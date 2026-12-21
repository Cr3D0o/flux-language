// Native Objective-C + Metal reference for the Part 6 scheduler benchmark.
// Runs the same add / matmul / image(stencil) / reduce / multi / mixed workloads.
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

static uint64_t cb_gpu_ns(id<MTLCommandBuffer> cb) {
    CFTimeInterval gs = cb.GPUStartTime, ge = cb.GPUEndTime;
    if (gs > 0 && ge >= gs) return (uint64_t)((ge - gs) * 1e9);
    return 0;
}

static const char *kSource =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"kernel void add_f32(device const float* a [[buffer(0)]], device const float* b [[buffer(1)]], device float* out [[buffer(2)]], constant ulong& n [[buffer(3)]], uint gid [[thread_position_in_grid]]) { if ((ulong)gid >= n) return; out[gid] = a[gid] + b[gid]; }\n"
"kernel void stencil_i32(device const int* a [[buffer(0)]], device int* out [[buffer(1)]], constant ulong& w [[buffer(2)]], constant ulong& h [[buffer(3)]], uint gid [[thread_position_in_grid]]) { ulong n = w * h; if ((ulong)gid >= n) return; ulong idx = (ulong)gid; ulong r = idx / w; ulong c = idx % w; uint s = ((uint)a[idx]) * 4u; if (r > 0) s += (uint)a[idx - w]; if (r + 1 < h) s += (uint)a[idx + w]; if (c > 0) s += (uint)a[idx - 1]; if (c + 1 < w) s += (uint)a[idx + 1]; out[idx] = (int)s; }\n"
"kernel void matmul_f32(device const float* A [[buffer(0)]], device const float* B [[buffer(1)]], device float* C [[buffer(2)]], constant ulong& n [[buffer(3)]], uint gid [[thread_position_in_grid]]) { ulong bpr = n / 4u; ulong br = (ulong)gid / bpr; ulong bc = (ulong)gid % bpr; ulong r0 = br * 4u; ulong c0 = bc * 4u; if (r0 >= n || c0 >= n) return; float s00=0,s01=0,s02=0,s03=0,s10=0,s11=0,s12=0,s13=0,s20=0,s21=0,s22=0,s23=0,s30=0,s31=0,s32=0,s33=0; for (ulong k = 0; k < n; ++k) { float av0=A[(r0+0)*n+k], av1=A[(r0+1)*n+k], av2=A[(r0+2)*n+k], av3=A[(r0+3)*n+k]; float bv0=B[k*n+c0+0], bv1=B[k*n+c0+1], bv2=B[k*n+c0+2], bv3=B[k*n+c0+3]; s00+=av0*bv0; s01+=av0*bv1; s02+=av0*bv2; s03+=av0*bv3; s10+=av1*bv0; s11+=av1*bv1; s12+=av1*bv2; s13+=av1*bv3; s20+=av2*bv0; s21+=av2*bv1; s22+=av2*bv2; s23+=av2*bv3; s30+=av3*bv0; s31+=av3*bv1; s32+=av3*bv2; s33+=av3*bv3; } C[(r0+0)*n+c0+0]=s00; C[(r0+0)*n+c0+1]=s01; C[(r0+0)*n+c0+2]=s02; C[(r0+0)*n+c0+3]=s03; C[(r0+1)*n+c0+0]=s10; C[(r0+1)*n+c0+1]=s11; C[(r0+1)*n+c0+2]=s12; C[(r0+1)*n+c0+3]=s13; C[(r0+2)*n+c0+0]=s20; C[(r0+2)*n+c0+1]=s21; C[(r0+2)*n+c0+2]=s22; C[(r0+2)*n+c0+3]=s23; C[(r0+3)*n+c0+0]=s30; C[(r0+3)*n+c0+1]=s31; C[(r0+3)*n+c0+2]=s32; C[(r0+3)*n+c0+3]=s33; }\n"
"kernel void reduce_partial(device const int* a [[buffer(0)]], device uint* partials [[buffer(1)]], constant ulong& n [[buffer(2)]], constant ulong& p [[buffer(3)]], uint gid [[thread_position_in_grid]]) { if ((ulong)gid >= p) return; uint sum = 0; for (ulong i = (ulong)gid; i < n; i += p) sum += (uint)a[i]; partials[gid] = sum; }\n"
"kernel void reduce_final(device const uint* partials [[buffer(0)]], device uint* out [[buffer(1)]], constant ulong& p [[buffer(2)]], uint lid [[thread_position_in_threadgroup]]) { threadgroup uint sh[256]; uint sum = 0; for (ulong j = (ulong)lid; j < p; j += 256u) sum += partials[j]; sh[lid] = sum; threadgroup_barrier(mem_flags::mem_threadgroup); for (uint s = 128u; s > 0u; s >>= 1u) { if (lid < s) sh[lid] += sh[lid + s]; threadgroup_barrier(mem_flags::mem_threadgroup); } if (lid == 0u) out[0] = sh[0]; }\n";

static id<MTLDevice> dev;
static id<MTLCommandQueue> q1, q2;
static id<MTLComputePipelineState> pAdd, pStencil, pMatmul, pPartial, pFinal;

static id<MTLBuffer> mk(size_t bytes) {
    id<MTLBuffer> b = [dev newBufferWithLength:bytes options:MTLResourceStorageModeShared];
    if (!b) { fprintf(stderr, "alloc failed\n"); exit(1); }
    return b;
}

static id<MTLComputePipelineState> pso(id<MTLLibrary> lib, NSString *name) {
    id<MTLFunction> fn = [lib newFunctionWithName:name];
    NSError *err = nil;
    id<MTLComputePipelineState> p = [dev newComputePipelineStateWithFunction:fn error:&err];
    if (!p) { fprintf(stderr, "pipeline %s failed: %s\n", name.UTF8String, err.localizedDescription.UTF8String); exit(1); }
    return p;
}

static void enc_add(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a, id<MTLBuffer> b, id<MTLBuffer> out, uint64_t n) {
    [enc setComputePipelineState:pAdd];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:b offset:0 atIndex:1];
    [enc setBuffer:out offset:0 atIndex:2];
    [enc setBytes:&n length:sizeof(n) atIndex:3];
    [enc dispatchThreads:MTLSizeMake((NSUInteger)n, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
}

static void enc_stencil(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a, id<MTLBuffer> out, uint64_t w, uint64_t h) {
    [enc setComputePipelineState:pStencil];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:out offset:0 atIndex:1];
    [enc setBytes:&w length:sizeof(w) atIndex:2];
    [enc setBytes:&h length:sizeof(h) atIndex:3];
    [enc dispatchThreads:MTLSizeMake((NSUInteger)(w * h), 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
}

static void enc_matmul(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a, id<MTLBuffer> b, id<MTLBuffer> out, uint64_t n) {
    [enc setComputePipelineState:pMatmul];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:b offset:0 atIndex:1];
    [enc setBuffer:out offset:0 atIndex:2];
    [enc setBytes:&n length:sizeof(n) atIndex:3];
    uint64_t blocks = (n / 4u) * (n / 4u);
    [enc dispatchThreads:MTLSizeMake((NSUInteger)blocks, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
}

static void enc_reduce(id<MTLComputeCommandEncoder> enc, id<MTLBuffer> a, id<MTLBuffer> partials, id<MTLBuffer> out, uint64_t n) {
    uint64_t p = 16384;
    [enc setComputePipelineState:pPartial];
    [enc setBuffer:a offset:0 atIndex:0];
    [enc setBuffer:partials offset:0 atIndex:1];
    [enc setBytes:&n length:sizeof(n) atIndex:2];
    [enc setBytes:&p length:sizeof(p) atIndex:3];
    [enc dispatchThreads:MTLSizeMake((NSUInteger)p, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
    [enc memoryBarrierWithScope:MTLBarrierScopeBuffers];
    [enc setComputePipelineState:pFinal];
    [enc setBuffer:partials offset:0 atIndex:0];
    [enc setBuffer:out offset:0 atIndex:1];
    [enc setBytes:&p length:sizeof(p) atIndex:2];
    [enc dispatchThreads:MTLSizeMake(256, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
    [enc memoryBarrierWithScope:MTLBarrierScopeBuffers];
}

static void emit(const char *name, long long checksum, uint64_t setup_ns, uint64_t wall_ns, uint64_t gpu_ns) {
    printf("W %s\n%lld\n%llu\n%llu\n%llu\n", name, checksum,
           (unsigned long long)setup_ns, (unsigned long long)wall_ns, (unsigned long long)gpu_ns);
}

static void run_add(void) {
    @autoreleasepool {
        const uint64_t n = 16777216, bytes = n * 4;
        double s0 = now_ns();
        id<MTLBuffer> a = mk(bytes), b = mk(bytes), out = mk(bytes);
        float *ap = a.contents, *bp = b.contents, *op = out.contents;
        for (uint64_t i = 0; i < n; i++) { ap[i] = 1.0f; bp[i] = 2.0f; op[i] = 0.0f; }
        id<MTLCommandBuffer> cb = [q1 commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        enc_add(enc, a, b, out, n); [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        uint64_t setup_ns = (uint64_t)(now_ns() - s0);
        double t0 = now_ns();
        cb = [q1 commandBuffer];
        enc = [cb computeCommandEncoder];
        for (int i = 0; i < 10; i++) enc_add(enc, a, b, out, n);
        [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        double t1 = now_ns();
        long long checksum = (long long)op[0] + (long long)op[n / 2] + (long long)op[n - 1];
        emit("add", checksum, setup_ns, (uint64_t)(t1 - t0), cb_gpu_ns(cb));
    }
}

static void run_matmul(void) {
    @autoreleasepool {
        const uint64_t n = 512, bytes = n * n * 4;
        double s0 = now_ns();
        id<MTLBuffer> a = mk(bytes), b = mk(bytes), out = mk(bytes);
        float *ap = a.contents, *bp = b.contents, *op = out.contents;
        for (uint64_t i = 0; i < n * n; i++) { ap[i] = 1.0f; bp[i] = 1.0f; op[i] = 0.0f; }
        id<MTLCommandBuffer> cb = [q1 commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        enc_matmul(enc, a, b, out, n); [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        uint64_t setup_ns = (uint64_t)(now_ns() - s0);
        double t0 = now_ns();
        cb = [q1 commandBuffer];
        enc = [cb computeCommandEncoder];
        for (int i = 0; i < 5; i++) enc_matmul(enc, a, b, out, n);
        [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        double t1 = now_ns();
        uint64_t mid = (n / 2) * n + (n / 2);
        long long checksum = (long long)op[0] + (long long)op[mid] + (long long)op[n * n - 1];
        emit("matmul", checksum, setup_ns, (uint64_t)(t1 - t0), cb_gpu_ns(cb));
    }
}

static void run_image(void) {
    @autoreleasepool {
        const uint64_t w = 2048, h = 2048, n = w * h, bytes = n * 4;
        double s0 = now_ns();
        id<MTLBuffer> a = mk(bytes), out = mk(bytes);
        int32_t *ap = a.contents, *op = out.contents;
        for (uint64_t i = 0; i < n; i++) { ap[i] = 1; op[i] = 0; }
        id<MTLCommandBuffer> cb = [q1 commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        enc_stencil(enc, a, out, w, h); [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        uint64_t setup_ns = (uint64_t)(now_ns() - s0);
        double t0 = now_ns();
        cb = [q1 commandBuffer];
        enc = [cb computeCommandEncoder];
        for (int i = 0; i < 10; i++) enc_stencil(enc, a, out, w, h);
        [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        double t1 = now_ns();
        long long checksum = (long long)op[0] + (long long)op[n / 2] + (long long)op[n - 1];
        emit("image", checksum, setup_ns, (uint64_t)(t1 - t0), cb_gpu_ns(cb));
    }
}

static void run_reduce(void) {
    @autoreleasepool {
        const uint64_t n = 16777216, bytes = n * 4;
        double s0 = now_ns();
        id<MTLBuffer> a = mk(bytes), partials = mk(16384 * 4), out = mk(4);
        int32_t *ap = a.contents;
        for (uint64_t i = 0; i < n; i++) ap[i] = 1;
        id<MTLCommandBuffer> cb = [q1 commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        enc_reduce(enc, a, partials, out, n); [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        uint64_t setup_ns = (uint64_t)(now_ns() - s0);
        double t0 = now_ns();
        cb = [q1 commandBuffer];
        enc = [cb computeCommandEncoder];
        for (int i = 0; i < 10; i++) enc_reduce(enc, a, partials, out, n);
        [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        double t1 = now_ns();
        long long checksum = (long long)(*(uint32_t *)out.contents);
        emit("reduce", checksum, setup_ns, (uint64_t)(t1 - t0), cb_gpu_ns(cb));
    }
}

static void run_multi(void) {
    @autoreleasepool {
        const uint64_t n = 4194304, bytes = n * 4;
        double s0 = now_ns();
        id<MTLBuffer> a[4], b[4], o[4];
        for (int i = 0; i < 4; i++) {
            a[i] = mk(bytes); b[i] = mk(bytes); o[i] = mk(bytes);
            float *ap = a[i].contents, *bp = b[i].contents, *op = o[i].contents;
            for (uint64_t j = 0; j < n; j++) { ap[j] = 1.0f; bp[j] = 2.0f; op[j] = 0.0f; }
        }
        id<MTLCommandBuffer> cb = [q1 commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        enc_add(enc, a[0], b[0], o[0], n); [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        uint64_t setup_ns = (uint64_t)(now_ns() - s0);
        double t0 = now_ns();
        uint64_t gpu_ns = 0;
        for (int r = 0; r < 5; r++) {
            cb = [q1 commandBuffer];
            enc = [cb computeCommandEncoder];
            for (int i = 0; i < 4; i++) enc_add(enc, a[i], b[i], o[i], n);
            [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
            gpu_ns += cb_gpu_ns(cb);
        }
        double t1 = now_ns();
        long long checksum = 0;
        for (int i = 0; i < 4; i++) checksum += (long long)((float *)o[i].contents)[0];
        emit("multi", checksum, setup_ns, (uint64_t)(t1 - t0), gpu_ns);
    }
}

static void run_mixed(void) {
    @autoreleasepool {
        const uint64_t w = 2048, h = 2048, n = w * h;
        const uint64_t m = 512, mb = m * m * 4;
        double s0 = now_ns();
        id<MTLBuffer> img = mk(n * 4), img_out = mk(n * 4);
        id<MTLBuffer> ma = mk(mb), mbuf = mk(mb), mo = mk(mb);
        int32_t *ip = img.contents, *iop = img_out.contents;
        for (uint64_t i = 0; i < n; i++) { ip[i] = 1; iop[i] = 0; }
        float *map = ma.contents, *mbp = mbuf.contents, *mop = mo.contents;
        for (uint64_t i = 0; i < m * m; i++) { map[i] = 1.0f; mbp[i] = 1.0f; mop[i] = 0.0f; }
        id<MTLCommandBuffer> cb = [q1 commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        enc_stencil(enc, img, img_out, w, h); [enc endEncoding]; [cb commit]; [cb waitUntilCompleted];
        uint64_t setup_ns = (uint64_t)(now_ns() - s0);
        double t0 = now_ns();
        uint64_t gpu_ns = 0;
        for (int r = 0; r < 5; r++) {
            id<MTLCommandBuffer> c1 = [q1 commandBuffer];
            id<MTLComputeCommandEncoder> e1 = [c1 computeCommandEncoder];
            enc_stencil(e1, img, img_out, w, h);
            [e1 endEncoding]; [c1 commit];
            id<MTLCommandBuffer> c2 = [q2 commandBuffer];
            id<MTLComputeCommandEncoder> e2 = [c2 computeCommandEncoder];
            enc_matmul(e2, ma, mbuf, mo, m);
            [e2 endEncoding]; [c2 commit];
            [c1 waitUntilCompleted]; [c2 waitUntilCompleted];
            gpu_ns += cb_gpu_ns(c1) + cb_gpu_ns(c2);
        }
        double t1 = now_ns();
        long long checksum = (long long)iop[0] + (long long)mop[0];
        emit("mixed", checksum, setup_ns, (uint64_t)(t1 - t0), gpu_ns);
    }
}

int main(void) {
    @autoreleasepool {
        dev = MTLCreateSystemDefaultDevice();
        if (!dev) { printf("NOGPU\n"); return 0; }
        q1 = [dev newCommandQueue];
        q2 = [dev newCommandQueue];
        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:kSource] options:nil error:&err];
        if (!lib) { fprintf(stderr, "shader compile failed: %s\n", err.localizedDescription.UTF8String); return 1; }
        pAdd = pso(lib, @"add_f32");
        pStencil = pso(lib, @"stencil_i32");
        pMatmul = pso(lib, @"matmul_f32");
        pPartial = pso(lib, @"reduce_partial");
        pFinal = pso(lib, @"reduce_final");
        run_add();
        run_matmul();
        run_image();
        run_reduce();
        run_multi();
        run_mixed();
    }
    return 0;
}
