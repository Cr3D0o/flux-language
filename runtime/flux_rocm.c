// FLUX AMD ROCm/HIP backend.
//
// The HIP runtime and hipRTC are loaded dynamically so a FLUX binary builds and
// runs on machines without ROCm installed (gpu.available() returns false and
// GPU operations report a clear unavailable error). HIP kernel source is
// compiled at runtime by hipRTC for the selected AMD GPU architecture, buffers
// are device allocations with generation-checked handles, and launches are
// queued on one HIP stream with event-based asynchronous futures.
#include "gpu_backend.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef int hipError_t;
typedef int hipDevice_t;
typedef void *hipStream_t;
typedef void *hipEvent_t;
typedef void *hipModule_t;
typedef void *hipFunction_t;
typedef struct hiprtcProgram *hiprtcProgram;

#define HIP_SUCCESS 0
#define HIP_ERROR_NOT_READY 600
#define ROCM_MAX_ARGS 64
#define ROCM_MAX_PARAMS 256
#define ROCM_MAX_FUTURES 256
#define ROCM_MAX_SLOTS 1048576u
#define HIP_ATTR_INTEGRATED 16
#define HIP_ATTR_CC_MAJOR 23
#define HIP_ATTR_MAX_BLOCK_DIM_X 26
#define HIP_ATTR_MAX_BLOCK_DIM_Y 27
#define HIP_ATTR_MAX_BLOCK_DIM_Z 28
#define HIP_ATTR_MAX_GRID_DIM_X 29
#define HIP_ATTR_MAX_GRID_DIM_Y 30
#define HIP_ATTR_MAX_GRID_DIM_Z 31
#define HIP_ATTR_MAX_THREADS_PER_BLOCK 56
#define HIP_ATTR_CC_MINOR 61
#define HIP_ATTR_MP_COUNT 63
#define HIP_ATTR_MAX_SHARED_PER_BLOCK 74
#define HIP_ATTR_WARP_SIZE 87

typedef struct {
    hipError_t (*hipGetDeviceCount)(int *count);
    hipError_t (*hipSetDevice)(int device);
    hipError_t (*hipGetDevice)(int *device);
    hipError_t (*hipDeviceGetAttribute)(int *pi, int attr, int device);
    hipError_t (*hipDeviceGetName)(char *name, int len, int device);
    hipError_t (*hipDeviceTotalMem)(size_t *bytes, int device);
    hipError_t (*hipGetDevicePropertiesR0600)(void *props, int device);
    hipError_t (*hipStreamCreate)(hipStream_t *stream);
    hipError_t (*hipStreamDestroy)(hipStream_t stream);
    hipError_t (*hipStreamSynchronize)(hipStream_t stream);
    hipError_t (*hipMalloc)(void **ptr, size_t size);
    hipError_t (*hipFree)(void *ptr);
    hipError_t (*hipMemcpyHtoD)(void *dst, const void *src, size_t size);
    hipError_t (*hipMemcpyDtoH)(void *dst, void *src, size_t size);
    hipError_t (*hipMemsetD32)(void *dst, int value, size_t count);
    hipError_t (*hipEventCreate)(hipEvent_t *event);
    hipError_t (*hipEventRecord)(hipEvent_t event, hipStream_t stream);
    hipError_t (*hipEventQuery)(hipEvent_t event);
    hipError_t (*hipEventSynchronize)(hipEvent_t event);
    hipError_t (*hipEventElapsedTime)(float *ms, hipEvent_t start, hipEvent_t stop);
    hipError_t (*hipEventDestroy)(hipEvent_t event);
    hipError_t (*hipModuleLoadData)(hipModule_t *module, const void *image);
    hipError_t (*hipModuleUnload)(hipModule_t module);
    hipError_t (*hipModuleGetFunction)(hipFunction_t *function, hipModule_t module, const char *name);
    hipError_t (*hipModuleLaunchKernel)(hipFunction_t f, unsigned int gx, unsigned int gy, unsigned int gz,
                                        unsigned int bx, unsigned int by, unsigned int bz,
                                        unsigned int sharedMemBytes, hipStream_t stream,
                                        void **kernelParams, void **extra);
    const char *(*hipGetErrorString)(hipError_t error);
} HipApi;

typedef struct {
    int (*hiprtcCreateProgram)(hiprtcProgram *prog, const char *src, const char *name,
                               int numHeaders, const char *const *headers, const char *const *includeNames);
    int (*hiprtcCompileProgram)(hiprtcProgram prog, int numOptions, const char *const *options);
    int (*hiprtcGetProgramLogSize)(hiprtcProgram prog, size_t *logSizeRet);
    int (*hiprtcGetProgramLog)(hiprtcProgram prog, char *log);
    int (*hiprtcGetCodeSize)(hiprtcProgram prog, size_t *codeSizeRet);
    int (*hiprtcGetCode)(hiprtcProgram prog, char *code);
    int (*hiprtcDestroyProgram)(hiprtcProgram *prog);
    const char *(*hiprtcGetErrorString)(int result);
} HiprtcApi;

typedef struct {
    void *ptr;
    uint64_t count;
    uint64_t bytes;
    uint32_t gen;
    int live;
} RocmBuf;

typedef struct {
    uint32_t gen;
    int used;
    int finished;
    int failed;
    int reusable;
    hipEvent_t start;
    hipEvent_t end;
    uint64_t gpu_ns;
} RocmFuture;

static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static HipApi g_hip;
static HiprtcApi g_rt;
static void *g_hip_lib = NULL;
static void *g_rt_lib = NULL;
static int g_hip_tried = 0;
static int g_hip_ok = 0;
static char g_hip_err[512];
static int g_rt_tried = 0;
static int g_rt_ok = 0;
static char g_rt_err[512];
static int64_t g_device_count = -1;
static int64_t g_selected = 0;

static int g_context_ready = 0;
static hipStream_t g_stream = NULL;
static int g_max_threads = 1024;
static int g_max_shared = 65536;
static int g_warp_size = 64;
static int g_max_grid_x = 2147483647;
static int64_t g_global_bytes = 0;
static int g_integrated = 0;
static int64_t g_cc_major = 0;
static int64_t g_cc_minor = 0;
static int64_t g_mp_count = 0;

static int g_ready = 0;
static hipModule_t g_module = NULL;
static hipFunction_t *g_funcs = NULL;
static int g_kernel_count = 0;

static RocmBuf *g_bufs = NULL;
static size_t g_buf_cap = 0;
static size_t g_buf_count = 0;
static uint32_t *g_free_slots = NULL;
static size_t g_free_len = 0;
static size_t g_free_cap = 0;

static int g_batch_open = 0;
static uint64_t g_batch_launches = 0;
static hipEvent_t g_batch_start = NULL;
static RocmFuture g_futures[ROCM_MAX_FUTURES];
static uint64_t g_last_gpu_ns = 0;

static int gpu_disabled_env(void) {
    const char *env = getenv("FLUX_DISABLE_GPU");
    return env && env[0] && atoi(env) != 0;
}

static const char *hip_err(hipError_t r) {
    const char *s = NULL;
    if (g_hip.hipGetErrorString && g_hip.hipGetErrorString(r)) s = g_hip.hipGetErrorString(r);
    return s ? s : "unknown HIP error";
}

static const char *rtc_err(int r) {
    const char *s = NULL;
    if (g_rt.hiprtcGetErrorString) s = g_rt.hiprtcGetErrorString(r);
    return s ? s : "unknown hipRTC error";
}

static void rocm_fail(const char *fmt, ...) {
    char msg[2048];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(msg, sizeof(msg), fmt, ap);
    va_end(ap);
    fprintf(stderr, "FLUX GPU error: %s\n", msg);
    fflush(NULL);
    _exit(1);
}

static int load_sym(void *lib, const char *name, void *dst, size_t size) {
    void *p = dlsym(lib, name);
    if (!p) return 0;
    memcpy(dst, &p, size < sizeof(p) ? size : sizeof(p));
    return 1;
}

static void *open_first(const char *env_name, const char *const *names) {
    const char *env = getenv(env_name);
    if (env && env[0]) return dlopen(env, RTLD_NOW | RTLD_LOCAL);
    for (int i = 0; names[i]; i++) {
        void *h = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
        if (h) return h;
    }
    return NULL;
}

#define LOAD_HIP_REQ(field, sym) \
    do { if (!load_sym(g_hip_lib, (sym), &(g_hip.field), sizeof(g_hip.field))) { \
        snprintf(g_hip_err, sizeof(g_hip_err), "HIP symbol %s is missing", (sym)); return 0; } } while (0)
#define LOAD_RTC_REQ(field, sym) \
    do { if (!load_sym(g_rt_lib, (sym), &(g_rt.field), sizeof(g_rt.field))) { \
        snprintf(g_rt_err, sizeof(g_rt_err), "hipRTC symbol %s is missing", (sym)); return 0; } } while (0)

static int ensure_hip_locked(void) {
    if (g_hip_tried) return g_hip_ok;
    g_hip_tried = 1;
    static const char *names[] = {
        "libamdhip64.so", "libamdhip64.so.7", "libamdhip64.so.6", "libamdhip64.so.5",
        "/opt/rocm/lib/libamdhip64.so", "/opt/rocm/lib64/libamdhip64.so",
        "libamdhip64.dylib", NULL
    };
    g_hip_lib = open_first("FLUX_HIP_LIB", names);
    if (!g_hip_lib) {
        snprintf(g_hip_err, sizeof(g_hip_err), "HIP runtime library not found (install ROCm)");
        return 0;
    }
    LOAD_HIP_REQ(hipGetDeviceCount, "hipGetDeviceCount");
    LOAD_HIP_REQ(hipSetDevice, "hipSetDevice");
    LOAD_HIP_REQ(hipDeviceGetAttribute, "hipDeviceGetAttribute");
    LOAD_HIP_REQ(hipDeviceGetName, "hipDeviceGetName");
    LOAD_HIP_REQ(hipDeviceTotalMem, "hipDeviceTotalMem");
    LOAD_HIP_REQ(hipStreamCreate, "hipStreamCreate");
    LOAD_HIP_REQ(hipStreamSynchronize, "hipStreamSynchronize");
    LOAD_HIP_REQ(hipMalloc, "hipMalloc");
    LOAD_HIP_REQ(hipFree, "hipFree");
    LOAD_HIP_REQ(hipMemcpyHtoD, "hipMemcpyHtoD");
    LOAD_HIP_REQ(hipMemcpyDtoH, "hipMemcpyDtoH");
    LOAD_HIP_REQ(hipMemsetD32, "hipMemsetD32");
    LOAD_HIP_REQ(hipEventCreate, "hipEventCreate");
    LOAD_HIP_REQ(hipEventRecord, "hipEventRecord");
    LOAD_HIP_REQ(hipEventQuery, "hipEventQuery");
    LOAD_HIP_REQ(hipEventSynchronize, "hipEventSynchronize");
    LOAD_HIP_REQ(hipEventElapsedTime, "hipEventElapsedTime");
    LOAD_HIP_REQ(hipEventDestroy, "hipEventDestroy");
    LOAD_HIP_REQ(hipModuleLoadData, "hipModuleLoadData");
    LOAD_HIP_REQ(hipModuleGetFunction, "hipModuleGetFunction");
    LOAD_HIP_REQ(hipModuleLaunchKernel, "hipModuleLaunchKernel");
    (void)load_sym(g_hip_lib, "hipGetDevicePropertiesR0600", &g_hip.hipGetDevicePropertiesR0600, sizeof(g_hip.hipGetDevicePropertiesR0600));
    (void)load_sym(g_hip_lib, "hipStreamDestroy", &g_hip.hipStreamDestroy, sizeof(g_hip.hipStreamDestroy));
    (void)load_sym(g_hip_lib, "hipModuleUnload", &g_hip.hipModuleUnload, sizeof(g_hip.hipModuleUnload));
    (void)load_sym(g_hip_lib, "hipGetDevice", &g_hip.hipGetDevice, sizeof(g_hip.hipGetDevice));
    (void)load_sym(g_hip_lib, "hipGetErrorString", &g_hip.hipGetErrorString, sizeof(g_hip.hipGetErrorString));
    g_hip_ok = 1;
    return 1;
}

static int ensure_hiprtc_locked(void) {
    if (g_rt_tried) return g_rt_ok;
    g_rt_tried = 1;
    static const char *names[] = {
        "libhiprtc.so", "libhiprtc.so.7", "libhiprtc.so.6", "libhiprtc.so.5",
        "/opt/rocm/lib/libhiprtc.so", "/opt/rocm/lib64/libhiprtc.so",
        "libhiprtc.dylib", NULL
    };
    g_rt_lib = open_first("FLUX_HIPRTC_LIB", names);
    if (!g_rt_lib) {
        snprintf(g_rt_err, sizeof(g_rt_err), "hipRTC library not found (install ROCm)");
        return 0;
    }
    LOAD_RTC_REQ(hiprtcCreateProgram, "hiprtcCreateProgram");
    LOAD_RTC_REQ(hiprtcCompileProgram, "hiprtcCompileProgram");
    LOAD_RTC_REQ(hiprtcGetProgramLogSize, "hiprtcGetProgramLogSize");
    LOAD_RTC_REQ(hiprtcGetProgramLog, "hiprtcGetProgramLog");
    LOAD_RTC_REQ(hiprtcGetCodeSize, "hiprtcGetCodeSize");
    LOAD_RTC_REQ(hiprtcGetCode, "hiprtcGetCode");
    LOAD_RTC_REQ(hiprtcDestroyProgram, "hiprtcDestroyProgram");
    (void)load_sym(g_rt_lib, "hiprtcGetErrorString", &g_rt.hiprtcGetErrorString, sizeof(g_rt.hiprtcGetErrorString));
    g_rt_ok = 1;
    return 1;
}

static int64_t device_count_locked(void) {
    if (gpu_disabled_env()) return 0;
    if (g_device_count >= 0) return g_device_count;
    if (!ensure_hip_locked()) {
        g_device_count = 0;
        return 0;
    }
    int n = 0;
    hipError_t r = g_hip.hipGetDeviceCount(&n);
    if (r != HIP_SUCCESS || n < 0) {
        snprintf(g_hip_err, sizeof(g_hip_err), "HIP device enumeration failed: %s", hip_err(r));
        g_device_count = 0;
        return 0;
    }
    g_device_count = (int64_t)n;
    return g_device_count;
}

static int ensure_context_locked(void) {
    if (g_context_ready) return 1;
    if (!ensure_hip_locked()) return 0;
    int64_t n = device_count_locked();
    if (g_selected < 0 || g_selected >= n) {
        snprintf(g_hip_err, sizeof(g_hip_err), "ROCm device %lld is not available", (long long)g_selected);
        return 0;
    }
    hipError_t r = g_hip.hipSetDevice((int)g_selected);
    if (r != HIP_SUCCESS) {
        snprintf(g_hip_err, sizeof(g_hip_err), "ROCm device selection failed: %s", hip_err(r));
        return 0;
    }
    r = g_hip.hipStreamCreate(&g_stream);
    if (r != HIP_SUCCESS) {
        g_stream = NULL;
        snprintf(g_hip_err, sizeof(g_hip_err), "ROCm stream creation failed: %s", hip_err(r));
        return 0;
    }
    int dev = (int)g_selected;
    int v = 0;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_THREADS_PER_BLOCK, dev) == HIP_SUCCESS && v > 0) g_max_threads = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_SHARED_PER_BLOCK, dev) == HIP_SUCCESS && v > 0) g_max_shared = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_WARP_SIZE, dev) == HIP_SUCCESS && v > 0) g_warp_size = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_GRID_DIM_X, dev) == HIP_SUCCESS && v > 0) g_max_grid_x = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_INTEGRATED, dev) == HIP_SUCCESS) g_integrated = v != 0;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_CC_MAJOR, dev) == HIP_SUCCESS) g_cc_major = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_CC_MINOR, dev) == HIP_SUCCESS) g_cc_minor = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MP_COUNT, dev) == HIP_SUCCESS) g_mp_count = v;
    size_t total = 0;
    if (g_hip.hipDeviceTotalMem(&total, dev) == HIP_SUCCESS) g_global_bytes = (int64_t)total;
    g_context_ready = 1;
    return 1;
}

static RocmBuf *decode_locked(long handle, size_t *out_idx) {
    if (handle <= 0) return NULL;
    uint64_t u = (uint64_t)handle;
    uint64_t slot_plus = u & 0xFFFFFFFFULL;
    uint32_t gen = (uint32_t)(u >> 32);
    if (slot_plus == 0 || gen == 0) return NULL;
    size_t idx = (size_t)(slot_plus - 1);
    if (idx >= g_buf_count) return NULL;
    RocmBuf *b = &g_bufs[idx];
    if (!b->live || b->gen != gen) return NULL;
    if (out_idx) *out_idx = idx;
    return b;
}

static RocmFuture *future_decode_locked(int64_t token) {
    if (token <= 0) return NULL;
    uint64_t u = (uint64_t)token;
    uint64_t slot_plus = u & 0xFFFFULL;
    uint32_t gen = (uint32_t)(u >> 16);
    if (slot_plus == 0 || gen == 0) return NULL;
    size_t idx = (size_t)(slot_plus - 1);
    if (idx >= ROCM_MAX_FUTURES) return NULL;
    RocmFuture *f = &g_futures[idx];
    if (!f->used || f->gen != gen) return NULL;
    return f;
}

static void finalize_future_locked(RocmFuture *f) {
    if (f->finished) return;
    float ms = 0.0f;
    if (g_hip.hipEventElapsedTime(&ms, f->start, f->end) == HIP_SUCCESS && ms >= 0.0f) {
        f->gpu_ns = (uint64_t)((double)ms * 1e6);
    } else {
        f->gpu_ns = 0;
    }
    f->finished = 1;
    g_last_gpu_ns = f->gpu_ns;
}

static void rocm_sync_locked(void) {
    if (!g_context_ready || !g_stream) return;
    hipEvent_t end = NULL;
    int had_batch = g_batch_open && g_batch_launches > 0;
    if (had_batch) {
        hipError_t er = g_hip.hipEventCreate(&end);
        if (er != HIP_SUCCESS) rocm_fail("ROCm event creation failed: %s", hip_err(er));
        er = g_hip.hipEventRecord(end, g_stream);
        if (er != HIP_SUCCESS) rocm_fail("ROCm event record failed: %s", hip_err(er));
    }
    hipError_t r = g_hip.hipStreamSynchronize(g_stream);
    if (r != HIP_SUCCESS) rocm_fail("ROCm stream synchronisation failed: %s", hip_err(r));
    if (had_batch) {
        float ms = 0.0f;
        if (g_hip.hipEventElapsedTime(&ms, g_batch_start, end) == HIP_SUCCESS && ms >= 0.0f) {
            g_last_gpu_ns = (uint64_t)((double)ms * 1e6);
        }
        g_hip.hipEventDestroy(end);
        g_hip.hipEventDestroy(g_batch_start);
        g_batch_start = NULL;
        g_batch_open = 0;
        g_batch_launches = 0;
    }
}

static int32_t rocm_available(void) {
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    int ok = ensure_hip_locked() && device_count_locked() > 0;
    pthread_mutex_unlock(&g_lock);
    return ok ? 1 : 0;
}

static int64_t rocm_device_count(void) {
    pthread_mutex_lock(&g_lock);
    int64_t n = device_count_locked();
    pthread_mutex_unlock(&g_lock);
    return n;
}

static int32_t rocm_select_device(int64_t index) {
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    int64_t n = device_count_locked();
    if (index < 0 || index >= n) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if ((g_context_ready || g_ready) && index != g_selected) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    g_selected = index;
    pthread_mutex_unlock(&g_lock);
    return 1;
}

static int64_t rocm_device_index(void) {
    pthread_mutex_lock(&g_lock);
    int64_t n = device_count_locked();
    int64_t idx = n > 0 ? g_selected : -1;
    pthread_mutex_unlock(&g_lock);
    return idx;
}

static int rocm_caps(FluxGpuCaps *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    out->selected_device = -1;
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    if (!ensure_hip_locked() || device_count_locked() <= 0) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (g_selected < 0 || g_selected >= g_device_count) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    int dev = (int)g_selected;
    out->available = 1;
    out->device_count = g_device_count;
    out->selected_device = g_selected;
    int v = 0;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_THREADS_PER_BLOCK, dev) == HIP_SUCCESS) out->max_threads_per_group = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_SHARED_PER_BLOCK, dev) == HIP_SUCCESS) out->max_shared_bytes = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_WARP_SIZE, dev) == HIP_SUCCESS) out->subgroup_size = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_INTEGRATED, dev) == HIP_SUCCESS) out->unified_memory = v != 0;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_BLOCK_DIM_X, dev) == HIP_SUCCESS) out->max_threads_dim[0] = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_BLOCK_DIM_Y, dev) == HIP_SUCCESS) out->max_threads_dim[1] = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MAX_BLOCK_DIM_Z, dev) == HIP_SUCCESS) out->max_threads_dim[2] = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_CC_MAJOR, dev) == HIP_SUCCESS) out->compute_capability_major = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_CC_MINOR, dev) == HIP_SUCCESS) out->compute_capability_minor = v;
    if (g_hip.hipDeviceGetAttribute(&v, HIP_ATTR_MP_COUNT, dev) == HIP_SUCCESS) out->multiprocessor_count = v;
    size_t total = 0;
    if (g_hip.hipDeviceTotalMem(&total, dev) == HIP_SUCCESS) out->global_bytes = (int64_t)total;
    char name[256];
    name[0] = '\0';
    if (g_hip.hipDeviceGetName(name, (int)sizeof(name), dev) == HIP_SUCCESS) {
        strncpy(out->device_name, name, sizeof(out->device_name) - 1);
        out->device_name[sizeof(out->device_name) - 1] = '\0';
    }
    pthread_mutex_unlock(&g_lock);
    return 1;
}

static int get_gcn_arch_locked(char *out, size_t out_size) {
    out[0] = '\0';
    if (!g_hip.hipGetDevicePropertiesR0600) return 0;
    // ROCm 6/7 hipDeviceProp_tR0600 layout: gcnArchName is at byte offset 1160.
    unsigned char props[1600];
    memset(props, 0, sizeof(props));
    hipError_t r = g_hip.hipGetDevicePropertiesR0600(props, (int)g_selected);
    if (r != HIP_SUCCESS) return 0;
    const char *arch = (const char *)(props + 1160);
    size_t n = 0;
    while (n + 1 < out_size && n < 256 && arch[n] != '\0') {
        out[n] = arch[n];
        n++;
    }
    out[n] = '\0';
    return n > 0;
}

static void rocm_init_text(const char *source, int count) {
    if (!source || count < 0) rocm_fail("invalid ROCm kernel source");
    pthread_mutex_lock(&g_lock);
    if (g_ready) {
        pthread_mutex_unlock(&g_lock);
        return;
    }
    if (!ensure_context_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_hip_err[0] ? g_hip_err : "no ROCm device is available");
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm backend unavailable: %s", e);
        return;
    }
    if (!ensure_hiprtc_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_rt_err[0] ? g_rt_err : "hipRTC is not available");
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm backend unavailable: %s", e);
        return;
    }
    char arch[300];
    char arch_opt[320];
    const char *opts[4];
    int nopts = 0;
    if (get_gcn_arch_locked(arch, sizeof(arch))) {
        snprintf(arch_opt, sizeof(arch_opt), "--gpu-architecture=%s", arch);
        opts[nopts++] = arch_opt;
    }
    opts[nopts++] = "-std=c++17";
    opts[nopts++] = "-O3";
    opts[nopts++] = "-DFLUX_HIP=1";
    hiprtcProgram prog = NULL;
    int nr = g_rt.hiprtcCreateProgram(&prog, source, "flux_kernels.hip", 0, NULL, NULL);
    if (nr != 0 || !prog) rocm_fail("hipRTC program creation failed: %s", rtc_err(nr));
    nr = g_rt.hiprtcCompileProgram(prog, nopts, opts);
    if (nr != 0) {
        size_t log_size = 0;
        char *log = NULL;
        g_rt.hiprtcGetProgramLogSize(prog, &log_size);
        if (log_size > 0) {
            log = (char *)malloc(log_size + 1);
            if (log) {
                if (g_rt.hiprtcGetProgramLog(prog, log) == 0) log[log_size] = '\0';
                else log[0] = '\0';
            }
        }
        g_rt.hiprtcDestroyProgram(&prog);
        pthread_mutex_unlock(&g_lock);
        rocm_fail("HIP kernel compilation failed: %s", log && log[0] ? log : rtc_err(nr));
        free(log);
        return;
    }
    size_t code_size = 0;
    nr = g_rt.hiprtcGetCodeSize(prog, &code_size);
    if (nr != 0 || code_size == 0) {
        g_rt.hiprtcDestroyProgram(&prog);
        pthread_mutex_unlock(&g_lock);
        rocm_fail("hipRTC code extraction failed: %s", rtc_err(nr));
        return;
    }
    char *code = (char *)malloc(code_size);
    if (!code) {
        g_rt.hiprtcDestroyProgram(&prog);
        pthread_mutex_unlock(&g_lock);
        rocm_fail("out of host memory for hipRTC code object");
        return;
    }
    nr = g_rt.hiprtcGetCode(prog, code);
    g_rt.hiprtcDestroyProgram(&prog);
    if (nr != 0) {
        free(code);
        pthread_mutex_unlock(&g_lock);
        rocm_fail("hipRTC code extraction failed: %s", rtc_err(nr));
        return;
    }
    hipError_t r = g_hip.hipModuleLoadData(&g_module, code);
    free(code);
    if (r != HIP_SUCCESS) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm module load failed: %s", hip_err(r));
        return;
    }
    g_kernel_count = count;
    if (count > 0) {
        g_funcs = (hipFunction_t *)calloc((size_t)count, sizeof(hipFunction_t));
        if (!g_funcs) {
            pthread_mutex_unlock(&g_lock);
            rocm_fail("out of host memory for ROCm kernel table");
            return;
        }
        for (int i = 0; i < count; i++) {
            char name[64];
            snprintf(name, sizeof(name), "flux_kernel_%d", i);
            r = g_hip.hipModuleGetFunction(&g_funcs[i], g_module, name);
            if (r != HIP_SUCCESS) {
                pthread_mutex_unlock(&g_lock);
                rocm_fail("ROCm kernel function %s is missing: %s", name, hip_err(r));
                return;
            }
        }
    }
    g_ready = 1;
    pthread_mutex_unlock(&g_lock);
}

static void rocm_init_binary(const uint8_t *data, uint64_t len, int count) {
    (void)data; (void)len; (void)count;
    rocm_fail("ROCm backend expects HIP source kernels, not binary data");
}

static long rocm_alloc(uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    if (!ensure_context_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_hip_err[0] ? g_hip_err : "no ROCm device is available");
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm backend unavailable: %s", e);
        return 0;
    }
    if (elem_size == 0) elem_size = 1;
    if (count > UINT64_MAX / elem_size) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("GPU allocation size overflow");
        return 0;
    }
    uint64_t bytes = count * elem_size;
    uint64_t alloc_bytes = bytes == 0 ? 1 : bytes;
    void *ptr = NULL;
    hipError_t r = g_hip.hipMalloc(&ptr, (size_t)alloc_bytes);
    if (r != HIP_SUCCESS || !ptr) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm buffer allocation failed: %s", hip_err(r));
        return 0;
    }
    size_t idx = 0;
    if (g_free_len > 0) {
        idx = (size_t)g_free_slots[--g_free_len];
    } else {
        if (g_buf_count >= ROCM_MAX_SLOTS) {
            g_hip.hipFree(ptr);
            pthread_mutex_unlock(&g_lock);
            rocm_fail("too many live ROCm buffers");
            return 0;
        }
        if (g_buf_count == g_buf_cap) {
            size_t cap = g_buf_cap ? g_buf_cap * 2 : 64;
            if (cap > ROCM_MAX_SLOTS) cap = ROCM_MAX_SLOTS;
            RocmBuf *nb = (RocmBuf *)realloc(g_bufs, cap * sizeof(RocmBuf));
            if (!nb) {
                g_hip.hipFree(ptr);
                pthread_mutex_unlock(&g_lock);
                rocm_fail("out of host memory for ROCm buffer table");
                return 0;
            }
            memset(nb + g_buf_cap, 0, (cap - g_buf_cap) * sizeof(RocmBuf));
            g_bufs = nb;
            g_buf_cap = cap;
        }
        idx = g_buf_count++;
    }
    RocmBuf *b = &g_bufs[idx];
    uint32_t gen = b->gen + 1;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    memset(b, 0, sizeof(*b));
    b->gen = gen;
    b->ptr = ptr;
    b->count = count;
    b->bytes = bytes;
    b->live = 1;
    long handle = (long)(((uint64_t)gen << 32) | (uint64_t)(idx + 1));
    pthread_mutex_unlock(&g_lock);
    return handle;
}

static void rocm_free(long handle) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    RocmBuf *b = decode_locked(handle, &idx);
    if (!b) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("invalid GPU buffer handle in free");
        return;
    }
    rocm_sync_locked();
    b = &g_bufs[idx];
    hipError_t r = g_hip.hipFree(b->ptr);
    if (r != HIP_SUCCESS) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm buffer free failed: %s", hip_err(r));
        return;
    }
    b->ptr = NULL;
    b->count = 0;
    b->bytes = 0;
    b->live = 0;
    if (g_free_len == g_free_cap) {
        size_t cap = g_free_cap ? g_free_cap * 2 : 64;
        uint32_t *ns = (uint32_t *)realloc(g_free_slots, cap * sizeof(uint32_t));
        if (ns) {
            g_free_slots = ns;
            g_free_cap = cap;
        }
    }
    if (g_free_len < g_free_cap) g_free_slots[g_free_len++] = (uint32_t)idx;
    pthread_mutex_unlock(&g_lock);
}

static void fill_u32_locked(long handle, uint64_t count, uint32_t bits) {
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU fill out of bounds"); return; }
    rocm_sync_locked();
    if (count > 0) {
        hipError_t r = g_hip.hipMemsetD32(b->ptr, (int)bits, (size_t)count);
        if (r != HIP_SUCCESS) { pthread_mutex_unlock(&g_lock); rocm_fail("ROCm fill failed: %s", hip_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void rocm_fill_f32(long handle, uint64_t count, float value) {
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    pthread_mutex_lock(&g_lock);
    fill_u32_locked(handle, count, bits);
}

static void rocm_fill_i32(long handle, uint64_t count, int32_t value) {
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    pthread_mutex_lock(&g_lock);
    fill_u32_locked(handle, count, bits);
}

static void rocm_fill_u32(long handle, uint64_t count, uint32_t value) {
    pthread_mutex_lock(&g_lock);
    fill_u32_locked(handle, count, value);
}

static void rocm_fill_f64(long handle, uint64_t count, double value) {
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU fill out of bounds"); return; }
    rocm_sync_locked();
    enum { CHUNK = 512 };
    double chunk[CHUNK];
    for (int i = 0; i < CHUNK; i++) chunk[i] = value;
    uint64_t done = 0;
    while (done < count) {
        uint64_t n = count - done;
        if (n > CHUNK) n = CHUNK;
        hipError_t r = g_hip.hipMemcpyHtoD((char *)b->ptr + done * 8, chunk, (size_t)(n * 8));
        if (r != HIP_SUCCESS) { pthread_mutex_unlock(&g_lock); rocm_fail("ROCm fill failed: %s", hip_err(r)); return; }
        done += n;
    }
    pthread_mutex_unlock(&g_lock);
}

static float rocm_read_f32(long handle, uint64_t index) {
    float value = 0.0f;
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return 0.0f; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU buffer index out of bounds"); return 0.0f; }
    rocm_sync_locked();
    hipError_t r = g_hip.hipMemcpyDtoH(&value, (char *)b->ptr + index * 4, 4);
    pthread_mutex_unlock(&g_lock);
    if (r != HIP_SUCCESS) rocm_fail("ROCm read failed: %s", hip_err(r));
    return value;
}

static int32_t rocm_read_i32(long handle, uint64_t index) {
    int32_t value = 0;
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return 0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU buffer index out of bounds"); return 0; }
    rocm_sync_locked();
    hipError_t r = g_hip.hipMemcpyDtoH(&value, (char *)b->ptr + index * 4, 4);
    pthread_mutex_unlock(&g_lock);
    if (r != HIP_SUCCESS) rocm_fail("ROCm read failed: %s", hip_err(r));
    return value;
}

static uint32_t rocm_read_u32(long handle, uint64_t index) {
    uint32_t value = 0;
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return 0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU buffer index out of bounds"); return 0; }
    rocm_sync_locked();
    hipError_t r = g_hip.hipMemcpyDtoH(&value, (char *)b->ptr + index * 4, 4);
    pthread_mutex_unlock(&g_lock);
    if (r != HIP_SUCCESS) rocm_fail("ROCm read failed: %s", hip_err(r));
    return value;
}

static double rocm_read_f64(long handle, uint64_t index) {
    double value = 0.0;
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return 0.0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU buffer index out of bounds"); return 0.0; }
    rocm_sync_locked();
    hipError_t r = g_hip.hipMemcpyDtoH(&value, (char *)b->ptr + index * 8, 8);
    pthread_mutex_unlock(&g_lock);
    if (r != HIP_SUCCESS) rocm_fail("ROCm read failed: %s", hip_err(r));
    return value;
}

static void write_bytes_locked(long handle, uint64_t index, uint64_t elem_size, const void *src, const char *what) {
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU buffer index out of bounds"); return; }
    rocm_sync_locked();
    hipError_t r = g_hip.hipMemcpyHtoD((char *)b->ptr + index * elem_size, src, (size_t)elem_size);
    pthread_mutex_unlock(&g_lock);
    if (r != HIP_SUCCESS) rocm_fail("ROCm %s failed: %s", what, hip_err(r));
}

static void rocm_write_f32(long handle, uint64_t index, float value) {
    pthread_mutex_lock(&g_lock);
    write_bytes_locked(handle, index, 4, &value, "write");
}
static void rocm_write_i32(long handle, uint64_t index, int32_t value) {
    pthread_mutex_lock(&g_lock);
    write_bytes_locked(handle, index, 4, &value, "write");
}
static void rocm_write_u32(long handle, uint64_t index, uint32_t value) {
    pthread_mutex_lock(&g_lock);
    write_bytes_locked(handle, index, 4, &value, "write");
}
static void rocm_write_f64(long handle, uint64_t index, double value) {
    pthread_mutex_lock(&g_lock);
    write_bytes_locked(handle, index, 8, &value, "write");
}

static void rocm_upload(long handle, const void *src, uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return; }
    if (elem_size != 4 || count != b->count || count * elem_size != b->bytes) {
        pthread_mutex_unlock(&g_lock); rocm_fail("GPU upload length or element size mismatch"); return;
    }
    if (b->bytes > 0) {
        rocm_sync_locked();
        hipError_t r = g_hip.hipMemcpyHtoD((char *)b->ptr, src, (size_t)b->bytes);
        if (r != HIP_SUCCESS) { pthread_mutex_unlock(&g_lock); rocm_fail("ROCm upload failed: %s", hip_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void rocm_download(long handle, void *dst, uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); rocm_fail("invalid GPU buffer handle"); return; }
    if (elem_size != 4 || count != b->count || count * elem_size != b->bytes) {
        pthread_mutex_unlock(&g_lock); rocm_fail("GPU download length or element size mismatch"); return;
    }
    if (b->bytes > 0) {
        rocm_sync_locked();
        hipError_t r = g_hip.hipMemcpyDtoH(dst, (char *)b->ptr, (size_t)b->bytes);
        if (r != HIP_SUCCESS) { pthread_mutex_unlock(&g_lock); rocm_fail("ROCm download failed: %s", hip_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void rocm_launch(int kernel_id, const long *handles, int nbufs,
                        const uint64_t *slots, int nslots, long grid, long group) {
    pthread_mutex_lock(&g_lock);
    if (!g_ready) { pthread_mutex_unlock(&g_lock); rocm_fail("GPU runtime is not initialized"); return; }
    if (kernel_id < 0 || kernel_id >= g_kernel_count) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("invalid GPU kernel id");
        return;
    }
    if (nbufs < 0 || nbufs > ROCM_MAX_ARGS || nslots < nbufs || nslots < 0) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("invalid GPU launch arguments");
        return;
    }
    if (grid < 0 || grid > 0x7FFFFFFFL || group < 0 || group > 0x7FFFFFFFL) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("invalid GPU launch grid or threadgroup size");
        return;
    }
    int nscalars = nslots - nbufs;
    int nparams = nbufs + nscalars + nbufs;
    if (nparams > ROCM_MAX_PARAMS) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("GPU kernel has too many parameters");
        return;
    }
    RocmBuf *bufs[ROCM_MAX_ARGS];
    uint64_t max_bytes = 0;
    for (int i = 0; i < nbufs; i++) {
        RocmBuf *b = decode_locked(handles[i], NULL);
        if (!b) {
            pthread_mutex_unlock(&g_lock);
            rocm_fail("invalid GPU buffer handle in launch");
            return;
        }
        bufs[i] = b;
        if (b->bytes > max_bytes) max_bytes = b->bytes;
    }
    int max_threads = g_max_threads > 0 ? g_max_threads : 1024;
    int warp = g_warp_size > 0 ? g_warp_size : 64;
    // Auto grid matches Metal: enough threads for the largest buffer when it
    // holds 4-byte elements (buffer byte size divided by four).
    long want = grid > 0 ? grid : (max_bytes > 0x7FFFFFFEULL ? 0x7FFFFFFFL : (long)((max_bytes + 3) / 4));
    long g;
    if (group > 0) {
        if (group > max_threads) {
            pthread_mutex_unlock(&g_lock);
            rocm_fail("GPU threadgroup size exceeds device limit");
            return;
        }
        g = group;
    } else {
        long auto_g = 256;
        if (auto_g > max_threads) auto_g = max_threads;
        long aligned = (auto_g / warp) * warp;
        if (aligned == 0) aligned = warp;
        if (aligned > max_threads) aligned = max_threads;
        auto_g = aligned;
        if (want > 0 && want < auto_g) {
            long w = want;
            long rounded = ((w + warp - 1) / warp) * warp;
            if (rounded < warp) rounded = warp;
            if (rounded < auto_g) auto_g = rounded;
        }
        if (auto_g < 1) auto_g = 1;
        g = auto_g;
    }
    long total;
    if (grid > 0) {
        total = grid;
    } else {
        long w = want < 1 ? 1 : want;
        if (w > 0x7FFFFFFFL - g) {
            pthread_mutex_unlock(&g_lock);
            rocm_fail("GPU launch grid is too large");
            return;
        }
        total = ((w + g - 1) / g) * g;
        if (total < g) total = g;
    }
    uint64_t blocks64 = ((uint64_t)total + (uint64_t)g - 1) / (uint64_t)g;
    if (blocks64 < 1) blocks64 = 1;
    if (blocks64 > (uint64_t)g_max_grid_x || blocks64 > 0x7FFFFFFFULL) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("GPU launch grid is too large");
        return;
    }
    uint64_t raw[ROCM_MAX_PARAMS];
    void *params[ROCM_MAX_PARAMS];
    for (int i = 0; i < nbufs; i++) raw[i] = (uint64_t)(uintptr_t)bufs[i]->ptr;
    for (int j = 0; j < nscalars; j++) raw[nbufs + j] = slots[j];
    for (int i = 0; i < nbufs; i++) raw[nbufs + nscalars + i] = bufs[i]->count;
    for (int i = 0; i < nparams; i++) params[i] = &raw[i];
    if (!g_batch_open) {
        hipError_t r = g_hip.hipEventCreate(&g_batch_start);
        if (r != HIP_SUCCESS) { pthread_mutex_unlock(&g_lock); rocm_fail("ROCm event creation failed: %s", hip_err(r)); return; }
        r = g_hip.hipEventRecord(g_batch_start, g_stream);
        if (r != HIP_SUCCESS) { pthread_mutex_unlock(&g_lock); rocm_fail("ROCm event record failed: %s", hip_err(r)); return; }
        g_batch_open = 1;
        g_batch_launches = 0;
    }
    hipError_t r = g_hip.hipModuleLaunchKernel(g_funcs[kernel_id], (unsigned int)blocks64, 1, 1,
                                               (unsigned int)g, 1, 1, 0, g_stream, params, NULL);
    if (r != HIP_SUCCESS) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm kernel launch failed: %s", hip_err(r));
        return;
    }
    g_batch_launches++;
    pthread_mutex_unlock(&g_lock);
}

static void rocm_sync(void) {
    pthread_mutex_lock(&g_lock);
    rocm_sync_locked();
    pthread_mutex_unlock(&g_lock);
}

static void destroy_future_events_locked(RocmFuture *f) {
    if (f->start) { g_hip.hipEventDestroy(f->start); f->start = NULL; }
    if (f->end) { g_hip.hipEventDestroy(f->end); f->end = NULL; }
}

static int64_t rocm_submit(void) {
    pthread_mutex_lock(&g_lock);
    if (!g_ready || !g_context_ready || !g_batch_open || g_batch_launches == 0) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    int slot = -1;
    for (int i = 0; i < ROCM_MAX_FUTURES; i++) {
        if (!g_futures[i].used || g_futures[i].reusable) { slot = i; break; }
    }
    if (slot < 0) {
        for (int i = 0; i < ROCM_MAX_FUTURES; i++) {
            if (g_futures[i].used && g_futures[i].finished) { slot = i; break; }
        }
    }
    if (slot < 0) {
        slot = 0;
        RocmFuture *old = &g_futures[0];
        if (!old->finished) {
            hipError_t r = g_hip.hipEventSynchronize(old->end);
            if (r != HIP_SUCCESS) {
                pthread_mutex_unlock(&g_lock);
                rocm_fail("ROCm future wait failed: %s", hip_err(r));
                return 0;
            }
            finalize_future_locked(old);
        }
    }
    hipEvent_t end = NULL;
    hipError_t r = g_hip.hipEventCreate(&end);
    if (r != HIP_SUCCESS) {
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm event creation failed: %s", hip_err(r));
        return 0;
    }
    r = g_hip.hipEventRecord(end, g_stream);
    if (r != HIP_SUCCESS) {
        g_hip.hipEventDestroy(end);
        pthread_mutex_unlock(&g_lock);
        rocm_fail("ROCm event record failed: %s", hip_err(r));
        return 0;
    }
    RocmFuture *f = &g_futures[slot];
    destroy_future_events_locked(f);
    uint32_t gen = f->gen + 1;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    memset(f, 0, sizeof(*f));
    f->used = 1;
    f->gen = gen;
    f->start = g_batch_start;
    f->end = end;
    f->reusable = 0;
    g_batch_start = NULL;
    g_batch_open = 0;
    g_batch_launches = 0;
    int64_t token = (int64_t)(((uint64_t)gen << 16) | (uint64_t)(slot + 1));
    pthread_mutex_unlock(&g_lock);
    return token;
}

static int32_t rocm_future_wait(int64_t token) {
    if (token == 0) return 1;
    pthread_mutex_lock(&g_lock);
    RocmFuture *f = future_decode_locked(token);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (!f->finished) {
        hipError_t r = g_hip.hipEventSynchronize(f->end);
        if (r != HIP_SUCCESS) {
            f->finished = 1;
            f->failed = 1;
            pthread_mutex_unlock(&g_lock);
            rocm_fail("ROCm future wait failed: %s", hip_err(r));
            return 0;
        }
        finalize_future_locked(f);
    }
    int32_t ok = f->failed ? 0 : 1;
    if (ok) {
        g_last_gpu_ns = f->gpu_ns;
        f->reusable = 1;
    }
    pthread_mutex_unlock(&g_lock);
    return ok;
}

static int32_t rocm_future_done(int64_t token) {
    if (token == 0) return 1;
    pthread_mutex_lock(&g_lock);
    RocmFuture *f = future_decode_locked(token);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (f->finished) {
        int32_t ok = f->failed ? 0 : 1;
        if (ok) g_last_gpu_ns = f->gpu_ns;
        pthread_mutex_unlock(&g_lock);
        return ok;
    }
    hipError_t q = g_hip.hipEventQuery(f->end);
    if (q == HIP_SUCCESS) {
        finalize_future_locked(f);
        pthread_mutex_unlock(&g_lock);
        return 1;
    }
    if (q != HIP_ERROR_NOT_READY) {
        f->finished = 1;
        f->failed = 1;
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    pthread_mutex_unlock(&g_lock);
    return 0;
}

static int64_t rocm_future_gpu_ns(int64_t token) {
    if (token == 0) return 0;
    pthread_mutex_lock(&g_lock);
    RocmFuture *f = future_decode_locked(token);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (!f->finished) {
        hipError_t q = g_hip.hipEventQuery(f->end);
        if (q == HIP_SUCCESS) finalize_future_locked(f);
        else if (q != HIP_ERROR_NOT_READY) { f->finished = 1; f->failed = 1; }
    }
    int64_t ns = (f->finished && !f->failed) ? (int64_t)f->gpu_ns : 0;
    pthread_mutex_unlock(&g_lock);
    return ns;
}

static int64_t rocm_last_gpu_ns(void) {
    pthread_mutex_lock(&g_lock);
    int64_t ns = (int64_t)g_last_gpu_ns;
    pthread_mutex_unlock(&g_lock);
    return ns;
}

static uint64_t rocm_bytes(long handle) {
    pthread_mutex_lock(&g_lock);
    RocmBuf *b = decode_locked(handle, NULL);
    uint64_t bytes = b ? b->bytes : 0;
    pthread_mutex_unlock(&g_lock);
    return bytes;
}

static void rocm_cleanup(void) {
    pthread_mutex_lock(&g_lock);
    if (g_context_ready) {
        rocm_sync_locked();
        for (size_t i = 0; i < ROCM_MAX_FUTURES; i++) {
            RocmFuture *f = &g_futures[i];
            if (!f->used) continue;
            if (!f->finished && f->end) finalize_future_locked(f);
            destroy_future_events_locked(f);
        }
    }
    pthread_mutex_unlock(&g_lock);
}

static void __attribute__((destructor)) flux_rocm_shutdown(void) {
    pthread_mutex_lock(&g_lock);
    if (g_context_ready && g_stream) g_hip.hipStreamSynchronize(g_stream);
    if (g_module && g_hip.hipModuleUnload) g_hip.hipModuleUnload(g_module);
    g_module = NULL;
    free(g_funcs);
    g_funcs = NULL;
    if (g_context_ready && g_stream && g_hip.hipStreamDestroy) g_hip.hipStreamDestroy(g_stream);
    g_stream = NULL;
    for (size_t i = 0; i < ROCM_MAX_FUTURES; i++) {
        if (!g_futures[i].used) continue;
        destroy_future_events_locked(&g_futures[i]);
        g_futures[i].used = 0;
    }
    if (g_batch_start && g_hip.hipEventDestroy) g_hip.hipEventDestroy(g_batch_start);
    g_batch_start = NULL;
    for (size_t i = 0; i < g_buf_count; i++) {
        if (g_bufs[i].live && g_hip.hipFree) g_hip.hipFree(g_bufs[i].ptr);
    }
    free(g_bufs);
    g_bufs = NULL;
    g_buf_count = 0;
    g_buf_cap = 0;
    free(g_free_slots);
    g_free_slots = NULL;
    if (g_hip_lib) dlclose(g_hip_lib);
    if (g_rt_lib) dlclose(g_rt_lib);
    g_hip_lib = NULL;
    g_rt_lib = NULL;
    pthread_mutex_unlock(&g_lock);
}

const FluxGpuBackendOps flux_gpu_backend_rocm_ops = {
    .kind = FLUX_GPU_BACKEND_ROCM,
    .name = "rocm",
    .available = rocm_available,
    .device_count = rocm_device_count,
    .select_device = rocm_select_device,
    .device_index = rocm_device_index,
    .caps = rocm_caps,
    .init_text = rocm_init_text,
    .init_binary = rocm_init_binary,
    .alloc = rocm_alloc,
    .free = rocm_free,
    .fill_f32 = rocm_fill_f32,
    .fill_f64 = rocm_fill_f64,
    .fill_i32 = rocm_fill_i32,
    .fill_u32 = rocm_fill_u32,
    .read_f32 = rocm_read_f32,
    .read_f64 = rocm_read_f64,
    .read_i32 = rocm_read_i32,
    .read_u32 = rocm_read_u32,
    .write_f32 = rocm_write_f32,
    .write_f64 = rocm_write_f64,
    .write_i32 = rocm_write_i32,
    .write_u32 = rocm_write_u32,
    .upload = rocm_upload,
    .download = rocm_download,
    .launch = rocm_launch,
    .sync = rocm_sync,
    .submit = rocm_submit,
    .future_wait = rocm_future_wait,
    .future_done = rocm_future_done,
    .future_gpu_ns = rocm_future_gpu_ns,
    .last_gpu_ns = rocm_last_gpu_ns,
    .bytes = rocm_bytes,
    .cleanup = rocm_cleanup,
    .sched_ops = NULL,
};
