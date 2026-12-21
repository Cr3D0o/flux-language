// Unified FLUX GPU runtime dispatcher.
//
// The compiler emits __flux_gpu_set_backend(id) plus a backend-specific kernel
// init call. All public __flux_gpu_* ABI calls route to the selected backend's
// FluxGpuBackendOps. Backends without hardware report graceful unavailable
// results for queries and a clear diagnostic for operations that need a GPU.
#include "gpu_backend.h"
#include "flux_prof.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#ifdef __APPLE__
extern const FluxGpuBackendOps flux_gpu_backend_metal_ops;
#endif
extern const FluxGpuBackendOps flux_gpu_backend_cuda_ops;
extern const FluxGpuBackendOps flux_gpu_backend_vulkan_ops;
extern const FluxGpuBackendOps flux_gpu_backend_rocm_ops;

static const FluxGpuBackendOps *ops_for_kind(int kind) {
    switch (kind) {
        case FLUX_GPU_BACKEND_METAL:
#ifdef __APPLE__
            return &flux_gpu_backend_metal_ops;
#else
            return NULL;
#endif
        case FLUX_GPU_BACKEND_CUDA:
            return &flux_gpu_backend_cuda_ops;
        case FLUX_GPU_BACKEND_VULKAN:
            return &flux_gpu_backend_vulkan_ops;
        case FLUX_GPU_BACKEND_ROCM:
            return &flux_gpu_backend_rocm_ops;
        default:
            return NULL;
    }
}

static int g_backend_kind =
#ifdef __APPLE__
    FLUX_GPU_BACKEND_METAL;
#else
    FLUX_GPU_BACKEND_VULKAN;
#endif

static const FluxGpuBackendOps *g_ops =
#ifdef __APPLE__
    &flux_gpu_backend_metal_ops;
#else
    &flux_gpu_backend_vulkan_ops;
#endif

static int g_prof_info_kind = -1;
static int32_t g_sched_profile_hint = 0;

static uint64_t prof_wall_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static void prof_gpu_info(void) {
    if (!__flux_prof_gpu_info) return;
    if (g_prof_info_kind == g_backend_kind) return;
    g_prof_info_kind = g_backend_kind;
    FluxGpuCaps caps;
    memset(&caps, 0, sizeof(caps));
    int avail = 0;
    const char *name = "";
    if (g_ops && g_ops->caps && g_ops->caps(&caps)) {
        avail = caps.available;
        name = caps.device_name;
    }
    __flux_prof_gpu_info(g_backend_kind, avail, name);
}

static const char *backend_name(int kind) {
    switch (kind) {
        case FLUX_GPU_BACKEND_METAL: return "metal";
        case FLUX_GPU_BACKEND_CUDA: return "cuda";
        case FLUX_GPU_BACKEND_VULKAN: return "vulkan";
        case FLUX_GPU_BACKEND_ROCM: return "rocm";
        default: return "unknown";
    }
}

static void dispatch_fail(const char *fmt, ...) {
    char msg[1024];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(msg, sizeof(msg), fmt, ap);
    va_end(ap);
    fprintf(stderr, "FLUX GPU error: %s\n", msg);
    fflush(NULL);
    _exit(1);
}

static const FluxGpuBackendOps *require_ops(const char *what) {
    if (!g_ops) {
        dispatch_fail("%s: %s backend is not available on this platform", what, backend_name(g_backend_kind));
    }
    return g_ops;
}

// Generated programs register their kernels before main starts. Keep that
// request pending until the first launch so device selection in main can still
// pick the device used to create the backend context and compile kernels.
static int g_kernels_ready = 0;
static int g_pending_kind = 0; // 1 = text source, 2 = binary module
static int g_pending_count = 0;
static char *g_pending_text = NULL;
static unsigned char *g_pending_binary = NULL;
static uint64_t g_pending_len = 0;

static void clear_pending_init(void) {
    free(g_pending_text);
    free(g_pending_binary);
    g_pending_text = NULL;
    g_pending_binary = NULL;
    g_pending_kind = 0;
    g_pending_count = 0;
    g_pending_len = 0;
}

static void schedule_text_init(const char *source, int count) {
    if (!source) dispatch_fail("invalid GPU kernel source");
    size_t n = strlen(source) + 1;
    char *copy = (char *)malloc(n);
    if (!copy) dispatch_fail("out of host memory for GPU kernel source");
    memcpy(copy, source, n);
    clear_pending_init();
    g_pending_kind = 1;
    g_pending_text = copy;
    g_pending_count = count;
    g_kernels_ready = 0;
}

static void schedule_binary_init(const unsigned char *data, uint64_t len, int count) {
    if (!data && len > 0) dispatch_fail("invalid GPU kernel binary");
    size_t n = len > 0 ? (size_t)len : 1;
    unsigned char *copy = (unsigned char *)malloc(n);
    if (!copy) dispatch_fail("out of host memory for GPU kernel binary");
    if (len > 0) memcpy(copy, data, (size_t)len);
    clear_pending_init();
    g_pending_kind = 2;
    g_pending_binary = copy;
    g_pending_len = len;
    g_pending_count = count;
    g_kernels_ready = 0;
}

static void ensure_kernels_ready(void) {
    if (g_kernels_ready || g_pending_kind == 0) return;
    const FluxGpuBackendOps *ops = require_ops("kernel initialization");
    if (g_pending_kind == 1) {
        if (!ops->init_text) dispatch_fail("%s backend does not support text kernels", ops->name);
        ops->init_text(g_pending_text, g_pending_count);
    } else {
        if (!ops->init_binary) dispatch_fail("%s backend does not support binary kernels", ops->name);
        ops->init_binary(g_pending_binary, g_pending_len, g_pending_count);
    }
    clear_pending_init();
    g_kernels_ready = 1;
}

void __flux_gpu_set_backend(int kind) {
    if (kind < FLUX_GPU_BACKEND_METAL || kind > FLUX_GPU_BACKEND_ROCM) {
        dispatch_fail("invalid GPU backend id %d", kind);
    }
    if (kind != g_backend_kind) {
        clear_pending_init();
        g_kernels_ready = 0;
    }
    g_backend_kind = kind;
    g_ops = ops_for_kind(kind);
    g_prof_info_kind = -1;
    if (g_sched_profile_hint && g_ops && g_ops->sched_ops) {
        const FluxSchedOps *s = g_ops->sched_ops;
        if (s->get_mode && s->set_mode && s->get_mode() == 0) s->set_mode(g_sched_profile_hint);
    }
}

int __flux_gpu_backend_id(void) {
    return g_backend_kind;
}

void __flux_gpu_init_text(int kind, const char *source, int count) {
    __flux_gpu_set_backend(kind);
    const FluxGpuBackendOps *ops = require_ops("kernel initialization");
    if (!ops->init_text) dispatch_fail("%s backend does not support text kernels", ops->name);
    if (ops->validate_init_text) ops->validate_init_text(source, count);
    schedule_text_init(source, count);
}

void __flux_gpu_init_binary(int kind, const unsigned char *data, uint64_t len, int count) {
    __flux_gpu_set_backend(kind);
    const FluxGpuBackendOps *ops = require_ops("binary kernel initialization");
    if (!ops->init_binary) dispatch_fail("%s backend does not support binary kernels", ops->name);
    if (ops->validate_init_binary) ops->validate_init_binary(data, len, count);
    schedule_binary_init(data, len, count);
}

// Legacy entry point used by runtime tests and older generated executables.
// It initializes the currently selected backend (Metal by default on macOS).
void __flux_gpu_init(const char *source, int count) {
    const FluxGpuBackendOps *ops = require_ops("kernel initialization");
    if (!ops->init_text) dispatch_fail("%s backend does not support text kernels", ops->name);
    if (ops->validate_init_text) ops->validate_init_text(source, count);
    schedule_text_init(source, count);
}

long __flux_gpu_available(void) {
    if (!g_ops || !g_ops->available) return 0;
    return g_ops->available() ? 1 : 0;
}

int64_t __flux_gpu_device_count(void) {
    if (!g_ops || !g_ops->device_count) return 0;
    return g_ops->device_count();
}

int32_t __flux_gpu_select_device(int64_t index) {
    if (!g_ops || !g_ops->select_device) return 0;
    return g_ops->select_device(index);
}

int64_t __flux_gpu_device_index(void) {
    if (!g_ops || !g_ops->device_index) return -1;
    return g_ops->device_index();
}

int32_t __flux_gpu_cap_unified_memory(void) {
    FluxGpuCaps c;
    if (!g_ops || !g_ops->caps || !g_ops->caps(&c)) return 0;
    return c.unified_memory ? 1 : 0;
}

int64_t __flux_gpu_cap_max_threads(void) {
    FluxGpuCaps c;
    if (!g_ops || !g_ops->caps || !g_ops->caps(&c)) return 0;
    return c.max_threads_per_group;
}

int64_t __flux_gpu_cap_shared_bytes(void) {
    FluxGpuCaps c;
    if (!g_ops || !g_ops->caps || !g_ops->caps(&c)) return 0;
    return c.max_shared_bytes;
}

int64_t __flux_gpu_cap_subgroup_size(void) {
    FluxGpuCaps c;
    if (!g_ops || !g_ops->caps || !g_ops->caps(&c)) return 0;
    return c.subgroup_size;
}

int64_t __flux_gpu_cap_global_bytes(void) {
    FluxGpuCaps c;
    if (!g_ops || !g_ops->caps || !g_ops->caps(&c)) return 0;
    return c.global_bytes;
}

void __flux_gpu_cleanup(void) {
    if (g_ops && g_ops->cleanup) g_ops->cleanup();
}

long __flux_gpu_alloc(uint64_t count, uint64_t elem_size) {
    const FluxGpuBackendOps *ops = require_ops("buffer allocation");
    if (!ops->alloc) dispatch_fail("%s backend does not support buffer allocation", ops->name);
    prof_gpu_info();
    long h = ops->alloc(count, elem_size);
    if (__flux_prof_gpu_alloc) {
        uint64_t es = elem_size ? elem_size : 1;
        uint64_t bytes = count > UINT64_MAX / es ? UINT64_MAX : count * es;
        __flux_prof_gpu_alloc(bytes);
    }
    return h;
}

void __flux_gpu_free(long handle) {
    const FluxGpuBackendOps *ops = require_ops("buffer free");
    uint64_t bytes = 0;
    if (__flux_prof_gpu_free && ops->bytes) bytes = ops->bytes(handle);
    if (ops->free) ops->free(handle);
    if (__flux_prof_gpu_free) __flux_prof_gpu_free(bytes);
}

#define FORWARD_FILL(name, ty) \
    void __flux_gpu_##name(long handle, uint64_t count, ty value) { \
        const FluxGpuBackendOps *ops = require_ops("buffer fill"); \
        if (ops->name) ops->name(handle, count, value); \
    }
FORWARD_FILL(fill_f32, float)
FORWARD_FILL(fill_f64, double)
FORWARD_FILL(fill_i32, int32_t)
FORWARD_FILL(fill_u32, uint32_t)

#define FORWARD_READ(name, ty, failval) \
    ty __flux_gpu_##name(long handle, uint64_t index) { \
        const FluxGpuBackendOps *ops = require_ops("buffer read"); \
        if (ops->name) return ops->name(handle, index); \
        return failval; \
    }
FORWARD_READ(read_f32, float, 0.0f)
FORWARD_READ(read_f64, double, 0.0)
FORWARD_READ(read_i32, int32_t, 0)
FORWARD_READ(read_u32, uint32_t, 0)

#define FORWARD_WRITE(name, ty) \
    void __flux_gpu_##name(long handle, uint64_t index, ty value) { \
        const FluxGpuBackendOps *ops = require_ops("buffer write"); \
        if (ops->name) ops->name(handle, index, value); \
    }
FORWARD_WRITE(write_f32, float)
FORWARD_WRITE(write_f64, double)
FORWARD_WRITE(write_i32, int32_t)
FORWARD_WRITE(write_u32, uint32_t)

void __flux_gpu_upload(long handle, const void *src, uint64_t count, uint64_t elem_size) {
    const FluxGpuBackendOps *ops = require_ops("buffer upload");
    if (!ops->upload) dispatch_fail("%s backend does not support buffer upload", ops->name);
    prof_gpu_info();
    uint64_t t0 = __flux_prof_gpu_transfer ? prof_wall_ns() : 0;
    ops->upload(handle, src, count, elem_size);
    if (t0) {
        uint64_t es = elem_size ? elem_size : 1;
        uint64_t bytes = count > UINT64_MAX / es ? UINT64_MAX : count * es;
        __flux_prof_gpu_transfer(0, bytes, prof_wall_ns() - t0);
    }
}

void __flux_gpu_download(long handle, void *dst, uint64_t count, uint64_t elem_size) {
    const FluxGpuBackendOps *ops = require_ops("buffer download");
    if (!ops->download) dispatch_fail("%s backend does not support buffer download", ops->name);
    prof_gpu_info();
    uint64_t t0 = __flux_prof_gpu_transfer ? prof_wall_ns() : 0;
    ops->download(handle, dst, count, elem_size);
    if (t0) {
        uint64_t es = elem_size ? elem_size : 1;
        uint64_t bytes = count > UINT64_MAX / es ? UINT64_MAX : count * es;
        __flux_prof_gpu_transfer(1, bytes, prof_wall_ns() - t0);
    }
}

void __flux_gpu_launch(int kernel_id, const long *handles, int nbufs,
                       const uint64_t *slots, int nslots, long grid, long group) {
    const FluxGpuBackendOps *ops = require_ops("kernel launch");
    if (!ops->launch) dispatch_fail("%s backend does not support kernel launch", ops->name);
    ensure_kernels_ready();
    prof_gpu_info();
    uint64_t t0 = __flux_prof_gpu_launch ? prof_wall_ns() : 0;
    uint64_t working = 0;
    if (t0 && ops->bytes && handles) {
        for (int i = 0; i < nbufs && i < 64; i++) {
            int dup = 0;
            for (int j = 0; j < i; j++) if (handles[j] == handles[i]) { dup = 1; break; }
            if (!dup) working += ops->bytes(handles[i]);
        }
    }
    ops->launch(kernel_id, handles, nbufs, slots, nslots, grid, group);
    if (t0) __flux_prof_gpu_launch(prof_wall_ns() - t0, working, nbufs > 0 ? (uint64_t)nbufs : 0);
}

void __flux_gpu_sync(void) {
    const FluxGpuBackendOps *ops = require_ops("synchronisation");
    prof_gpu_info();
    uint64_t t0 = __flux_prof_gpu_sync ? prof_wall_ns() : 0;
    if (ops->sync) ops->sync();
    if (t0) {
        uint64_t gpu = ops->last_gpu_ns ? (uint64_t)ops->last_gpu_ns() : 0;
        __flux_prof_gpu_sync(prof_wall_ns() - t0, gpu);
    }
}

int64_t __flux_gpu_submit(void) {
    const FluxGpuBackendOps *ops = require_ops("asynchronous submit");
    if (!ops->submit) return 0;
    prof_gpu_info();
    uint64_t t0 = __flux_prof_gpu_submit ? prof_wall_ns() : 0;
    int64_t token = ops->submit();
    if (t0) __flux_prof_gpu_submit(prof_wall_ns() - t0);
    return token;
}

int32_t __flux_gpu_future_wait(int64_t token) {
    if (!__flux_prof_gpu_future_wait) {
        if (!g_ops || !g_ops->future_wait) return token == 0 ? 1 : 0;
        return g_ops->future_wait(token);
    }
    if (!g_ops || !g_ops->future_wait) return token == 0 ? 1 : 0;
    prof_gpu_info();
    uint64_t t0 = prof_wall_ns();
    int32_t ok = g_ops->future_wait(token);
    uint64_t gpu = (token > 0 && g_ops->future_gpu_ns) ? (uint64_t)g_ops->future_gpu_ns(token) : 0;
    __flux_prof_gpu_future_wait(prof_wall_ns() - t0, gpu);
    if (gpu > 0 && g_backend_kind != FLUX_GPU_BACKEND_METAL && __flux_prof_gpu_kernel) {
        __flux_prof_gpu_kernel(gpu);
    }
    return ok;
}

int32_t __flux_gpu_future_done(int64_t token) {
    if (!g_ops || !g_ops->future_done) return token == 0 ? 1 : 0;
    return g_ops->future_done(token);
}

int64_t __flux_gpu_future_gpu_ns(int64_t token) {
    if (!g_ops || !g_ops->future_gpu_ns) return 0;
    return g_ops->future_gpu_ns(token);
}

int64_t __flux_gpu_last_gpu_ns(void) {
    if (!g_ops || !g_ops->last_gpu_ns) return 0;
    return g_ops->last_gpu_ns();
}

uint64_t __flux_gpu_bytes(long handle) {
    if (!g_ops || !g_ops->bytes) return 0;
    return g_ops->bytes(handle);
}

// ---------------------------------------------------------------------------
// Scheduler ABI. Metal provides the complete scheduler through sched_ops.
// Other backends keep a small control/telemetry state and report unavailable.
// ---------------------------------------------------------------------------

static int32_t g_fallback_mode = 0;
static int32_t g_fallback_latency = 0;
static int64_t g_fallback_budget = 0;

static const FluxSchedOps *sched_ops(void) {
    return g_ops ? g_ops->sched_ops : NULL;
}

static void sched_unavailable(const char *what) {
    fprintf(stderr, "FLUX scheduler error: %s is not available for the %s backend\n",
            what, backend_name(g_backend_kind));
    fflush(NULL);
    _exit(1);
}

void __flux_sched_add_f32(long out_h, long a_h, long b_h) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->add_f32) { s->add_f32(out_h, a_h, b_h); return; }
    sched_unavailable("sched.add_f32");
}
int64_t __flux_sched_add_f32_async(long out_h, long a_h, long b_h) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->add_f32_async) return s->add_f32_async(out_h, a_h, b_h);
    sched_unavailable("sched.add_f32_async");
    return 0;
}
void __flux_sched_scale_f32(long out_h, long a_h, float alpha) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->scale_f32) { s->scale_f32(out_h, a_h, alpha); return; }
    sched_unavailable("sched.scale_f32");
}
int64_t __flux_sched_scale_f32_async(long out_h, long a_h, float alpha) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->scale_f32_async) return s->scale_f32_async(out_h, a_h, alpha);
    sched_unavailable("sched.scale_f32_async");
    return 0;
}
void __flux_sched_stencil_i32(long out_h, long in_h, uint64_t width, uint64_t height) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stencil_i32) { s->stencil_i32(out_h, in_h, width, height); return; }
    sched_unavailable("sched.stencil_i32");
}
int64_t __flux_sched_stencil_i32_async(long out_h, long in_h, uint64_t width, uint64_t height) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stencil_i32_async) return s->stencil_i32_async(out_h, in_h, width, height);
    sched_unavailable("sched.stencil_i32_async");
    return 0;
}
void __flux_sched_matmul_f32(long out_h, long a_h, long b_h, uint64_t n) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->matmul_f32) { s->matmul_f32(out_h, a_h, b_h, n); return; }
    sched_unavailable("sched.matmul_f32");
}
int64_t __flux_sched_matmul_f32_async(long out_h, long a_h, long b_h, uint64_t n) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->matmul_f32_async) return s->matmul_f32_async(out_h, a_h, b_h, n);
    sched_unavailable("sched.matmul_f32_async");
    return 0;
}
int64_t __flux_sched_reduce_i32(long a_h) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->reduce_i32) return s->reduce_i32(a_h);
    sched_unavailable("sched.reduce_i32");
    return 0;
}

void __flux_sched_set_mode(int32_t mode) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->set_mode) { s->set_mode(mode); return; }
    if (mode < 0 || mode > 3) {
        fprintf(stderr, "FLUX scheduler error: sched.set_mode expects 0 (auto), 1 (cpu), 2 (gpu), or 3 (hybrid)\n");
        fflush(NULL);
        _exit(1);
    }
    g_fallback_mode = mode;
}

void __flux_sched_apply_profile_hint(int32_t mode) {
    g_sched_profile_hint = (mode == 1) ? 1 : 0;
    const FluxSchedOps *s = sched_ops();
    if (g_sched_profile_hint && s && s->get_mode && s->set_mode && s->get_mode() == 0) {
        s->set_mode(g_sched_profile_hint);
    }
}
int32_t __flux_sched_get_mode(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->get_mode) return s->get_mode();
    return g_fallback_mode;
}
int32_t __flux_sched_available(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->available) return s->available();
    return 0;
}
void __flux_sched_calibrate(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->calibrate) s->calibrate();
}
void __flux_sched_set_memory_budget(int64_t bytes) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->set_memory_budget) { s->set_memory_budget(bytes); return; }
    g_fallback_budget = bytes > 0 ? bytes : 0;
}
int32_t __flux_sched_memory_pressure(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->memory_pressure) return s->memory_pressure();
    return 0;
}
void __flux_sched_set_latency_mode(int32_t on) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->set_latency_mode) { s->set_latency_mode(on); return; }
    g_fallback_latency = on ? 1 : 0;
}
int32_t __flux_sched_latency_mode(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->latency_mode) return s->latency_mode();
    return g_fallback_latency;
}
int32_t __flux_sched_last_target(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->last_target) return s->last_target();
    return 0;
}
int64_t __flux_sched_last_cpu_elems(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->last_cpu_elems) return s->last_cpu_elems();
    return 0;
}
int64_t __flux_sched_last_gpu_elems(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->last_gpu_elems) return s->last_gpu_elems();
    return 0;
}
int64_t __flux_sched_last_cpu_ns(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->last_cpu_ns) return s->last_cpu_ns();
    return 0;
}
int64_t __flux_sched_last_gpu_ns(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->last_gpu_ns) return s->last_gpu_ns();
    return 0;
}
int64_t __flux_sched_last_sync_ns(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->last_sync_ns) return s->last_sync_ns();
    return 0;
}
int64_t __flux_sched_last_transfer_bytes(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->last_transfer_bytes) return s->last_transfer_bytes();
    return 0;
}
void __flux_sched_stats_reset(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_reset) s->stats_reset();
}
int64_t __flux_sched_stats_cpu_jobs(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_cpu_jobs) return s->stats_cpu_jobs();
    return 0;
}
int64_t __flux_sched_stats_gpu_jobs(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_gpu_jobs) return s->stats_gpu_jobs();
    return 0;
}
int64_t __flux_sched_stats_hybrid_jobs(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_hybrid_jobs) return s->stats_hybrid_jobs();
    return 0;
}
int64_t __flux_sched_stats_skipped_gpu(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_skipped_gpu) return s->stats_skipped_gpu();
    return 0;
}
int64_t __flux_sched_stats_copies_bytes(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_copies_bytes) return s->stats_copies_bytes();
    return 0;
}
int64_t __flux_sched_stats_syncs(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_syncs) return s->stats_syncs();
    return 0;
}
int64_t __flux_sched_stats_sync_ns(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->stats_sync_ns) return s->stats_sync_ns();
    return 0;
}
int64_t __flux_sched_cpu_bw_mbps(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->cpu_bw_mbps) return s->cpu_bw_mbps();
    return 0;
}
int64_t __flux_sched_gpu_bw_mbps(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->gpu_bw_mbps) return s->gpu_bw_mbps();
    return 0;
}
int64_t __flux_sched_gpu_launch_ns(void) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->gpu_launch_ns) return s->gpu_launch_ns();
    return 0;
}
int32_t __flux_sched_wait(int64_t token) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->wait) return s->wait(token);
    if (token == 0) return 1;
    return 0;
}
int32_t __flux_sched_done(int64_t token) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->done) return s->done(token);
    if (token == 0) return 1;
    return 0;
}
int32_t __flux_sched_task_target(int64_t token) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->task_target) return s->task_target(token);
    if (token == 0) return __flux_sched_last_target();
    return -1;
}
int64_t __flux_sched_task_gpu_ns(int64_t token) {
    const FluxSchedOps *s = sched_ops();
    if (s && s->task_gpu_ns) return s->task_gpu_ns(token);
    return 0;
}
