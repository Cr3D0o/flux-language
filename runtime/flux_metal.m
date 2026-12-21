// FLUX Metal runtime bridge. Compiles MSL kernels at runtime through the Metal
// framework and runs them on the real system GPU.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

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
static id<MTLCommandBuffer> g_command = nil;
static id<MTLComputeCommandEncoder> g_encoder = nil;
static uint64_t g_last_gpu_ns = 0;
static int g_ready = 0;

#define FLUX_GPU_CACHE_MAX_BYTES (64ULL * 1024ULL * 1024ULL)
#define FLUX_GPU_CACHE_MAX_PER_SIZE 4
#define FLUX_GPU_CACHE_MAX_KEYS 64
#define FLUX_GPU_MAX_SLOTS 0xFFFFFFFEULL

static void flux_gpu_fail(NSString *msg) {
    fprintf(stderr, "FLUX GPU error: %s\n", msg.UTF8String);
    fflush(stderr);
    // A broken Metal pipeline or command buffer invalidates all later GPU
    // work. Stop the process instead of returning zeroed buffers.
    exit(1);
}

// Creates the device, command queue, and buffer tables without requiring any
// kernels. Programs that only allocate/read/write GPU buffers never call
// __flux_gpu_init, so allocation may lazily initialize this base state.
static int gpu_ensure_base(void) {
    if (!g_device) g_device = MTLCreateSystemDefaultDevice();
    if (!g_device) {
        flux_gpu_fail(@"no Metal device is available");
        return 0;
    }
    if (!g_queue) g_queue = [g_device newCommandQueue];
    if (!g_buffers) g_buffers = [NSMutableArray array];
    if (!g_buffer_counts) g_buffer_counts = [NSMutableArray array];
    if (!g_buffer_gens) g_buffer_gens = [NSMutableArray array];
    if (!g_free_slots) g_free_slots = [NSMutableArray array];
    if (!g_buffer_cache) g_buffer_cache = [NSMutableDictionary dictionary];
    if (!g_queue || !g_buffers || !g_buffer_counts || !g_buffer_gens || !g_free_slots || !g_buffer_cache) {
        flux_gpu_fail(@"failed to create Metal command queue");
        return 0;
    }
    return 1;
}

void __flux_gpu_init(const char *source, int count) {
    @autoreleasepool {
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

static void gpu_sync_locked(void) {
    if (!g_command) return;
    id<MTLCommandBuffer> cb = g_command;
    g_command = nil;
    if (g_encoder) {
        [g_encoder endEncoding];
        g_encoder = nil;
    }
    [cb commit];
    [cb waitUntilCompleted];
    if (cb.status != MTLCommandBufferStatusCompleted) {
        flux_gpu_fail(cb.error ? cb.error.localizedDescription : @"Metal command buffer failed");
    }
    CFTimeInterval gpu_start = cb.GPUStartTime;
    CFTimeInterval gpu_end = cb.GPUEndTime;
    if (gpu_end >= gpu_start && gpu_start > 0) {
        g_last_gpu_ns = (uint64_t)((gpu_end - gpu_start) * 1e9);
    } else {
        g_last_gpu_ns = 0;
    }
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

long __flux_gpu_alloc(uint64_t count, uint64_t elem_size) {
    @autoreleasepool {
        if (!g_ready && g_pipelines != nil) {
            // Initialization failed (failures exit, so this is defensive).
            flux_gpu_fail(@"GPU runtime is not initialized");
            return 0;
        }
        if (!g_ready) {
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
        return (long)(((uint64_t)gen << 32) | (uint64_t)(idx + 1));
    }
}

void __flux_gpu_free(long handle) {
    if (handle <= 0 || !g_buffers || !gpu_decode_handle(handle, NULL)) {
        flux_gpu_fail(@"invalid GPU buffer handle in free");
        return;
    }
    // A pending command buffer may still reference the buffer, so wait for
    // queued work first. Then clear the slot (invalidating this generation)
    // and either cache the buffer by exact length or release it immediately.
    @synchronized ([NSObject class]) {
        gpu_sync_locked();
    }
    NSUInteger idx;
    if (!gpu_decode_handle(handle, &idx)) {
        flux_gpu_fail(@"invalid GPU buffer handle in free");
        return;
    }
    id<MTLBuffer> buf = (id<MTLBuffer>)g_buffers[idx];
    g_buffers[idx] = [NSNull null];
    g_buffer_counts[idx] = @0;
    [g_free_slots addObject:[NSNumber numberWithUnsignedInteger:idx]];
    gpu_cache_put(buf);
}

static void *gpu_contents(long handle) {
    @synchronized ([NSObject class]) {
        gpu_sync_locked();
    }
    id<MTLBuffer> buf = gpu_buffer(handle);
    if (!buf || (id)buf == [NSNull null]) {
        flux_gpu_fail(@"invalid GPU buffer handle");
        return NULL;
    }
    return buf.contents;
}

// Host access functions synchronize pending GPU work, then access the shared
// MTLBuffer directly. On Apple Silicon this is unified memory: no copy is made.
// All indices are checked against the element count stored at allocation.
void __flux_gpu_fill_f32(long handle, uint64_t count, float value) {
    if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
    float *p = (float *)gpu_contents(handle);
    if (!p) return;
    for (uint64_t i = 0; i < count; i++) p[i] = value;
}
void __flux_gpu_fill_f64(long handle, uint64_t count, double value) {
    if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
    double *p = (double *)gpu_contents(handle);
    if (!p) return;
    for (uint64_t i = 0; i < count; i++) p[i] = value;
}
void __flux_gpu_fill_i32(long handle, uint64_t count, int32_t value) {
    if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
    int32_t *p = (int32_t *)gpu_contents(handle);
    if (!p) return;
    for (uint64_t i = 0; i < count; i++) p[i] = value;
}
void __flux_gpu_fill_u32(long handle, uint64_t count, uint32_t value) {
    if (count > gpu_buffer_count(handle)) flux_gpu_fail(@"GPU fill out of bounds");
    uint32_t *p = (uint32_t *)gpu_contents(handle);
    if (!p) return;
    for (uint64_t i = 0; i < count; i++) p[i] = value;
}
float __flux_gpu_read_f32(long handle, uint64_t index) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    float *p = (float *)gpu_contents(handle);
    return p ? p[index] : 0.0f;
}
double __flux_gpu_read_f64(long handle, uint64_t index) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    double *p = (double *)gpu_contents(handle);
    return p ? p[index] : 0.0;
}
int32_t __flux_gpu_read_i32(long handle, uint64_t index) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    int32_t *p = (int32_t *)gpu_contents(handle);
    return p ? p[index] : 0;
}
uint32_t __flux_gpu_read_u32(long handle, uint64_t index) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    uint32_t *p = (uint32_t *)gpu_contents(handle);
    return p ? p[index] : 0;
}
void __flux_gpu_write_f32(long handle, uint64_t index, float value) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    float *p = (float *)gpu_contents(handle);
    if (p) p[index] = value;
}
void __flux_gpu_write_f64(long handle, uint64_t index, double value) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    double *p = (double *)gpu_contents(handle);
    if (p) p[index] = value;
}
void __flux_gpu_write_i32(long handle, uint64_t index, int32_t value) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    int32_t *p = (int32_t *)gpu_contents(handle);
    if (p) p[index] = value;
}
void __flux_gpu_write_u32(long handle, uint64_t index, uint32_t value) {
    if (index >= gpu_buffer_count(handle)) flux_gpu_fail(@"GPU buffer index out of bounds");
    uint32_t *p = (uint32_t *)gpu_contents(handle);
    if (p) p[index] = value;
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
        // buffer. Ending it only at sync keeps command batching cheap and
        // preserves submission order across kernels.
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
        }
        for (int i = 0; i < nslots; i++) {
            uint64_t v = slots[i];
            [enc setBytes:&v length:sizeof(v) atIndex:(NSUInteger)(nbufs + i)];
        }
        [enc dispatchThreads:MTLSizeMake((NSUInteger)total, 1, 1)
        threadsPerThreadgroup:MTLSizeMake((NSUInteger)g, 1, 1)];
      }
    }
}

void __flux_gpu_sync(void) {
    @synchronized ([NSObject class]) {
        if (g_ready) gpu_sync_locked();
    }
}

long __flux_gpu_available(void) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        return dev != nil ? 1 : 0;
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
