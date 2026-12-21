// Native Objective-C + Metal reference for the FLUX GPU sprite rendering workload.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>

static double now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
}

static const char *kSource =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"kernel void init_positions(device float* pos [[buffer(0)]], constant ulong& n_sprites [[buffer(1)]], uint gid [[thread_position_in_grid]]) {\n"
"    if (gid < n_sprites) {\n"
"        pos[gid * 2] = 40.0f + (float)((gid * 97u) % 1840u);\n"
"        pos[gid * 2 + 1] = 30.0f + (float)((gid * 53u) % 1020u);\n"
"    }\n"
"}\n"
"kernel void render_sprites(device const float* pos [[buffer(0)]], device float* out [[buffer(1)]], constant ulong& n_pix [[buffer(2)]], constant ulong& n_sprites [[buffer(3)]], constant ulong& width [[buffer(4)]], constant ulong& height [[buffer(5)]], uint gid [[thread_position_in_grid]]) {\n"
"    if (gid >= n_pix) return;\n"
"    float px = (float)(gid % width);\n"
"    float py = (float)(gid / width);\n"
"    float acc = 0.0f;\n"
"    for (ulong j = 0; j < n_sprites; ++j) {\n"
"        float dx = px - pos[j * 2];\n"
"        float dy = py - pos[j * 2 + 1];\n"
"        float d2 = dx * dx + dy * dy;\n"
"        if (d2 < 4096.0f) {\n"
"            acc = acc + 1.0f / (1.0f + d2);\n"
"        }\n"
"    }\n"
"    out[gid] = acc;\n"
"}\n";

static id<MTLComputePipelineState> make_pso(id<MTLLibrary> lib, NSString *name) {
    id<MTLFunction> fn = [lib newFunctionWithName:name];
    if (!fn) { fprintf(stderr, "missing function %s\n", name.UTF8String); exit(1); }
    NSError *err = nil;
    id<MTLComputePipelineState> ps = [lib.device newComputePipelineStateWithFunction:fn error:&err];
    if (!ps) { fprintf(stderr, "pipeline error: %s\n", err ? err.localizedDescription.UTF8String : "unknown"); exit(1); }
    return ps;
}

int main(void) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) { fprintf(stderr, "no Metal device\n"); return 1; }
        id<MTLCommandQueue> q = [dev newCommandQueue];
        NSError *err = nil;
        double setup0 = now_ns();
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:kSource] options:nil error:&err];
        if (!lib) { fprintf(stderr, "shader compile error: %s\n", err ? err.localizedDescription.UTF8String : "unknown"); return 1; }
        id<MTLComputePipelineState> pInit = make_pso(lib, @"init_positions");
        id<MTLComputePipelineState> pRender = make_pso(lib, @"render_sprites");
        const uint64_t width = 1920, height = 1080, n_pix = width * height, n_sprites = 64, iters = 10;
        id<MTLBuffer> pos = [dev newBufferWithLength:n_sprites * 2 * sizeof(float) options:MTLResourceStorageModeShared];
        id<MTLBuffer> out = [dev newBufferWithLength:n_pix * sizeof(float) options:MTLResourceStorageModeShared];
        if (!pos || !out) { fprintf(stderr, "buffer allocation failed\n"); return 1; }
        NSUInteger tg = pRender.maxTotalThreadsPerThreadgroup < 256 ? pRender.maxTotalThreadsPerThreadgroup : 256;

        id<MTLCommandBuffer> cb0 = [q commandBuffer];
        id<MTLComputeCommandEncoder> enc0 = [cb0 computeCommandEncoder];
        [enc0 setComputePipelineState:pInit];
        [enc0 setBuffer:pos offset:0 atIndex:0];
        [enc0 setBytes:&n_sprites length:sizeof(n_sprites) atIndex:1];
        [enc0 dispatchThreads:MTLSizeMake(128, 1, 1) threadsPerThreadgroup:MTLSizeMake(128, 1, 1)];
        [enc0 setComputePipelineState:pRender];
        [enc0 setBuffer:pos offset:0 atIndex:0];
        [enc0 setBuffer:out offset:0 atIndex:1];
        [enc0 setBytes:&n_pix length:sizeof(n_pix) atIndex:2];
        [enc0 setBytes:&n_sprites length:sizeof(n_sprites) atIndex:3];
        [enc0 setBytes:&width length:sizeof(width) atIndex:4];
        [enc0 setBytes:&height length:sizeof(height) atIndex:5];
        [enc0 dispatchThreads:MTLSizeMake(n_pix, 1, 1) threadsPerThreadgroup:MTLSizeMake(tg, 1, 1)];
        [enc0 endEncoding];
        [cb0 commit];
        [cb0 waitUntilCompleted];
        double setup_ns = now_ns() - setup0;

        double t0 = now_ns();
        id<MTLCommandBuffer> cb = [q commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        [enc setComputePipelineState:pRender];
        [enc setBuffer:pos offset:0 atIndex:0];
        [enc setBuffer:out offset:0 atIndex:1];
        [enc setBytes:&n_pix length:sizeof(n_pix) atIndex:2];
        [enc setBytes:&n_sprites length:sizeof(n_sprites) atIndex:3];
        [enc setBytes:&width length:sizeof(width) atIndex:4];
        [enc setBytes:&height length:sizeof(height) atIndex:5];
        for (uint64_t i = 0; i < iters; i++) {
            [enc dispatchThreads:MTLSizeMake(n_pix, 1, 1) threadsPerThreadgroup:MTLSizeMake(tg, 1, 1)];
        }
        [enc endEncoding];
        double t1 = now_ns();
        [cb commit];
        [cb waitUntilCompleted];
        double t2 = now_ns();
        CFTimeInterval gs = cb.GPUStartTime, ge = cb.GPUEndTime;
        long long gpu_ns = (gs > 0 && ge >= gs) ? (long long)((ge - gs) * 1e9) : 0;
        const float *p = (const float *)out.contents;
        long long checksum = (long long)(p[width * 30 + 40] * 1000.0f)
            + (long long)(p[width * 83 + 137] * 1000.0f)
            + (long long)(p[width * 400 + 500] * 1000.0f);
        printf("%lld\n", checksum);
        printf("%lld\n", (long long)setup_ns);
        printf("%lld\n", (long long)(t1 - t0));
        printf("%lld\n", (long long)(t2 - t0));
        printf("%lld\n", gpu_ns);
        return 0;
    }
}
