// FLUX Metal runtime bridge. Compiles MSL kernels at runtime through the Metal
// framework and runs them on the real system GPU.
//
// Part 6 adds:
//   - asynchronous GPU futures (gpu.submit/wait/done/future_gpu_ns and async
//     launches) with per-buffer dependency waits instead of a global stall,
//   - a measured CPU/GPU/hybrid workload scheduler (sched.*) that operates on
//     shared-storage Metal buffers, so CPU workers use the same unified memory
//     as the GPU without staging copies.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include "gpu_backend.h"
#include "flux_prof.h"
#include <math.h>
#include <mach/mach.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>
#include <time.h>
#include <unistd.h>

// Prefix the Metal backend ABI so gpu_dispatch.c can expose the stable public
// __flux_gpu_*/__flux_sched_* symbols for every backend.
#define __flux_gpu_init flux_metal_gpu_init
#define __flux_gpu_alloc flux_metal_gpu_alloc
#define __flux_gpu_free flux_metal_gpu_free
#define __flux_gpu_fill_f32 flux_metal_gpu_fill_f32
#define __flux_gpu_fill_f64 flux_metal_gpu_fill_f64
#define __flux_gpu_fill_i32 flux_metal_gpu_fill_i32
#define __flux_gpu_fill_u32 flux_metal_gpu_fill_u32
#define __flux_gpu_read_f32 flux_metal_gpu_read_f32
#define __flux_gpu_read_f64 flux_metal_gpu_read_f64
#define __flux_gpu_read_i32 flux_metal_gpu_read_i32
#define __flux_gpu_read_u32 flux_metal_gpu_read_u32
#define __flux_gpu_write_f32 flux_metal_gpu_write_f32
#define __flux_gpu_write_f64 flux_metal_gpu_write_f64
#define __flux_gpu_write_i32 flux_metal_gpu_write_i32
#define __flux_gpu_write_u32 flux_metal_gpu_write_u32
#define __flux_gpu_upload flux_metal_gpu_upload
#define __flux_gpu_download flux_metal_gpu_download
#define __flux_gpu_launch flux_metal_gpu_launch
#define __flux_gpu_sync flux_metal_gpu_sync
#define __flux_gpu_submit flux_metal_gpu_submit
#define __flux_gpu_future_wait flux_metal_gpu_future_wait
#define __flux_gpu_future_done flux_metal_gpu_future_done
#define __flux_gpu_future_gpu_ns flux_metal_gpu_future_gpu_ns
#define __flux_gpu_available flux_metal_gpu_available
#define __flux_gpu_last_gpu_ns flux_metal_gpu_last_gpu_ns
#define __flux_gpu_bytes flux_metal_gpu_bytes
#define __flux_sched_add_f32 flux_metal_sched_add_f32
#define __flux_sched_add_f32_async flux_metal_sched_add_f32_async
#define __flux_sched_scale_f32 flux_metal_sched_scale_f32
#define __flux_sched_scale_f32_async flux_metal_sched_scale_f32_async
#define __flux_sched_stencil_i32 flux_metal_sched_stencil_i32
#define __flux_sched_stencil_i32_async flux_metal_sched_stencil_i32_async
#define __flux_sched_matmul_f32 flux_metal_sched_matmul_f32
#define __flux_sched_matmul_f32_async flux_metal_sched_matmul_f32_async
#define __flux_sched_reduce_i32 flux_metal_sched_reduce_i32
#define __flux_sched_set_mode flux_metal_sched_set_mode
#define __flux_sched_get_mode flux_metal_sched_get_mode
#define __flux_sched_available flux_metal_sched_available
#define __flux_sched_calibrate flux_metal_sched_calibrate
#define __flux_sched_set_memory_budget flux_metal_sched_set_memory_budget
#define __flux_sched_memory_pressure flux_metal_sched_memory_pressure
#define __flux_sched_set_latency_mode flux_metal_sched_set_latency_mode
#define __flux_sched_latency_mode flux_metal_sched_latency_mode
#define __flux_sched_last_target flux_metal_sched_last_target
#define __flux_sched_last_cpu_elems flux_metal_sched_last_cpu_elems
#define __flux_sched_last_gpu_elems flux_metal_sched_last_gpu_elems
#define __flux_sched_last_cpu_ns flux_metal_sched_last_cpu_ns
#define __flux_sched_last_gpu_ns flux_metal_sched_last_gpu_ns
#define __flux_sched_last_sync_ns flux_metal_sched_last_sync_ns
#define __flux_sched_last_transfer_bytes flux_metal_sched_last_transfer_bytes
#define __flux_sched_stats_reset flux_metal_sched_stats_reset
#define __flux_sched_stats_cpu_jobs flux_metal_sched_stats_cpu_jobs
#define __flux_sched_stats_gpu_jobs flux_metal_sched_stats_gpu_jobs
#define __flux_sched_stats_hybrid_jobs flux_metal_sched_stats_hybrid_jobs
#define __flux_sched_stats_skipped_gpu flux_metal_sched_stats_skipped_gpu
#define __flux_sched_stats_copies_bytes flux_metal_sched_stats_copies_bytes
#define __flux_sched_stats_syncs flux_metal_sched_stats_syncs
#define __flux_sched_stats_sync_ns flux_metal_sched_stats_sync_ns
#define __flux_sched_cpu_bw_mbps flux_metal_sched_cpu_bw_mbps
#define __flux_sched_gpu_bw_mbps flux_metal_sched_gpu_bw_mbps
#define __flux_sched_gpu_launch_ns flux_metal_sched_gpu_launch_ns
#define __flux_sched_wait flux_metal_sched_wait
#define __flux_sched_done flux_metal_sched_done
#define __flux_sched_task_target flux_metal_sched_task_target
#define __flux_sched_task_gpu_ns flux_metal_sched_task_gpu_ns

static id<MTLDevice> g_device = nil;
static id<MTLCommandQueue> g_queue = nil;
static NSMutableArray<id<MTLComputePipelineState>> *g_pipelines = nil;
static NSMutableArray *g_buffers = nil;
static NSMutableArray<NSNumber *> *g_buffer_counts = nil;
// Handles are (generation << 32) | (slot + 1). Freeing a buffer clears its
// slot and returns the slot to g_free_slots; the next allocation increments
// the generation, so a stale handle from a freed GpuBuf can never address a
// newly allocated buffer. Freed buffers are also kept in a bounded exact-size
// cache so repeated alloc/free cycles reuse Metal storage instead of touching
// new unified-memory pages each time.
static NSMutableArray<NSNumber *> *g_buffer_gens = nil;
static NSMutableArray<NSNumber *> *g_free_slots = nil;
static NSMutableDictionary<NSNumber *, NSMutableArray<id<MTLBuffer>> *> *g_buffer_cache = nil;
static uint64_t g_cache_bytes = 0;
static uint64_t g_live_bytes = 0;
static id<MTLCommandBuffer> g_command = nil;
static id<MTLComputeCommandEncoder> g_encoder = nil;
static uint64_t g_last_gpu_ns = 0;
static int g_ready = 0;

#define FLUX_GPU_CACHE_MAX_BYTES (64ULL * 1024ULL * 1024ULL)
#define FLUX_GPU_CACHE_MAX_PER_SIZE 4
#define FLUX_GPU_CACHE_MAX_KEYS 64
#define FLUX_GPU_MAX_SLOTS 0xFFFFFFFEULL

// Track which buffer handles are referenced by the uncommitted pending batch.
// Host access, buffer free and CPU-side scheduler work only flush/wait pending
// work that can touch the handle in question.
static NSMutableSet<NSNumber *> *g_pending_handles = nil;
static int g_pending_launches = 0;

// ---------------------------------------------------------------------------
// Asynchronous GPU futures
// ---------------------------------------------------------------------------

@interface FluxGpuFuture : NSObject
@property (nonatomic, strong) id<MTLCommandBuffer> cb;
@property (nonatomic, strong) NSArray<NSNumber *> *handles;
@property (nonatomic) uint64_t gpuNs;
@property (nonatomic) int finished;
@property (nonatomic) int failed;
@property (nonatomic) int reusable;
@property (nonatomic) int schedKind;
@property (nonatomic) double schedWork;
@end

@implementation FluxGpuFuture
@end

#define FLUX_GPU_MAX_FUTURES 256
static NSMutableArray *g_future_slots = nil;       // FluxGpuFuture or NSNull
static NSMutableArray<NSNumber *> *g_future_gens = nil;

// ---------------------------------------------------------------------------
// Asynchronous scheduler tasks
// ---------------------------------------------------------------------------

typedef struct {
    _Atomic int finished;
    _Atomic int failed;
    _Atomic int64_t cpu_ns;
    _Atomic int64_t gpu_ns;
} SchedTaskAtomics;

@interface FluxSchedTask : NSObject {
@public
    SchedTaskAtomics *at;
}
@property (nonatomic) int op;
@property (nonatomic) int target;
@property (nonatomic) int skipped;
@property (nonatomic) double gpu_share;
@property (nonatomic) double work;
@property (nonatomic) uint64_t n;
@property (nonatomic) uint64_t width;
@property (nonatomic) uint64_t height;
@property (nonatomic) uint64_t cpu_units;
@property (nonatomic) uint64_t mdim;
@property (nonatomic) float alpha;
@property (nonatomic, strong) id<MTLBuffer> a;
@property (nonatomic, strong) id<MTLBuffer> b;
@property (nonatomic, strong) id<MTLBuffer> out;
@property (nonatomic, strong) id<MTLBuffer> inbuf;
@property (nonatomic, strong) NSArray<NSNumber *> *handles;
@property (nonatomic) int64_t cpu_elems;
@property (nonatomic) int64_t gpu_elems;
@property (nonatomic) int accounted;
@end

#define FLUX_SCHED_MAX_TASKS 256
static NSMutableArray *g_sched_task_slots = nil;   // FluxSchedTask or NSNull
static NSMutableArray<NSNumber *> *g_sched_task_gens = nil;

// ---------------------------------------------------------------------------
// Scheduler state and model
// ---------------------------------------------------------------------------

typedef enum {
    SCHED_OP_ADD = 0,
    SCHED_OP_SCALE = 1,
    SCHED_OP_REDUCE = 2,
    SCHED_OP_STENCIL = 3,
    SCHED_OP_MATMUL = 4,
    SCHED_OP_COUNT = 5,
} SchedOp;

typedef enum {
    SCHED_PIPE_ADD = 0,
    SCHED_PIPE_SCALE = 1,
    SCHED_PIPE_STENCIL = 2,
    SCHED_PIPE_MATMUL = 3,
    SCHED_PIPE_REDUCE_PARTIAL = 4,
    SCHED_PIPE_REDUCE_FINAL = 5,
    SCHED_PIPE_COUNT = 6,
} SchedPipe;

#define SCHED_MODE_AUTO 0
#define SCHED_MODE_CPU 1
#define SCHED_MODE_GPU 2
#define SCHED_MODE_HYBRID 3

#define SCHED_TARGET_CPU 0
#define SCHED_TARGET_GPU 1
#define SCHED_TARGET_HYBRID 2

typedef struct {
    double cpu_rate[SCHED_OP_COUNT];
    double gpu_rate[SCHED_OP_COUNT];
    int cpu_samples[SCHED_OP_COUNT];
    int gpu_samples[SCHED_OP_COUNT];
} SchedProfile;

typedef struct {
    int cpu_calibrated;
    int gpu_calibrated;
    int unified;
    int has_device;
    double cpu_bw;          // bytes/s, measured parallel add kernel
    double gpu_bw;          // bytes/s, measured add kernel
    double cpu_flops;       // flop/s, measured parallel matmul kernel
    double gpu_flops;       // flop/s, measured GPU matmul kernel
    double cpu_dispatch_ns; // measured tiny CPU range dispatch
    double gpu_encode_ns;   // measured tiny encode/commit CPU cost
    double gpu_dispatch_ns; // measured commit -> completion latency minus GPU time
    double gpu_roundtrip_ns;// measured tiny launch+sync wall time
    uint64_t cpu_bw_mbps;
    uint64_t gpu_bw_mbps;
    uint64_t gpu_launch_ns;
    double hybrid_eta[SCHED_OP_COUNT]; // measured concurrent slowdown vs solo work
} SchedModel;

static SchedModel g_model;
static SchedProfile g_profile;
static id<MTLComputePipelineState> g_sched_pipes[SCHED_PIPE_COUNT];
static int g_sched_pipes_ready = 0;
static id<MTLBuffer> g_sched_partials_buf = nil;
static id<MTLBuffer> g_sched_reduce_out_buf = nil;
static uint64_t g_sched_scratch_bytes = 0;

static int32_t g_sched_mode = SCHED_MODE_AUTO;
static int32_t g_sched_latency_mode = 0;
static int32_t g_sched_last_target = SCHED_TARGET_CPU;
static int64_t g_sched_mem_budget = 0; // <= 0 means automatic probing
static int64_t g_sched_last_cpu_elems = 0;
static int64_t g_sched_last_gpu_elems = 0;
static int64_t g_sched_last_cpu_ns = 0;
static int64_t g_sched_last_gpu_ns = 0;
static int64_t g_sched_last_sync_ns = 0;
static int64_t g_sched_last_transfer_bytes = 0;
static int64_t g_stats_cpu_jobs = 0;
static int64_t g_stats_gpu_jobs = 0;
static int64_t g_stats_hybrid_jobs = 0;
static int64_t g_stats_skipped_gpu = 0;
static int64_t g_stats_copies_bytes = 0;
static int64_t g_stats_syncs = 0;
static int64_t g_stats_sync_ns = 0;

static int g_probe_done = 0;
static int g_probe_has_device = 0;
static int64_t g_selected_device_index = 0;

static id<MTLDevice> flux_metal_pick_device(int64_t index) {
    NSArray<id<MTLDevice>> *devices = MTLCopyAllDevices();
    if (devices && devices.count > 0) {
        if (index < 0 || index >= (int64_t)devices.count) return nil;
        return devices[(NSUInteger)index];
    }
    if (index != 0) return nil;
    return MTLCreateSystemDefaultDevice();
}

static double sched_now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
}

static uint64_t sched_wall_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static int sched_gpu_disabled_env(void) {
    const char *env = getenv("FLUX_DISABLE_GPU");
    return env && env[0] && atoi(env) != 0;
}

static void flux_gpu_fail(NSString *msg) {
    fprintf(stderr, "FLUX GPU error: %s\n", msg.UTF8String);
    fflush(stderr);
    // A broken Metal pipeline or command buffer invalidates all later GPU
    // work. Stop the process instead of returning zeroed buffers. Skip atexit
    // handlers and destructors that would try to lock state held by the caller.
    fflush(NULL);
    _exit(1);
}

static void flux_sched_fail(NSString *msg) {
    fprintf(stderr, "FLUX scheduler error: %s\n", msg.UTF8String);
    fflush(NULL);
    _exit(1);
}

static uint64_t cb_gpu_ns(id<MTLCommandBuffer> cb) {
    if (!cb) return 0;
    CFTimeInterval gpu_start = cb.GPUStartTime;
    CFTimeInterval gpu_end = cb.GPUEndTime;
    if (gpu_end >= gpu_start && gpu_start > 0) {
        return (uint64_t)((gpu_end - gpu_start) * 1e9);
    }
    return 0;
}

static void gpu_probe_device(void) {
    if (g_probe_done) return;
    @autoreleasepool {
        id<MTLDevice> dev = flux_metal_pick_device(g_selected_device_index);
        g_probe_has_device = dev != nil ? 1 : 0;
    }
    g_probe_done = 1;
}

// Creates the device, command queue, and buffer/future tables without requiring
// any kernels. Programs that only allocate/read/write GPU buffers never call
// __flux_gpu_init, so allocation may lazily initialize this base state.
static int gpu_ensure_base(void) {
    if (!g_device) g_device = flux_metal_pick_device(g_selected_device_index);
    if (!g_device) {
        flux_gpu_fail(@"no Metal device is available");
        return 0;
    }
    g_probe_has_device = 1;
    g_probe_done = 1;
    if (!g_queue) g_queue = [g_device newCommandQueue];
    if (!g_buffers) g_buffers = [NSMutableArray array];
    if (!g_buffer_counts) g_buffer_counts = [NSMutableArray array];
    if (!g_buffer_gens) g_buffer_gens = [NSMutableArray array];
    if (!g_free_slots) g_free_slots = [NSMutableArray array];
    if (!g_buffer_cache) g_buffer_cache = [NSMutableDictionary dictionary];
    if (!g_pending_handles) g_pending_handles = [NSMutableSet set];
    if (!g_future_slots) g_future_slots = [NSMutableArray array];
    if (!g_future_gens) g_future_gens = [NSMutableArray array];
    if (!g_sched_task_slots) g_sched_task_slots = [NSMutableArray array];
    if (!g_sched_task_gens) g_sched_task_gens = [NSMutableArray array];
    if (!g_queue || !g_buffers || !g_buffer_counts || !g_buffer_gens || !g_free_slots ||
        !g_buffer_cache || !g_pending_handles || !g_future_slots || !g_future_gens ||
        !g_sched_task_slots || !g_sched_task_gens) {
        flux_gpu_fail(@"failed to create Metal command queue");
        return 0;
    }
    return 1;
}

void __flux_gpu_init(const char *source, int count) {
    @autoreleasepool {
        @synchronized ([NSObject class]) {
            if (g_ready) return;
            if (!gpu_ensure_base()) return;
            g_pipelines = [NSMutableArray arrayWithCapacity:(NSUInteger)count];
            if (!g_pipelines) {
                flux_gpu_fail(@"failed to create Metal pipeline table");
                return;
            }
            NSString *src = [NSString stringWithUTF8String:source];
            MTLCompileOptions *opts = [MTLCompileOptions new];
            NSError *err = nil;
            id<MTLLibrary> lib = [g_device newLibraryWithSource:src options:opts error:&err];
            if (!lib) {
                flux_gpu_fail(err ? err.localizedDescription : @"Metal shader compilation failed");
                return;
            }
            for (int i = 0; i < count; i++) {
                NSString *name = [NSString stringWithFormat:@"flux_kernel_%d", i];
                id<MTLFunction> fn = [lib newFunctionWithName:name];
                if (!fn) {
                    flux_gpu_fail([NSString stringWithFormat:@"kernel function %@ is missing", name]);
                    return;
                }
                id<MTLComputePipelineState> pso = [g_device newComputePipelineStateWithFunction:fn error:&err];
                if (!pso) {
                    flux_gpu_fail(err ? err.localizedDescription : @"failed to build compute pipeline");
                    return;
                }
                [g_pipelines addObject:pso];
            }
            g_ready = 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Scheduler MSL pipelines (independent of user program kernels)
// ---------------------------------------------------------------------------

static NSString *sched_msl_source(void) {
    return @"#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "kernel void flux_sched_add_f32(device const float* a [[buffer(0)]], device const float* b [[buffer(1)]], device float* out [[buffer(2)]], constant ulong& start [[buffer(3)]], constant ulong& end [[buffer(4)]], uint gid [[thread_position_in_grid]]) {\n"
    "    ulong i = start + (ulong)gid;\n"
    "    if (i >= end) return;\n"
    "    out[i] = a[i] + b[i];\n"
    "}\n"
    "kernel void flux_sched_scale_f32(device const float* a [[buffer(0)]], device float* out [[buffer(1)]], constant float& alpha [[buffer(2)]], constant ulong& start [[buffer(3)]], constant ulong& end [[buffer(4)]], uint gid [[thread_position_in_grid]]) {\n"
    "    ulong i = start + (ulong)gid;\n"
    "    if (i >= end) return;\n"
    "    out[i] = a[i] * alpha;\n"
    "}\n"
    "kernel void flux_sched_stencil_i32(device const int* in [[buffer(0)]], device int* out [[buffer(1)]], constant ulong& width [[buffer(2)]], constant ulong& height [[buffer(3)]], constant ulong& row_start [[buffer(4)]], constant ulong& row_end [[buffer(5)]], uint gid [[thread_position_in_grid]]) {\n"
    "    ulong rows = row_end - row_start;\n"
    "    ulong total = rows * width;\n"
    "    if ((ulong)gid >= total) return;\n"
    "    ulong r = row_start + (ulong)gid / width;\n"
    "    ulong c = (ulong)gid % width;\n"
    "    ulong idx = r * width + c;\n"
    "    uint s = ((uint)in[idx]) * 4u;\n"
    "    if (r > 0) s += (uint)in[idx - width];\n"
    "    if (r + 1 < height) s += (uint)in[idx + width];\n"
    "    if (c > 0) s += (uint)in[idx - 1];\n"
    "    if (c + 1 < width) s += (uint)in[idx + 1];\n"
    "    out[idx] = (int)s;\n"
    "}\n"
    "kernel void flux_sched_matmul_f32(device const float* A [[buffer(0)]], device const float* B [[buffer(1)]], device float* C [[buffer(2)]], constant ulong& n [[buffer(3)]], constant ulong& row_start [[buffer(4)]], constant ulong& row_end [[buffer(5)]], uint gid [[thread_position_in_grid]]) {\n"
    "    ulong col_blocks = (n + 3u) / 4u;\n"
    "    ulong row_blocks = (row_end - row_start + 3u) / 4u;\n"
    "    ulong total = row_blocks * col_blocks;\n"
    "    if ((ulong)gid >= total) return;\n"
    "    ulong rb = (ulong)gid / col_blocks;\n"
    "    ulong cb = (ulong)gid % col_blocks;\n"
    "    ulong r0 = row_start + rb * 4u;\n"
    "    ulong c0 = cb * 4u;\n"
    "    float s00=0,s01=0,s02=0,s03=0,s10=0,s11=0,s12=0,s13=0,s20=0,s21=0,s22=0,s23=0,s30=0,s31=0,s32=0,s33=0;\n"
    "    for (ulong k = 0; k < n; ++k) {\n"
    "        bool r1 = r0 + 1u < row_end && r0 + 1u < n;\n"
    "        bool r2 = r0 + 2u < row_end && r0 + 2u < n;\n"
    "        bool r3 = r0 + 3u < row_end && r0 + 3u < n;\n"
    "        bool c1 = c0 + 1u < n;\n"
    "        bool c2 = c0 + 2u < n;\n"
    "        bool c3 = c0 + 3u < n;\n"
    "        float av0 = A[r0*n + k];\n"
    "        float av1 = r1 ? A[(r0+1u)*n + k] : 0.0f;\n"
    "        float av2 = r2 ? A[(r0+2u)*n + k] : 0.0f;\n"
    "        float av3 = r3 ? A[(r0+3u)*n + k] : 0.0f;\n"
    "        float bv0 = B[k*n + c0];\n"
    "        float bv1 = c1 ? B[k*n + c0 + 1u] : 0.0f;\n"
    "        float bv2 = c2 ? B[k*n + c0 + 2u] : 0.0f;\n"
    "        float bv3 = c3 ? B[k*n + c0 + 3u] : 0.0f;\n"
    "        s00 += av0*bv0; s01 += av0*bv1; s02 += av0*bv2; s03 += av0*bv3;\n"
    "        s10 += av1*bv0; s11 += av1*bv1; s12 += av1*bv2; s13 += av1*bv3;\n"
    "        s20 += av2*bv0; s21 += av2*bv1; s22 += av2*bv2; s23 += av2*bv3;\n"
    "        s30 += av3*bv0; s31 += av3*bv1; s32 += av3*bv2; s33 += av3*bv3;\n"
    "    }\n"
    "    if (r0 < row_end && r0 < n) {\n"
    "        if (c0 < n) C[r0*n+c0] = s00;\n"
    "        if (c0+1u < n) C[r0*n+c0+1u] = s01;\n"
    "        if (c0+2u < n) C[r0*n+c0+2u] = s02;\n"
    "        if (c0+3u < n) C[r0*n+c0+3u] = s03;\n"
    "    }\n"
    "    if (r0+1u < row_end && r0+1u < n) {\n"
    "        if (c0 < n) C[(r0+1u)*n+c0] = s10;\n"
    "        if (c0+1u < n) C[(r0+1u)*n+c0+1u] = s11;\n"
    "        if (c0+2u < n) C[(r0+1u)*n+c0+2u] = s12;\n"
    "        if (c0+3u < n) C[(r0+1u)*n+c0+3u] = s13;\n"
    "    }\n"
    "    if (r0+2u < row_end && r0+2u < n) {\n"
    "        if (c0 < n) C[(r0+2u)*n+c0] = s20;\n"
    "        if (c0+1u < n) C[(r0+2u)*n+c0+1u] = s21;\n"
    "        if (c0+2u < n) C[(r0+2u)*n+c0+2u] = s22;\n"
    "        if (c0+3u < n) C[(r0+2u)*n+c0+3u] = s23;\n"
    "    }\n"
    "    if (r0+3u < row_end && r0+3u < n) {\n"
    "        if (c0 < n) C[(r0+3u)*n+c0] = s30;\n"
    "        if (c0+1u < n) C[(r0+3u)*n+c0+1u] = s31;\n"
    "        if (c0+2u < n) C[(r0+3u)*n+c0+2u] = s32;\n"
    "        if (c0+3u < n) C[(r0+3u)*n+c0+3u] = s33;\n"
    "    }\n"
    "}\n"
    "kernel void flux_sched_reduce_partial_i32(device const int* a [[buffer(0)]], device uint* partials [[buffer(1)]], constant ulong& start [[buffer(2)]], constant ulong& end [[buffer(3)]], constant ulong& p [[buffer(4)]], uint gid [[thread_position_in_grid]]) {\n"
    "    if ((ulong)gid >= p) return;\n"
    "    ulong len = end - start;\n"
    "    uint sum = 0;\n"
    "    for (ulong i = (ulong)gid; i < len; i += p) sum += (uint)a[start + i];\n"
    "    partials[gid] = sum;\n"
    "}\n"
    "kernel void flux_sched_reduce_final_i32(device const uint* partials [[buffer(0)]], device uint* out [[buffer(1)]], constant ulong& p [[buffer(2)]], uint lid [[thread_position_in_threadgroup]], uint gid [[thread_position_in_grid]]) {\n"
    "    if (gid >= 256u) return;\n"
    "    threadgroup uint sh[256];\n"
    "    uint sum = 0;\n"
    "    for (ulong j = (ulong)lid; j < p; j += 256u) sum += partials[j];\n"
    "    sh[lid] = sum;\n"
    "    threadgroup_barrier(mem_flags::mem_threadgroup);\n"
    "    for (uint stride = 128u; stride > 0u; stride >>= 1u) {\n"
    "        if (lid < stride) sh[lid] += sh[lid + stride];\n"
    "        threadgroup_barrier(mem_flags::mem_threadgroup);\n"
    "    }\n"
    "    if (lid == 0u) out[0] = sh[0];\n"
    "}\n";
}

static void gpu_ensure_sched_pipes_locked(void) {
    if (g_sched_pipes_ready) return;
    if (!g_device) {
        if (!gpu_ensure_base()) return;
    }
    NSError *err = nil;
    MTLCompileOptions *opts = [MTLCompileOptions new];
    id<MTLLibrary> lib = [g_device newLibraryWithSource:sched_msl_source() options:opts error:&err];
    if (!lib) {
        flux_gpu_fail(err ? err.localizedDescription : @"scheduler Metal shader compilation failed");
        return;
    }
    static const char *names[SCHED_PIPE_COUNT] = {
        "flux_sched_add_f32", "flux_sched_scale_f32", "flux_sched_stencil_i32",
        "flux_sched_matmul_f32", "flux_sched_reduce_partial_i32", "flux_sched_reduce_final_i32",
    };
    for (int i = 0; i < SCHED_PIPE_COUNT; i++) {
        NSString *name = [NSString stringWithUTF8String:names[i]];
        id<MTLFunction> fn = [lib newFunctionWithName:name];
        if (!fn) {
            flux_gpu_fail([NSString stringWithFormat:@"scheduler kernel %@ is missing", name]);
            return;
        }
        id<MTLComputePipelineState> pso = [g_device newComputePipelineStateWithFunction:fn error:&err];
        if (!pso) {
            flux_gpu_fail(err ? err.localizedDescription : @"failed to build scheduler pipeline");
            return;
        }
        g_sched_pipes[i] = pso;
    }
    g_sched_pipes_ready = 1;
}

static void sched_ensure_scratch_locked(void) {
    if (!g_sched_partials_buf) {
        g_sched_partials_buf = [g_device newBufferWithLength:16384u * sizeof(uint32_t)
                                                     options:MTLResourceStorageModeShared];
        if (!g_sched_partials_buf) flux_gpu_fail(@"failed to allocate scheduler partial buffer");
        g_sched_scratch_bytes += (uint64_t)g_sched_partials_buf.length;
    }
    if (!g_sched_reduce_out_buf) {
        g_sched_reduce_out_buf = [g_device newBufferWithLength:sizeof(uint32_t)
                                                       options:MTLResourceStorageModeShared];
        if (!g_sched_reduce_out_buf) flux_gpu_fail(@"failed to allocate scheduler reduction buffer");
        g_sched_scratch_bytes += (uint64_t)g_sched_reduce_out_buf.length;
    }
}

static NSUInteger sched_group_for(NSUInteger total) {
    NSUInteger g = 256;
    if (total < g) g = total < 1 ? 1 : total;
    return g;
}

static void sched_set_ulong(id<MTLComputeCommandEncoder> enc, uint64_t v, NSUInteger idx) {
    [enc setBytes:&v length:sizeof(v) atIndex:idx];
}

static void sched_encode_add_locked(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a,
                                    id<MTLBuffer> b, id<MTLBuffer> out, uint64_t start, uint64_t end) {
    if (end <= start) return;
    [enc setComputePipelineState:g_sched_pipes[SCHED_PIPE_ADD]];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:b offset:0 atIndex:1];
    [enc setBuffer:out offset:0 atIndex:2];
    sched_set_ulong(enc, start, 3);
    sched_set_ulong(enc, end, 4);
    NSUInteger total = (NSUInteger)(end - start);
    [enc dispatchThreads:MTLSizeMake(total, 1, 1)
        threadsPerThreadgroup:MTLSizeMake(sched_group_for(total), 1, 1)];
}

static void sched_encode_scale_locked(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a,
                                      id<MTLBuffer> out, float alpha, uint64_t start, uint64_t end) {
    if (end <= start) return;
    [enc setComputePipelineState:g_sched_pipes[SCHED_PIPE_SCALE]];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:out offset:0 atIndex:1];
    [enc setBytes:&alpha length:sizeof(alpha) atIndex:2];
    sched_set_ulong(enc, start, 3);
    sched_set_ulong(enc, end, 4);
    NSUInteger total = (NSUInteger)(end - start);
    [enc dispatchThreads:MTLSizeMake(total, 1, 1)
        threadsPerThreadgroup:MTLSizeMake(sched_group_for(total), 1, 1)];
}

static void sched_encode_stencil_locked(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> in,
                                        id<MTLBuffer> out, uint64_t width, uint64_t height,
                                        uint64_t row_start, uint64_t row_end) {
    if (row_end <= row_start || width == 0) return;
    [enc setComputePipelineState:g_sched_pipes[SCHED_PIPE_STENCIL]];
    [enc setBuffer:in offset:0 atIndex:0];
    [enc setBuffer:out offset:0 atIndex:1];
    sched_set_ulong(enc, width, 2);
    sched_set_ulong(enc, height, 3);
    sched_set_ulong(enc, row_start, 4);
    sched_set_ulong(enc, row_end, 5);
    NSUInteger total = (NSUInteger)((row_end - row_start) * width);
    [enc dispatchThreads:MTLSizeMake(total, 1, 1)
        threadsPerThreadgroup:MTLSizeMake(sched_group_for(total), 1, 1)];
}

static void sched_encode_matmul_locked(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a,
                                       id<MTLBuffer> b, id<MTLBuffer> out, uint64_t n,
                                       uint64_t row_start, uint64_t row_end) {
    if (n == 0 || row_end <= row_start) return;
    [enc setComputePipelineState:g_sched_pipes[SCHED_PIPE_MATMUL]];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:b offset:0 atIndex:1];
    [enc setBuffer:out offset:0 atIndex:2];
    sched_set_ulong(enc, n, 3);
    sched_set_ulong(enc, row_start, 4);
    sched_set_ulong(enc, row_end, 5);
    uint64_t col_blocks = (n + 3u) / 4u;
    uint64_t row_blocks = (row_end - row_start + 3u) / 4u;
    uint64_t total64 = row_blocks * col_blocks;
    if (total64 > 0x7FFFFFFFULL) flux_sched_fail(@"matmul grid is too large");
    NSUInteger total = (NSUInteger)total64;
    [enc dispatchThreads:MTLSizeMake(total, 1, 1)
        threadsPerThreadgroup:MTLSizeMake(sched_group_for(total), 1, 1)];
}

static void sched_encode_reduce_locked(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a,
                                       uint64_t start, uint64_t end) {
    if (end <= start) return;
    uint64_t p = 16384;
    [enc setComputePipelineState:g_sched_pipes[SCHED_PIPE_REDUCE_PARTIAL]];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:g_sched_partials_buf offset:0 atIndex:1];
    sched_set_ulong(enc, start, 2);
    sched_set_ulong(enc, end, 3);
    sched_set_ulong(enc, p, 4);
    [enc dispatchThreads:MTLSizeMake((NSUInteger)p, 1, 1)
        threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
    [enc memoryBarrierWithScope:MTLBarrierScopeBuffers];
    [enc setComputePipelineState:g_sched_pipes[SCHED_PIPE_REDUCE_FINAL]];
    [enc setBuffer:g_sched_partials_buf offset:0 atIndex:0];
    [enc setBuffer:g_sched_reduce_out_buf offset:0 atIndex:1];
    sched_set_ulong(enc, p, 2);
    [enc dispatchThreads:MTLSizeMake(256, 1, 1)
        threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
    [enc memoryBarrierWithScope:MTLBarrierScopeBuffers];
}

// ---------------------------------------------------------------------------
// CPU kernels used by the scheduler (operate directly on unified Metal memory)
// ---------------------------------------------------------------------------

extern void __flux_rt_parallel_for(uint64_t count, uint64_t min_chunk,
                                   void (*fn)(void *ctx, uint64_t lo, uint64_t hi), void *ctx);

static void sched_parallel(uint64_t count, uint64_t min_chunk,
                           void (*fn)(void *ctx, uint64_t lo, uint64_t hi), void *ctx) {
    if (count == 0) return;
    __flux_rt_parallel_for(count, min_chunk, fn, ctx);
}

typedef struct {
    const float *a;
    const float *b;
    float *out;
} CpuAddCtx;

static void cpu_add_range(void *vctx, uint64_t lo, uint64_t hi) {
    CpuAddCtx *c = (CpuAddCtx *)vctx;
    const float *a = c->a;
    const float *b = c->b;
    float *out = c->out;
    for (uint64_t i = lo; i < hi; i++) out[i] = a[i] + b[i];
}

typedef struct {
    const float *a;
    float *out;
    float alpha;
} CpuScaleCtx;

static void cpu_scale_range(void *vctx, uint64_t lo, uint64_t hi) {
    CpuScaleCtx *c = (CpuScaleCtx *)vctx;
    const float *a = c->a;
    float *out = c->out;
    float alpha = c->alpha;
    for (uint64_t i = lo; i < hi; i++) out[i] = a[i] * alpha;
}

typedef struct {
    const int32_t *in;
    int32_t *out;
    uint64_t width;
    uint64_t height;
    uint64_t row_start;
} CpuStencilCtx;

static void cpu_stencil_range(void *vctx, uint64_t lo, uint64_t hi) {
    CpuStencilCtx *c = (CpuStencilCtx *)vctx;
    uint64_t w = c->width;
    uint64_t h = c->height;
    const int32_t *in = c->in;
    int32_t *out = c->out;
    for (uint64_t off = lo; off < hi; off++) {
        uint64_t r = c->row_start + off / w;
        uint64_t col = off % w;
        uint64_t idx = r * w + col;
        uint32_t s = ((uint32_t)in[idx]) * 4u;
        if (r > 0) s += (uint32_t)in[idx - w];
        if (r + 1 < h) s += (uint32_t)in[idx + w];
        if (col > 0) s += (uint32_t)in[idx - 1];
        if (col + 1 < w) s += (uint32_t)in[idx + 1];
        out[idx] = (int32_t)s;
    }
}

typedef struct {
    const float *a;
    const float *b;
    float *out;
    uint64_t n;
    uint64_t row_start;
} CpuMatmulCtx;

static void cpu_matmul_blocks_range(void *vctx, uint64_t lo, uint64_t hi) {
    CpuMatmulCtx *c = (CpuMatmulCtx *)vctx;
    uint64_t n = c->n;
    const float *A = c->a;
    const float *B = c->b;
    float *C = c->out;
    uint64_t col_blocks = (n + 3u) / 4u;
    for (uint64_t rb = lo; rb < hi; rb++) {
        uint64_t r0 = c->row_start + rb * 4u;
        for (uint64_t cb = 0; cb < col_blocks; cb++) {
            uint64_t c0 = cb * 4u;
            float s00=0,s01=0,s02=0,s03=0,s10=0,s11=0,s12=0,s13=0;
            float s20=0,s21=0,s22=0,s23=0,s30=0,s31=0,s32=0,s33=0;
            bool r1 = r0 + 1u < n;
            bool r2 = r0 + 2u < n;
            bool r3 = r0 + 3u < n;
            bool c1 = c0 + 1u < n;
            bool c2 = c0 + 2u < n;
            bool c3 = c0 + 3u < n;
            for (uint64_t k = 0; k < n; k++) {
                float av0 = A[r0*n + k];
                float av1 = r1 ? A[(r0+1u)*n + k] : 0.0f;
                float av2 = r2 ? A[(r0+2u)*n + k] : 0.0f;
                float av3 = r3 ? A[(r0+3u)*n + k] : 0.0f;
                float bv0 = B[k*n + c0];
                float bv1 = c1 ? B[k*n + c0 + 1u] : 0.0f;
                float bv2 = c2 ? B[k*n + c0 + 2u] : 0.0f;
                float bv3 = c3 ? B[k*n + c0 + 3u] : 0.0f;
                s00 += av0*bv0; s01 += av0*bv1; s02 += av0*bv2; s03 += av0*bv3;
                s10 += av1*bv0; s11 += av1*bv1; s12 += av1*bv2; s13 += av1*bv3;
                s20 += av2*bv0; s21 += av2*bv1; s22 += av2*bv2; s23 += av2*bv3;
                s30 += av3*bv0; s31 += av3*bv1; s32 += av3*bv2; s33 += av3*bv3;
            }
            if (r0 < n) {
                if (c0 < n) C[r0*n+c0] = s00;
                if (c1) C[r0*n+c0+1u] = s01;
                if (c2) C[r0*n+c0+2u] = s02;
                if (c3) C[r0*n+c0+3u] = s03;
            }
            if (r0 + 1u < n) {
                if (c0 < n) C[(r0+1u)*n+c0] = s10;
                if (c1) C[(r0+1u)*n+c0+1u] = s11;
                if (c2) C[(r0+1u)*n+c0+2u] = s12;
                if (c3) C[(r0+1u)*n+c0+3u] = s13;
            }
            if (r0 + 2u < n) {
                if (c0 < n) C[(r0+2u)*n+c0] = s20;
                if (c1) C[(r0+2u)*n+c0+1u] = s21;
                if (c2) C[(r0+2u)*n+c0+2u] = s22;
                if (c3) C[(r0+2u)*n+c0+3u] = s23;
            }
            if (r0 + 3u < n) {
                if (c0 < n) C[(r0+3u)*n+c0] = s30;
                if (c1) C[(r0+3u)*n+c0+1u] = s31;
                if (c2) C[(r0+3u)*n+c0+2u] = s32;
                if (c3) C[(r0+3u)*n+c0+3u] = s33;
            }
        }
    }
}

typedef struct {
    const int32_t *a;
    _Atomic uint32_t *acc;
} CpuReduceCtx;

static void cpu_reduce_range(void *vctx, uint64_t lo, uint64_t hi) {
    CpuReduceCtx *c = (CpuReduceCtx *)vctx;
    const int32_t *a = c->a;
    uint32_t sum = 0;
    for (uint64_t i = lo; i < hi; i++) sum += (uint32_t)a[i];
    atomic_fetch_add_explicit(c->acc, sum, memory_order_relaxed);
}

static void sched_wait_tasks_for_handle_locked(long handle);
static void sched_wait_all_tasks_locked(void);
static void sched_collect_tasks_locked(void);

@implementation FluxSchedTask
- (instancetype)init {
    self = [super init];
    if (self) {
        at = (SchedTaskAtomics *)calloc(1, sizeof(SchedTaskAtomics));
        if (!at) return nil;
    }
    return self;
}
- (void)dealloc {
    free(at);
}
- (void)runTask {
    @autoreleasepool {
        int failed = 0;
        double cpu_ns = 0.0, gpu_ns = 0.0;
        id<MTLCommandBuffer> cb = nil;
        if (self.target == SCHED_TARGET_GPU || self.target == SCHED_TARGET_HYBRID) {
            cb = [g_queue commandBuffer];
            if (!cb) {
                failed = 1;
            } else {
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                if (!enc) {
                    failed = 1;
                } else {
                    switch (self.op) {
                        case SCHED_OP_ADD:
                            sched_encode_add_locked(enc, self.a, self.b, self.out,
                                self.target == SCHED_TARGET_HYBRID ? self.cpu_units : 0, self.n);
                            break;
                        case SCHED_OP_SCALE:
                            sched_encode_scale_locked(enc, self.a, self.out, self.alpha,
                                self.target == SCHED_TARGET_HYBRID ? self.cpu_units : 0, self.n);
                            break;
                        case SCHED_OP_STENCIL: {
                            uint64_t start = self.target == SCHED_TARGET_HYBRID ? self.cpu_units : 0;
                            sched_encode_stencil_locked(enc, self.inbuf, self.out, self.width, self.height, start, self.height);
                            break;
                        }
                        case SCHED_OP_MATMUL: {
                            uint64_t rows = 0;
                            if (self.target == SCHED_TARGET_HYBRID) {
                                rows = self.cpu_units * 4u;
                                if (rows > self.mdim) rows = self.mdim;
                            }
                            sched_encode_matmul_locked(enc, self.a, self.b, self.out, self.mdim, rows, self.mdim);
                            break;
                        }
                        default: failed = 1; break;
                    }
                    [enc endEncoding];
                    if (!failed) [cb commit];
                }
            }
        }
        if (!failed && (self.target == SCHED_TARGET_CPU || self.target == SCHED_TARGET_HYBRID)) {
            double t0 = sched_now_ns();
            switch (self.op) {
                case SCHED_OP_ADD: {
                    uint64_t cnt = self.target == SCHED_TARGET_HYBRID ? self.cpu_units : self.n;
                    CpuAddCtx ctx = { (const float *)self.a.contents, (const float *)self.b.contents, (float *)self.out.contents };
                    sched_parallel(cnt, 32768, cpu_add_range, &ctx);
                    break;
                }
                case SCHED_OP_SCALE: {
                    uint64_t cnt = self.target == SCHED_TARGET_HYBRID ? self.cpu_units : self.n;
                    CpuScaleCtx ctx = { (const float *)self.a.contents, (float *)self.out.contents, self.alpha };
                    sched_parallel(cnt, 32768, cpu_scale_range, &ctx);
                    break;
                }
                case SCHED_OP_STENCIL: {
                    uint64_t rows = self.target == SCHED_TARGET_HYBRID ? self.cpu_units : self.height;
                    CpuStencilCtx ctx = { (const int32_t *)self.inbuf.contents, (int32_t *)self.out.contents,
                                           self.width, self.height, 0 };
                    sched_parallel(rows * self.width, 32768, cpu_stencil_range, &ctx);
                    break;
                }
                case SCHED_OP_MATMUL: {
                    uint64_t blocks = self.target == SCHED_TARGET_HYBRID ? self.cpu_units : (self.mdim + 3u) / 4u;
                    CpuMatmulCtx ctx = { (const float *)self.a.contents, (const float *)self.b.contents,
                                         (float *)self.out.contents, self.mdim, 0 };
                    sched_parallel(blocks, 1, cpu_matmul_blocks_range, &ctx);
                    break;
                }
                default: break;
            }
            cpu_ns = sched_now_ns() - t0;
        }
        if (cb) {
            [cb waitUntilCompleted];
            if (cb.status != MTLCommandBufferStatusCompleted) failed = 1;
            else gpu_ns = (double)cb_gpu_ns(cb);
        }
        atomic_store_explicit(&at->cpu_ns, (int64_t)cpu_ns, memory_order_relaxed);
        atomic_store_explicit(&at->gpu_ns, (int64_t)gpu_ns, memory_order_relaxed);
        atomic_store_explicit(&at->failed, failed, memory_order_relaxed);
        atomic_store_explicit(&at->finished, 1, memory_order_release);
    }
}
@end

// ---------------------------------------------------------------------------
// GPU completion / buffer dependency helpers
// ---------------------------------------------------------------------------

// Returns 1 if finished successfully, 0 if still pending, -1 on GPU error.
static int gpu_future_refresh_locked(FluxGpuFuture *f) {
    if (!f || !f.cb) return 1;
    if (f.finished) return f.failed ? -1 : 1;
    MTLCommandBufferStatus st = f.cb.status;
    if (st == MTLCommandBufferStatusCompleted) {
        f.gpuNs = cb_gpu_ns(f.cb);
        f.finished = 1;
        f.failed = 0;
        if (f.gpuNs > 0 && __flux_prof_gpu_kernel) __flux_prof_gpu_kernel(f.gpuNs);
        // Drop retained command-buffer and handle references once finished;
        // wait/done/gpu_ns only need the scalar result now.
        f.cb = nil;
        f.handles = nil;
        return 1;
    }
    if (st == MTLCommandBufferStatusError) {
        f.gpuNs = 0;
        f.finished = 1;
        f.failed = 1;
        return -1;
    }
    return 0;
}

static int gpu_future_wait_locked(FluxGpuFuture *f, int fatal) {
    if (!f || !f.cb) return 1;
    if (!f.finished && f.cb.status != MTLCommandBufferStatusCompleted &&
        f.cb.status != MTLCommandBufferStatusError) {
        [f.cb waitUntilCompleted];
    }
    int r = gpu_future_refresh_locked(f);
    if (r == 1) {
        g_last_gpu_ns = f.gpuNs;
        return 1;
    }
    if (r == -1) {
        if (fatal) {
            NSError *err = f.cb.error;
            flux_gpu_fail(err ? err.localizedDescription : @"Metal command buffer failed");
        }
        return 0;
    }
    return 0;
}

static void gpu_future_table_init_locked(void) {
    if (!g_future_slots) g_future_slots = [NSMutableArray array];
    if (!g_future_gens) g_future_gens = [NSMutableArray array];
}

static uint64_t gpu_future_token(int slot, uint32_t gen) {
    return ((uint64_t)gen << 16) | (uint64_t)(slot + 1);
}

static FluxGpuFuture *gpu_future_decode_locked(int64_t token, int *out_slot) {
    if (token <= 0 || !g_future_slots) return nil;
    uint64_t u = (uint64_t)token;
    uint64_t slot_plus = u & 0xFFFFULL;
    uint32_t gen = (uint32_t)(u >> 16);
    if (slot_plus == 0 || gen == 0) return nil;
    NSUInteger idx = (NSUInteger)(slot_plus - 1);
    if (idx >= g_future_slots.count || idx >= g_future_gens.count) return nil;
    if (g_future_gens[idx].unsignedIntValue != gen) return nil;
    id obj = g_future_slots[idx];
    if (!obj || obj == [NSNull null]) return nil;
    if (out_slot) *out_slot = (int)idx;
    return (FluxGpuFuture *)obj;
}

static uint64_t gpu_future_install_locked(FluxGpuFuture *f) {
    gpu_future_table_init_locked();
    NSUInteger slot = NSNotFound;
    for (NSUInteger i = 0; i < g_future_slots.count; i++) {
        id obj = g_future_slots[i];
        if (obj == [NSNull null]) { slot = i; break; }
        FluxGpuFuture *cur = (FluxGpuFuture *)obj;
        if (cur.reusable) { slot = i; break; }
    }
    if (slot == NSNotFound) {
        // Prefer a completed future so its token is recycled only after the
        // GPU work is already finished; if all are in flight, wait for the
        // oldest one rather than failing.
        for (NSUInteger i = 0; i < g_future_slots.count; i++) {
            FluxGpuFuture *cur = (FluxGpuFuture *)g_future_slots[i];
            if (gpu_future_refresh_locked(cur) != 0) { slot = i; break; }
        }
    }
    if (slot == NSNotFound) {
        if (g_future_slots.count < FLUX_GPU_MAX_FUTURES) {
            slot = g_future_slots.count;
            [g_future_slots addObject:[NSNull null]];
            [g_future_gens addObject:@0];
        } else {
            slot = 0;
            FluxGpuFuture *old = (FluxGpuFuture *)g_future_slots[0];
            gpu_future_wait_locked(old, 1);
        }
    }
    uint32_t gen = g_future_gens[slot].unsignedIntValue + 1u;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    g_future_gens[slot] = [NSNumber numberWithUnsignedInt:gen];
    g_future_slots[slot] = f;
    return gpu_future_token((int)slot, gen);
}

// Commits the pending batch without waiting, returning the future (not yet in
// the future table). The caller must either wait it or install it.
static FluxGpuFuture *gpu_commit_pending_future_locked(void) {
    if (!g_command) return nil;
    id<MTLCommandBuffer> cb = g_command;
    g_command = nil;
    if (g_encoder) {
        [g_encoder endEncoding];
        g_encoder = nil;
    }
    NSArray<NSNumber *> *handles = g_pending_handles ? [g_pending_handles allObjects] : @[];
    [g_pending_handles removeAllObjects];
    g_pending_launches = 0;
    [cb commit];
    FluxGpuFuture *f = [[FluxGpuFuture alloc] init];
    f.cb = cb;
    f.handles = handles;
    f.gpuNs = 0;
    f.finished = 0;
    f.failed = 0;
    f.reusable = 0;
    f.schedKind = -1;
    f.schedWork = 0.0;
    return f;
}

static void gpu_sync_locked(void) {
    sched_wait_all_tasks_locked();
    FluxGpuFuture *pending = gpu_commit_pending_future_locked();
    if (pending) {
        gpu_future_wait_locked(pending, 1);
        g_sched_last_gpu_ns = (int64_t)g_last_gpu_ns;
    }
    if (!g_future_slots) return;
    for (NSUInteger i = 0; i < g_future_slots.count; i++) {
        id obj = g_future_slots[i];
        if (!obj || obj == [NSNull null]) continue;
        FluxGpuFuture *f = (FluxGpuFuture *)obj;
        if (!f.finished) gpu_future_wait_locked(f, 1);
    }
    g_sched_last_gpu_ns = (int64_t)g_last_gpu_ns;
}

// Waits for all committed futures that reference this handle. Does not wait on
// futures for independent buffers.
static void gpu_wait_futures_for_handle_locked(long handle) {
    if (!g_future_slots) return;
    uint64_t prof_t0 = __flux_prof_gpu_dep_wait ? sched_wall_ns() : 0;
    NSNumber *key = [NSNumber numberWithLong:handle];
    for (NSUInteger i = 0; i < g_future_slots.count; i++) {
        id obj = g_future_slots[i];
        if (!obj || obj == [NSNull null]) continue;
        FluxGpuFuture *f = (FluxGpuFuture *)obj;
        if (f.finished) continue;
        if ([f.handles containsObject:key]) {
            gpu_future_wait_locked(f, 1);
        }
    }
    if (prof_t0) __flux_prof_gpu_dep_wait(sched_wall_ns() - prof_t0, 1);
}

// Ensures all GPU work that may touch this handle has completed before host /
// CPU-thread access to the shared buffer. Only the pending batch is flushed
// when it references this handle.
static void gpu_prepare_handle_for_host_locked(long handle) {
    sched_wait_tasks_for_handle_locked(handle);
    NSNumber *key = [NSNumber numberWithLong:handle];
    if (g_command && g_pending_handles && [g_pending_handles containsObject:key]) {
        uint64_t prof_t0 = __flux_prof_gpu_dep_wait ? sched_wall_ns() : 0;
        FluxGpuFuture *pending = gpu_commit_pending_future_locked();
        if (pending) gpu_future_wait_locked(pending, 1);
        if (prof_t0) __flux_prof_gpu_dep_wait(sched_wall_ns() - prof_t0, 1);
    }
    gpu_wait_futures_for_handle_locked(handle);
}

static int gpu_decode_handle(long handle, NSUInteger *out_idx) {
    if (handle <= 0 || !g_buffers || !g_buffer_gens) return 0;
    uint64_t u = (uint64_t)handle;
    uint64_t slot_plus_one = u & 0xFFFFFFFFULL;
    uint32_t gen = (uint32_t)(u >> 32);
    if (slot_plus_one == 0 || gen == 0) return 0;
    NSUInteger idx = (NSUInteger)(slot_plus_one - 1);
    if (idx >= g_buffers.count || idx >= g_buffer_gens.count) return 0;
    if (g_buffer_gens[idx].unsignedIntValue != gen) return 0;
    id obj = g_buffers[idx];
    if (!obj || obj == [NSNull null]) return 0;
    if (out_idx) *out_idx = idx;
    return 1;
}

static id<MTLBuffer> gpu_buffer(long handle) {
    NSUInteger idx;
    if (!gpu_decode_handle(handle, &idx)) return nil;
    return (id<MTLBuffer>)g_buffers[idx];
}

static uint64_t gpu_buffer_count(long handle) {
    NSUInteger idx;
    if (!gpu_decode_handle(handle, &idx) || !g_buffer_counts) return 0;
    return g_buffer_counts[idx].unsignedLongLongValue;
}

// Exact-size buffer cache. g_cache_bytes is updated only by these two helpers
// and always equals the sum of the cached buffers' byte lengths.
static id<MTLBuffer> gpu_cache_take(uint64_t bytes) {
    NSNumber *key = [NSNumber numberWithUnsignedLongLong:bytes];
    NSMutableArray<id<MTLBuffer>> *bucket = g_buffer_cache[key];
    if (bucket.count == 0) return nil;
    id<MTLBuffer> buf = bucket.lastObject;
    [bucket removeLastObject];
    uint64_t len = (uint64_t)buf.length;
    if (g_cache_bytes >= len) g_cache_bytes -= len;
    else g_cache_bytes = 0;
    if (bucket.count == 0) [g_buffer_cache removeObjectForKey:key];
    return buf;
}

static void gpu_cache_put(id<MTLBuffer> buf) {
    uint64_t len = (uint64_t)buf.length;
    if (len == 0 || len > FLUX_GPU_CACHE_MAX_BYTES ||
        g_cache_bytes + len > FLUX_GPU_CACHE_MAX_BYTES) return;
    NSNumber *key = [NSNumber numberWithUnsignedLongLong:len];
    NSMutableArray<id<MTLBuffer>> *bucket = g_buffer_cache[key];
    if (!bucket) {
        // Bound cached size buckets too, so a stream of one-off sizes cannot
        // grow the cache dictionary without limit.
        if (g_buffer_cache.count >= FLUX_GPU_CACHE_MAX_KEYS) return;
        bucket = [NSMutableArray array];
        g_buffer_cache[key] = bucket;
    }
    if (bucket.count >= FLUX_GPU_CACHE_MAX_PER_SIZE) return;
    [bucket addObject:buf];
    g_cache_bytes += len;
}

static void gpu_discard_cached_buffers_locked(void) {
    [g_buffer_cache removeAllObjects];
    g_cache_bytes = 0;
}

long __flux_gpu_alloc(uint64_t count, uint64_t elem_size) {
    @autoreleasepool {
        @synchronized ([NSObject class]) {
            if (!g_ready && g_pipelines != nil) {
                // Initialization failed (failures exit, so this is defensive).
                flux_gpu_fail(@"GPU runtime is not initialized");
                return 0;
            }
            if (!g_device) {
                if (!gpu_ensure_base()) return 0;
            }
            if (!g_buffers) {
                if (!gpu_ensure_base()) return 0;
            }
            if (elem_size == 0) elem_size = 1;
            if (count > UINT64_MAX / elem_size) {
                flux_gpu_fail(@"GPU allocation size overflow");
                return 0;
            }
            uint64_t bytes = count * elem_size;
            // Metal buffer length must be non-zero; count 0 still stores a real
            // buffer with logical length 0 so every index is rejected.
            if (bytes == 0) bytes = 1;
            id<MTLBuffer> buf = gpu_cache_take(bytes);
            if (!buf) {
                buf = [g_device newBufferWithLength:(NSUInteger)bytes options:MTLResourceStorageModeShared];
            }
            if (!buf) {
                flux_gpu_fail(@"failed to allocate Metal buffer");
                return 0;
            }
            NSUInteger idx;
            if (g_free_slots.count > 0) {
                idx = g_free_slots.lastObject.unsignedIntegerValue;
                [g_free_slots removeLastObject];
            } else {
                if ((uint64_t)g_buffers.count >= FLUX_GPU_MAX_SLOTS) {
                    flux_gpu_fail(@"too many live Metal buffers");
                    return 0;
                }
                idx = g_buffers.count;
                [g_buffers addObject:[NSNull null]];
                [g_buffer_counts addObject:@0];
                [g_buffer_gens addObject:@0];
            }
            uint32_t gen = g_buffer_gens[idx].unsignedIntValue + 1;
            if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
            g_buffer_gens[idx] = [NSNumber numberWithUnsignedInt:gen];
            g_buffers[idx] = buf;
            g_buffer_counts[idx] = [NSNumber numberWithUnsignedLongLong:count];
            g_live_bytes += (uint64_t)buf.length;
            return (long)(((uint64_t)gen << 32) | (uint64_t)(idx + 1));
        }
    }
}

void __flux_gpu_free(long handle) {
    @autoreleasepool {
        @synchronized ([NSObject class]) {
            if (handle <= 0 || !g_buffers || !gpu_decode_handle(handle, NULL)) {
                flux_gpu_fail(@"invalid GPU buffer handle in free");
                return;
            }
            // Wait only for GPU commands that reference this buffer before
            // invalidating its generation and returning storage to the cache.
            gpu_prepare_handle_for_host_locked(handle);
            NSUInteger idx;
            if (!gpu_decode_handle(handle, &idx)) {
                flux_gpu_fail(@"invalid GPU buffer handle in free");
                return;
            }
            id<MTLBuffer> buf = (id<MTLBuffer>)g_buffers[idx];
            uint64_t len = (uint64_t)buf.length;
            g_buffers[idx] = [NSNull null];
            g_buffer_counts[idx] = @0;
            [g_free_slots addObject:[NSNumber numberWithUnsignedInteger:idx]];
            if (g_live_bytes >= len) g_live_bytes -= len; else g_live_bytes = 0;
            gpu_cache_put(buf);
        }
    }
}

// Prepare shared buffer for direct host/CPU access and return a pointer.
static void *gpu_contents(long handle) {
    gpu_prepare_handle_for_host_locked(handle);
    id<MTLBuffer> buf = gpu_buffer(handle);
    if (!buf || (id)buf == [NSNull null]) {
        flux_gpu_fail(@"invalid GPU buffer handle");
        return NULL;
    }
    return buf.contents;
}

// Host access functions wait for work touching that buffer, then access the
// shared MTLBuffer directly. On Apple Silicon this is unified memory: no copy.
// All indices are checked against the element count stored at allocation.
void __flux_gpu_fill_f32(long handle, uint64_t count, float value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
        float *p = (float *)gpu_contents(handle);
        if (!p) return;
        for (uint64_t i = 0; i < count; i++) p[i] = value;
    }}
}
void __flux_gpu_fill_f64(long handle, uint64_t count, double value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
        double *p = (double *)gpu_contents(handle);
        if (!p) return;
        for (uint64_t i = 0; i < count; i++) p[i] = value;
    }}
}
void __flux_gpu_fill_i32(long handle, uint64_t count, int32_t value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
        int32_t *p = (int32_t *)gpu_contents(handle);
        if (!p) return;
        for (uint64_t i = 0; i < count; i++) p[i] = value;
    }}
}
void __flux_gpu_fill_u32(long handle, uint64_t count, uint32_t value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
        uint32_t *p = (uint32_t *)gpu_contents(handle);
        if (!p) return;
        for (uint64_t i = 0; i < count; i++) p[i] = value;
    }}
}
float __flux_gpu_read_f32(long handle, uint64_t index) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        float *p = (float *)gpu_contents(handle);
        return p ? p[index] : 0.0f;
    }}
}
double __flux_gpu_read_f64(long handle, uint64_t index) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        double *p = (double *)gpu_contents(handle);
        return p ? p[index] : 0.0;
    }}
}
int32_t __flux_gpu_read_i32(long handle, uint64_t index) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        int32_t *p = (int32_t *)gpu_contents(handle);
        return p ? p[index] : 0;
    }}
}
uint32_t __flux_gpu_read_u32(long handle, uint64_t index) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        uint32_t *p = (uint32_t *)gpu_contents(handle);
        return p ? p[index] : 0;
    }}
}
void __flux_gpu_write_f32(long handle, uint64_t index, float value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        float *p = (float *)gpu_contents(handle);
        if (p) p[index] = value;
    }}
}
void __flux_gpu_write_f64(long handle, uint64_t index, double value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        double *p = (double *)gpu_contents(handle);
        if (p) p[index] = value;
    }}
}
void __flux_gpu_write_i32(long handle, uint64_t index, int32_t value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        int32_t *p = (int32_t *)gpu_contents(handle);
        if (p) p[index] = value;
    }}
}
void __flux_gpu_write_u32(long handle, uint64_t index, uint32_t value) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
        uint32_t *p = (uint32_t *)gpu_contents(handle);
        if (p) p[index] = value;
    }}
}

void __flux_gpu_upload(long handle, const void *src, uint64_t count, uint64_t elem_size) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        void *p = gpu_contents(handle);
        uint64_t have = gpu_buffer_count(handle);
        if (elem_size != 4) flux_gpu_fail(@"GPU upload supports f32/i32 buffers only");
        if (count != have) flux_gpu_fail(@"GPU upload length mismatch");
        if (count == 0) return;
        if (!src) flux_gpu_fail(@"GPU upload source is null");
        if (p) memcpy(p, src, (size_t)(count * elem_size));
    }}
}
void __flux_gpu_download(long handle, void *dst, uint64_t count, uint64_t elem_size) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        void *p = gpu_contents(handle);
        uint64_t have = gpu_buffer_count(handle);
        if (elem_size != 4) flux_gpu_fail(@"GPU download supports f32/i32 buffers only");
        if (count != have) flux_gpu_fail(@"GPU download length mismatch");
        if (count == 0) return;
        if (!dst) flux_gpu_fail(@"GPU download destination is null");
        if (p) memcpy(dst, p, (size_t)(count * elem_size));
    }}
}

#define FLUX_GPU_MAX_ARGS 64

void __flux_gpu_launch(int kernel_id, const long *handles, int nbufs,
                       const uint64_t *slots, int nslots, long grid, long group) {
    @autoreleasepool {
      @synchronized ([NSObject class]) {
        if (!g_ready) {
            flux_gpu_fail(@"GPU runtime is not initialized");
            return;
        }
        if (kernel_id < 0 || (NSUInteger)kernel_id >= g_pipelines.count) {
            flux_gpu_fail(@"invalid GPU kernel id");
            return;
        }
        if (nbufs < 0 || nbufs > FLUX_GPU_MAX_ARGS || nslots < nbufs) {
            flux_gpu_fail(@"invalid GPU launch arguments");
            return;
        }
        if (grid < 0 || grid > 0x7FFFFFFFL || group < 0) {
            flux_gpu_fail(@"invalid GPU launch grid or threadgroup size");
            return;
        }
        if (group > 0x7FFFFFFFL) {
            flux_gpu_fail(@"invalid GPU launch threadgroup size");
            return;
        }
        id<MTLComputePipelineState> pso = g_pipelines[(NSUInteger)kernel_id];
        NSUInteger indices[FLUX_GPU_MAX_ARGS];
        uint64_t max_len = 0;
        uint64_t *slotw = (uint64_t *)slots;
        int hidden_base = nslots - nbufs;
        for (int i = 0; i < nbufs; i++) {
            NSUInteger idx;
            if (!gpu_decode_handle(handles[i], &idx)) {
                flux_gpu_fail(@"invalid GPU buffer handle in launch");
                return;
            }
            id<MTLBuffer> b = (id<MTLBuffer>)g_buffers[idx];
            if (!b || (id)b == [NSNull null]) {
                flux_gpu_fail(@"invalid GPU buffer handle in launch");
                return;
            }
            indices[i] = idx;
            // Respect pending asynchronous scheduler work on this buffer
            // before queueing a dependent user kernel.
            sched_wait_tasks_for_handle_locked(handles[i]);
            if (b.length > max_len) max_len = b.length;
            // Hidden slice lengths are logical element counts. The runtime
            // fills them from the buffer table so host code avoids repeated
            // __flux_gpu_bytes calls and division per slice per launch.
            slotw[hidden_base + i] = g_buffer_counts[idx].unsignedLongLongValue;
        }
        NSUInteger max_threads = pso.maxTotalThreadsPerThreadgroup;
        NSUInteger exec_width = pso.threadExecutionWidth;
        if (exec_width == 0) exec_width = 32;
        if (max_threads == 0) max_threads = 256;
        long want = grid > 0 ? grid : (long)((max_len + 3) / 4);
        long g;
        if (group > 0) {
            if ((NSUInteger)group > max_threads) {
                flux_gpu_fail(@"GPU threadgroup size exceeds device limit");
                return;
            }
            g = group;
        } else {
            // Automatic threadgroup sizing: start from 256 (the measured
            // optimum on Apple silicon for bandwidth kernels), align down to
            // the pipeline execution width, and shrink small grids to a
            // multiple of the execution width to avoid empty lanes.
            NSUInteger auto_g = 256;
            if (auto_g > max_threads) auto_g = max_threads;
            NSUInteger aligned = (auto_g / exec_width) * exec_width;
            if (aligned == 0) aligned = exec_width;
            if (aligned > max_threads) aligned = max_threads;
            auto_g = aligned;
            if (want > 0 && (NSUInteger)want < auto_g) {
                NSUInteger w = (NSUInteger)want;
                NSUInteger rounded = ((w + exec_width - 1) / exec_width) * exec_width;
                if (rounded < exec_width) rounded = exec_width;
                if (rounded < auto_g) auto_g = rounded;
            }
            if (auto_g < 1) auto_g = 1;
            g = (long)auto_g;
        }
        long total;
        if (grid > 0) {
            total = grid;
        } else {
            // Auto grid: enough threads for the largest buffer when it holds
            // 4-byte elements. Explicit launch_threads sets the grid itself.
            long w = want < 1 ? 1 : want;
            if (w > 0x7FFFFFFFL - g) {
                flux_gpu_fail(@"GPU launch grid is too large");
                return;
            }
            total = ((w + g - 1) / g) * g;
            if (total < g) total = g;
        }
        // Reuse one compute encoder for every launch in the pending command
        // buffer. Ending it only at submit/sync keeps command batching cheap
        // and preserves submission order across kernels.
        if (!g_command) {
            g_command = [g_queue commandBuffer];
            g_encoder = nil;
            if (!g_command) {
                flux_gpu_fail(@"failed to create Metal command buffer");
                return;
            }
        }
        if (!g_encoder) {
            g_encoder = [g_command computeCommandEncoder];
            if (!g_encoder) {
                flux_gpu_fail(@"failed to create Metal compute encoder");
                return;
            }
        }
        id<MTLComputeCommandEncoder> enc = g_encoder;
        [enc setComputePipelineState:pso];
        for (int i = 0; i < nbufs; i++) {
            id<MTLBuffer> b = (id<MTLBuffer>)g_buffers[indices[i]];
            [enc setBuffer:b offset:0 atIndex:(NSUInteger)i];
            if (g_pending_handles) [g_pending_handles addObject:[NSNumber numberWithLong:handles[i]]];
        }
        for (int i = 0; i < nslots; i++) {
            uint64_t v = slots[i];
            [enc setBytes:&v length:sizeof(v) atIndex:(NSUInteger)(nbufs + i)];
        }
        [enc dispatchThreads:MTLSizeMake((NSUInteger)total, 1, 1)
        threadsPerThreadgroup:MTLSizeMake((NSUInteger)g, 1, 1)];
        g_pending_launches++;
      }
    }
}

void __flux_gpu_sync(void) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        gpu_sync_locked();
    }}
}

int64_t __flux_gpu_submit(void) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        FluxGpuFuture *f = gpu_commit_pending_future_locked();
        if (!f) return 0;
        return (int64_t)gpu_future_install_locked(f);
    }}
}

int32_t __flux_gpu_future_wait(int64_t token) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (token == 0) return 1;
        FluxGpuFuture *f = gpu_future_decode_locked(token, NULL);
        if (!f) return 0; // stale/invalid future: non-fatal error recovery
        // A valid future whose command buffer failed is a fatal GPU error;
        // only invalid/stale tokens are non-fatal and return false.
        int ok = gpu_future_wait_locked(f, 1);
        f.reusable = 1;
        return ok ? 1 : 0;
    }}
}

int32_t __flux_gpu_future_done(int64_t token) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (token == 0) return 1;
        FluxGpuFuture *f = gpu_future_decode_locked(token, NULL);
        if (!f) return 0;
        int r = gpu_future_refresh_locked(f);
        if (r == 1) {
            g_last_gpu_ns = f.gpuNs;
            return 1;
        }
        return 0;
    }}
}

int64_t __flux_gpu_future_gpu_ns(int64_t token) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        if (token == 0) return 0;
        FluxGpuFuture *f = gpu_future_decode_locked(token, NULL);
        if (!f) return 0;
        int r = gpu_future_refresh_locked(f);
        return r == 1 ? (int64_t)f.gpuNs : 0;
    }}
}

long __flux_gpu_available(void) {
    if (sched_gpu_disabled_env()) return 0;
    @autoreleasepool {
        gpu_probe_device();
        return g_probe_has_device ? 1 : 0;
    }
}

int64_t __flux_gpu_last_gpu_ns(void) {
    @synchronized ([NSObject class]) {
        return (int64_t)g_last_gpu_ns;
    }
}

uint64_t __flux_gpu_bytes(long handle) {
    @autoreleasepool {
        id<MTLBuffer> buf = gpu_buffer(handle);
        if (!buf || (id)buf == [NSNull null]) return 0;
        return (uint64_t)buf.length;
    }
}

// ---------------------------------------------------------------------------
// Scheduler: memory pressure and calibration
// ---------------------------------------------------------------------------

static uint64_t sched_system_available_bytes(void) {
    mach_port_t host = mach_host_self();
    uint64_t avail = 0;
    vm_size_t page_size = 0;
    if (host_page_size(host, &page_size) == KERN_SUCCESS && page_size > 0) {
        vm_statistics64_data_t vm;
        mach_msg_type_number_t count = HOST_VM_INFO64_COUNT;
        if (host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&vm, &count) == KERN_SUCCESS) {
            uint64_t pages = (uint64_t)vm.free_count + (uint64_t)vm.inactive_count + (uint64_t)vm.speculative_count;
            avail = pages * (uint64_t)page_size;
        }
    }
    mach_port_deallocate(mach_task_self(), host);
    if (avail > 0) return avail;
    uint64_t memsize = 0;
    size_t len = sizeof(memsize);
    if (sysctlbyname("hw.memsize", &memsize, &len, NULL, 0) == 0 && memsize > 0) {
        return memsize / 2;
    }
    return 0;
}

static uint64_t sched_gpu_footprint_locked(void) {
    return g_live_bytes + g_cache_bytes + g_sched_scratch_bytes;
}

static int sched_memory_pressure_locked(void) {
    if (g_sched_mem_budget > 0) {
        return sched_gpu_footprint_locked() > (uint64_t)g_sched_mem_budget;
    }
    const char *env = getenv("FLUX_GPU_MEMORY_BUDGET");
    if (env && env[0]) {
        long long v = atoll(env);
        if (v > 0) return sched_gpu_footprint_locked() > (uint64_t)v;
    }
    uint64_t avail = sched_system_available_bytes();
    if (avail > 0 && sched_gpu_footprint_locked() > avail) return 1;
    return 0;
}

static int sched_gpu_present_locked(void) {
    if (sched_gpu_disabled_env()) return 0;
    gpu_probe_device();
    return g_probe_has_device ? 1 : 0;
}

static int sched_gpu_usable_locked(void) {
    if (!sched_gpu_present_locked()) return 0;
    if (sched_memory_pressure_locked()) return 0;
    return 1;
}

static void sched_update_profile_cpu_locked(int op, double work, double ns) {
    if (op < 0 || op >= SCHED_OP_COUNT || work <= 0.0 || ns <= 0.0) return;
    double obs = work / (ns * 1e-9);
    double cur = g_profile.cpu_rate[op];
    double alpha = g_profile.cpu_samples[op] == 0 ? 0.10 : 0.15;
    g_profile.cpu_rate[op] = cur > 0.0 ? cur * (1.0 - alpha) + obs * alpha : obs;
    g_profile.cpu_samples[op]++;
}

static void sched_update_profile_gpu_locked(int op, double work, double ns) {
    if (op < 0 || op >= SCHED_OP_COUNT || work <= 0.0 || ns <= 0.0) return;
    double obs = work / (ns * 1e-9);
    double cur = g_profile.gpu_rate[op];
    double alpha = g_profile.gpu_samples[op] == 0 ? 0.10 : 0.15;
    g_profile.gpu_rate[op] = cur > 0.0 ? cur * (1.0 - alpha) + obs * alpha : obs;
    g_profile.gpu_samples[op]++;
}

static int sched_is_bandwidth_op(int op) {
    return op == SCHED_OP_ADD || op == SCHED_OP_SCALE || op == SCHED_OP_REDUCE || op == SCHED_OP_STENCIL;
}

static double sched_op_work(int op, uint64_t elems, uint64_t dim) {
    switch (op) {
        case SCHED_OP_ADD: return 3.0 * 4.0 * (double)elems;
        case SCHED_OP_SCALE: return 2.0 * 4.0 * (double)elems;
        case SCHED_OP_REDUCE: return 4.0 * (double)elems;
        case SCHED_OP_STENCIL: return 6.0 * 4.0 * (double)elems;
        case SCHED_OP_MATMUL: return 2.0 * (double)dim * (double)dim * (double)dim;
        default: return 0.0;
    }
}

static double sched_hybrid_add_wall_ns_locked(id<MTLBuffer> a, id<MTLBuffer> b, id<MTLBuffer> out,
                                               uint64_t cpu_n, uint64_t n) {
    double t0 = sched_now_ns();
    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    sched_encode_add_locked(enc, a, b, out, cpu_n, n);
    [enc endEncoding];
    [cb commit];
    CpuAddCtx ctx = { (const float *)a.contents, (const float *)b.contents, (float *)out.contents };
    sched_parallel(cpu_n, 32768, cpu_add_range, &ctx);
    [cb waitUntilCompleted];
    double t1 = sched_now_ns();
    if (cb.status != MTLCommandBufferStatusCompleted) {
        flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
    }
    return t1 - t0;
}

static double sched_hybrid_scale_wall_ns_locked(id<MTLBuffer> a, id<MTLBuffer> out, float alpha,
                                                uint64_t cpu_n, uint64_t n) {
    double t0 = sched_now_ns();
    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    sched_encode_scale_locked(enc, a, out, alpha, cpu_n, n);
    [enc endEncoding];
    [cb commit];
    CpuScaleCtx ctx = { (const float *)a.contents, (float *)out.contents, alpha };
    sched_parallel(cpu_n, 32768, cpu_scale_range, &ctx);
    [cb waitUntilCompleted];
    double t1 = sched_now_ns();
    if (cb.status != MTLCommandBufferStatusCompleted) {
        flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
    }
    return t1 - t0;
}

static double sched_hybrid_stencil_wall_ns_locked(id<MTLBuffer> in, id<MTLBuffer> out,
                                                  uint64_t w, uint64_t h, uint64_t cpu_rows) {
    double t0 = sched_now_ns();
    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    sched_encode_stencil_locked(enc, in, out, w, h, cpu_rows, h);
    [enc endEncoding];
    [cb commit];
    CpuStencilCtx ctx = { (const int32_t *)in.contents, (int32_t *)out.contents, w, h, 0 };
    sched_parallel(cpu_rows * w, 32768, cpu_stencil_range, &ctx);
    [cb waitUntilCompleted];
    double t1 = sched_now_ns();
    if (cb.status != MTLCommandBufferStatusCompleted) {
        flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
    }
    return t1 - t0;
}

static double sched_hybrid_reduce_wall_ns_locked(id<MTLBuffer> a, uint64_t cpu_n, uint64_t n) {
    double t0 = sched_now_ns();
    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    sched_encode_reduce_locked(enc, a, cpu_n, n);
    [enc endEncoding];
    [cb commit];
    _Atomic uint32_t acc = 0;
    CpuReduceCtx ctx = { (const int32_t *)a.contents, &acc };
    sched_parallel(cpu_n, 32768, cpu_reduce_range, &ctx);
    [cb waitUntilCompleted];
    double t1 = sched_now_ns();
    if (cb.status != MTLCommandBufferStatusCompleted) {
        flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
    }
    (void)atomic_load_explicit(&acc, memory_order_relaxed);
    return t1 - t0;
}

static double sched_hybrid_matmul_wall_ns_locked(id<MTLBuffer> a, id<MTLBuffer> b, id<MTLBuffer> out,
                                                 uint64_t n, uint64_t cpu_blocks) {
    double t0 = sched_now_ns();
    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    uint64_t cpu_rows = cpu_blocks * 4u;
    sched_encode_matmul_locked(enc, a, b, out, n, cpu_rows, n);
    [enc endEncoding];
    [cb commit];
    CpuMatmulCtx ctx = { (const float *)a.contents, (const float *)b.contents, (float *)out.contents, n, 0 };
    sched_parallel(cpu_blocks, 1, cpu_matmul_blocks_range, &ctx);
    [cb waitUntilCompleted];
    double t1 = sched_now_ns();
    if (cb.status != MTLCommandBufferStatusCompleted) {
        flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
    }
    return t1 - t0;
}

static double sched_median3(double a, double b, double c) {
    if (a > b) { double t = a; a = b; b = t; }
    if (b > c) { double t = b; b = c; c = t; }
    if (a > b) { double t = a; a = b; b = t; }
    return b;
}

static void sched_set_hybrid_eta_locked(int op, double wall_ns, double f_cal) {
    double cpu_rate = g_profile.cpu_rate[op];
    double gpu_rate = g_profile.gpu_rate[op];
    if (cpu_rate <= 0.0 || gpu_rate <= 0.0) return;
    double work = (op == SCHED_OP_MATMUL) ? 2.0 * 512.0 * 512.0 * 512.0
                                          : (op == SCHED_OP_ADD ? 3.0 * 4.0 * 8388608.0
                                          : (op == SCHED_OP_SCALE ? 2.0 * 4.0 * 8388608.0
                                          : (op == SCHED_OP_REDUCE ? 4.0 * 4194304.0
                                          : 6.0 * 4.0 * 4194304.0)));
    double tc = work / cpu_rate * 1e9;
    double tg = work / gpu_rate * 1e9;
    double gf = g_model.gpu_encode_ns + g_model.gpu_dispatch_ns;
    // f_cal balances CPU work against GPU work plus its fixed roundtrip, so
    // ideal is the zero-contention hybrid wall time.
    double ideal = fmax((1.0 - f_cal) * tc, gf + f_cal * tg);
    double eta = ideal > 0.0 ? wall_ns / ideal : 1.0;
    if (eta < 0.5) eta = 0.5;
    if (eta > 4.0) eta = 4.0;
    g_model.hybrid_eta[op] = eta;
}

static void sched_calibrate_locked(void) {
    if (!g_model.cpu_calibrated) {
        // CPU bandwidth calibration using the same parallel add kernel as the
        // scheduler, so dispatch and memory limits are included in the rate.
        // 16M elements: 192 MB of traffic, matching the large-array workload
        // and exceeding cache, so the calibrated rate is sustained bandwidth.
        const uint64_t n = 1u << 24;
        float *a = NULL, *b = NULL, *out = NULL;
        if (posix_memalign((void **)&a, 64, n * sizeof(float)) != 0 ||
            posix_memalign((void **)&b, 64, n * sizeof(float)) != 0 ||
            posix_memalign((void **)&out, 64, n * sizeof(float)) != 0) {
            free(a); free(b); free(out);
            flux_sched_fail(@"out of memory during CPU calibration");
            return;
        }
        for (uint64_t i = 0; i < n; i++) { a[i] = (float)(i % 97u); b[i] = (float)(i % 31u); }
        CpuAddCtx ctx = { a, b, out };
        sched_parallel(n, 16384, cpu_add_range, &ctx); // warmup + pool init
        const int reps = 3;
        double best = 1e30;
        for (int b = 0; b < 2; b++) {
            double t0 = sched_now_ns();
            for (int r = 0; r < reps; r++) sched_parallel(n, 16384, cpu_add_range, &ctx);
            double dt = sched_now_ns() - t0;
            if (dt < best) best = dt;
        }
        double bytes = 3.0 * 4.0 * (double)n * (double)reps;
        double add_rate = bytes / (best * 1e-9);
        g_model.cpu_bw = add_rate;
        g_model.cpu_bw_mbps = (uint64_t)(add_rate / 1e6);

        CpuScaleCtx sctx = { a, out, 1.5f };
        sched_parallel(n, 16384, cpu_scale_range, &sctx);
        best = 1e30;
        for (int b = 0; b < 2; b++) {
            double t0 = sched_now_ns();
            for (int r = 0; r < reps; r++) sched_parallel(n, 16384, cpu_scale_range, &sctx);
            double dt = sched_now_ns() - t0;
            if (dt < best) best = dt;
        }
        double scale_bytes = 2.0 * 4.0 * (double)n * (double)reps;
        double scale_rate = scale_bytes / (best * 1e-9);
        free(a); free(b); free(out);

        // CPU reduction with the exact scheduler kernel (32-bit wrapping sum).
        int32_t *ri = NULL;
        if (posix_memalign((void **)&ri, 64, n * sizeof(int32_t)) != 0) {
            free(ri);
            flux_sched_fail(@"out of memory during CPU reduce calibration");
            return;
        }
        for (uint64_t i = 0; i < n; i++) ri[i] = (int32_t)(i % 97u);
        _Atomic uint32_t racc = 0;
        CpuReduceCtx rctx = { ri, &racc };
        sched_parallel(n, 16384, cpu_reduce_range, &rctx);
        best = 1e30;
        for (int b = 0; b < 2; b++) {
            double t0 = sched_now_ns();
            for (int r = 0; r < reps; r++) sched_parallel(n, 16384, cpu_reduce_range, &rctx);
            double dt = sched_now_ns() - t0;
            if (dt < best) best = dt;
        }
        double reduce_rate = (4.0 * (double)n * (double)reps) / (best * 1e-9);
        free(ri);

        // CPU 5-point stencil on a 2048 x 2048 image.
        const uint64_t sw = 2048, sh = 2048, sn = sw * sh;
        int32_t *si = NULL, *so = NULL;
        if (posix_memalign((void **)&si, 64, sn * sizeof(int32_t)) != 0 ||
            posix_memalign((void **)&so, 64, sn * sizeof(int32_t)) != 0) {
            free(si); free(so);
            flux_sched_fail(@"out of memory during CPU stencil calibration");
            return;
        }
        for (uint64_t i = 0; i < sn; i++) si[i] = (int32_t)((i * 7u + 13u) % 17u);
        CpuStencilCtx stctx = { si, so, sw, sh, 0 };
        sched_parallel(sn, 32768, cpu_stencil_range, &stctx);
        int streps = 2;
        best = 1e30;
        for (int b = 0; b < 2; b++) {
            double t0 = sched_now_ns();
            for (int r = 0; r < streps; r++) sched_parallel(sn, 32768, cpu_stencil_range, &stctx);
            double dt = sched_now_ns() - t0;
            if (dt < best) best = dt;
        }
        double stencil_rate = (6.0 * 4.0 * (double)sn * (double)streps) / (best * 1e-9);
        free(si); free(so);

        // Tiny CPU range dispatch overhead (measured, not assumed).
        float tiny[3] = {1.0f, 2.0f, 0.0f};
        CpuAddCtx tc = { tiny + 0, tiny + 1, tiny + 2 };
        sched_parallel(1, 65536, cpu_add_range, &tc);
        double o0 = sched_now_ns();
        for (int i = 0; i < 512; i++) sched_parallel(1, 65536, cpu_add_range, &tc);
        double o1 = sched_now_ns();
        g_model.cpu_dispatch_ns = (o1 - o0) / 512.0;

        // CPU matmul calibration with the exact scheduler CPU kernel.
        const uint64_t mn = 512;
        const uint64_t mnn = mn * mn;
        float *ma = NULL, *mb = NULL, *mo = NULL;
        if (posix_memalign((void **)&ma, 64, mnn * sizeof(float)) != 0 ||
            posix_memalign((void **)&mb, 64, mnn * sizeof(float)) != 0 ||
            posix_memalign((void **)&mo, 64, mnn * sizeof(float)) != 0) {
            free(ma); free(mb); free(mo);
            flux_sched_fail(@"out of memory during CPU matmul calibration");
            return;
        }
        for (uint64_t i = 0; i < mnn; i++) {
            ma[i] = (float)((i * 13u + 5u) % 10u);
            mb[i] = (float)((i * 29u + 3u) % 10u);
        }
        CpuMatmulCtx mctx = { ma, mb, mo, mn, 0 };
        uint64_t blocks = (mn + 3u) / 4u;
        sched_parallel(blocks, 1, cpu_matmul_blocks_range, &mctx);
        sched_parallel(blocks, 1, cpu_matmul_blocks_range, &mctx);
        double bestm = 1e30;
        for (int r = 0; r < 3; r++) {
            double m0 = sched_now_ns();
            sched_parallel(blocks, 1, cpu_matmul_blocks_range, &mctx);
            double dt = sched_now_ns() - m0;
            if (dt < bestm) bestm = dt;
        }
        double mflops = 2.0 * (double)mn * (double)mn * (double)mn;
        double matmul_rate = mflops / (bestm * 1e-9);
        g_model.cpu_flops = matmul_rate;
        free(ma); free(mb); free(mo);
        g_model.cpu_calibrated = 1;
        g_profile.cpu_rate[SCHED_OP_ADD] = add_rate;
        g_profile.cpu_rate[SCHED_OP_SCALE] = scale_rate;
        g_profile.cpu_rate[SCHED_OP_REDUCE] = reduce_rate;
        g_profile.cpu_rate[SCHED_OP_STENCIL] = stencil_rate;
        g_profile.cpu_rate[SCHED_OP_MATMUL] = matmul_rate;
        for (int op = 0; op < SCHED_OP_COUNT; op++) {
            g_profile.cpu_samples[op] = 0;
            g_profile.gpu_samples[op] = 0;
            if (g_profile.gpu_rate[op] <= 0.0) g_profile.gpu_rate[op] = 0.0;
            if (g_model.hybrid_eta[op] <= 0.0) g_model.hybrid_eta[op] = 1.0;
        }
    }

    if (!g_model.gpu_calibrated && sched_gpu_usable_locked()) {
        @autoreleasepool {
            if (!g_device) {
                if (!gpu_ensure_base()) return;
            }
            gpu_ensure_sched_pipes_locked();
            g_model.unified = g_device.hasUnifiedMemory ? 1 : 0;

            const uint64_t n = 1u << 23; // 8M f32, 96 MB traffic per add
            const uint64_t bytes = n * sizeof(float);
            id<MTLBuffer> a = [g_device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
            id<MTLBuffer> b = [g_device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
            id<MTLBuffer> out = [g_device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
            if (!a || !b || !out) flux_gpu_fail(@"failed to allocate calibration buffers");
            float *ap = (float *)a.contents, *bp = (float *)b.contents, *op = (float *)out.contents;
            for (uint64_t i = 0; i < n; i++) { ap[i] = (float)(i % 97u); bp[i] = (float)(i % 31u); op[i] = 0.0f; }

            // Warmup long enough to bring the GPU clocks up before timing.
            const int reps = 4;
            {
                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                for (int r = 0; r < 4; r++) sched_encode_add_locked(enc, a, b, out, 0, n);
                [enc endEncoding];
                [cb commit];
                [cb waitUntilCompleted];
            }
            // Batched GPU throughput.
            {
                double e0 = sched_now_ns();
                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                for (int r = 0; r < reps; r++) sched_encode_add_locked(enc, a, b, out, 0, n);
                [enc endEncoding];
                [cb commit];
                double e1 = sched_now_ns();
                [cb waitUntilCompleted];
                double e2 = sched_now_ns();
                uint64_t gns = cb_gpu_ns(cb);
                double denom = gns > 0 ? (double)gns * 1e-9 : (e2 - e0) * 1e-9;
                double bused = 3.0 * 4.0 * (double)n * (double)reps;
                double gpu_add_rate = bused / denom;
                g_profile.gpu_rate[SCHED_OP_ADD] = gpu_add_rate;
                g_profile.gpu_samples[SCHED_OP_ADD] = 0;
                g_model.gpu_bw = gpu_add_rate;
                g_model.gpu_bw_mbps = (uint64_t)(gpu_add_rate / 1e6);
                (void)e1;
            }
            // GPU scale throughput.
            {
                id<MTLCommandBuffer> wcb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> wenc = [wcb computeCommandEncoder];
                for (int r = 0; r < reps; r++) sched_encode_scale_locked(wenc, a, out, 1.5f, 0, n);
                [wenc endEncoding];
                [wcb commit];
                [wcb waitUntilCompleted];
                double e0 = sched_now_ns();
                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                for (int r = 0; r < reps; r++) sched_encode_scale_locked(enc, a, out, 1.5f, 0, n);
                [enc endEncoding];
                [cb commit];
                [cb waitUntilCompleted];
                double e1 = sched_now_ns();
                uint64_t gns = cb_gpu_ns(cb);
                double denom = gns > 0 ? (double)gns * 1e-9 : (e1 - e0) * 1e-9;
                double sb = 2.0 * 4.0 * (double)n * (double)reps;
                g_profile.gpu_rate[SCHED_OP_SCALE] = sb / denom;
                g_profile.gpu_samples[SCHED_OP_SCALE] = 0;
            }
            // Tiny single launch measures encode and roundtrip/sync overhead.
            {
                double e0 = sched_now_ns();
                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                sched_encode_add_locked(enc, a, b, out, 0, 1024);
                [enc endEncoding];
                double e1 = sched_now_ns();
                [cb commit];
                [cb waitUntilCompleted];
                double e2 = sched_now_ns();
                uint64_t gns = cb_gpu_ns(cb);
                double encode_ns = e1 - e0;
                double roundtrip = e2 - e0;
                double dispatch = roundtrip - encode_ns - (double)gns;
                if (dispatch < 0.0) dispatch = 0.0;
                g_model.gpu_encode_ns = encode_ns;
                g_model.gpu_dispatch_ns = dispatch;
                g_model.gpu_roundtrip_ns = roundtrip;
                g_model.gpu_launch_ns = (uint64_t)roundtrip;
            }
            // GPU matmul calibration with the exact scheduler GPU kernel.
            {
                const uint64_t mn = 512;
                const uint64_t mnbytes = mn * mn * sizeof(float);
                id<MTLBuffer> ma = [g_device newBufferWithLength:mnbytes options:MTLResourceStorageModeShared];
                id<MTLBuffer> mb = [g_device newBufferWithLength:mnbytes options:MTLResourceStorageModeShared];
                id<MTLBuffer> mo = [g_device newBufferWithLength:mnbytes options:MTLResourceStorageModeShared];
                if (!ma || !mb || !mo) flux_gpu_fail(@"failed to allocate calibration matmul buffers");
                float *map = (float *)ma.contents, *mbp = (float *)mb.contents, *mop = (float *)mo.contents;
                for (uint64_t i = 0; i < mn * mn; i++) {
                    map[i] = (float)((i * 13u + 5u) % 10u);
                    mbp[i] = (float)((i * 29u + 3u) % 10u);
                    mop[i] = 0.0f;
                }
                {
                    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                    for (int r = 0; r < 4; r++) sched_encode_matmul_locked(enc, ma, mb, mo, mn, 0, mn);
                    [enc endEncoding];
                    [cb commit];
                    [cb waitUntilCompleted];
                }
                int mreps = 4;
                double m0 = sched_now_ns();
                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                for (int r = 0; r < mreps; r++) sched_encode_matmul_locked(enc, ma, mb, mo, mn, 0, mn);
                [enc endEncoding];
                [cb commit];
                [cb waitUntilCompleted];
                double m1 = sched_now_ns();
                uint64_t gns = cb_gpu_ns(cb);
                double mflops = 2.0 * (double)mn * (double)mn * (double)mn * (double)mreps;
                double denom = gns > 0 ? (double)gns * 1e-9 : (m1 - m0) * 1e-9;
                g_model.gpu_flops = mflops / denom;
                g_profile.gpu_rate[SCHED_OP_MATMUL] = g_model.gpu_flops;
                g_profile.gpu_samples[SCHED_OP_MATMUL] = 0;
            }
            // GPU stencil throughput.
            {
                const uint64_t sw = 2048, sh = 2048, sn = sw * sh;
                const uint64_t sb = sn * sizeof(int32_t);
                id<MTLBuffer> si = [g_device newBufferWithLength:sb options:MTLResourceStorageModeShared];
                id<MTLBuffer> so = [g_device newBufferWithLength:sb options:MTLResourceStorageModeShared];
                if (!si || !so) flux_gpu_fail(@"failed to allocate calibration stencil buffers");
                int32_t *sip = (int32_t *)si.contents, *sop = (int32_t *)so.contents;
                for (uint64_t i = 0; i < sn; i++) { sip[i] = (int32_t)((i * 7u + 13u) % 17u); sop[i] = 0; }
                {
                    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                    for (int r = 0; r < 2; r++) sched_encode_stencil_locked(enc, si, so, sw, sh, 0, sh);
                    [enc endEncoding];
                    [cb commit];
                    [cb waitUntilCompleted];
                }
                int sreps = 4;
                double s0 = sched_now_ns();
                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                for (int r = 0; r < sreps; r++) sched_encode_stencil_locked(enc, si, so, sw, sh, 0, sh);
                [enc endEncoding];
                [cb commit];
                [cb waitUntilCompleted];
                double s1 = sched_now_ns();
                uint64_t sgns = cb_gpu_ns(cb);
                double sdenom = sgns > 0 ? (double)sgns * 1e-9 : (s1 - s0) * 1e-9;
                double srate = (6.0 * 4.0 * (double)sn * (double)sreps) / sdenom;
                g_profile.gpu_rate[SCHED_OP_STENCIL] = srate;
                g_profile.gpu_samples[SCHED_OP_STENCIL] = 0;
                // Measure concurrent hybrid efficiency for the stencil.
                double sw_work = 6.0 * 4.0 * (double)sn;
                double stc = sw_work / g_profile.cpu_rate[SCHED_OP_STENCIL] * 1e9;
                double stg = sw_work / (double)srate * 1e9;
                double sgf = g_model.gpu_encode_ns + g_model.gpu_dispatch_ns;
                double f_cal = (stc - sgf) / (stc + stg);
                if (f_cal < 0.01) f_cal = 0.01;
                if (f_cal > 0.95) f_cal = 0.95;
                uint64_t cpu_rows = (uint64_t)((1.0 - f_cal) * (double)sh);
                if (cpu_rows < 1) cpu_rows = 1;
                if (cpu_rows >= sh) cpu_rows = sh - 1;
                double w0 = sched_hybrid_stencil_wall_ns_locked(si, so, sw, sh, cpu_rows);
                double w1 = sched_hybrid_stencil_wall_ns_locked(si, so, sw, sh, cpu_rows);
                double w2 = sched_hybrid_stencil_wall_ns_locked(si, so, sw, sh, cpu_rows);
                sched_set_hybrid_eta_locked(SCHED_OP_STENCIL, sched_median3(w0, w1, w2), f_cal);
            }
            // GPU reduction throughput (partial + final kernels).
            {
                const uint64_t rn = 1u << 22;
                const uint64_t rb = rn * sizeof(int32_t);
                id<MTLBuffer> ri = [g_device newBufferWithLength:rb options:MTLResourceStorageModeShared];
                if (!ri) flux_gpu_fail(@"failed to allocate calibration reduce buffer");
                int32_t *rip = (int32_t *)ri.contents;
                for (uint64_t i = 0; i < rn; i++) rip[i] = (int32_t)(i % 97u);
                {
                    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                    sched_encode_reduce_locked(enc, ri, 0, rn);
                    [enc endEncoding];
                    [cb commit];
                    [cb waitUntilCompleted];
                }
                int rreps = 4;
                double r0 = sched_now_ns();
                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                for (int r = 0; r < rreps; r++) sched_encode_reduce_locked(enc, ri, 0, rn);
                [enc endEncoding];
                [cb commit];
                [cb waitUntilCompleted];
                double r1 = sched_now_ns();
                uint64_t rgns = cb_gpu_ns(cb);
                double rdenom = rgns > 0 ? (double)rgns * 1e-9 : (r1 - r0) * 1e-9;
                double rrate = (4.0 * (double)rn * (double)rreps) / rdenom;
                g_profile.gpu_rate[SCHED_OP_REDUCE] = rrate;
                g_profile.gpu_samples[SCHED_OP_REDUCE] = 0;
                sched_ensure_scratch_locked();
                double r_work = 4.0 * (double)rn;
                double rtc = r_work / g_profile.cpu_rate[SCHED_OP_REDUCE] * 1e9;
                double rtg = r_work / rrate * 1e9;
                double rgf = g_model.gpu_encode_ns + g_model.gpu_dispatch_ns;
                double f_red = (rtc - rgf) / (rtc + rtg);
                if (f_red < 0.05) f_red = 0.05;
                if (f_red > 0.95) f_red = 0.95;
                uint64_t rcn = (uint64_t)((1.0 - f_red) * (double)rn);
                rcn &= ~63ULL;
                if (rcn < 64) rcn = 64;
                if (rcn > rn - 64) rcn = rn - 64;
                double wr0 = sched_hybrid_reduce_wall_ns_locked(ri, rcn, rn);
                double wr1 = sched_hybrid_reduce_wall_ns_locked(ri, rcn, rn);
                double wr2 = sched_hybrid_reduce_wall_ns_locked(ri, rcn, rn);
                sched_set_hybrid_eta_locked(SCHED_OP_REDUCE, sched_median3(wr0, wr1, wr2), f_red);
            }
            // Measure concurrent bandwidth contention for elementwise kernels.
            {
                double add_work = 3.0 * 4.0 * (double)n;
                double atc = add_work / g_profile.cpu_rate[SCHED_OP_ADD] * 1e9;
                double atg = add_work / g_profile.gpu_rate[SCHED_OP_ADD] * 1e9;
                double agf = g_model.gpu_encode_ns + g_model.gpu_dispatch_ns;
                double f_add = (atc - agf) / (atc + atg);
                if (f_add < 0.05) f_add = 0.05;
                if (f_add > 0.95) f_add = 0.95;
                uint64_t cn = (uint64_t)((1.0 - f_add) * (double)n);
                cn = (cn / 32768u) * 32768u;
                if (cn < 32768u) cn = 32768u;
                if (cn > n - 32768u) cn = n - 32768u;
                double wa0 = sched_hybrid_add_wall_ns_locked(a, b, out, cn, n);
                double wa1 = sched_hybrid_add_wall_ns_locked(a, b, out, cn, n);
                double wa2 = sched_hybrid_add_wall_ns_locked(a, b, out, cn, n);
                sched_set_hybrid_eta_locked(SCHED_OP_ADD, sched_median3(wa0, wa1, wa2), f_add);
                double scale_work = 2.0 * 4.0 * (double)n;
                double sctc = scale_work / g_profile.cpu_rate[SCHED_OP_SCALE] * 1e9;
                double sctg = scale_work / g_profile.gpu_rate[SCHED_OP_SCALE] * 1e9;
                double scgf = g_model.gpu_encode_ns + g_model.gpu_dispatch_ns;
                double f_scale = (sctc - scgf) / (sctc + sctg);
                if (f_scale < 0.05) f_scale = 0.05;
                if (f_scale > 0.95) f_scale = 0.95;
                uint64_t csn = (uint64_t)((1.0 - f_scale) * (double)n);
                csn = (csn / 32768u) * 32768u;
                if (csn < 32768u) csn = 32768u;
                if (csn > n - 32768u) csn = n - 32768u;
                double wsc0 = sched_hybrid_scale_wall_ns_locked(a, out, 1.5f, csn, n);
                double wsc1 = sched_hybrid_scale_wall_ns_locked(a, out, 1.5f, csn, n);
                double wsc2 = sched_hybrid_scale_wall_ns_locked(a, out, 1.5f, csn, n);
                sched_set_hybrid_eta_locked(SCHED_OP_SCALE, sched_median3(wsc0, wsc1, wsc2), f_scale);
            }
            // Measure concurrent hybrid efficiency for compute-bound matmul.
            {
                const uint64_t hn = 512;
                const uint64_t hb = hn * hn * sizeof(float);
                id<MTLBuffer> ha = [g_device newBufferWithLength:hb options:MTLResourceStorageModeShared];
                id<MTLBuffer> hbuf = [g_device newBufferWithLength:hb options:MTLResourceStorageModeShared];
                id<MTLBuffer> ho = [g_device newBufferWithLength:hb options:MTLResourceStorageModeShared];
                if (!ha || !hbuf || !ho) flux_gpu_fail(@"failed to allocate calibration matmul buffers");
                float *hap = (float *)ha.contents, *hbp = (float *)hbuf.contents, *hop = (float *)ho.contents;
                for (uint64_t i = 0; i < hn * hn; i++) {
                    hap[i] = (float)((i * 13u + 5u) % 10u);
                    hbp[i] = (float)((i * 29u + 3u) % 10u);
                    hop[i] = 0.0f;
                }
                double m_work = 2.0 * (double)hn * (double)hn * (double)hn;
                double mtc = m_work / g_profile.cpu_rate[SCHED_OP_MATMUL] * 1e9;
                double mtg = m_work / g_profile.gpu_rate[SCHED_OP_MATMUL] * 1e9;
                double mgf = g_model.gpu_encode_ns + g_model.gpu_dispatch_ns;
                double f_m = (mtc - mgf) / (mtc + mtg);
                if (f_m < 0.01) f_m = 0.01;
                if (f_m > 0.95) f_m = 0.95;
                uint64_t nblocks = (hn + 3u) / 4u;
                uint64_t cblocks = (uint64_t)((1.0 - f_m) * (double)nblocks);
                if (cblocks < 1) cblocks = 1;
                if (cblocks >= nblocks) cblocks = nblocks - 1;
                double wm0 = sched_hybrid_matmul_wall_ns_locked(ha, hbuf, ho, hn, cblocks);
                double wm1 = sched_hybrid_matmul_wall_ns_locked(ha, hbuf, ho, hn, cblocks);
                double wm2 = sched_hybrid_matmul_wall_ns_locked(ha, hbuf, ho, hn, cblocks);
                sched_set_hybrid_eta_locked(SCHED_OP_MATMUL, sched_median3(wm0, wm1, wm2), f_m);
            }
            g_model.gpu_calibrated = 1;
            for (int op = 0; op < SCHED_OP_COUNT; op++) {
                g_profile.gpu_samples[op] = 0;
                if (g_profile.gpu_rate[op] <= 0.0) {
                    g_profile.gpu_rate[op] = sched_is_bandwidth_op(op) ? g_model.gpu_bw : g_model.gpu_flops;
                }
                if (g_model.hybrid_eta[op] <= 0.0) g_model.hybrid_eta[op] = 1.0;
            }
        }
    }
}

static void sched_ensure_calibrated_locked(void) {
    if (!g_model.cpu_calibrated || (!g_model.gpu_calibrated && sched_gpu_usable_locked())) {
        sched_calibrate_locked();
    }
}

// ---------------------------------------------------------------------------
// Scheduler target selection
// ---------------------------------------------------------------------------

typedef struct {
    int target;
    double gpu_share; // 0..1, meaningful for hybrid targets
    double cpu_cost_ns;
    double gpu_cost_ns;
    double hybrid_cost_ns;
} SchedPlan;

static double sched_transfer_cost_ns_locked(uint64_t bytes) {
    if (g_model.unified) return 0.0; // shared unified memory: no staging copy
    double copy_bw = 0.5 * fmin(g_model.cpu_bw, g_model.gpu_bw);
    if (copy_bw <= 0.0) return 0.0;
    return (double)bytes * 2.0 / copy_bw * 1e9;
}

static SchedPlan sched_make_plan_locked(int op, uint64_t total_units, double total_work,
                                        double f_min, int allow_hybrid, int force_gpu,
                                        int force_hybrid) {
    SchedPlan plan;
    memset(&plan, 0, sizeof(plan));
    plan.target = SCHED_TARGET_CPU;
    int32_t mode = g_sched_mode;
    int gpu_usable = sched_gpu_usable_locked();
    int gpu_ready = gpu_usable && g_model.gpu_calibrated && g_profile.gpu_rate[op] > 0.0;
    int cpu_ready = g_model.cpu_calibrated && g_profile.cpu_rate[op] > 0.0;

    if (mode == SCHED_MODE_CPU) {
        plan.cpu_cost_ns = cpu_ready ? total_work / g_profile.cpu_rate[op] : 0.0;
        plan.target = SCHED_TARGET_CPU;
        return plan;
    }
    if (!gpu_usable) {
        plan.cpu_cost_ns = cpu_ready ? total_work / g_profile.cpu_rate[op] : 0.0;
        plan.gpu_cost_ns = INFINITY;
        plan.hybrid_cost_ns = INFINITY;
        plan.target = SCHED_TARGET_CPU;
        return plan;
    }
    if (!sched_is_bandwidth_op(op) && mode == SCHED_MODE_GPU) {
        // GPU path still needs no CPU calibration; pipelines are compiled lazily.
        plan.target = SCHED_TARGET_GPU;
        return plan;
    }
    if (mode == SCHED_MODE_GPU && gpu_usable) {
        plan.target = SCHED_TARGET_GPU;
        return plan;
    }
    // Auto and hybrid need a measured cost model. GPU rate may be missing if a
    // previous calibration ran under memory pressure; calibrate now if allowed.
    sched_ensure_calibrated_locked();
    gpu_usable = sched_gpu_usable_locked();
    gpu_ready = gpu_usable && g_model.gpu_calibrated && g_profile.gpu_rate[op] > 0.0;
    cpu_ready = g_model.cpu_calibrated && g_profile.cpu_rate[op] > 0.0;
    if (!gpu_ready) {
        plan.cpu_cost_ns = cpu_ready ? total_work / g_profile.cpu_rate[op] : 0.0;
        plan.gpu_cost_ns = INFINITY;
        plan.hybrid_cost_ns = INFINITY;
        plan.target = SCHED_TARGET_CPU;
        return plan;
    }
    double cpu_rate = g_profile.cpu_rate[op];
    double gpu_rate = g_profile.gpu_rate[op];
    double tc = total_work / cpu_rate * 1e9; // pure CPU work time, ns
    double tg = total_work / gpu_rate * 1e9; // pure GPU work time, ns
    double cc = g_model.cpu_dispatch_ns;
    double ge = g_model.gpu_encode_ns;
    double gf = ge + g_model.gpu_dispatch_ns;
    double transfer = sched_transfer_cost_ns_locked((uint64_t)fmax(0.0, total_work / 3.0));
    double cpu_cost = cc + tc + transfer;
    // Queued GPU operations (add/scale/stencil/matmul) return after encoding and
    // sync in batches, so their throughput cost is encode + work. Reductions
    // return a scalar and must pay the full commit/wait roundtrip.
    int sync_result = (op == SCHED_OP_REDUCE);
    double gpu_cost = (sync_result ? gf : ge) + tg + transfer;
    double gpu_latency_cost = gf + tg + transfer;
    plan.cpu_cost_ns = cpu_cost;
    plan.gpu_cost_ns = gpu_cost;
    int can_hybrid = allow_hybrid && total_units >= 2 && f_min > 0.0 && f_min < 0.5;
    double hy_cost = INFINITY;
    double gpu_share = 0.5;
    if (can_hybrid) {
        // Balance CPU work against GPU (fixed overhead + work). Shared-memory
        // contention is measured as eta >= 1 and scales the work on both sides;
        // the slow side sets the wall time, and gf is paid only on the GPU side.
        double eta = g_model.hybrid_eta[op] > 0.0 ? g_model.hybrid_eta[op] : 1.0;
        double f = (tc - gf / eta) / (tc + tg);
        if (f < f_min) f = f_min;
        if (f > 1.0 - f_min) f = 1.0 - f_min;
        double cpu_side = eta * (1.0 - f) * tc;
        double gpu_side = gf + eta * f * tg;
        hy_cost = fmax(cpu_side, gpu_side) + cc + transfer;
        gpu_share = f;
    }
    plan.hybrid_cost_ns = hy_cost;

    if (mode == SCHED_MODE_HYBRID) {
        if (can_hybrid) {
            plan.target = SCHED_TARGET_HYBRID;
            plan.gpu_share = gpu_share;
        } else {
            plan.target = (gpu_cost < cpu_cost) ? SCHED_TARGET_GPU : SCHED_TARGET_CPU;
        }
        return plan;
    }
    if (mode == SCHED_MODE_AUTO) {
        if (force_hybrid) {
            if (can_hybrid) {
                plan.target = SCHED_TARGET_HYBRID;
                plan.gpu_share = gpu_share;
                return plan;
            }
        }
        if (g_sched_latency_mode) {
            // Latency-sensitive work avoids split dispatch and uses the full
            // commit/wait cost when comparing GPU against CPU.
            plan.target = (gpu_latency_cost < cpu_cost) ? SCHED_TARGET_GPU : SCHED_TARGET_CPU;
            return plan;
        }
        // Require a clear predicted gain before paying hybrid join overhead;
        // marginal predictions are usually shared-memory contention noise.
        // Demand a clear predicted gain before paying hybrid join and
        // shared-memory contention (25% generally, 12% for stencil where the
        // calibrated split matches measured workloads closely); reduction is
        // fastest on CPU in this runtime and does not auto-split.
        double margin = (op == SCHED_OP_STENCIL) ? 1.12 : 1.25;
        if (can_hybrid && op != SCHED_OP_REDUCE && hy_cost * margin < cpu_cost && hy_cost * margin < gpu_cost) {
            plan.target = SCHED_TARGET_HYBRID;
            plan.gpu_share = gpu_share;
        } else if (gpu_cost < cpu_cost) {
            plan.target = SCHED_TARGET_GPU;
        } else {
            plan.target = SCHED_TARGET_CPU;
        }
        return plan;
    }
    // Forced GPU fallback path (mode GPU handled above).
    plan.target = force_gpu ? SCHED_TARGET_GPU : SCHED_TARGET_CPU;
    return plan;
}

// Decode a live GpuBuf handle under the scheduler lock. Returns nil only with a
// fatal scheduler error.
static id<MTLBuffer> sched_get_buf_locked(long handle, uint64_t *count, const char *what) {
    NSUInteger idx;
    if (!gpu_decode_handle(handle, &idx)) {
        flux_sched_fail([NSString stringWithFormat:@"%s: invalid GpuBuf handle", what]);
        return nil;
    }
    id<MTLBuffer> b = (id<MTLBuffer>)g_buffers[idx];
    if (!b || (id)b == [NSNull null]) {
        flux_sched_fail([NSString stringWithFormat:@"%s: invalid GpuBuf handle", what]);
        return nil;
    }
    if (count) *count = g_buffer_counts[idx].unsignedLongLongValue;
    return b;
}

// Wait for all prior GPU work touching the handles, then return buffer objects.
static void sched_prepare_handles_locked(long *handles, int nhandles, int64_t *sync_ns_acc) {
    uint64_t t0 = sched_wall_ns();
    for (int i = 0; i < nhandles; i++) {
        gpu_prepare_handle_for_host_locked(handles[i]);
    }
    uint64_t t1 = sched_wall_ns();
    if (sync_ns_acc) *sync_ns_acc += (int64_t)(t1 - t0);
}

// Queued sync GPU operations may stay in the pending command buffer, but must
// wait for earlier scheduler tasks that touch the same buffers before encoding.
// Pending GPU batches/futures on the same queue are already ordered by commit.
static void sched_prepare_gpu_queue_locked(long *handles, int nhandles, int64_t *sync_ns_acc) {
    uint64_t t0 = sched_wall_ns();
    for (int i = 0; i < nhandles; i++) {
        sched_wait_tasks_for_handle_locked(handles[i]);
    }
    uint64_t t1 = sched_wall_ns();
    if (sync_ns_acc) *sync_ns_acc += (int64_t)(t1 - t0);
}

static void sched_account_wait_locked(int64_t sync_ns) {
    g_sched_last_sync_ns = sync_ns;
    g_stats_sync_ns += sync_ns;
    if (sync_ns > 0) g_stats_syncs++;
}

static void sched_commit_stats_locked(int target, uint64_t cpu_elems, uint64_t gpu_elems,
                                      int auto_skipped_gpu) {
    g_sched_last_target = target;
    g_sched_last_cpu_elems = (int64_t)cpu_elems;
    g_sched_last_gpu_elems = (int64_t)gpu_elems;
    g_sched_last_transfer_bytes = 0;
    if (target == SCHED_TARGET_CPU) g_stats_cpu_jobs++;
    else if (target == SCHED_TARGET_GPU) g_stats_gpu_jobs++;
    else g_stats_hybrid_jobs++;
    if (auto_skipped_gpu) g_stats_skipped_gpu++;
    if (__flux_prof_sched_task) {
        int64_t cns = g_sched_last_cpu_ns > 0 ? g_sched_last_cpu_ns : 0;
        __flux_prof_sched_task(target, auto_skipped_gpu, (uint64_t)cns, 0);
    }
}

// ---------------------------------------------------------------------------
// Asynchronous scheduler task table and public async operations
// ---------------------------------------------------------------------------

static void sched_wait_task_finished(FluxSchedTask *t) {
    while (t && !atomic_load_explicit(&t->at->finished, memory_order_acquire)) {
        usleep(50);
    }
}

static void sched_collect_tasks_locked(void) {
    if (!g_sched_task_slots) return;
    for (NSUInteger i = 0; i < g_sched_task_slots.count; i++) {
        id obj = g_sched_task_slots[i];
        if (!obj || obj == [NSNull null]) continue;
        FluxSchedTask *t = (FluxSchedTask *)obj;
        if (t.accounted) continue;
        if (!atomic_load_explicit(&t->at->finished, memory_order_acquire)) continue;
        t.accounted = 1;
        int failed = atomic_load_explicit(&t->at->failed, memory_order_relaxed);
        int64_t cns = atomic_load_explicit(&t->at->cpu_ns, memory_order_relaxed);
        int64_t gns = atomic_load_explicit(&t->at->gpu_ns, memory_order_relaxed);
        g_sched_last_target = t.target;
        g_sched_last_cpu_elems = t.cpu_elems;
        g_sched_last_gpu_elems = t.gpu_elems;
        g_sched_last_cpu_ns = cns;
        g_sched_last_gpu_ns = gns;
        g_sched_last_sync_ns = 0;
        g_sched_last_transfer_bytes = 0;
        if (t.target == SCHED_TARGET_CPU) g_stats_cpu_jobs++;
        else if (t.target == SCHED_TARGET_GPU) g_stats_gpu_jobs++;
        else g_stats_hybrid_jobs++;
        if (t.skipped) g_stats_skipped_gpu++;
        if (__flux_prof_sched_task && !failed) {
            __flux_prof_sched_task(t.target, t.skipped, cns > 0 ? (uint64_t)cns : 0, gns > 0 ? (uint64_t)gns : 0);
        }
        if (!failed) {
            if (t.target == SCHED_TARGET_CPU && cns > 0) {
                sched_update_profile_cpu_locked(t.op, t.work, (double)cns);
            } else if (t.target == SCHED_TARGET_GPU && gns > 0) {
                sched_update_profile_gpu_locked(t.op, t.work, (double)gns);
            }
        }
        // Release Metal buffer references; the task token keeps only scalar
        // telemetry and generation information for wait/done queries.
        t.a = nil;
        t.b = nil;
        t.out = nil;
        t.inbuf = nil;
    }
}

static void sched_wait_tasks_for_handle_locked(long handle) {
    if (!g_sched_task_slots) return;
    uint64_t prof_t0 = __flux_prof_gpu_dep_wait ? sched_wall_ns() : 0;
    NSNumber *key = [NSNumber numberWithLong:handle];
    for (NSUInteger i = 0; i < g_sched_task_slots.count; i++) {
        id obj = g_sched_task_slots[i];
        if (!obj || obj == [NSNull null]) continue;
        FluxSchedTask *t = (FluxSchedTask *)obj;
        if (!atomic_load_explicit(&t->at->finished, memory_order_acquire) &&
            [t.handles containsObject:key]) {
            sched_wait_task_finished(t);
        }
    }
    if (prof_t0) __flux_prof_gpu_dep_wait(sched_wall_ns() - prof_t0, 1);
    sched_collect_tasks_locked();
}

static void sched_wait_all_tasks_locked(void) {
    if (!g_sched_task_slots) return;
    for (NSUInteger i = 0; i < g_sched_task_slots.count; i++) {
        id obj = g_sched_task_slots[i];
        if (!obj || obj == [NSNull null]) continue;
        FluxSchedTask *t = (FluxSchedTask *)obj;
        sched_wait_task_finished(t);
    }
    sched_collect_tasks_locked();
}

static FluxSchedTask *sched_task_decode_locked(int64_t token) {
    if (token <= 0 || !g_sched_task_slots || !g_sched_task_gens) return nil;
    uint64_t u = (uint64_t)token;
    uint64_t slot_plus = u & 0xFFFFULL;
    uint32_t gen = (uint32_t)(u >> 16);
    if (slot_plus == 0 || gen == 0) return nil;
    NSUInteger idx = (NSUInteger)(slot_plus - 1);
    if (idx >= g_sched_task_slots.count || idx >= g_sched_task_gens.count) return nil;
    if (g_sched_task_gens[idx].unsignedIntValue != gen) return nil;
    id obj = g_sched_task_slots[idx];
    if (!obj || obj == [NSNull null]) return nil;
    return (FluxSchedTask *)obj;
}

static uint64_t sched_task_install_locked(FluxSchedTask *t) {
    sched_collect_tasks_locked();
    NSUInteger slot = NSNotFound;
    for (NSUInteger i = 0; i < g_sched_task_slots.count; i++) {
        id obj = g_sched_task_slots[i];
        if (obj == [NSNull null]) { slot = i; break; }
    }
    if (slot == NSNotFound && g_sched_task_slots.count < FLUX_SCHED_MAX_TASKS) {
        slot = g_sched_task_slots.count;
        [g_sched_task_slots addObject:[NSNull null]];
        [g_sched_task_gens addObject:@0];
    }
    if (slot == NSNotFound) {
        // All slots used: recycle a completed task. Older tokens from that
        // slot become stale and wait/done reject them. Prefer a finished slot;
        // otherwise wait for slot 0 to finish.
        for (NSUInteger i = 0; i < g_sched_task_slots.count; i++) {
            id obj = g_sched_task_slots[i];
            if (!obj || obj == [NSNull null]) { slot = i; break; }
            FluxSchedTask *cur = (FluxSchedTask *)obj;
            if (atomic_load_explicit(&cur->at->finished, memory_order_acquire)) {
                slot = i;
                break;
            }
        }
        if (slot == NSNotFound) {
            FluxSchedTask *old = (FluxSchedTask *)g_sched_task_slots[0];
            sched_wait_task_finished(old);
            sched_collect_tasks_locked();
            slot = 0;
        }
    }
    uint32_t gen = g_sched_task_gens[slot].unsignedIntValue + 1u;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    g_sched_task_gens[slot] = [NSNumber numberWithUnsignedInt:gen];
    g_sched_task_slots[slot] = t;
    return (((uint64_t)gen << 16) | (uint64_t)(slot + 1));
}

// Prepare dependencies and start a scheduled task. Caller holds the global lock.
static int64_t sched_spawn_task_locked(FluxSchedTask *t, const long *handles, int nhandles) {
    if (!g_sched_task_slots) {
        g_sched_task_slots = [NSMutableArray array];
        g_sched_task_gens = [NSMutableArray array];
    }
    for (int i = 0; i < nhandles; i++) gpu_prepare_handle_for_host_locked(handles[i]);
    uint64_t token = sched_task_install_locked(t);
    NSThread *th = [[NSThread alloc] initWithTarget:t selector:@selector(runTask) object:nil];
    if (!th) flux_sched_fail(@"failed to start scheduler task thread");
    [th start];
    return (int64_t)token;
}

static int64_t sched_async_add_impl(long out_h, long a_h, long b_h) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_a = 0, n_b = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.add_f32_async");
        id<MTLBuffer> a = sched_get_buf_locked(a_h, &n_a, "sched.add_f32_async");
        id<MTLBuffer> b = sched_get_buf_locked(b_h, &n_b, "sched.add_f32_async");
        if (n_out != n_a || n_out != n_b) flux_sched_fail(@"sched.add_f32 buffer length mismatch");
        if (out_h == a_h || out_h == b_h) flux_sched_fail(@"sched.add_f32 output aliases an input");
        FluxSchedTask *t = [[FluxSchedTask alloc] init];
        if (!t) flux_sched_fail(@"out of memory for scheduler task");
        t.op = SCHED_OP_ADD;
        t.n = n_out;
        t.work = sched_op_work(SCHED_OP_ADD, n_out, 0);
        t.a = a; t.b = b; t.out = out;
        int skipped = 0;
        if (n_out == 0) {
            t.target = SCHED_TARGET_CPU;
            t.cpu_units = 0; t.cpu_elems = 0; t.gpu_elems = 0;
        } else {
            SchedPlan plan = sched_make_plan_locked(SCHED_OP_ADD, n_out, t.work, 128.0 / (double)n_out, 1, 0, 0);
            t.target = plan.target;
            int32_t mode = g_sched_mode;
            skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
            if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
            if (plan.target == SCHED_TARGET_CPU) {
                t.cpu_units = n_out; t.cpu_elems = (int64_t)n_out; t.gpu_elems = 0;
            } else if (plan.target == SCHED_TARGET_GPU) {
                t.cpu_units = n_out; t.cpu_elems = 0; t.gpu_elems = (int64_t)n_out;
                gpu_ensure_sched_pipes_locked();
            } else {
                uint64_t cn = (uint64_t)((1.0 - plan.gpu_share) * (double)n_out + 0.5);
                cn &= ~63ULL;
                if (cn < 64) cn = 64;
                if (cn > n_out - 64) cn = n_out - 64;
                t.cpu_units = cn; t.cpu_elems = (int64_t)cn; t.gpu_elems = (int64_t)(n_out - cn);
                gpu_ensure_sched_pipes_locked();
            }
        }
        t.skipped = skipped;
        t.handles = @[[NSNumber numberWithLong:out_h], [NSNumber numberWithLong:a_h], [NSNumber numberWithLong:b_h]];
        long hs[3] = { out_h, a_h, b_h };
        return sched_spawn_task_locked(t, hs, 3);
    }}
}

static int64_t sched_async_scale_impl(long out_h, long a_h, float alpha) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_a = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.scale_f32_async");
        id<MTLBuffer> a = sched_get_buf_locked(a_h, &n_a, "sched.scale_f32_async");
        if (n_out != n_a) flux_sched_fail(@"sched.scale_f32 buffer length mismatch");
        FluxSchedTask *t = [[FluxSchedTask alloc] init];
        if (!t) flux_sched_fail(@"out of memory for scheduler task");
        t.op = SCHED_OP_SCALE;
        t.n = n_out; t.alpha = alpha;
        t.work = sched_op_work(SCHED_OP_SCALE, n_out, 0);
        t.a = a; t.out = out;
        int skipped = 0;
        if (n_out == 0) {
            t.target = SCHED_TARGET_CPU;
            t.cpu_units = 0; t.cpu_elems = 0; t.gpu_elems = 0;
        } else {
            SchedPlan plan = sched_make_plan_locked(SCHED_OP_SCALE, n_out, t.work, 128.0 / (double)n_out, 1, 0, 0);
            t.target = plan.target;
            int32_t mode = g_sched_mode;
            skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
            if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
            if (plan.target == SCHED_TARGET_CPU) {
                t.cpu_units = n_out; t.cpu_elems = (int64_t)n_out; t.gpu_elems = 0;
            } else if (plan.target == SCHED_TARGET_GPU) {
                t.cpu_units = n_out; t.cpu_elems = 0; t.gpu_elems = (int64_t)n_out;
                gpu_ensure_sched_pipes_locked();
            } else {
                uint64_t cn = (uint64_t)((1.0 - plan.gpu_share) * (double)n_out + 0.5);
                cn &= ~63ULL;
                if (cn < 64) cn = 64;
                if (cn > n_out - 64) cn = n_out - 64;
                t.cpu_units = cn; t.cpu_elems = (int64_t)cn; t.gpu_elems = (int64_t)(n_out - cn);
                gpu_ensure_sched_pipes_locked();
            }
        }
        t.skipped = skipped;
        t.handles = @[[NSNumber numberWithLong:out_h], [NSNumber numberWithLong:a_h]];
        long hs[2] = { out_h, a_h };
        return sched_spawn_task_locked(t, hs, 2);
    }}
}

static int64_t sched_async_stencil_impl(long out_h, long in_h, uint64_t width, uint64_t height) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_in = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.stencil_i32_async");
        id<MTLBuffer> in = sched_get_buf_locked(in_h, &n_in, "sched.stencil_i32_async");
        if (out_h == in_h) flux_sched_fail(@"sched.stencil_i32 output aliases input");
        if (width > 0 && height > UINT64_MAX / width) flux_sched_fail(@"sched.stencil_i32 dimensions overflow");
        uint64_t n = width * height;
        if (n_out != n || n_in != n) flux_sched_fail(@"sched.stencil_i32 buffer length does not match width*height");
        FluxSchedTask *t = [[FluxSchedTask alloc] init];
        if (!t) flux_sched_fail(@"out of memory for scheduler task");
        t.op = SCHED_OP_STENCIL;
        t.n = n; t.width = width; t.height = height;
        t.work = sched_op_work(SCHED_OP_STENCIL, n, 0);
        t.inbuf = in; t.out = out;
        int skipped = 0;
        if (n == 0) {
            t.target = SCHED_TARGET_CPU;
            t.cpu_units = 0; t.cpu_elems = 0; t.gpu_elems = 0;
        } else {
            SchedPlan plan = sched_make_plan_locked(SCHED_OP_STENCIL, height, t.work, 1.0 / (double)height, 1, 0, 0);
            t.target = plan.target;
            int32_t mode = g_sched_mode;
            skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
            if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
            if (plan.target == SCHED_TARGET_CPU) {
                t.cpu_units = height; t.cpu_elems = (int64_t)n; t.gpu_elems = 0;
            } else if (plan.target == SCHED_TARGET_GPU) {
                t.cpu_units = 0; t.cpu_elems = 0; t.gpu_elems = (int64_t)n;
                gpu_ensure_sched_pipes_locked();
            } else {
                uint64_t cpu_rows = (uint64_t)((1.0 - plan.gpu_share) * (double)height + 0.5);
                if (cpu_rows < 1) cpu_rows = 1;
                if (cpu_rows >= height) cpu_rows = height - 1;
                t.cpu_units = cpu_rows;
                t.cpu_elems = (int64_t)(cpu_rows * width);
                t.gpu_elems = (int64_t)((height - cpu_rows) * width);
                gpu_ensure_sched_pipes_locked();
            }
        }
        t.skipped = skipped;
        t.handles = @[[NSNumber numberWithLong:out_h], [NSNumber numberWithLong:in_h]];
        long hs[2] = { out_h, in_h };
        return sched_spawn_task_locked(t, hs, 2);
    }}
}

static int64_t sched_async_matmul_impl(long out_h, long a_h, long b_h, uint64_t n) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_a = 0, n_b = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.matmul_f32_async");
        id<MTLBuffer> a = sched_get_buf_locked(a_h, &n_a, "sched.matmul_f32_async");
        id<MTLBuffer> b = sched_get_buf_locked(b_h, &n_b, "sched.matmul_f32_async");
        if (n > 0 && n > UINT64_MAX / n) flux_sched_fail(@"sched.matmul_f32 dimension overflow");
        uint64_t nn = n * n;
        if (n_out != nn || n_a != nn || n_b != nn) flux_sched_fail(@"sched.matmul_f32 buffers must have exactly n*n elements");
        if (out_h == a_h || out_h == b_h) flux_sched_fail(@"sched.matmul_f32 output aliases an input");
        FluxSchedTask *t = [[FluxSchedTask alloc] init];
        if (!t) flux_sched_fail(@"out of memory for scheduler task");
        t.op = SCHED_OP_MATMUL;
        t.n = nn; t.mdim = n;
        t.work = sched_op_work(SCHED_OP_MATMUL, nn, n);
        t.a = a; t.b = b; t.out = out;
        int skipped = 0;
        if (n == 0) {
            t.target = SCHED_TARGET_CPU;
            t.cpu_units = 0; t.cpu_elems = 0; t.gpu_elems = 0;
        } else {
            double row_blocks = (double)((n + 3u) / 4u);
            SchedPlan plan = sched_make_plan_locked(SCHED_OP_MATMUL, (uint64_t)row_blocks, t.work, 1.0 / row_blocks, 1, 0, 0);
            t.target = plan.target;
            int32_t mode = g_sched_mode;
            skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
            if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
            if (plan.target == SCHED_TARGET_CPU) {
                t.cpu_units = (n + 3u) / 4u; t.cpu_elems = (int64_t)nn; t.gpu_elems = 0;
            } else if (plan.target == SCHED_TARGET_GPU) {
                t.cpu_units = 0; t.cpu_elems = 0; t.gpu_elems = (int64_t)nn;
                gpu_ensure_sched_pipes_locked();
            } else {
                uint64_t total_blocks = (n + 3u) / 4u;
                uint64_t cpu_blocks = (uint64_t)((1.0 - plan.gpu_share) * (double)total_blocks + 0.5);
                if (cpu_blocks < 1) cpu_blocks = 1;
                if (cpu_blocks >= total_blocks) cpu_blocks = total_blocks - 1;
                uint64_t cpu_rows = cpu_blocks * 4u;
                if (cpu_rows > n) cpu_rows = n;
                t.cpu_units = cpu_blocks;
                t.cpu_elems = (int64_t)(cpu_rows * n);
                t.gpu_elems = (int64_t)((n - cpu_rows) * n);
                gpu_ensure_sched_pipes_locked();
            }
        }
        t.skipped = skipped;
        t.handles = @[[NSNumber numberWithLong:out_h], [NSNumber numberWithLong:a_h], [NSNumber numberWithLong:b_h]];
        long hs[3] = { out_h, a_h, b_h };
        return sched_spawn_task_locked(t, hs, 3);
    }}
}

// ---------------------------------------------------------------------------
// Scheduler operations: add_f32
// ---------------------------------------------------------------------------

static void sched_add_f32_impl(long out_h, long a_h, long b_h, int async) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_a = 0, n_b = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.add_f32");
        id<MTLBuffer> a = sched_get_buf_locked(a_h, &n_a, "sched.add_f32");
        id<MTLBuffer> b = sched_get_buf_locked(b_h, &n_b, "sched.add_f32");
        if (n_out != n_a || n_out != n_b) flux_sched_fail(@"sched.add_f32 buffer length mismatch");
        if (out_h == a_h || out_h == b_h) flux_sched_fail(@"sched.add_f32 output aliases an input");
        uint64_t n = n_out;
        if (n == 0) { sched_commit_stats_locked(SCHED_TARGET_CPU, 0, 0, 0); return; }
        double work = sched_op_work(SCHED_OP_ADD, n, 0);
        double f_min = 128.0 / (double)n;
        SchedPlan plan = sched_make_plan_locked(SCHED_OP_ADD, n, work, f_min, 1, 0, 0);
        int32_t mode = g_sched_mode;
        int skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
        if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
        if (plan.target == SCHED_TARGET_CPU) {
            int64_t sync_ns = 0;
            long hs[3] = { out_h, a_h, b_h };
            sched_prepare_handles_locked(hs, 3, &sync_ns);
            sched_account_wait_locked(sync_ns);
            double t0 = sched_now_ns();
            uint64_t cpu_n = n;
            CpuAddCtx ctx = { (const float *)a.contents, (const float *)b.contents, (float *)out.contents };
            sched_parallel(cpu_n, 32768, cpu_add_range, &ctx);
            double t1 = sched_now_ns();
            g_sched_last_cpu_ns = (int64_t)(t1 - t0);
            g_sched_last_gpu_ns = 0;
            sched_update_profile_cpu_locked(SCHED_OP_ADD, work, t1 - t0);
            sched_commit_stats_locked(SCHED_TARGET_CPU, n, 0, skipped);
            return;
        }
        if (plan.target == SCHED_TARGET_GPU) {
            gpu_ensure_sched_pipes_locked();
            if (!g_command) {
                g_command = [g_queue commandBuffer];
                g_encoder = nil;
                if (!g_command) flux_gpu_fail(@"failed to create Metal command buffer");
            }
            if (!g_encoder) {
                g_encoder = [g_command computeCommandEncoder];
                if (!g_encoder) flux_gpu_fail(@"failed to create Metal compute encoder");
            }
            int64_t gpu_wait_ns = 0;
            long ghs[3] = { out_h, a_h, b_h };
            sched_prepare_gpu_queue_locked(ghs, 3, &gpu_wait_ns);
            sched_account_wait_locked(gpu_wait_ns);
            sched_encode_add_locked(g_encoder, a, b, out, 0, n);
            [g_pending_handles addObject:[NSNumber numberWithLong:out_h]];
            [g_pending_handles addObject:[NSNumber numberWithLong:a_h]];
            [g_pending_handles addObject:[NSNumber numberWithLong:b_h]];
            g_pending_launches++;
            g_sched_last_cpu_ns = 0;
            g_sched_last_sync_ns = gpu_wait_ns;
            g_sched_last_gpu_ns = 0;
            sched_commit_stats_locked(SCHED_TARGET_GPU, 0, n, 0);
            return;
        }
        // Hybrid: wait prior work, commit GPU range as its own command buffer,
        // run CPU range on the work-stealing pool while the GPU runs, then join.
        int64_t sync_ns = 0;
        long hs[3] = { out_h, a_h, b_h };
        sched_prepare_handles_locked(hs, 3, &sync_ns);
        uint64_t cpu_n = (uint64_t)((1.0 - plan.gpu_share) * (double)n + 0.5);
        cpu_n &= ~63ULL;
        if (cpu_n < 64) cpu_n = 64;
        if (cpu_n > n - 64) cpu_n = n - 64;
        gpu_ensure_sched_pipes_locked();
        double e0 = sched_now_ns();
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        sched_encode_add_locked(enc, a, b, out, cpu_n, n);
        [enc endEncoding];
        [cb commit];
        double e1 = sched_now_ns();
        CpuAddCtx ctx = { (const float *)a.contents, (const float *)b.contents, (float *)out.contents };
        sched_parallel(cpu_n, 32768, cpu_add_range, &ctx);
        double e2 = sched_now_ns();
        [cb waitUntilCompleted];
        double e3 = sched_now_ns();
        if (cb.status != MTLCommandBufferStatusCompleted) {
            flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
        }
        uint64_t gns = cb_gpu_ns(cb);
        g_last_gpu_ns = gns;
        g_sched_last_gpu_ns = (int64_t)gns;
        g_sched_last_cpu_ns = (int64_t)(e2 - e1);
        sync_ns += (int64_t)(e3 - e2);
        sched_account_wait_locked(sync_ns + (int64_t)(e3 - e2 > 0 && e2 < e3 ? 0 : 0));
        (void)e0;
        sched_commit_stats_locked(SCHED_TARGET_HYBRID, cpu_n, n - cpu_n, 0);
        (void)async;
    }}
}

void __flux_sched_add_f32(long out_h, long a_h, long b_h) { sched_add_f32_impl(out_h, a_h, b_h, 0); }
int64_t __flux_sched_add_f32_async(long out_h, long a_h, long b_h) {
    return sched_async_add_impl(out_h, a_h, b_h);
}

// ---------------------------------------------------------------------------
// Scheduler operations: scale_f32
// ---------------------------------------------------------------------------

static void sched_scale_f32_impl(long out_h, long a_h, float alpha, int async) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_a = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.scale_f32");
        id<MTLBuffer> a = sched_get_buf_locked(a_h, &n_a, "sched.scale_f32");
        if (n_out != n_a) flux_sched_fail(@"sched.scale_f32 buffer length mismatch");
        uint64_t n = n_out;
        if (n == 0) { sched_commit_stats_locked(SCHED_TARGET_CPU, 0, 0, 0); return; }
        double work = sched_op_work(SCHED_OP_SCALE, n, 0);
        SchedPlan plan = sched_make_plan_locked(SCHED_OP_SCALE, n, work, 128.0 / (double)n, 1, 0, 0);
        int32_t mode = g_sched_mode;
        int skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
        if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
        if (plan.target == SCHED_TARGET_CPU) {
            int64_t sync_ns = 0;
            long hs[2] = { out_h, a_h };
            sched_prepare_handles_locked(hs, 2, &sync_ns);
            sched_account_wait_locked(sync_ns);
            double t0 = sched_now_ns();
            CpuScaleCtx ctx = { (const float *)a.contents, (float *)out.contents, alpha };
            sched_parallel(n, 32768, cpu_scale_range, &ctx);
            double t1 = sched_now_ns();
            g_sched_last_cpu_ns = (int64_t)(t1 - t0);
            g_sched_last_gpu_ns = 0;
            sched_update_profile_cpu_locked(SCHED_OP_SCALE, work, t1 - t0);
            sched_commit_stats_locked(SCHED_TARGET_CPU, n, 0, skipped);
            return;
        }
        if (plan.target == SCHED_TARGET_GPU) {
            gpu_ensure_sched_pipes_locked();
            if (!g_command) {
                g_command = [g_queue commandBuffer];
                g_encoder = nil;
                if (!g_command) flux_gpu_fail(@"failed to create Metal command buffer");
            }
            if (!g_encoder) {
                g_encoder = [g_command computeCommandEncoder];
                if (!g_encoder) flux_gpu_fail(@"failed to create Metal compute encoder");
            }
            int64_t gpu_wait_ns = 0;
            long ghs[2] = { out_h, a_h };
            sched_prepare_gpu_queue_locked(ghs, 2, &gpu_wait_ns);
            sched_account_wait_locked(gpu_wait_ns);
            sched_encode_scale_locked(g_encoder, a, out, alpha, 0, n);
            [g_pending_handles addObject:[NSNumber numberWithLong:out_h]];
            [g_pending_handles addObject:[NSNumber numberWithLong:a_h]];
            g_pending_launches++;
            g_sched_last_cpu_ns = 0;
            g_sched_last_sync_ns = gpu_wait_ns;
            g_sched_last_gpu_ns = 0;
            sched_commit_stats_locked(SCHED_TARGET_GPU, 0, n, 0);
            return;
        }
        int64_t sync_ns = 0;
        long hs[2] = { out_h, a_h };
        sched_prepare_handles_locked(hs, 2, &sync_ns);
        uint64_t cpu_n = (uint64_t)((1.0 - plan.gpu_share) * (double)n + 0.5);
        cpu_n &= ~63ULL;
        if (cpu_n < 64) cpu_n = 64;
        if (cpu_n > n - 64) cpu_n = n - 64;
        gpu_ensure_sched_pipes_locked();
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        sched_encode_scale_locked(enc, a, out, alpha, cpu_n, n);
        [enc endEncoding];
        [cb commit];
        double e1 = sched_now_ns();
        CpuScaleCtx ctx = { (const float *)a.contents, (float *)out.contents, alpha };
        sched_parallel(cpu_n, 32768, cpu_scale_range, &ctx);
        double e2 = sched_now_ns();
        [cb waitUntilCompleted];
        double e3 = sched_now_ns();
        if (cb.status != MTLCommandBufferStatusCompleted) {
            flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
        }
        uint64_t gns = cb_gpu_ns(cb);
        g_last_gpu_ns = gns;
        g_sched_last_gpu_ns = (int64_t)gns;
        g_sched_last_cpu_ns = (int64_t)(e2 - e1);
        sync_ns += (int64_t)(e3 - e2);
        sched_account_wait_locked(sync_ns);
        sched_commit_stats_locked(SCHED_TARGET_HYBRID, cpu_n, n - cpu_n, 0);
        (void)async;
    }}
}

void __flux_sched_scale_f32(long out_h, long a_h, float alpha) { sched_scale_f32_impl(out_h, a_h, alpha, 0); }
int64_t __flux_sched_scale_f32_async(long out_h, long a_h, float alpha) {
    return sched_async_scale_impl(out_h, a_h, alpha);
}

// ---------------------------------------------------------------------------
// Scheduler operations: stencil_i32
// ---------------------------------------------------------------------------

static void sched_stencil_i32_impl(long out_h, long in_h, uint64_t width, uint64_t height, int async) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_in = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.stencil_i32");
        id<MTLBuffer> in = sched_get_buf_locked(in_h, &n_in, "sched.stencil_i32");
        if (out_h == in_h) flux_sched_fail(@"sched.stencil_i32 output aliases input");
        if (width > 0 && height > UINT64_MAX / width) flux_sched_fail(@"sched.stencil_i32 dimensions overflow");
        uint64_t n = width * height;
        if (n_out != n || n_in != n) flux_sched_fail(@"sched.stencil_i32 buffer length does not match width*height");
        if (n == 0) { sched_commit_stats_locked(SCHED_TARGET_CPU, 0, 0, 0); return; }
        double work = sched_op_work(SCHED_OP_STENCIL, n, 0);
        SchedPlan plan = sched_make_plan_locked(SCHED_OP_STENCIL, height, work, 1.0 / (double)height, 1, 0, 0);
        int32_t mode = g_sched_mode;
        int skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
        if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
        if (plan.target == SCHED_TARGET_CPU) {
            int64_t sync_ns = 0;
            long hs[2] = { out_h, in_h };
            sched_prepare_handles_locked(hs, 2, &sync_ns);
            sched_account_wait_locked(sync_ns);
            double t0 = sched_now_ns();
            CpuStencilCtx ctx = { (const int32_t *)in.contents, (int32_t *)out.contents, width, height, 0 };
            sched_parallel(n, 32768, cpu_stencil_range, &ctx);
            double t1 = sched_now_ns();
            g_sched_last_cpu_ns = (int64_t)(t1 - t0);
            g_sched_last_gpu_ns = 0;
            sched_update_profile_cpu_locked(SCHED_OP_STENCIL, work, t1 - t0);
            sched_commit_stats_locked(SCHED_TARGET_CPU, n, 0, skipped);
            return;
        }
        if (plan.target == SCHED_TARGET_GPU) {
            gpu_ensure_sched_pipes_locked();
            if (!g_command) {
                g_command = [g_queue commandBuffer];
                g_encoder = nil;
                if (!g_command) flux_gpu_fail(@"failed to create Metal command buffer");
            }
            if (!g_encoder) {
                g_encoder = [g_command computeCommandEncoder];
                if (!g_encoder) flux_gpu_fail(@"failed to create Metal compute encoder");
            }
            int64_t gpu_wait_ns = 0;
            long ghs[2] = { out_h, in_h };
            sched_prepare_gpu_queue_locked(ghs, 2, &gpu_wait_ns);
            sched_account_wait_locked(gpu_wait_ns);
            sched_encode_stencil_locked(g_encoder, in, out, width, height, 0, height);
            [g_pending_handles addObject:[NSNumber numberWithLong:out_h]];
            [g_pending_handles addObject:[NSNumber numberWithLong:in_h]];
            g_pending_launches++;
            g_sched_last_cpu_ns = 0;
            g_sched_last_sync_ns = gpu_wait_ns;
            g_sched_last_gpu_ns = 0;
            sched_commit_stats_locked(SCHED_TARGET_GPU, 0, n, 0);
            return;
        }
        int64_t sync_ns = 0;
        long hs[2] = { out_h, in_h };
        sched_prepare_handles_locked(hs, 2, &sync_ns);
        uint64_t cpu_rows = (uint64_t)((1.0 - plan.gpu_share) * (double)height + 0.5);
        if (cpu_rows < 1) cpu_rows = 1;
        if (cpu_rows >= height) cpu_rows = height - 1;
        gpu_ensure_sched_pipes_locked();
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        sched_encode_stencil_locked(enc, in, out, width, height, cpu_rows, height);
        [enc endEncoding];
        [cb commit];
        double e1 = sched_now_ns();
        CpuStencilCtx ctx = { (const int32_t *)in.contents, (int32_t *)out.contents, width, height, 0 };
        sched_parallel(cpu_rows * width, 32768, cpu_stencil_range, &ctx);
        double e2 = sched_now_ns();
        [cb waitUntilCompleted];
        double e3 = sched_now_ns();
        if (cb.status != MTLCommandBufferStatusCompleted) {
            flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
        }
        uint64_t gns = cb_gpu_ns(cb);
        g_last_gpu_ns = gns;
        g_sched_last_gpu_ns = (int64_t)gns;
        g_sched_last_cpu_ns = (int64_t)(e2 - e1);
        sync_ns += (int64_t)(e3 - e2);
        sched_account_wait_locked(sync_ns);
        sched_commit_stats_locked(SCHED_TARGET_HYBRID, cpu_rows * width, (height - cpu_rows) * width, 0);
        (void)async;
    }}
}

void __flux_sched_stencil_i32(long out_h, long in_h, uint64_t width, uint64_t height) {
    sched_stencil_i32_impl(out_h, in_h, width, height, 0);
}
int64_t __flux_sched_stencil_i32_async(long out_h, long in_h, uint64_t width, uint64_t height) {
    return sched_async_stencil_impl(out_h, in_h, width, height);
}

// ---------------------------------------------------------------------------
// Scheduler operations: matmul_f32
// ---------------------------------------------------------------------------

static void sched_matmul_f32_impl(long out_h, long a_h, long b_h, uint64_t n, int async) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n_out = 0, n_a = 0, n_b = 0;
        id<MTLBuffer> out = sched_get_buf_locked(out_h, &n_out, "sched.matmul_f32");
        id<MTLBuffer> a = sched_get_buf_locked(a_h, &n_a, "sched.matmul_f32");
        id<MTLBuffer> b = sched_get_buf_locked(b_h, &n_b, "sched.matmul_f32");
        if (n > 0 && n > UINT64_MAX / n) flux_sched_fail(@"sched.matmul_f32 dimension overflow");
        uint64_t nn = n * n;
        if (n_out != nn || n_a != nn || n_b != nn) flux_sched_fail(@"sched.matmul_f32 buffers must have exactly n*n elements");
        if (out_h == a_h || out_h == b_h) flux_sched_fail(@"sched.matmul_f32 output aliases an input");
        if (n == 0) { sched_commit_stats_locked(SCHED_TARGET_CPU, 0, 0, 0); return; }
        double work = sched_op_work(SCHED_OP_MATMUL, nn, n);
        double row_blocks = (double)((n + 3u) / 4u);
        SchedPlan plan = sched_make_plan_locked(SCHED_OP_MATMUL, (uint64_t)row_blocks, work, 1.0 / row_blocks, 1, 0, 0);
        int32_t mode = g_sched_mode;
        int skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
        if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
        if (plan.target == SCHED_TARGET_CPU) {
            int64_t sync_ns = 0;
            long hs[3] = { out_h, a_h, b_h };
            sched_prepare_handles_locked(hs, 3, &sync_ns);
            sched_account_wait_locked(sync_ns);
            double t0 = sched_now_ns();
            CpuMatmulCtx ctx = { (const float *)a.contents, (const float *)b.contents, (float *)out.contents, n, 0 };
            sched_parallel((n + 3u) / 4u, 1, cpu_matmul_blocks_range, &ctx);
            double t1 = sched_now_ns();
            g_sched_last_cpu_ns = (int64_t)(t1 - t0);
            g_sched_last_gpu_ns = 0;
            sched_update_profile_cpu_locked(SCHED_OP_MATMUL, work, t1 - t0);
            sched_commit_stats_locked(SCHED_TARGET_CPU, nn, 0, skipped);
            return;
        }
        if (plan.target == SCHED_TARGET_GPU) {
            gpu_ensure_sched_pipes_locked();
            if (!g_command) {
                g_command = [g_queue commandBuffer];
                g_encoder = nil;
                if (!g_command) flux_gpu_fail(@"failed to create Metal command buffer");
            }
            if (!g_encoder) {
                g_encoder = [g_command computeCommandEncoder];
                if (!g_encoder) flux_gpu_fail(@"failed to create Metal compute encoder");
            }
            int64_t gpu_wait_ns = 0;
            long ghs[3] = { out_h, a_h, b_h };
            sched_prepare_gpu_queue_locked(ghs, 3, &gpu_wait_ns);
            sched_account_wait_locked(gpu_wait_ns);
            sched_encode_matmul_locked(g_encoder, a, b, out, n, 0, n);
            [g_pending_handles addObject:[NSNumber numberWithLong:out_h]];
            [g_pending_handles addObject:[NSNumber numberWithLong:a_h]];
            [g_pending_handles addObject:[NSNumber numberWithLong:b_h]];
            g_pending_launches++;
            g_sched_last_cpu_ns = 0;
            g_sched_last_sync_ns = gpu_wait_ns;
            g_sched_last_gpu_ns = 0;
            sched_commit_stats_locked(SCHED_TARGET_GPU, 0, nn, 0);
            return;
        }
        int64_t sync_ns = 0;
        long hs[3] = { out_h, a_h, b_h };
        sched_prepare_handles_locked(hs, 3, &sync_ns);
        uint64_t total_blocks = (n + 3u) / 4u;
        uint64_t cpu_blocks = (uint64_t)((1.0 - plan.gpu_share) * (double)total_blocks + 0.5);
        if (cpu_blocks < 1) cpu_blocks = 1;
        if (cpu_blocks >= total_blocks) cpu_blocks = total_blocks - 1;
        uint64_t cpu_rows = cpu_blocks * 4u;
        if (cpu_rows > n) cpu_rows = n;
        gpu_ensure_sched_pipes_locked();
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        sched_encode_matmul_locked(enc, a, b, out, n, cpu_rows, n);
        [enc endEncoding];
        [cb commit];
        double e1 = sched_now_ns();
        CpuMatmulCtx ctx = { (const float *)a.contents, (const float *)b.contents, (float *)out.contents, n, 0 };
        sched_parallel(cpu_blocks, 1, cpu_matmul_blocks_range, &ctx);
        double e2 = sched_now_ns();
        [cb waitUntilCompleted];
        double e3 = sched_now_ns();
        if (cb.status != MTLCommandBufferStatusCompleted) {
            flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
        }
        uint64_t gns = cb_gpu_ns(cb);
        g_last_gpu_ns = gns;
        g_sched_last_gpu_ns = (int64_t)gns;
        g_sched_last_cpu_ns = (int64_t)(e2 - e1);
        sync_ns += (int64_t)(e3 - e2);
        sched_account_wait_locked(sync_ns);
        sched_commit_stats_locked(SCHED_TARGET_HYBRID, cpu_rows * n, (n - cpu_rows) * n, 0);
        (void)async;
    }}
}

void __flux_sched_matmul_f32(long out_h, long a_h, long b_h, uint64_t n) {
    sched_matmul_f32_impl(out_h, a_h, b_h, n, 0);
}
int64_t __flux_sched_matmul_f32_async(long out_h, long a_h, long b_h, uint64_t n) {
    return sched_async_matmul_impl(out_h, a_h, b_h, n);
}

// ---------------------------------------------------------------------------
// Scheduler operations: reduce_i32
// ---------------------------------------------------------------------------

int64_t __flux_sched_reduce_i32(long a_h) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        uint64_t n = 0;
        id<MTLBuffer> a = sched_get_buf_locked(a_h, &n, "sched.reduce_i32");
        if (n == 0) { sched_commit_stats_locked(SCHED_TARGET_CPU, 0, 0, 0); return 0; }
        double work = sched_op_work(SCHED_OP_REDUCE, n, 0);
        SchedPlan plan = sched_make_plan_locked(SCHED_OP_REDUCE, n, work, 128.0 / (double)n, 1, 0, 0);
        int32_t mode = g_sched_mode;
        int skipped = (mode == SCHED_MODE_AUTO && plan.target == SCHED_TARGET_CPU && sched_gpu_present_locked()) ? 1 : 0;
        if (mode == SCHED_MODE_GPU && plan.target == SCHED_TARGET_CPU) skipped = 1;
        if (plan.target == SCHED_TARGET_CPU) {
            int64_t sync_ns = 0;
            long hs[1] = { a_h };
            sched_prepare_handles_locked(hs, 1, &sync_ns);
            sched_account_wait_locked(sync_ns);
            double t0 = sched_now_ns();
            _Atomic uint32_t acc = 0;
            CpuReduceCtx ctx = { (const int32_t *)a.contents, &acc };
            sched_parallel(n, 32768, cpu_reduce_range, &ctx);
            double t1 = sched_now_ns();
            uint32_t sum = atomic_load_explicit(&acc, memory_order_relaxed);
            g_sched_last_cpu_ns = (int64_t)(t1 - t0);
            g_sched_last_gpu_ns = 0;
            sched_update_profile_cpu_locked(SCHED_OP_REDUCE, work, t1 - t0);
            sched_commit_stats_locked(SCHED_TARGET_CPU, n, 0, skipped);
            return (int64_t)(int32_t)sum;
        }
        if (plan.target == SCHED_TARGET_GPU) {
            int64_t sync_ns = 0;
            long hs[1] = { a_h };
            sched_prepare_handles_locked(hs, 1, &sync_ns);
            gpu_ensure_sched_pipes_locked();
            sched_ensure_scratch_locked();
            double t0 = sched_now_ns();
            id<MTLCommandBuffer> cb = [g_queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            sched_encode_reduce_locked(enc, a, 0, n);
            [enc endEncoding];
            [cb commit];
            [cb waitUntilCompleted];
            double t1 = sched_now_ns();
            if (cb.status != MTLCommandBufferStatusCompleted) {
                flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
            }
            uint64_t gns = cb_gpu_ns(cb);
            g_last_gpu_ns = gns;
            g_sched_last_gpu_ns = (int64_t)gns;
            g_sched_last_cpu_ns = 0;
            sync_ns += (int64_t)(t1 - t0);
            sched_account_wait_locked(sync_ns);
            g_model.unified = g_device.hasUnifiedMemory ? 1 : 0;
            uint32_t sum = *(uint32_t *)g_sched_reduce_out_buf.contents;
            sched_update_profile_gpu_locked(SCHED_OP_REDUCE, work, (double)gns > 0 ? (double)gns : (t1 - t0));
            sched_commit_stats_locked(SCHED_TARGET_GPU, 0, n, 0);
            return (int64_t)(int32_t)sum;
        }
        // Hybrid reduction: split the index range, run CPU and GPU partial sums
        // concurrently, then combine modulo 2^32 (order-independent).
        int64_t sync_ns = 0;
        long hs[1] = { a_h };
        sched_prepare_handles_locked(hs, 1, &sync_ns);
        uint64_t cpu_n = (uint64_t)((1.0 - plan.gpu_share) * (double)n + 0.5);
        cpu_n &= ~63ULL;
        if (cpu_n < 64) cpu_n = 64;
        if (cpu_n > n - 64) cpu_n = n - 64;
        gpu_ensure_sched_pipes_locked();
        sched_ensure_scratch_locked();
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        sched_encode_reduce_locked(enc, a, cpu_n, n);
        [enc endEncoding];
        [cb commit];
        double e1 = sched_now_ns();
        _Atomic uint32_t acc = 0;
        CpuReduceCtx ctx = { (const int32_t *)a.contents, &acc };
        sched_parallel(cpu_n, 32768, cpu_reduce_range, &ctx);
        double e2 = sched_now_ns();
        [cb waitUntilCompleted];
        double e3 = sched_now_ns();
        if (cb.status != MTLCommandBufferStatusCompleted) {
            flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
        }
        uint64_t gns = cb_gpu_ns(cb);
        g_last_gpu_ns = gns;
        g_sched_last_gpu_ns = (int64_t)gns;
        g_sched_last_cpu_ns = (int64_t)(e2 - e1);
        sync_ns += (int64_t)(e3 - e2);
        sched_account_wait_locked(sync_ns);
        uint32_t cpu_sum = atomic_load_explicit(&acc, memory_order_relaxed);
        uint32_t gpu_sum = *(uint32_t *)g_sched_reduce_out_buf.contents;
        sched_commit_stats_locked(SCHED_TARGET_HYBRID, cpu_n, n - cpu_n, 0);
        return (int64_t)(int32_t)(cpu_sum + gpu_sum);
    }}
}

// ---------------------------------------------------------------------------
// Scheduler public controls and telemetry
// ---------------------------------------------------------------------------

void __flux_sched_set_mode(int32_t mode) {
    @synchronized ([NSObject class]) {
        if (mode < SCHED_MODE_AUTO || mode > SCHED_MODE_HYBRID) {
            flux_sched_fail(@"sched.set_mode expects 0 (auto), 1 (cpu), 2 (gpu), or 3 (hybrid)");
            return;
        }
        g_sched_mode = mode;
    }
}

int32_t __flux_sched_get_mode(void) {
    @synchronized ([NSObject class]) { return g_sched_mode; }
}

int32_t __flux_sched_available(void) {
    if (sched_gpu_disabled_env()) return 0;
    @autoreleasepool {
        gpu_probe_device();
        return g_probe_has_device ? 1 : 0;
    }
}

void __flux_sched_calibrate(void) {
    @autoreleasepool { @synchronized ([NSObject class]) {
        sched_calibrate_locked();
    }}
}

void __flux_sched_set_memory_budget(int64_t bytes) {
    @synchronized ([NSObject class]) {
        g_sched_mem_budget = bytes > 0 ? bytes : 0;
    }
}

int32_t __flux_sched_memory_pressure(void) {
    @synchronized ([NSObject class]) {
        return sched_memory_pressure_locked() ? 1 : 0;
    }
}

void __flux_sched_set_latency_mode(int32_t on) {
    @synchronized ([NSObject class]) { g_sched_latency_mode = on != 0 ? 1 : 0; }
}

int32_t __flux_sched_latency_mode(void) {
    @synchronized ([NSObject class]) { return g_sched_latency_mode; }
}

int32_t __flux_sched_last_target(void) {
    @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_sched_last_target; }
}
int64_t __flux_sched_last_cpu_elems(void) {
    @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_sched_last_cpu_elems; }
}
int64_t __flux_sched_last_gpu_elems(void) {
    @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_sched_last_gpu_elems; }
}
int64_t __flux_sched_last_cpu_ns(void) {
    @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_sched_last_cpu_ns; }
}
int64_t __flux_sched_last_gpu_ns(void) {
    @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_sched_last_gpu_ns; }
}
int64_t __flux_sched_last_sync_ns(void) {
    @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_sched_last_sync_ns; }
}
int64_t __flux_sched_last_transfer_bytes(void) {
    @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_sched_last_transfer_bytes; }
}

void __flux_sched_stats_reset(void) {
    @synchronized ([NSObject class]) {
        g_stats_cpu_jobs = 0;
        g_stats_gpu_jobs = 0;
        g_stats_hybrid_jobs = 0;
        g_stats_skipped_gpu = 0;
        g_stats_copies_bytes = 0;
        g_stats_syncs = 0;
        g_stats_sync_ns = 0;
    }
}
int64_t __flux_sched_stats_cpu_jobs(void) { @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_stats_cpu_jobs; } }
int64_t __flux_sched_stats_gpu_jobs(void) { @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_stats_gpu_jobs; } }
int64_t __flux_sched_stats_hybrid_jobs(void) { @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_stats_hybrid_jobs; } }
int64_t __flux_sched_stats_skipped_gpu(void) { @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_stats_skipped_gpu; } }
int64_t __flux_sched_stats_copies_bytes(void) { @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_stats_copies_bytes; } }
int64_t __flux_sched_stats_syncs(void) { @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_stats_syncs; } }
int64_t __flux_sched_stats_sync_ns(void) { @synchronized ([NSObject class]) { sched_collect_tasks_locked(); return g_stats_sync_ns; } }

int64_t __flux_sched_cpu_bw_mbps(void) {
    @synchronized ([NSObject class]) { return (int64_t)g_model.cpu_bw_mbps; }
}
int64_t __flux_sched_gpu_bw_mbps(void) {
    @synchronized ([NSObject class]) { return (int64_t)g_model.gpu_bw_mbps; }
}
int64_t __flux_sched_gpu_launch_ns(void) {
    @synchronized ([NSObject class]) { return (int64_t)g_model.gpu_launch_ns; }
}

int32_t __flux_sched_wait(int64_t token) {
    if (token == 0) return 1;
    if (token < 0) return 0;
    @autoreleasepool {
        FluxSchedTask *t = nil;
        @synchronized ([NSObject class]) { t = sched_task_decode_locked(token); }
        if (!t) return 0;
        sched_wait_task_finished(t);
        @synchronized ([NSObject class]) { sched_collect_tasks_locked(); }
        return atomic_load_explicit(&t->at->failed, memory_order_relaxed) ? 0 : 1;
    }
}

int32_t __flux_sched_done(int64_t token) {
    if (token == 0) return 1;
    if (token < 0) return 0;
    @synchronized ([NSObject class]) {
        FluxSchedTask *t = sched_task_decode_locked(token);
        if (!t) return 0;
        int fin = atomic_load_explicit(&t->at->finished, memory_order_acquire);
        if (fin) sched_collect_tasks_locked();
        return (fin && !atomic_load_explicit(&t->at->failed, memory_order_relaxed)) ? 1 : 0;
    }
}

int32_t __flux_sched_task_target(int64_t token) {
    if (token == 0) return __flux_sched_last_target();
    @synchronized ([NSObject class]) {
        FluxSchedTask *t = sched_task_decode_locked(token);
        return t ? t.target : -1;
    }
}

int64_t __flux_sched_task_gpu_ns(int64_t token) {
    if (token == 0) return 0;
    @synchronized ([NSObject class]) {
        FluxSchedTask *t = sched_task_decode_locked(token);
        if (!t) return 0;
        return atomic_load_explicit(&t->at->gpu_ns, memory_order_relaxed);
    }
}

// ---------------------------------------------------------------------------
// Unified backend interface: device discovery, capabilities and selection
// ---------------------------------------------------------------------------

static int64_t flux_metal_device_count_impl(void) {
    if (sched_gpu_disabled_env()) return 0;
    @autoreleasepool {
        NSArray<id<MTLDevice>> *devs = MTLCopyAllDevices();
        if (devs && devs.count > 0) return (int64_t)devs.count;
        return MTLCreateSystemDefaultDevice() != nil ? 1 : 0;
    }
}

static int32_t flux_metal_select_device(int64_t index) {
    if (sched_gpu_disabled_env()) return 0;
    @autoreleasepool {
        @synchronized ([NSObject class]) {
            int64_t count = flux_metal_device_count_impl();
            if (index < 0 || index >= count) return 0;
            if (g_device && index != g_selected_device_index) return 0;
            g_selected_device_index = index;
            g_probe_done = 1;
            g_probe_has_device = 1;
            return 1;
        }
    }
}

static int64_t flux_metal_device_index(void) {
    if (flux_metal_device_count_impl() <= 0) return -1;
    @synchronized ([NSObject class]) { return g_selected_device_index; }
}

static int flux_metal_caps(FluxGpuCaps *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    out->selected_device = -1;
    if (sched_gpu_disabled_env()) return 0;
    @autoreleasepool {
        @synchronized ([NSObject class]) {
            gpu_probe_device();
            if (!g_probe_has_device) return 0;
            id<MTLDevice> dev = g_device ? g_device : flux_metal_pick_device(g_selected_device_index);
            if (!dev) return 0;
            out->available = 1;
            out->device_count = flux_metal_device_count_impl();
            out->selected_device = g_selected_device_index;
            out->unified_memory = dev.hasUnifiedMemory ? 1 : 0;
            MTLSize max_tg = dev.maxThreadsPerThreadgroup;
            out->max_threads_per_group = (int64_t)max_tg.width;
            out->max_threads_dim[0] = (int64_t)max_tg.width;
            out->max_threads_dim[1] = (int64_t)max_tg.height;
            out->max_threads_dim[2] = (int64_t)max_tg.depth;
            out->max_shared_bytes = (int64_t)dev.maxThreadgroupMemoryLength;
            out->subgroup_size = 32;
            if (g_pipelines && g_pipelines.count > 0) {
                id<MTLComputePipelineState> pso = g_pipelines[0];
                if (pso.threadExecutionWidth > 0) out->subgroup_size = (int64_t)pso.threadExecutionWidth;
            }
            out->global_bytes = (int64_t)dev.recommendedMaxWorkingSetSize;
            out->multiprocessor_count = 0;
            const char *name = dev.name ? dev.name.UTF8String : "Metal GPU";
            if (name) {
                strncpy(out->device_name, name, sizeof(out->device_name) - 1);
                out->device_name[sizeof(out->device_name) - 1] = '\0';
            }
            return 1;
        }
    }
}

static void flux_metal_cleanup(void) {
    if (sched_gpu_disabled_env()) return;
    @autoreleasepool {
        @synchronized ([NSObject class]) {
            if (!g_device) return;
            gpu_sync_locked();
            gpu_discard_cached_buffers_locked();
            if (g_pending_handles) [g_pending_handles removeAllObjects];
            g_pending_launches = 0;
            if (!g_command && g_encoder == nil) return;
            g_encoder = nil;
            g_command = nil;
        }
    }
}

static int flux_metal_ops_available(void) {
    return __flux_gpu_available() != 0 ? 1 : 0;
}

static void flux_metal_init_binary(const uint8_t *data, uint64_t len, int count) {
    (void)data; (void)len; (void)count;
    flux_gpu_fail(@"Metal backend expects MSL source kernels, not binary data");
}

static const FluxSchedOps flux_metal_sched_ops = {
    .add_f32 = flux_metal_sched_add_f32,
    .add_f32_async = flux_metal_sched_add_f32_async,
    .scale_f32 = flux_metal_sched_scale_f32,
    .scale_f32_async = flux_metal_sched_scale_f32_async,
    .stencil_i32 = flux_metal_sched_stencil_i32,
    .stencil_i32_async = flux_metal_sched_stencil_i32_async,
    .matmul_f32 = flux_metal_sched_matmul_f32,
    .matmul_f32_async = flux_metal_sched_matmul_f32_async,
    .reduce_i32 = flux_metal_sched_reduce_i32,
    .set_mode = flux_metal_sched_set_mode,
    .get_mode = flux_metal_sched_get_mode,
    .available = flux_metal_sched_available,
    .calibrate = flux_metal_sched_calibrate,
    .set_memory_budget = flux_metal_sched_set_memory_budget,
    .memory_pressure = flux_metal_sched_memory_pressure,
    .set_latency_mode = flux_metal_sched_set_latency_mode,
    .latency_mode = flux_metal_sched_latency_mode,
    .last_target = flux_metal_sched_last_target,
    .last_cpu_elems = flux_metal_sched_last_cpu_elems,
    .last_gpu_elems = flux_metal_sched_last_gpu_elems,
    .last_cpu_ns = flux_metal_sched_last_cpu_ns,
    .last_gpu_ns = flux_metal_sched_last_gpu_ns,
    .last_sync_ns = flux_metal_sched_last_sync_ns,
    .last_transfer_bytes = flux_metal_sched_last_transfer_bytes,
    .stats_reset = flux_metal_sched_stats_reset,
    .stats_cpu_jobs = flux_metal_sched_stats_cpu_jobs,
    .stats_gpu_jobs = flux_metal_sched_stats_gpu_jobs,
    .stats_hybrid_jobs = flux_metal_sched_stats_hybrid_jobs,
    .stats_skipped_gpu = flux_metal_sched_stats_skipped_gpu,
    .stats_copies_bytes = flux_metal_sched_stats_copies_bytes,
    .stats_syncs = flux_metal_sched_stats_syncs,
    .stats_sync_ns = flux_metal_sched_stats_sync_ns,
    .cpu_bw_mbps = flux_metal_sched_cpu_bw_mbps,
    .gpu_bw_mbps = flux_metal_sched_gpu_bw_mbps,
    .gpu_launch_ns = flux_metal_sched_gpu_launch_ns,
    .wait = flux_metal_sched_wait,
    .done = flux_metal_sched_done,
    .task_target = flux_metal_sched_task_target,
    .task_gpu_ns = flux_metal_sched_task_gpu_ns,
};

const FluxGpuBackendOps flux_gpu_backend_metal_ops = {
    .kind = FLUX_GPU_BACKEND_METAL,
    .name = "metal",
    .available = flux_metal_ops_available,
    .device_count = flux_metal_device_count_impl,
    .select_device = flux_metal_select_device,
    .device_index = flux_metal_device_index,
    .caps = flux_metal_caps,
    .init_text = flux_metal_gpu_init,
    .init_binary = flux_metal_init_binary,
    .alloc = flux_metal_gpu_alloc,
    .free = flux_metal_gpu_free,
    .fill_f32 = flux_metal_gpu_fill_f32,
    .fill_f64 = flux_metal_gpu_fill_f64,
    .fill_i32 = flux_metal_gpu_fill_i32,
    .fill_u32 = flux_metal_gpu_fill_u32,
    .read_f32 = flux_metal_gpu_read_f32,
    .read_f64 = flux_metal_gpu_read_f64,
    .read_i32 = flux_metal_gpu_read_i32,
    .read_u32 = flux_metal_gpu_read_u32,
    .write_f32 = flux_metal_gpu_write_f32,
    .write_f64 = flux_metal_gpu_write_f64,
    .write_i32 = flux_metal_gpu_write_i32,
    .write_u32 = flux_metal_gpu_write_u32,
    .upload = flux_metal_gpu_upload,
    .download = flux_metal_gpu_download,
    .launch = flux_metal_gpu_launch,
    .sync = flux_metal_gpu_sync,
    .submit = flux_metal_gpu_submit,
    .future_wait = flux_metal_gpu_future_wait,
    .future_done = flux_metal_gpu_future_done,
    .future_gpu_ns = flux_metal_gpu_future_gpu_ns,
    .last_gpu_ns = flux_metal_gpu_last_gpu_ns,
    .bytes = flux_metal_gpu_bytes,
    .cleanup = flux_metal_cleanup,
    .sched_ops = &flux_metal_sched_ops,
};
