// Native Objective-C + Metal reference implementations for the FLUX GPU suite.
// Each mode prints the same fixed-order integer lines as the FLUX benchmarks,
// followed by one extra line with the runtime shader compile + pipeline time.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

static double now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
}

typedef struct {
    long long enc;
    long long wall;
    long long gpu;
} Timing;

static long long cb_gpu_ns(id<MTLCommandBuffer> cb) {
    CFTimeInterval gs = cb.GPUStartTime;
    CFTimeInterval ge = cb.GPUEndTime;
    if (gs > 0 && ge >= gs) return (long long)((ge - gs) * 1e9);
    return 0;
}

static Timing finish_cb(id<MTLCommandBuffer> cb, id<MTLComputeCommandEncoder> enc,
                        double t_start, double t_enc_start) {
    [enc endEncoding];
    double t_enc_end = now_ns();
    [cb commit];
    [cb waitUntilCompleted];
    double t_end = now_ns();
    Timing t;
    t.enc = (long long)(t_enc_end - t_enc_start);
    t.wall = (long long)(t_end - t_start);
    t.gpu = cb_gpu_ns(cb);
    return t;
}

static const char *kSource =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"kernel void init_f32(device float* a [[buffer(0)]], constant uint& n [[buffer(1)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; a[gid] = (float)((gid * 17u + 3u) % 100u); }\n"
"kernel void init_i32(device int* a [[buffer(0)]], constant uint& n [[buffer(1)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; a[gid] = (int)((gid * 11u + 7u) % 251u); }\n"
"kernel void init_img(device int* a [[buffer(0)]], constant uint& n [[buffer(1)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; a[gid] = (int)((gid * 7u + 13u) % 17u); }\n"
"kernel void init_mat(device float* a [[buffer(0)]], device float* b [[buffer(1)]], constant uint& n [[buffer(2)]], uint gid [[thread_position_in_grid]]) { uint total = n * n; if (gid >= total) return; a[gid] = (float)((gid * 13u + 5u) % 10u); b[gid] = (float)((gid * 29u + 3u) % 10u); }\n"
"kernel void add_f32(device const float* a [[buffer(0)]], device const float* b [[buffer(1)]], device float* out [[buffer(2)]], constant uint& n [[buffer(3)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; out[gid] = a[gid] + b[gid]; }\n"
"kernel void copy_f32(device const float* a [[buffer(0)]], device float* out [[buffer(1)]], constant uint& n [[buffer(2)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; out[gid] = a[gid]; }\n"
"kernel void scale_f32(device const float* a [[buffer(0)]], device float* out [[buffer(1)]], constant float& alpha [[buffer(2)]], constant uint& n [[buffer(3)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; out[gid] = a[gid] * alpha; }\n"
"kernel void bias_f32(device const float* a [[buffer(0)]], device float* out [[buffer(1)]], constant float& beta [[buffer(2)]], constant uint& n [[buffer(3)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; out[gid] = a[gid] + beta; }\n"
"kernel void affine_f32(device const float* a [[buffer(0)]], device float* out [[buffer(1)]], constant float& alpha [[buffer(2)]], constant float& beta [[buffer(3)]], constant uint& n [[buffer(4)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; out[gid] = a[gid] * alpha + beta; }\n"
"kernel void matmul4x4(device const float* A [[buffer(0)]], device const float* B [[buffer(1)]], device float* C [[buffer(2)]], constant uint& n [[buffer(3)]], uint gid [[thread_position_in_grid]]) {\n"
"    uint bpr = n / 4u; uint br = gid / bpr; uint bc = gid % bpr; uint r0 = br * 4u; uint c0 = bc * 4u;\n"
"    float s00=0,s01=0,s02=0,s03=0,s10=0,s11=0,s12=0,s13=0,s20=0,s21=0,s22=0,s23=0,s30=0,s31=0,s32=0,s33=0;\n"
"    for (uint k = 0; k < n; ++k) {\n"
"        float av0=A[(r0+0)*n+k], av1=A[(r0+1)*n+k], av2=A[(r0+2)*n+k], av3=A[(r0+3)*n+k];\n"
"        float bv0=B[k*n+c0+0], bv1=B[k*n+c0+1], bv2=B[k*n+c0+2], bv3=B[k*n+c0+3];\n"
"        s00+=av0*bv0; s01+=av0*bv1; s02+=av0*bv2; s03+=av0*bv3;\n"
"        s10+=av1*bv0; s11+=av1*bv1; s12+=av1*bv2; s13+=av1*bv3;\n"
"        s20+=av2*bv0; s21+=av2*bv1; s22+=av2*bv2; s23+=av2*bv3;\n"
"        s30+=av3*bv0; s31+=av3*bv1; s32+=av3*bv2; s33+=av3*bv3;\n"
"    }\n"
"    C[(r0+0)*n+c0+0]=s00; C[(r0+0)*n+c0+1]=s01; C[(r0+0)*n+c0+2]=s02; C[(r0+0)*n+c0+3]=s03;\n"
"    C[(r0+1)*n+c0+0]=s10; C[(r0+1)*n+c0+1]=s11; C[(r0+1)*n+c0+2]=s12; C[(r0+1)*n+c0+3]=s13;\n"
"    C[(r0+2)*n+c0+0]=s20; C[(r0+2)*n+c0+1]=s21; C[(r0+2)*n+c0+2]=s22; C[(r0+2)*n+c0+3]=s23;\n"
"    C[(r0+3)*n+c0+0]=s30; C[(r0+3)*n+c0+1]=s31; C[(r0+3)*n+c0+2]=s32; C[(r0+3)*n+c0+3]=s33;\n"
"}\n"
"kernel void matmul_tiled(device const float* A [[buffer(0)]], device const float* B [[buffer(1)]], device float* C [[buffer(2)]], constant uint& n [[buffer(3)]], uint gid [[thread_position_in_grid]], uint lid [[thread_position_in_threadgroup]], uint tgid [[threadgroup_position_in_grid]]) {\n"
"    threadgroup float As[16][16]; threadgroup float Bs[16][16];\n"
"    uint tiles = n / 16u; uint tr = tgid / tiles; uint tc = tgid % tiles; uint lr = lid / 16u; uint lc = lid % 16u;\n"
"    float sum = 0.0f;\n"
"    for (uint kt = 0; kt < tiles; ++kt) {\n"
"        As[lr][lc] = A[(tr*16u+lr)*n + kt*16u+lc];\n"
"        Bs[lr][lc] = B[(kt*16u+lr)*n + tc*16u+lc];\n"
"        threadgroup_barrier(mem_flags::mem_threadgroup);\n"
"        for (uint k = 0; k < 16u; ++k) sum += As[lr][k] * Bs[k][lc];\n"
"        threadgroup_barrier(mem_flags::mem_threadgroup);\n"
"    }\n"
"    if (gid < n*n) C[(tr*16u+lr)*n + tc*16u+lc] = sum;\n"
"}\n"
"kernel void reduce_partial(device const int* a [[buffer(0)]], device int* partials [[buffer(1)]], constant uint& n [[buffer(2)]], constant uint& p [[buffer(3)]], uint gid [[thread_position_in_grid]]) { if (gid >= p) return; int sum = 0; for (uint j = gid; j < n; j += p) sum += a[j]; partials[gid] = sum; }\n"
"kernel void reduce_final(device const int* partials [[buffer(0)]], device int* out [[buffer(1)]], constant uint& p [[buffer(2)]], uint lid [[thread_position_in_threadgroup]]) {\n"
"    threadgroup int sh[256]; int sum = 0; for (uint j = lid; j < p; j += 256u) sum += partials[j]; sh[lid] = sum;\n"
"    threadgroup_barrier(mem_flags::mem_threadgroup);\n"
"    for (uint s = 128u; s > 0; s >>= 1u) { if (lid < s) sh[lid] += sh[lid + s]; threadgroup_barrier(mem_flags::mem_threadgroup); }\n"
"    if (lid == 0) out[0] = sh[0];\n"
"}\n"
"kernel void transform_i32(device const int* a [[buffer(0)]], device int* out [[buffer(1)]], constant uint& n [[buffer(2)]], uint gid [[thread_position_in_grid]]) { if (gid >= n) return; int v = a[gid]; out[gid] = v >= 128 ? (v * 3 - 127) : (v + 17); }\n"
"kernel void stencil(device const int* a [[buffer(0)]], device int* out [[buffer(1)]], constant uint& w [[buffer(2)]], constant uint& h [[buffer(3)]], uint gid [[thread_position_in_grid]]) {\n"
"    uint n = w * h; if (gid >= n) return; uint r = gid / w; uint c = gid % w; int sum = a[gid] * 4;\n"
"    if (r > 0) sum += a[gid - w]; if (r + 1 < h) sum += a[gid + w]; if (c > 0) sum += a[gid - 1]; if (c + 1 < w) sum += a[gid + 1];\n"
"    out[gid] = sum;\n"
"}\n";

static id<MTLComputePipelineState> get_pso(id<MTLLibrary> lib, NSString *name) {
    id<MTLFunction> fn = [lib newFunctionWithName:name];
    if (!fn) { fprintf(stderr, "missing function %s\n", name.UTF8String); exit(1); }
    NSError *err = nil;
    id<MTLComputePipelineState> ps = [lib.device newComputePipelineStateWithFunction:fn error:&err];
    if (!ps) { fprintf(stderr, "pipeline error: %s\n", err ? err.localizedDescription.UTF8String : "unknown"); exit(1); }
    return ps;
}

static id<MTLBuffer> make_buf(id<MTLDevice> dev, size_t bytes) {
    id<MTLBuffer> b = [dev newBufferWithLength:bytes options:MTLResourceStorageModeShared];
    if (!b) { fprintf(stderr, "buffer allocation failed\n"); exit(1); }
    return b;
}

static long long sum3_f(const float *p, uint32_t a, uint32_t b, uint32_t c) {
    return (long long)(p[a] + p[b] + p[c]);
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc < 2) { fprintf(stderr, "usage: native_metal <mode>\n"); return 2; }
        const char *mode = argv[1];
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) { fprintf(stderr, "no Metal device\n"); return 1; }
        id<MTLCommandQueue> q = [dev newCommandQueue];
        NSError *err = nil;
        double c0 = now_ns();
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:kSource] options:nil error:&err];
        if (!lib) { fprintf(stderr, "shader compile error: %s\n", err ? err.localizedDescription.UTF8String : "unknown"); return 1; }
        id<MTLComputePipelineState> pInitF = get_pso(lib, @"init_f32");
        id<MTLComputePipelineState> pInitI = get_pso(lib, @"init_i32");
        id<MTLComputePipelineState> pInitImg = get_pso(lib, @"init_img");
        id<MTLComputePipelineState> pInitMat = get_pso(lib, @"init_mat");
        id<MTLComputePipelineState> pAdd = get_pso(lib, @"add_f32");
        id<MTLComputePipelineState> pCopy = get_pso(lib, @"copy_f32");
        id<MTLComputePipelineState> pScale = get_pso(lib, @"scale_f32");
        id<MTLComputePipelineState> pBias = get_pso(lib, @"bias_f32");
        id<MTLComputePipelineState> pAffine = get_pso(lib, @"affine_f32");
        id<MTLComputePipelineState> pM4 = get_pso(lib, @"matmul4x4");
        id<MTLComputePipelineState> pMT = get_pso(lib, @"matmul_tiled");
        id<MTLComputePipelineState> pRedP = get_pso(lib, @"reduce_partial");
        id<MTLComputePipelineState> pRedF = get_pso(lib, @"reduce_final");
        id<MTLComputePipelineState> pStencil = get_pso(lib, @"stencil");
        id<MTLComputePipelineState> pTransform = get_pso(lib, @"transform_i32");
        long long compile_ns = (long long)(now_ns() - c0);

        double t_setup0 = now_ns();
        long long checksum = 0, extra1 = 0, extra2 = 0, unfused_checksum = 0;
        long long setup_ns = 0;
        Timing main_t = {0,0,0}, shared_t = {0,0,0}, serial_t = {0,0,0}, unfused_t = {0,0,0};

        if (strcmp(mode, "vec_add") == 0 || strcmp(mode, "bandwidth") == 0) {
            uint32_t n = 16777216u;
            id<MTLBuffer> a = make_buf(dev, (size_t)n * 4);
            id<MTLBuffer> b = nil, out = make_buf(dev, (size_t)n * 4);
            float *pa = a.contents;
            for (uint32_t i = 0; i < n; ++i) pa[i] = (float)((i * 17u + 3u) % 100u);
            id<MTLComputePipelineState> pso = pCopy;
            if (strcmp(mode, "vec_add") == 0) {
                b = make_buf(dev, (size_t)n * 4);
                float *pb = b.contents;
                for (uint32_t i = 0; i < n; ++i) pb[i] = (float)((i * 17u + 3u) % 100u);
                pso = pAdd;
            }
            // Warm-up launch.
            {
                id<MTLCommandBuffer> cb = [q commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                [enc setComputePipelineState:pso];
                [enc setBuffer:a offset:0 atIndex:0];
                if (b) [enc setBuffer:b offset:0 atIndex:1];
                [enc setBuffer:out offset:0 atIndex:b ? 2 : 1];
                [enc setBytes:&n length:4 atIndex:b ? 3 : 2];
                [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
            }
            setup_ns = (long long)(now_ns() - t_setup0);
            const uint32_t iters = 20;
            double st = now_ns();
            id<MTLCommandBuffer> cb = [q commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            [enc setComputePipelineState:pso];
            [enc setBuffer:a offset:0 atIndex:0];
            if (b) [enc setBuffer:b offset:0 atIndex:1];
            [enc setBuffer:out offset:0 atIndex:b ? 2 : 1];
            [enc setBytes:&n length:4 atIndex:b ? 3 : 2];
            double et = now_ns();
            for (uint32_t it = 0; it < iters; ++it) {
                [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
            }
            main_t = finish_cb(cb, enc, st, et);
            float *po = out.contents;
            checksum = sum3_f(po, 0, n / 2, n - 1);
        } else if (strcmp(mode, "matmul") == 0) {
            uint32_t n = 512u;
            id<MTLBuffer> a = make_buf(dev, (size_t)n * n * 4);
            id<MTLBuffer> b = make_buf(dev, (size_t)n * n * 4);
            id<MTLBuffer> out = make_buf(dev, (size_t)n * n * 4);
            id<MTLBuffer> outt = make_buf(dev, (size_t)n * n * 4);
            float *pa = a.contents, *pb = b.contents;
            for (uint32_t i = 0; i < n * n; ++i) {
                pa[i] = (float)((i * 13u + 5u) % 10u);
                pb[i] = (float)((i * 29u + 3u) % 10u);
            }
            {
                id<MTLCommandBuffer> cb = [q commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                [enc setComputePipelineState:pM4]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:b offset:0 atIndex:1]; [enc setBuffer:out offset:0 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
                [enc dispatchThreads:MTLSizeMake((n/4u)*(n/4u),1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc setComputePipelineState:pMT]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:b offset:0 atIndex:1]; [enc setBuffer:outt offset:0 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
                [enc dispatchThreads:MTLSizeMake(n*n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
            }
            setup_ns = (long long)(now_ns() - t_setup0);
            const uint32_t iters = 5;
            double st = now_ns();
            id<MTLCommandBuffer> cb = [q commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            [enc setComputePipelineState:pM4]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:b offset:0 atIndex:1]; [enc setBuffer:out offset:0 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
            double et = now_ns();
            for (uint32_t it = 0; it < iters; ++it)
                [enc dispatchThreads:MTLSizeMake((n/4u)*(n/4u),1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
            main_t = finish_cb(cb, enc, st, et);
            float *po = out.contents;
            checksum = (long long)(po[0] + po[(n/2)*n + n/2] + po[n*n-1]);

            double ss = now_ns();
            id<MTLCommandBuffer> cbs = [q commandBuffer];
            id<MTLComputeCommandEncoder> encs = [cbs computeCommandEncoder];
            [encs setComputePipelineState:pMT]; [encs setBuffer:a offset:0 atIndex:0]; [encs setBuffer:b offset:0 atIndex:1]; [encs setBuffer:outt offset:0 atIndex:2]; [encs setBytes:&n length:4 atIndex:3];
            double es = now_ns();
            for (uint32_t it = 0; it < iters; ++it)
                [encs dispatchThreads:MTLSizeMake(n*n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
            shared_t = finish_cb(cbs, encs, ss, es);
            float *pot = outt.contents;
            extra1 = (long long)(pot[0] + pot[(n/2)*n + n/2] + pot[n*n-1]);
        } else if (strcmp(mode, "reduce") == 0) {
            uint32_t n = 16777216u, p = 16384u;
            id<MTLBuffer> a = make_buf(dev, (size_t)n * 4);
            id<MTLBuffer> partials = make_buf(dev, (size_t)p * 4);
            id<MTLBuffer> out = make_buf(dev, 4);
            int32_t *pa = a.contents;
            for (uint32_t i = 0; i < n; ++i) pa[i] = (int32_t)(i % 97u);
            const uint32_t iters = 10;
            {
                id<MTLCommandBuffer> cb = [q commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                [enc setComputePipelineState:pRedP]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:partials offset:0 atIndex:1]; [enc setBytes:&n length:4 atIndex:2]; [enc setBytes:&p length:4 atIndex:3];
                [enc dispatchThreads:MTLSizeMake(p,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc setComputePipelineState:pRedF]; [enc setBuffer:partials offset:0 atIndex:0]; [enc setBuffer:out offset:0 atIndex:1]; [enc setBytes:&p length:4 atIndex:2];
                [enc dispatchThreads:MTLSizeMake(256,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
            }
            setup_ns = (long long)(now_ns() - t_setup0);
            double st = now_ns();
            id<MTLCommandBuffer> cb = [q commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            double et = now_ns();
            for (uint32_t it = 0; it < iters; ++it) {
                [enc setComputePipelineState:pRedP]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:partials offset:0 atIndex:1]; [enc setBytes:&n length:4 atIndex:2]; [enc setBytes:&p length:4 atIndex:3];
                [enc dispatchThreads:MTLSizeMake(p,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc setComputePipelineState:pRedF]; [enc setBuffer:partials offset:0 atIndex:0]; [enc setBuffer:out offset:0 atIndex:1]; [enc setBytes:&p length:4 atIndex:2];
                [enc dispatchThreads:MTLSizeMake(256,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
            }
            main_t = finish_cb(cb, enc, st, et);
            checksum = (long long)(*(int32_t *)out.contents);
        } else if (strcmp(mode, "image") == 0) {
            uint32_t w = 2048u, h = 2048u, n = w * h, p = 16384u;
            id<MTLBuffer> a = make_buf(dev, (size_t)n * 4);
            id<MTLBuffer> out = make_buf(dev, (size_t)n * 4);
            id<MTLBuffer> partials = make_buf(dev, (size_t)p * 4);
            id<MTLBuffer> sum = make_buf(dev, 4);
            int32_t *pa = a.contents;
            for (uint32_t i = 0; i < n; ++i) pa[i] = (int32_t)((i * 7u + 13u) % 17u);
            const uint32_t iters = 10;
            {
                id<MTLCommandBuffer> cb = [q commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                [enc setComputePipelineState:pStencil]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:out offset:0 atIndex:1]; [enc setBytes:&w length:4 atIndex:2]; [enc setBytes:&h length:4 atIndex:3];
                [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc setComputePipelineState:pRedP]; [enc setBuffer:out offset:0 atIndex:0]; [enc setBuffer:partials offset:0 atIndex:1]; [enc setBytes:&n length:4 atIndex:2]; [enc setBytes:&p length:4 atIndex:3];
                [enc dispatchThreads:MTLSizeMake(p,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc setComputePipelineState:pRedF]; [enc setBuffer:partials offset:0 atIndex:0]; [enc setBuffer:sum offset:0 atIndex:1]; [enc setBytes:&p length:4 atIndex:2];
                [enc dispatchThreads:MTLSizeMake(256,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
            }
            setup_ns = (long long)(now_ns() - t_setup0);
            double st = now_ns();
            id<MTLCommandBuffer> cb = [q commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            [enc setComputePipelineState:pStencil]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:out offset:0 atIndex:1]; [enc setBytes:&w length:4 atIndex:2]; [enc setBytes:&h length:4 atIndex:3];
            double et = now_ns();
            for (uint32_t it = 0; it < iters; ++it)
                [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
            main_t = finish_cb(cb, enc, st, et);
            {
                id<MTLCommandBuffer> cbc = [q commandBuffer];
                id<MTLComputeCommandEncoder> encc = [cbc computeCommandEncoder];
                [encc setComputePipelineState:pRedP]; [encc setBuffer:out offset:0 atIndex:0]; [encc setBuffer:partials offset:0 atIndex:1]; [encc setBytes:&n length:4 atIndex:2]; [encc setBytes:&p length:4 atIndex:3];
                [encc dispatchThreads:MTLSizeMake(p,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [encc setComputePipelineState:pRedF]; [encc setBuffer:partials offset:0 atIndex:0]; [encc setBuffer:sum offset:0 atIndex:1]; [encc setBytes:&p length:4 atIndex:2];
                [encc dispatchThreads:MTLSizeMake(256,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [encc endEncoding]; [cbc commit]; [cbc waitUntilCompleted];
            }
            checksum = (long long)(*(int32_t *)sum.contents);
        } else if (strcmp(mode, "large_scale") == 0) {
            uint32_t n = 67108864u;
            id<MTLBuffer> a = make_buf(dev, (size_t)n * 4);
            id<MTLBuffer> out = make_buf(dev, (size_t)n * 4);
            int32_t *pa = a.contents;
            for (uint32_t i = 0; i < n; ++i) pa[i] = (int32_t)((i * 11u + 7u) % 251u);
            const uint32_t iters = 4;
            {
                id<MTLCommandBuffer> cb = [q commandBuffer];
                id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                [enc setComputePipelineState:pTransform]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:out offset:0 atIndex:1]; [enc setBytes:&n length:4 atIndex:2];
                [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
            }
            setup_ns = (long long)(now_ns() - t_setup0);
            double st = now_ns();
            id<MTLCommandBuffer> cb = [q commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            [enc setComputePipelineState:pTransform]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:out offset:0 atIndex:1]; [enc setBytes:&n length:4 atIndex:2];
            double et = now_ns();
            for (uint32_t it = 0; it < iters; ++it)
                [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
            main_t = finish_cb(cb, enc, st, et);
            int32_t *po = out.contents;
            checksum = (long long)(po[0] + po[n/4] + po[n/2] + po[n-1]);
        } else if (strcmp(mode, "multi") == 0 || strcmp(mode, "fused") == 0) {
            if (strcmp(mode, "fused") == 0) {
                uint32_t n = 8388608u;
                id<MTLBuffer> a = make_buf(dev, (size_t)n * 4);
                id<MTLBuffer> tmp = make_buf(dev, (size_t)n * 4);
                id<MTLBuffer> out = make_buf(dev, (size_t)n * 4);
                id<MTLBuffer> outf = make_buf(dev, (size_t)n * 4);
                float *pa = a.contents;
                for (uint32_t i = 0; i < n; ++i) pa[i] = (float)((i * 17u + 3u) % 100u);
                float alpha = 2.0f, beta = 1.0f;
                {
                    id<MTLCommandBuffer> cb = [q commandBuffer];
                    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                    [enc setComputePipelineState:pScale]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:tmp offset:0 atIndex:1]; [enc setBytes:&alpha length:4 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
                    [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                    [enc setComputePipelineState:pBias]; [enc setBuffer:tmp offset:0 atIndex:0]; [enc setBuffer:out offset:0 atIndex:1]; [enc setBytes:&beta length:4 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
                    [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                    [enc setComputePipelineState:pAffine]; [enc setBuffer:a offset:0 atIndex:0]; [enc setBuffer:outf offset:0 atIndex:1]; [enc setBytes:&alpha length:4 atIndex:2]; [enc setBytes:&beta length:4 atIndex:3]; [enc setBytes:&n length:4 atIndex:4];
                    [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                    [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
                }
                setup_ns = (long long)(now_ns() - t_setup0);
                const uint32_t iters = 20;
                double u0 = now_ns();
                id<MTLCommandBuffer> cub = [q commandBuffer];
                id<MTLComputeCommandEncoder> cue = [cub computeCommandEncoder];
                double ue = now_ns();
                for (uint32_t it = 0; it < iters; ++it) {
                    [cue setComputePipelineState:pScale]; [cue setBuffer:a offset:0 atIndex:0]; [cue setBuffer:tmp offset:0 atIndex:1]; [cue setBytes:&alpha length:4 atIndex:2]; [cue setBytes:&n length:4 atIndex:3];
                    [cue dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                    [cue setComputePipelineState:pBias]; [cue setBuffer:tmp offset:0 atIndex:0]; [cue setBuffer:out offset:0 atIndex:1]; [cue setBytes:&beta length:4 atIndex:2]; [cue setBytes:&n length:4 atIndex:3];
                    [cue dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                }
                unfused_t = finish_cb(cub, cue, u0, ue);
                double f0 = now_ns();
                id<MTLCommandBuffer> cfb = [q commandBuffer];
                id<MTLComputeCommandEncoder> cfe = [cfb computeCommandEncoder];
                [cfe setComputePipelineState:pAffine]; [cfe setBuffer:a offset:0 atIndex:0]; [cfe setBuffer:outf offset:0 atIndex:1]; [cfe setBytes:&alpha length:4 atIndex:2]; [cfe setBytes:&beta length:4 atIndex:3]; [cfe setBytes:&n length:4 atIndex:4];
                double fe = now_ns();
                for (uint32_t it = 0; it < iters; ++it)
                    [cfe dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                main_t = finish_cb(cfb, cfe, f0, fe);
                float *po = outf.contents;
                checksum = sum3_f(po, 0, n / 2, n - 1);
                unfused_checksum = sum3_f((const float *)out.contents, 0, n / 2, n - 1);
            } else {
                uint32_t n = 2097152u;
                id<MTLBuffer> a[4], b[4], o[4];
                for (int i = 0; i < 4; ++i) {
                    a[i] = make_buf(dev, (size_t)n * 4);
                    b[i] = make_buf(dev, (size_t)n * 4);
                    o[i] = make_buf(dev, (size_t)n * 4);
                    float *pa = a[i].contents, *pb = b[i].contents;
                    for (uint32_t k = 0; k < n; ++k) {
                        pa[k] = (float)((k * 17u + 3u) % 100u);
                        pb[k] = (float)((k * 17u + 3u) % 100u);
                    }
                }
                {
                    id<MTLCommandBuffer> cb = [q commandBuffer];
                    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                    for (int i = 0; i < 4; ++i) {
                        [enc setComputePipelineState:pAdd];
                        [enc setBuffer:a[i] offset:0 atIndex:0]; [enc setBuffer:b[i] offset:0 atIndex:1]; [enc setBuffer:o[i] offset:0 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
                        [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                    }
                    [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
                }
                setup_ns = (long long)(now_ns() - t_setup0);
                const uint32_t iters = 10;
                long long s_enc = 0, s_gpu = 0;
                double sw0 = now_ns();
                for (uint32_t it = 0; it < iters; ++it) {
                    for (int i = 0; i < 4; ++i) {
                        double e0 = now_ns();
                        id<MTLCommandBuffer> cb = [q commandBuffer];
                        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                        [enc setComputePipelineState:pAdd];
                        [enc setBuffer:a[i] offset:0 atIndex:0]; [enc setBuffer:b[i] offset:0 atIndex:1]; [enc setBuffer:o[i] offset:0 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
                        [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                        [enc endEncoding];
                        double e1 = now_ns();
                        s_enc += (long long)(e1 - e0);
                        [cb commit]; [cb waitUntilCompleted];
                        s_gpu += cb_gpu_ns(cb);
                    }
                }
                double sw1 = now_ns();
                serial_t.enc = s_enc; serial_t.wall = (long long)(sw1 - sw0); serial_t.gpu = s_gpu;

                long long b_enc = 0, b_gpu = 0;
                double bw0 = now_ns();
                for (uint32_t it = 0; it < iters; ++it) {
                    double e0 = now_ns();
                    id<MTLCommandBuffer> cb = [q commandBuffer];
                    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
                    [enc setComputePipelineState:pAdd];
                    for (int i = 0; i < 4; ++i) {
                        [enc setBuffer:a[i] offset:0 atIndex:0]; [enc setBuffer:b[i] offset:0 atIndex:1]; [enc setBuffer:o[i] offset:0 atIndex:2]; [enc setBytes:&n length:4 atIndex:3];
                        [enc dispatchThreads:MTLSizeMake(n,1,1) threadsPerThreadgroup:MTLSizeMake(256,1,1)];
                    }
                    [enc endEncoding];
                    double e1 = now_ns();
                    b_enc += (long long)(e1 - e0);
                    [cb commit]; [cb waitUntilCompleted];
                    b_gpu += cb_gpu_ns(cb);
                }
                double bw1 = now_ns();
                main_t.enc = b_enc; main_t.wall = (long long)(bw1 - bw0); main_t.gpu = b_gpu;
                float *p0 = o[0].contents, *p1 = o[1].contents, *p2 = o[2].contents, *p3 = o[3].contents;
                checksum = (long long)(p0[0] + p1[n/2] + p2[n-1] + p3[123]);
            }
        }

        if (strcmp(mode, "vec_add") == 0 || strcmp(mode, "bandwidth") == 0) {
            printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n", checksum, setup_ns, main_t.enc, main_t.wall, main_t.gpu, compile_ns);
        } else if (strcmp(mode, "matmul") == 0) {
            printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n",
                   checksum, setup_ns, main_t.enc, main_t.wall, main_t.gpu,
                   extra1, shared_t.enc, shared_t.wall, shared_t.gpu, compile_ns);
        } else if (strcmp(mode, "reduce") == 0 || strcmp(mode, "image") == 0 || strcmp(mode, "large_scale") == 0) {
            printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n", checksum, setup_ns, main_t.enc, main_t.wall, main_t.gpu, compile_ns);
        } else if (strcmp(mode, "multi") == 0) {
            printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n",
                   checksum, setup_ns, main_t.enc, main_t.wall, main_t.gpu,
                   serial_t.enc, serial_t.wall, serial_t.gpu, compile_ns);
        } else if (strcmp(mode, "fused") == 0) {
            printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n",
                   checksum, setup_ns, main_t.enc, main_t.wall, main_t.gpu,
                   unfused_t.enc, unfused_t.wall, unfused_t.gpu, unfused_checksum, compile_ns);
        } else {
            fprintf(stderr, "unknown mode %s\n", mode);
            return 2;
        }
    }
    return 0;
}
