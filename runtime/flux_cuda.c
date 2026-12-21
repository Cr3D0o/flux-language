// FLUX NVIDIA CUDA backend.
//
// The driver API and NVRTC are loaded dynamically so a FLUX binary builds and
// runs on machines without CUDA installed (gpu.available() returns false and
// GPU operations report a clear unavailable error). Kernel compilation uses
// NVRTC for the selected device's compute capability, buffers are device
// allocations with generation-checked handles, and launches are queued on one
// CUDA stream with event-based asynchronous futures.
#include "gpu_backend.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef int CUresult;
typedef int CUdevice;
typedef unsigned long long CUdeviceptr;
typedef struct CUctx_st *CUcontext;
typedef struct CUmod_st *CUmodule;
typedef struct CUfunc_st *CUfunction;
typedef struct CUstream_st *CUstream;
typedef struct CUevent_st *CUevent;
typedef struct nvrtcProgram *nvrtcProgram;

#define CUDA_MAX_SLOTS 1048576u
#define CUDA_MAX_ARGS 64
#define CUDA_MAX_PARAMS 128
#define CUDA_MAX_FUTURES 256

typedef struct {
    int (*cuInit)(unsigned int flags);
    CUresult (*cuDeviceGetCount)(int *count);
    CUresult (*cuDeviceGet)(CUdevice *dev, int ordinal);
    CUresult (*cuDeviceGetName)(char *name, int len, CUdevice dev);
    CUresult (*cuDeviceGetAttribute)(int *pi, int attrib, CUdevice dev);
    CUresult (*cuDeviceTotalMem)(size_t *bytes, CUdevice dev);
    CUresult (*cuDevicePrimaryCtxRetain)(CUcontext *pctx, CUdevice dev);
    CUresult (*cuDevicePrimaryCtxRelease)(CUdevice dev);
    CUresult (*cuCtxSetCurrent)(CUcontext ctx);
    CUresult (*cuModuleLoadData)(CUmodule *module, const void *image);
    CUresult (*cuModuleUnload)(CUmodule hmod);
    CUresult (*cuModuleGetFunction)(CUfunction *hfunc, CUmodule hmod, const char *name);
    CUresult (*cuMemAlloc)(CUdeviceptr *dptr, size_t bytesize);
    CUresult (*cuMemFree)(CUdeviceptr dptr);
    CUresult (*cuMemcpyHtoD)(CUdeviceptr dstDevice, const void *srcHost, size_t byteCount);
    CUresult (*cuMemcpyDtoH)(void *dstHost, CUdeviceptr srcDevice, size_t byteCount);
    CUresult (*cuMemsetD32)(CUdeviceptr dstDevice, unsigned int ui, size_t N);
    CUresult (*cuStreamCreate)(CUstream *phStream, unsigned int flags);
    CUresult (*cuStreamSynchronize)(CUstream hStream);
    CUresult (*cuStreamDestroy)(CUstream hStream);
    CUresult (*cuEventCreate)(CUevent *phEvent, unsigned int flags);
    CUresult (*cuEventRecord)(CUevent hEvent, CUstream hStream);
    CUresult (*cuEventQuery)(CUevent hEvent);
    CUresult (*cuEventSynchronize)(CUevent hEvent);
    CUresult (*cuEventElapsedTime)(float *pMilliseconds, CUevent hStart, CUevent hEnd);
    CUresult (*cuEventDestroy)(CUevent hEvent);
    CUresult (*cuLaunchKernel)(CUfunction f, unsigned int gx, unsigned int gy, unsigned int gz,
                               unsigned int bx, unsigned int by, unsigned int bz,
                               unsigned int sharedMemBytes, CUstream hStream,
                               void **kernelParams, void **extra);
    CUresult (*cuGetErrorString)(CUresult error, const char **pStr);
} CudaApi;

typedef struct {
    int (*nvrtcCreateProgram)(nvrtcProgram *prog, const char *src, const char *name,
                              int numHeaders, const char *const *headers,
                              const char *const *includeNames);
    int (*nvrtcCompileProgram)(nvrtcProgram prog, int numOptions, const char *const *options);
    int (*nvrtcGetProgramLogSize)(nvrtcProgram prog, size_t *logSizeRet);
    int (*nvrtcGetProgramLog)(nvrtcProgram prog, char *log);
    int (*nvrtcGetPTXSize)(nvrtcProgram prog, size_t *ptxSizeRet);
    int (*nvrtcGetPTX)(nvrtcProgram prog, char *ptx);
    int (*nvrtcDestroyProgram)(nvrtcProgram *prog);
} NvrtcApi;

typedef struct {
    CUdeviceptr ptr;
    uint64_t count;
    uint64_t bytes;
    uint32_t gen;
    int live;
} CudaBuf;

typedef struct {
    uint32_t gen;
    int used;
    int reusable;
    CUevent start;
    CUevent end;
    int finished;
    int failed;
    uint64_t gpu_ns;
} CudaFuture;

static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static CudaApi g_cu;
static NvrtcApi g_rt;
static void *g_cu_lib = NULL;
static void *g_rt_lib = NULL;
static int g_driver_tried = 0;
static int g_driver_ok = 0;
static char g_driver_err[512];
static int g_rt_tried = 0;
static int g_rt_ok = 0;
static char g_rt_err[512];
static int64_t g_device_count = -1;
static int64_t g_selected = 0;

static int g_context_ready = 0;
static CUdevice g_cudev = 0;
static CUcontext g_ctx = NULL;
static CUstream g_stream = NULL;
static int g_max_threads = 1024;
static int g_warp_size = 32;

static int g_ready = 0;
static CUmodule g_module = NULL;
static CUfunction *g_funcs = NULL;
static int g_kernel_count = 0;

static CudaBuf *g_bufs = NULL;
static size_t g_buf_cap = 0;
static uint32_t *g_free_slots = NULL;
static size_t g_free_len = 0;
static size_t g_free_cap = 0;

static int g_batch_open = 0;
static uint64_t g_batch_launches = 0;
static CUevent g_batch_start = NULL;
static CudaFuture g_futures[CUDA_MAX_FUTURES];
static uint64_t g_last_gpu_ns = 0;

static int gpu_disabled_env(void) {
    const char *env = getenv("FLUX_DISABLE_GPU");
    return env && env[0] && atoi(env) != 0;
}

static const char *cu_err(CUresult r) {
    const char *s = NULL;
    if (g_cu.cuGetErrorString && g_cu.cuGetErrorString(r, &s) == 0 && s) return s;
    return "unknown CUDA error";
}

static void cuda_fail(const char *fmt, ...) {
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

#define LOAD_REQ(lib, field, sym) \
    do { if (!load_sym((lib), (sym), &(field), sizeof(field))) { \
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver symbol %s is missing", (sym)); \
        return 0; } } while (0)
#define LOAD_REQ_RT(lib, field, sym) \
    do { if (!load_sym((lib), (sym), &(field), sizeof(field))) { \
        snprintf(g_rt_err, sizeof(g_rt_err), "NVRTC symbol %s is missing", (sym)); \
        return 0; } } while (0)
#define LOAD_OPT(lib, field, sym1, sym2) \
    do { if (!load_sym((lib), (sym1), &(field), sizeof(field)) && (sym2)) \
        (void)load_sym((lib), (sym2), &(field), sizeof(field)); } while (0)

static void *open_first(const char *env_name, const char *const *names) {
    const char *env = getenv(env_name);
    if (env && env[0]) return dlopen(env, RTLD_NOW | RTLD_LOCAL);
    for (int i = 0; names[i]; i++) {
        void *h = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
        if (h) return h;
    }
    return NULL;
}

static int ensure_driver_locked(void) {
    if (g_driver_tried) return g_driver_ok;
    g_driver_tried = 1;
#ifdef __APPLE__
    static const char *names[] = {"libcuda.1.dylib", "libcuda.dylib", "/usr/local/cuda/lib/libcuda.dylib", NULL};
#else
    static const char *names[] = {"libcuda.so.1", "libcuda.so", "/usr/local/cuda/lib64/libcuda.so.1", NULL};
#endif
    g_cu_lib = open_first("FLUX_CUDA_DRIVER_LIB", names);
    if (!g_cu_lib) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver library not found (install an NVIDIA driver)");
        return 0;
    }
    void *h = g_cu_lib;
    LOAD_REQ(h, g_cu.cuInit, "cuInit");
    LOAD_REQ(h, g_cu.cuDeviceGetCount, "cuDeviceGetCount");
    LOAD_REQ(h, g_cu.cuDeviceGet, "cuDeviceGet");
    LOAD_REQ(h, g_cu.cuDeviceGetName, "cuDeviceGetName");
    LOAD_REQ(h, g_cu.cuDeviceGetAttribute, "cuDeviceGetAttribute");
    LOAD_REQ(h, g_cu.cuDevicePrimaryCtxRetain, "cuDevicePrimaryCtxRetain");
    LOAD_REQ(h, g_cu.cuCtxSetCurrent, "cuCtxSetCurrent");
    LOAD_REQ(h, g_cu.cuModuleLoadData, "cuModuleLoadData");
    LOAD_REQ(h, g_cu.cuModuleGetFunction, "cuModuleGetFunction");
    if (!load_sym(h, "cuMemAlloc_v2", &g_cu.cuMemAlloc, sizeof(g_cu.cuMemAlloc)) &&
        !load_sym(h, "cuMemAlloc", &g_cu.cuMemAlloc, sizeof(g_cu.cuMemAlloc))) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver symbol cuMemAlloc is missing");
        return 0;
    }
    if (!load_sym(h, "cuMemFree_v2", &g_cu.cuMemFree, sizeof(g_cu.cuMemFree)) &&
        !load_sym(h, "cuMemFree", &g_cu.cuMemFree, sizeof(g_cu.cuMemFree))) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver symbol cuMemFree is missing");
        return 0;
    }
    if (!load_sym(h, "cuMemcpyHtoD_v2", &g_cu.cuMemcpyHtoD, sizeof(g_cu.cuMemcpyHtoD)) &&
        !load_sym(h, "cuMemcpyHtoD", &g_cu.cuMemcpyHtoD, sizeof(g_cu.cuMemcpyHtoD))) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver symbol cuMemcpyHtoD is missing");
        return 0;
    }
    if (!load_sym(h, "cuMemcpyDtoH_v2", &g_cu.cuMemcpyDtoH, sizeof(g_cu.cuMemcpyDtoH)) &&
        !load_sym(h, "cuMemcpyDtoH", &g_cu.cuMemcpyDtoH, sizeof(g_cu.cuMemcpyDtoH))) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver symbol cuMemcpyDtoH is missing");
        return 0;
    }
    if (!load_sym(h, "cuMemsetD32_v2", &g_cu.cuMemsetD32, sizeof(g_cu.cuMemsetD32)) &&
        !load_sym(h, "cuMemsetD32", &g_cu.cuMemsetD32, sizeof(g_cu.cuMemsetD32))) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver symbol cuMemsetD32 is missing");
        return 0;
    }
    LOAD_REQ(h, g_cu.cuStreamCreate, "cuStreamCreate");
    LOAD_REQ(h, g_cu.cuStreamSynchronize, "cuStreamSynchronize");
    LOAD_REQ(h, g_cu.cuEventCreate, "cuEventCreate");
    LOAD_REQ(h, g_cu.cuEventRecord, "cuEventRecord");
    LOAD_REQ(h, g_cu.cuEventQuery, "cuEventQuery");
    LOAD_REQ(h, g_cu.cuEventSynchronize, "cuEventSynchronize");
    LOAD_REQ(h, g_cu.cuEventElapsedTime, "cuEventElapsedTime");
    if (!load_sym(h, "cuEventDestroy_v2", &g_cu.cuEventDestroy, sizeof(g_cu.cuEventDestroy)) &&
        !load_sym(h, "cuEventDestroy", &g_cu.cuEventDestroy, sizeof(g_cu.cuEventDestroy))) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver symbol cuEventDestroy is missing");
        return 0;
    }
    LOAD_REQ(h, g_cu.cuLaunchKernel, "cuLaunchKernel");
    LOAD_OPT(h, g_cu.cuGetErrorString, "cuGetErrorString", NULL);
    LOAD_OPT(h, g_cu.cuDeviceTotalMem, "cuDeviceTotalMem_v2", "cuDeviceTotalMem");
    LOAD_OPT(h, g_cu.cuDevicePrimaryCtxRelease, "cuDevicePrimaryCtxRelease_v2", "cuDevicePrimaryCtxRelease");
    LOAD_OPT(h, g_cu.cuModuleUnload, "cuModuleUnload", NULL);
    LOAD_OPT(h, g_cu.cuStreamDestroy, "cuStreamDestroy_v2", "cuStreamDestroy");
    CUresult r = g_cu.cuInit(0);
    if (r != 0) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA driver initialization failed: %s", cu_err(r));
        return 0;
    }
    g_driver_ok = 1;
    return 1;
}

static int ensure_nvrtc_locked(void) {
    if (g_rt_tried) return g_rt_ok;
    g_rt_tried = 1;
#ifdef __APPLE__
    static const char *names[] = {"libnvrtc.dylib", "/usr/local/cuda/lib/libnvrtc.dylib", NULL};
#else
    static const char *names[] = {"libnvrtc.so", "libnvrtc.so.12", "libnvrtc.so.11",
                                  "/usr/local/cuda/lib64/libnvrtc.so", NULL};
#endif
    g_rt_lib = open_first("FLUX_NVRTC_LIB", names);
    if (!g_rt_lib) {
        snprintf(g_rt_err, sizeof(g_rt_err), "NVRTC library not found (install the CUDA toolkit)");
        return 0;
    }
    void *h = g_rt_lib;
    LOAD_REQ_RT(h, g_rt.nvrtcCreateProgram, "nvrtcCreateProgram");
    LOAD_REQ_RT(h, g_rt.nvrtcCompileProgram, "nvrtcCompileProgram");
    LOAD_REQ_RT(h, g_rt.nvrtcGetProgramLogSize, "nvrtcGetProgramLogSize");
    LOAD_REQ_RT(h, g_rt.nvrtcGetProgramLog, "nvrtcGetProgramLog");
    LOAD_REQ_RT(h, g_rt.nvrtcGetPTXSize, "nvrtcGetPTXSize");
    LOAD_REQ_RT(h, g_rt.nvrtcGetPTX, "nvrtcGetPTX");
    LOAD_REQ_RT(h, g_rt.nvrtcDestroyProgram, "nvrtcDestroyProgram");
    g_rt_ok = 1;
    return 1;
}

static int64_t device_count_locked(void) {
    if (gpu_disabled_env()) return 0;
    if (g_device_count >= 0) return g_device_count;
    if (!ensure_driver_locked()) {
        g_device_count = 0;
        return 0;
    }
    int n = 0;
    CUresult r = g_cu.cuDeviceGetCount(&n);
    if (r != 0 || n < 0) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA device enumeration failed: %s", cu_err(r));
        g_device_count = 0;
        return 0;
    }
    g_device_count = (int64_t)n;
    return g_device_count;
}

static int ensure_context_locked(void) {
    if (g_context_ready) return 1;
    if (!ensure_driver_locked()) return 0;
    int64_t n = device_count_locked();
    if (g_selected < 0 || g_selected >= n) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA device %lld is not available", (long long)g_selected);
        return 0;
    }
    CUresult r = g_cu.cuDeviceGet(&g_cudev, (int)g_selected);
    if (r != 0) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA device selection failed: %s", cu_err(r));
        return 0;
    }
    r = g_cu.cuDevicePrimaryCtxRetain(&g_ctx, g_cudev);
    if (r != 0) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA context creation failed: %s", cu_err(r));
        return 0;
    }
    r = g_cu.cuCtxSetCurrent(g_ctx);
    if (r != 0) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA context activation failed: %s", cu_err(r));
        return 0;
    }
    r = g_cu.cuStreamCreate(&g_stream, 0);
    if (r != 0) {
        snprintf(g_driver_err, sizeof(g_driver_err), "CUDA stream creation failed: %s", cu_err(r));
        return 0;
    }
    int val = 0;
    if (g_cu.cuDeviceGetAttribute(&val, 1, g_cudev) == 0 && val > 0) g_max_threads = val;
    if (g_cu.cuDeviceGetAttribute(&val, 10, g_cudev) == 0 && val > 0) g_warp_size = val;
    g_context_ready = 1;
    return 1;
}

static CudaBuf *decode_locked(long handle, size_t *out_idx) {
    if (handle <= 0) return NULL;
    uint64_t u = (uint64_t)handle;
    uint64_t slot_plus = u & 0xFFFFFFFFULL;
    uint32_t gen = (uint32_t)(u >> 32);
    if (slot_plus == 0 || gen == 0) return NULL;
    size_t idx = (size_t)(slot_plus - 1);
    if (idx >= g_buf_cap) return NULL;
    CudaBuf *b = &g_bufs[idx];
    if (!b->live || b->gen != gen) return NULL;
    if (out_idx) *out_idx = idx;
    return b;
}

static CudaFuture *future_decode_locked(int64_t token, size_t *out_idx) {
    if (token <= 0) return NULL;
    uint64_t u = (uint64_t)token;
    uint64_t slot_plus = u & 0xFFFFULL;
    uint32_t gen = (uint32_t)(u >> 16);
    if (slot_plus == 0 || gen == 0) return NULL;
    size_t idx = (size_t)(slot_plus - 1);
    if (idx >= CUDA_MAX_FUTURES) return NULL;
    CudaFuture *f = &g_futures[idx];
    if (!f->used || f->gen != gen) return NULL;
    if (out_idx) *out_idx = idx;
    return f;
}

static void finalize_future_locked(CudaFuture *f) {
    if (f->finished) return;
    float ms = 0.0f;
    if (g_cu.cuEventElapsedTime(&ms, f->start, f->end) == 0 && ms >= 0.0f) {
        f->gpu_ns = (uint64_t)((double)ms * 1e6);
    } else {
        f->gpu_ns = 0;
    }
    f->finished = 1;
    g_last_gpu_ns = f->gpu_ns;
}

static void cuda_sync_locked(void) {
    if (!g_context_ready || !g_stream) return;
    CUevent end = NULL;
    int had_batch = g_batch_open && g_batch_launches > 0;
    if (had_batch) {
        CUresult er = g_cu.cuEventCreate(&end, 0);
        if (er != 0) cuda_fail("CUDA event creation failed: %s", cu_err(er));
        er = g_cu.cuEventRecord(end, g_stream);
        if (er != 0) cuda_fail("CUDA event record failed: %s", cu_err(er));
    }
    CUresult r = g_cu.cuStreamSynchronize(g_stream);
    if (r != 0) cuda_fail("CUDA stream synchronisation failed: %s", cu_err(r));
    if (had_batch) {
        float ms = 0.0f;
        if (g_cu.cuEventElapsedTime(&ms, g_batch_start, end) == 0 && ms >= 0.0f) {
            g_last_gpu_ns = (uint64_t)((double)ms * 1e6);
        }
        g_cu.cuEventDestroy(end);
        g_cu.cuEventDestroy(g_batch_start);
        g_batch_start = NULL;
        g_batch_open = 0;
        g_batch_launches = 0;
    }
}

static int32_t cuda_available(void) {
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    int ok = ensure_driver_locked() && device_count_locked() > 0;
    pthread_mutex_unlock(&g_lock);
    return ok ? 1 : 0;
}

static int64_t cuda_device_count(void) {
    pthread_mutex_lock(&g_lock);
    int64_t n = device_count_locked();
    pthread_mutex_unlock(&g_lock);
    return n;
}

static int32_t cuda_select_device(int64_t index) {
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

static int64_t cuda_device_index(void) {
    pthread_mutex_lock(&g_lock);
    int64_t n = device_count_locked();
    int64_t idx = n > 0 ? g_selected : -1;
    pthread_mutex_unlock(&g_lock);
    return idx;
}

static int cuda_caps(FluxGpuCaps *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    out->selected_device = -1;
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    if (!ensure_driver_locked() || device_count_locked() <= 0) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (g_selected < 0 || g_selected >= g_device_count) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    CUdevice dev = 0;
    CUresult r = g_cu.cuDeviceGet(&dev, (int)g_selected);
    if (r != 0) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    out->available = 1;
    out->device_count = g_device_count;
    out->selected_device = g_selected;
    out->unified_memory = 0;
    int v = 0;
    if (g_cu.cuDeviceGetAttribute(&v, 18, dev) == 0) out->unified_memory = v != 0;
    if (g_cu.cuDeviceGetAttribute(&v, 1, dev) == 0) out->max_threads_per_group = v;
    if (g_cu.cuDeviceGetAttribute(&v, 8, dev) == 0) out->max_shared_bytes = v;
    if (g_cu.cuDeviceGetAttribute(&v, 10, dev) == 0) out->subgroup_size = v;
    if (g_cu.cuDeviceGetAttribute(&v, 2, dev) == 0) out->max_threads_dim[0] = v;
    if (g_cu.cuDeviceGetAttribute(&v, 3, dev) == 0) out->max_threads_dim[1] = v;
    if (g_cu.cuDeviceGetAttribute(&v, 4, dev) == 0) out->max_threads_dim[2] = v;
    if (g_cu.cuDeviceGetAttribute(&v, 75, dev) == 0) out->compute_capability_major = v;
    if (g_cu.cuDeviceGetAttribute(&v, 76, dev) == 0) out->compute_capability_minor = v;
    if (g_cu.cuDeviceGetAttribute(&v, 16, dev) == 0) out->multiprocessor_count = v;
    size_t total = 0;
    if (g_cu.cuDeviceTotalMem && g_cu.cuDeviceTotalMem(&total, dev) == 0) out->global_bytes = (int64_t)total;
    char name[256];
    name[0] = '\0';
    if (g_cu.cuDeviceGetName(name, sizeof(name), dev) == 0) {
        strncpy(out->device_name, name, sizeof(out->device_name) - 1);
        out->device_name[sizeof(out->device_name) - 1] = '\0';
    }
    pthread_mutex_unlock(&g_lock);
    return 1;
}

static void cuda_init_text(const char *source, int count) {
    if (!source || count < 0) cuda_fail("invalid CUDA kernel source");
    pthread_mutex_lock(&g_lock);
    if (g_ready) {
        pthread_mutex_unlock(&g_lock);
        return;
    }
    if (!ensure_context_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_driver_err[0] ? g_driver_err : "no CUDA device is available");
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA backend unavailable: %s", e);
        return;
    }
    if (!ensure_nvrtc_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_rt_err[0] ? g_rt_err : "NVRTC is not available");
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA backend unavailable: %s", e);
        return;
    }
    int major = 0, minor = 0;
    if (g_cu.cuDeviceGetAttribute(&major, 75, g_cudev) != 0) major = 0;
    if (g_cu.cuDeviceGetAttribute(&minor, 76, g_cudev) != 0) minor = 0;
    char arch[64];
    snprintf(arch, sizeof(arch), "--gpu-architecture=compute_%d%d", major, minor);
    nvrtcProgram prog = NULL;
    int nr = g_rt.nvrtcCreateProgram(&prog, source, "flux_kernels.cu", 0, NULL, NULL);
    if (nr != 0 || !prog) cuda_fail("NVRTC program creation failed (code %d)", nr);
    const char *opts[] = {arch, "--std=c++14", "-DFLUX_CUDA=1"};
    nr = g_rt.nvrtcCompileProgram(prog, 3, opts);
    if (nr != 0) {
        size_t log_size = 0;
        char *log = NULL;
        g_rt.nvrtcGetProgramLogSize(prog, &log_size);
        if (log_size > 0) {
            log = (char *)malloc(log_size + 1);
            if (log) {
                if (g_rt.nvrtcGetProgramLog(prog, log) == 0) log[log_size] = '\0';
                else log[0] = '\0';
            }
        }
        g_rt.nvrtcDestroyProgram(&prog);
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA kernel compilation failed: %s", log && log[0] ? log : "NVRTC error");
        free(log);
        return;
    }
    size_t ptx_size = 0;
    nr = g_rt.nvrtcGetPTXSize(prog, &ptx_size);
    if (nr != 0 || ptx_size == 0) {
        g_rt.nvrtcDestroyProgram(&prog);
        pthread_mutex_unlock(&g_lock);
        cuda_fail("NVRTC PTX extraction failed (code %d)", nr);
        return;
    }
    char *ptx = (char *)malloc(ptx_size);
    if (!ptx) {
        g_rt.nvrtcDestroyProgram(&prog);
        pthread_mutex_unlock(&g_lock);
        cuda_fail("out of host memory for NVRTC PTX");
        return;
    }
    nr = g_rt.nvrtcGetPTX(prog, ptx);
    g_rt.nvrtcDestroyProgram(&prog);
    if (nr != 0) {
        free(ptx);
        pthread_mutex_unlock(&g_lock);
        cuda_fail("NVRTC PTX extraction failed (code %d)", nr);
        return;
    }
    CUresult r = g_cu.cuModuleLoadData(&g_module, ptx);
    free(ptx);
    if (r != 0) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA module load failed: %s", cu_err(r));
        return;
    }
    g_kernel_count = count;
    if (count > 0) {
        g_funcs = (CUfunction *)calloc((size_t)count, sizeof(CUfunction));
        if (!g_funcs) {
            pthread_mutex_unlock(&g_lock);
            cuda_fail("out of host memory for CUDA kernel table");
            return;
        }
        for (int i = 0; i < count; i++) {
            char name[64];
            snprintf(name, sizeof(name), "flux_kernel_%d", i);
            r = g_cu.cuModuleGetFunction(&g_funcs[i], g_module, name);
            if (r != 0) {
                pthread_mutex_unlock(&g_lock);
                cuda_fail("CUDA kernel function %s is missing: %s", name, cu_err(r));
                return;
            }
        }
    }
    g_ready = 1;
    pthread_mutex_unlock(&g_lock);
}

static void cuda_init_binary(const uint8_t *data, uint64_t len, int count) {
    (void)data; (void)len; (void)count;
    cuda_fail("CUDA backend expects source kernels, not binary data");
}

static long cuda_alloc(uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    if (!ensure_context_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_driver_err[0] ? g_driver_err : "no CUDA device is available");
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA backend unavailable: %s", e);
        return 0;
    }
    if (elem_size == 0) elem_size = 1;
    if (count > UINT64_MAX / elem_size) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("GPU allocation size overflow");
        return 0;
    }
    uint64_t bytes = count * elem_size;
    if (bytes == 0) bytes = 1;
    CUdeviceptr ptr = 0;
    CUresult r = g_cu.cuMemAlloc(&ptr, (size_t)bytes);
    if (r != 0) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA buffer allocation failed: %s", cu_err(r));
        return 0;
    }
    size_t idx;
    if (g_free_len > 0) {
        idx = (size_t)g_free_slots[--g_free_len];
    } else {
        if (g_buf_cap >= CUDA_MAX_SLOTS) {
            g_cu.cuMemFree(ptr);
            pthread_mutex_unlock(&g_lock);
            cuda_fail("too many live CUDA buffers");
            return 0;
        }
        if (g_buf_cap == 0) {
            g_buf_cap = 64;
            g_bufs = (CudaBuf *)calloc(g_buf_cap, sizeof(CudaBuf));
            if (!g_bufs) {
                g_cu.cuMemFree(ptr);
                pthread_mutex_unlock(&g_lock);
                cuda_fail("out of host memory for CUDA buffer table");
                return 0;
            }
        } else if (g_buf_cap <= CUDA_MAX_SLOTS / 2) {
            /* grow opportunistically when the table fills */
            size_t used = 0;
            for (size_t i = 0; i < g_buf_cap; i++) if (g_bufs[i].live || g_bufs[i].gen != 0) used++;
            if (used == g_buf_cap) {
                size_t old = g_buf_cap;
                size_t cap = old * 2;
                if (cap > CUDA_MAX_SLOTS) cap = CUDA_MAX_SLOTS;
                CudaBuf *nb = (CudaBuf *)realloc(g_bufs, cap * sizeof(CudaBuf));
                if (!nb) {
                    g_cu.cuMemFree(ptr);
                    pthread_mutex_unlock(&g_lock);
                    cuda_fail("out of host memory for CUDA buffer table");
                    return 0;
                }
                memset(nb + old, 0, (cap - old) * sizeof(CudaBuf));
                g_bufs = nb;
                g_buf_cap = cap;
            }
        }
        /* pick the lowest unused slot */
        idx = g_buf_cap;
        for (size_t i = 0; i < g_buf_cap; i++) {
            if (!g_bufs[i].live && g_bufs[i].gen == 0) { idx = i; break; }
        }
        if (idx == g_buf_cap) {
            g_cu.cuMemFree(ptr);
            pthread_mutex_unlock(&g_lock);
            cuda_fail("CUDA buffer table is full");
            return 0;
        }
    }
    CudaBuf *b = &g_bufs[idx];
    uint32_t gen = b->gen + 1;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    b->gen = gen;
    b->ptr = ptr;
    b->count = count;
    b->bytes = bytes;
    b->live = 1;
    long handle = (long)(((uint64_t)gen << 32) | (uint64_t)(idx + 1));
    pthread_mutex_unlock(&g_lock);
    return handle;
}

static void cuda_free(long handle) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    CudaBuf *b = decode_locked(handle, &idx);
    if (!b) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("invalid GPU buffer handle in free");
        return;
    }
    cuda_sync_locked();
    b = &g_bufs[idx];
    CUresult r = g_cu.cuMemFree(b->ptr);
    if (r != 0) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA buffer free failed: %s", cu_err(r));
        return;
    }
    b->ptr = 0;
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

static void cuda_fill_f32(long handle, uint64_t count, float value) {
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU fill out of bounds"); return; }
    cuda_sync_locked();
    if (count > 0) {
        CUresult r = g_cu.cuMemsetD32(b->ptr, bits, (size_t)count);
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA fill failed: %s", cu_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void cuda_fill_i32(long handle, uint64_t count, int32_t value) {
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU fill out of bounds"); return; }
    cuda_sync_locked();
    if (count > 0) {
        CUresult r = g_cu.cuMemsetD32(b->ptr, bits, (size_t)count);
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA fill failed: %s", cu_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void cuda_fill_u32(long handle, uint64_t count, uint32_t value) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU fill out of bounds"); return; }
    cuda_sync_locked();
    if (count > 0) {
        CUresult r = g_cu.cuMemsetD32(b->ptr, value, (size_t)count);
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA fill failed: %s", cu_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void cuda_fill_f64(long handle, uint64_t count, double value) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU fill out of bounds"); return; }
    cuda_sync_locked();
    enum { CHUNK = 512 };
    double chunk[CHUNK];
    for (int i = 0; i < CHUNK; i++) chunk[i] = value;
    uint64_t done = 0;
    while (done < count) {
        uint64_t n = count - done;
        if (n > CHUNK) n = CHUNK;
        CUresult r = g_cu.cuMemcpyHtoD(b->ptr + done * sizeof(double), chunk, (size_t)(n * sizeof(double)));
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA fill failed: %s", cu_err(r)); return; }
        done += n;
    }
    pthread_mutex_unlock(&g_lock);
}

static float cuda_read_f32(long handle, uint64_t index) {
    float value = 0.0f;
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return 0.0f; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return 0.0f; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyDtoH(&value, b->ptr + index * sizeof(float), sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA read failed: %s", cu_err(r));
    return value;
}

static int32_t cuda_read_i32(long handle, uint64_t index) {
    int32_t value = 0;
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return 0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return 0; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyDtoH(&value, b->ptr + index * sizeof(int32_t), sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA read failed: %s", cu_err(r));
    return value;
}

static uint32_t cuda_read_u32(long handle, uint64_t index) {
    uint32_t value = 0;
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return 0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return 0; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyDtoH(&value, b->ptr + index * sizeof(uint32_t), sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA read failed: %s", cu_err(r));
    return value;
}

static double cuda_read_f64(long handle, uint64_t index) {
    double value = 0.0;
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return 0.0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return 0.0; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyDtoH(&value, b->ptr + index * sizeof(double), sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA read failed: %s", cu_err(r));
    return value;
}

static void cuda_write_f32(long handle, uint64_t index, float value) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyHtoD(b->ptr + index * sizeof(float), &value, sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA write failed: %s", cu_err(r));
}

static void cuda_write_i32(long handle, uint64_t index, int32_t value) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyHtoD(b->ptr + index * sizeof(int32_t), &value, sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA write failed: %s", cu_err(r));
}

static void cuda_write_u32(long handle, uint64_t index, uint32_t value) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyHtoD(b->ptr + index * sizeof(uint32_t), &value, sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA write failed: %s", cu_err(r));
}

static void cuda_write_f64(long handle, uint64_t index, double value) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU buffer index out of bounds"); return; }
    cuda_sync_locked();
    CUresult r = g_cu.cuMemcpyHtoD(b->ptr + index * sizeof(double), &value, sizeof(value));
    pthread_mutex_unlock(&g_lock);
    if (r != 0) cuda_fail("CUDA write failed: %s", cu_err(r));
}

static void cuda_upload(long handle, const void *src, uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (elem_size != 4 || count != b->count || count * elem_size != b->bytes) {
        pthread_mutex_unlock(&g_lock); cuda_fail("GPU upload length or element size mismatch"); return;
    }
    if (b->bytes > 0) {
        cuda_sync_locked();
        CUresult r = g_cu.cuMemcpyHtoD(b->ptr, src, (size_t)b->bytes);
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA upload failed: %s", cu_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void cuda_download(long handle, void *dst, uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    if (!b) { pthread_mutex_unlock(&g_lock); cuda_fail("invalid GPU buffer handle"); return; }
    if (elem_size != 4 || count != b->count || count * elem_size != b->bytes) {
        pthread_mutex_unlock(&g_lock); cuda_fail("GPU download length or element size mismatch"); return;
    }
    if (b->bytes > 0) {
        cuda_sync_locked();
        CUresult r = g_cu.cuMemcpyDtoH(dst, b->ptr, (size_t)b->bytes);
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA download failed: %s", cu_err(r)); return; }
    }
    pthread_mutex_unlock(&g_lock);
}

static void cuda_launch(int kernel_id, const long *handles, int nbufs,
                        const uint64_t *slots, int nslots, long grid, long group) {
    pthread_mutex_lock(&g_lock);
    if (!g_ready) { pthread_mutex_unlock(&g_lock); cuda_fail("GPU runtime is not initialized"); return; }
    if (kernel_id < 0 || kernel_id >= g_kernel_count) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("invalid GPU kernel id");
        return;
    }
    if (nbufs < 0 || nbufs > CUDA_MAX_ARGS || nslots < nbufs || (nbufs == 0 && nslots < 0)) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("invalid GPU launch arguments");
        return;
    }
    if (grid < 0 || grid > 0x7FFFFFFFL || group < 0) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("invalid GPU launch grid or threadgroup size");
        return;
    }
    if (group > 0x7FFFFFFFL) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("invalid GPU launch threadgroup size");
        return;
    }
    int nscalars = nslots - nbufs;
    int nparams = nbufs + nscalars + nbufs;
    if (nparams > CUDA_MAX_PARAMS) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("GPU kernel has too many parameters");
        return;
    }
    CudaBuf *bufs[CUDA_MAX_ARGS];
    uint64_t max_bytes = 0;
    for (int i = 0; i < nbufs; i++) {
        CudaBuf *b = decode_locked(handles[i], NULL);
        if (!b) {
            pthread_mutex_unlock(&g_lock);
            cuda_fail("invalid GPU buffer handle in launch");
            return;
        }
        bufs[i] = b;
        if (b->bytes > max_bytes) max_bytes = b->bytes;
    }
    int max_threads = g_max_threads > 0 ? g_max_threads : 1024;
    int warp = g_warp_size > 0 ? g_warp_size : 32;
    // Auto grid matches Metal: enough threads for the largest buffer when it
    // holds 4-byte elements (buffer byte size divided by four).
    long want = grid > 0 ? grid : (max_bytes > 0x7FFFFFFEULL ? 0x7FFFFFFFL : (long)((max_bytes + 3) / 4));
    long g;
    if (group > 0) {
        if (group > max_threads) {
            pthread_mutex_unlock(&g_lock);
            cuda_fail("GPU threadgroup size exceeds device limit");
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
            cuda_fail("GPU launch grid is too large");
            return;
        }
        total = ((w + g - 1) / g) * g;
        if (total < g) total = g;
    }
    long blocks = (total + g - 1) / g;
    if (blocks < 1) blocks = 1;
    if (blocks > 0x7FFFFFFFL) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("GPU launch grid is too large");
        return;
    }
    uint64_t raw[CUDA_MAX_PARAMS];
    void *params[CUDA_MAX_PARAMS];
    for (int i = 0; i < nbufs; i++) raw[i] = (uint64_t)bufs[i]->ptr;
    for (int j = 0; j < nscalars; j++) raw[nbufs + j] = slots[j];
    for (int i = 0; i < nbufs; i++) raw[nbufs + nscalars + i] = bufs[i]->count;
    for (int i = 0; i < nparams; i++) params[i] = &raw[i];
    if (!g_batch_open) {
        CUresult r = g_cu.cuEventCreate(&g_batch_start, 0);
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA event creation failed: %s", cu_err(r)); return; }
        r = g_cu.cuEventRecord(g_batch_start, g_stream);
        if (r != 0) { pthread_mutex_unlock(&g_lock); cuda_fail("CUDA event record failed: %s", cu_err(r)); return; }
        g_batch_open = 1;
        g_batch_launches = 0;
    }
    CUresult r = g_cu.cuLaunchKernel(g_funcs[kernel_id], (unsigned int)blocks, 1, 1,
                                     (unsigned int)g, 1, 1, 0, g_stream, params, NULL);
    if (r != 0) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA kernel launch failed: %s", cu_err(r));
        return;
    }
    g_batch_launches++;
    pthread_mutex_unlock(&g_lock);
}

static void cuda_sync(void) {
    pthread_mutex_lock(&g_lock);
    cuda_sync_locked();
    pthread_mutex_unlock(&g_lock);
}

static int64_t cuda_submit(void) {
    pthread_mutex_lock(&g_lock);
    if (!g_ready || !g_context_ready || !g_batch_open || g_batch_launches == 0) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    size_t slot = CUDA_MAX_FUTURES;
    for (size_t i = 0; i < CUDA_MAX_FUTURES; i++) {
        if (!g_futures[i].used || g_futures[i].reusable) { slot = i; break; }
    }
    if (slot == CUDA_MAX_FUTURES) {
        /* recycle a completed slot if no reusable slot was released */
        for (size_t i = 0; i < CUDA_MAX_FUTURES; i++) {
            if (g_futures[i].used && g_futures[i].finished) { slot = i; break; }
        }
    }
    if (slot == CUDA_MAX_FUTURES) {
        slot = 0;
        CudaFuture *old = &g_futures[0];
        if (old->used && !old->finished) {
            CUresult sr = g_cu.cuEventSynchronize(old->end);
            if (sr != 0) {
                pthread_mutex_unlock(&g_lock);
                cuda_fail("CUDA future wait failed: %s", cu_err(sr));
                return 0;
            }
            finalize_future_locked(old);
        }
    }
    CUevent end = NULL;
    CUresult r = g_cu.cuEventCreate(&end, 0);
    if (r != 0) {
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA event creation failed: %s", cu_err(r));
        return 0;
    }
    r = g_cu.cuEventRecord(end, g_stream);
    if (r != 0) {
        g_cu.cuEventDestroy(end);
        pthread_mutex_unlock(&g_lock);
        cuda_fail("CUDA event record failed: %s", cu_err(r));
        return 0;
    }
    CudaFuture *f = &g_futures[slot];
    if (f->used && f->start) g_cu.cuEventDestroy(f->start);
    if (f->used && f->end) g_cu.cuEventDestroy(f->end);
    uint32_t gen = f->gen + 1;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    memset(f, 0, sizeof(*f));
    f->used = 1;
    f->gen = gen;
    f->start = g_batch_start;
    f->end = end;
    f->finished = 0;
    f->failed = 0;
    f->reusable = 0;
    f->gpu_ns = 0;
    g_batch_start = NULL;
    g_batch_open = 0;
    g_batch_launches = 0;
    int64_t token = (int64_t)(((uint64_t)gen << 16) | (uint64_t)(slot + 1));
    pthread_mutex_unlock(&g_lock);
    return token;
}

static int32_t cuda_future_wait(int64_t token) {
    if (token == 0) return 1;
    pthread_mutex_lock(&g_lock);
    CudaFuture *f = future_decode_locked(token, NULL);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (!f->finished) {
        CUresult r = g_cu.cuEventSynchronize(f->end);
        if (r != 0) {
            f->finished = 1;
            f->failed = 1;
            pthread_mutex_unlock(&g_lock);
            cuda_fail("CUDA future wait failed: %s", cu_err(r));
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

static int32_t cuda_future_done(int64_t token) {
    if (token == 0) return 1;
    pthread_mutex_lock(&g_lock);
    CudaFuture *f = future_decode_locked(token, NULL);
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
    CUresult q = g_cu.cuEventQuery(f->end);
    if (q == 0) {
        finalize_future_locked(f);
        pthread_mutex_unlock(&g_lock);
        return 1;
    }
    if (q != 600) {
        f->finished = 1;
        f->failed = 1;
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    pthread_mutex_unlock(&g_lock);
    return 0;
}

static int64_t cuda_future_gpu_ns(int64_t token) {
    if (token == 0) return 0;
    pthread_mutex_lock(&g_lock);
    CudaFuture *f = future_decode_locked(token, NULL);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (!f->finished) {
        CUresult q = g_cu.cuEventQuery(f->end);
        if (q == 0) finalize_future_locked(f);
        else if (q != 600) { f->finished = 1; f->failed = 1; }
    }
    int64_t ns = (f->finished && !f->failed) ? (int64_t)f->gpu_ns : 0;
    pthread_mutex_unlock(&g_lock);
    return ns;
}

static int64_t cuda_last_gpu_ns(void) {
    pthread_mutex_lock(&g_lock);
    int64_t ns = (int64_t)g_last_gpu_ns;
    pthread_mutex_unlock(&g_lock);
    return ns;
}

static uint64_t cuda_bytes(long handle) {
    pthread_mutex_lock(&g_lock);
    CudaBuf *b = decode_locked(handle, NULL);
    uint64_t bytes = b ? b->bytes : 0;
    pthread_mutex_unlock(&g_lock);
    return bytes;
}

static void cuda_cleanup(void) {
    pthread_mutex_lock(&g_lock);
    if (g_context_ready) {
        cuda_sync_locked();
        for (size_t i = 0; i < CUDA_MAX_FUTURES; i++) {
            CudaFuture *f = &g_futures[i];
            if (!f->used) continue;
            if (!f->finished && f->end) finalize_future_locked(f);
            if (f->start) { g_cu.cuEventDestroy(f->start); f->start = NULL; }
            if (f->end) { g_cu.cuEventDestroy(f->end); f->end = NULL; }
        }
    }
    pthread_mutex_unlock(&g_lock);
}

static void __attribute__((destructor)) flux_cuda_shutdown(void) {
    pthread_mutex_lock(&g_lock);
    if (g_context_ready && g_stream) g_cu.cuStreamSynchronize(g_stream);
    if (g_module && g_cu.cuModuleUnload) g_cu.cuModuleUnload(g_module);
    g_module = NULL;
    free(g_funcs);
    g_funcs = NULL;
    if (g_context_ready && g_stream && g_cu.cuStreamDestroy) g_cu.cuStreamDestroy(g_stream);
    g_stream = NULL;
    if (g_context_ready && g_cu.cuDevicePrimaryCtxRelease) g_cu.cuDevicePrimaryCtxRelease(g_cudev);
    g_ctx = NULL;
    for (size_t i = 0; i < CUDA_MAX_FUTURES; i++) {
        if (!g_futures[i].used) continue;
        if (g_futures[i].start && g_cu.cuEventDestroy) g_cu.cuEventDestroy(g_futures[i].start);
        if (g_futures[i].end && g_cu.cuEventDestroy) g_cu.cuEventDestroy(g_futures[i].end);
        g_futures[i].used = 0;
    }
    if (g_batch_start && g_cu.cuEventDestroy) g_cu.cuEventDestroy(g_batch_start);
    g_batch_start = NULL;
    for (size_t i = 0; i < g_buf_cap; i++) {
        if (g_bufs[i].live && g_cu.cuMemFree) g_cu.cuMemFree(g_bufs[i].ptr);
    }
    free(g_bufs);
    g_bufs = NULL;
    g_buf_cap = 0;
    free(g_free_slots);
    g_free_slots = NULL;
    if (g_cu_lib) dlclose(g_cu_lib);
    if (g_rt_lib) dlclose(g_rt_lib);
    g_cu_lib = NULL;
    g_rt_lib = NULL;
    pthread_mutex_unlock(&g_lock);
}

const FluxGpuBackendOps flux_gpu_backend_cuda_ops = {
    .kind = FLUX_GPU_BACKEND_CUDA,
    .name = "cuda",
    .available = cuda_available,
    .device_count = cuda_device_count,
    .select_device = cuda_select_device,
    .device_index = cuda_device_index,
    .caps = cuda_caps,
    .init_text = cuda_init_text,
    .init_binary = cuda_init_binary,
    .alloc = cuda_alloc,
    .free = cuda_free,
    .fill_f32 = cuda_fill_f32,
    .fill_f64 = cuda_fill_f64,
    .fill_i32 = cuda_fill_i32,
    .fill_u32 = cuda_fill_u32,
    .read_f32 = cuda_read_f32,
    .read_f64 = cuda_read_f64,
    .read_i32 = cuda_read_i32,
    .read_u32 = cuda_read_u32,
    .write_f32 = cuda_write_f32,
    .write_f64 = cuda_write_f64,
    .write_i32 = cuda_write_i32,
    .write_u32 = cuda_write_u32,
    .upload = cuda_upload,
    .download = cuda_download,
    .launch = cuda_launch,
    .sync = cuda_sync,
    .submit = cuda_submit,
    .future_wait = cuda_future_wait,
    .future_done = cuda_future_done,
    .future_gpu_ns = cuda_future_gpu_ns,
    .last_gpu_ns = cuda_last_gpu_ns,
    .bytes = cuda_bytes,
    .cleanup = cuda_cleanup,
    .sched_ops = NULL,
};
