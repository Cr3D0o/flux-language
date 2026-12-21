#import <Foundation/Foundation.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

long __flux_gpu_alloc(uint64_t count, uint64_t elem_size);
void __flux_gpu_free(long handle);
void __flux_gpu_fill_f32(long handle, uint64_t count, float value);
float __flux_gpu_read_f32(long handle, uint64_t index);
int32_t __flux_gpu_read_i32(long handle, uint64_t index);
uint64_t __flux_gpu_bytes(long handle);
void __flux_gpu_init(const char *source, int count);
void __flux_gpu_launch(int kernel_id, const long *handles, int nbufs, const uint64_t *slots, int nslots, long grid, long group);
void __flux_gpu_sync(void);
int64_t __flux_gpu_last_gpu_ns(void);
int64_t __flux_gpu_submit(void);
int32_t __flux_gpu_future_wait(int64_t token);
int32_t __flux_gpu_future_done(int64_t token);
int64_t __flux_gpu_future_gpu_ns(int64_t token);
int64_t __flux_sched_add_f32_async(long out_h, long a_h, long b_h);
int32_t __flux_sched_wait(int64_t token);
int32_t __flux_sched_done(int64_t token);
int32_t __flux_sched_task_target(int64_t token);
void __flux_sched_set_mode(int32_t mode);

static const char *kLaunchMsl =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "kernel void flux_kernel_0(device int* out [[buffer(0)]], constant ulong& l0 [[buffer(1)]], uint gid [[thread_position_in_grid]]) { if (gid < l0) out[gid] = 42; }\n";

static int check(int cond, const char *msg) {
    if (!cond) {
        fprintf(stderr, "FAIL: %s\n", msg);
        return 0;
    }
    return 1;
}

int main(int argc, char **argv) {
    @autoreleasepool {
        const char *mode = argc > 1 ? argv[1] : "normal";
        if (strcmp(mode, "stale") == 0) {
            long h = __flux_gpu_alloc(16, 4);
            if (h <= 0) return 2;
            __flux_gpu_free(h);
            __flux_gpu_free(h); // double free must be rejected (exit 1)
            return 3;
        }
        if (strcmp(mode, "stale_after_reuse") == 0) {
            long h1 = __flux_gpu_alloc(16, 4);
            if (h1 <= 0) return 2;
            __flux_gpu_free(h1);
            long h2 = __flux_gpu_alloc(16, 4);
            if (h2 <= 0) return 2;
            __flux_gpu_free(h1); // old generation must be rejected (exit 1)
            return 3;
        }
        if (strcmp(mode, "alloc_overflow") == 0) {
            long h = __flux_gpu_alloc(UINT64_MAX, 4);
            (void)h;
            return 3;
        }
        if (strcmp(mode, "launch_invalid_handle") == 0) {
            __flux_gpu_init(kLaunchMsl, 1);
            long bad = 0x123456789L;
            uint64_t slots[1] = {0};
            __flux_gpu_launch(0, &bad, 1, slots, 1, 1, 1);
            return 3;
        }
        if (strcmp(mode, "launch_bad_grid") == 0) {
            __flux_gpu_init(kLaunchMsl, 1);
            long h = __flux_gpu_alloc(4, 4);
            uint64_t slots[1] = {0};
            __flux_gpu_launch(0, &h, 1, slots, 1, -1, 0);
            return 3;
        }
        if (strcmp(mode, "launch_bad_group") == 0) {
            __flux_gpu_init(kLaunchMsl, 1);
            long h = __flux_gpu_alloc(4, 4);
            uint64_t slots[1] = {0};
            __flux_gpu_launch(0, &h, 1, slots, 1, 1, 1000000);
            return 3;
        }
        if (strcmp(mode, "launch_stale") == 0) {
            __flux_gpu_init(kLaunchMsl, 1);
            long h = __flux_gpu_alloc(4, 4);
            __flux_gpu_free(h);
            uint64_t slots[1] = {0};
            __flux_gpu_launch(0, &h, 1, slots, 1, 1, 1);
            return 3;
        }
        if (strcmp(mode, "launch_valid") == 0) {
            __flux_gpu_init(kLaunchMsl, 1);
            long h = __flux_gpu_alloc(4, 4);
            uint64_t slots[1] = {0};
            __flux_gpu_launch(0, &h, 1, slots, 1, 4, 4);
            __flux_gpu_sync();
            for (int i = 0; i < 4; i++) {
                if (!check(__flux_gpu_read_i32(h, (uint64_t)i) == 42, "launch hidden length result")) return 1;
            }
            for (int i = 0; i < 1000; i++) {
                __flux_gpu_launch(0, &h, 1, slots, 1, 1, 1);
            }
            __flux_gpu_sync();
            if (!check(__flux_gpu_read_i32(h, 0) == 42, "repeated launch result")) return 1;
            if (!check(__flux_gpu_last_gpu_ns() > 0, "last GPU time is reported")) return 1;
            printf("gpu-launch-safety-ok\n");
            return 0;
        }
        if (strcmp(mode, "sched_async_free") == 0) {
            const uint64_t n = 1u << 20;
            long a = __flux_gpu_alloc(n, 4);
            long b = __flux_gpu_alloc(n, 4);
            long out = __flux_gpu_alloc(n, 4);
            if (a <= 0 || b <= 0 || out <= 0) return 2;
            __flux_gpu_fill_f32(a, n, 2.0f);
            __flux_gpu_fill_f32(b, n, 3.0f);
            __flux_gpu_fill_f32(out, n, 0.0f);
            __flux_sched_set_mode(1); // CPU target through async task
            int64_t tok = __flux_sched_add_f32_async(out, a, b);
            if (!check(tok > 0, "async task token")) return 1;
            // Freeing while the task is in flight must wait for the task.
            __flux_gpu_free(out);
            __flux_gpu_free(a);
            __flux_gpu_free(b);
            if (!check(__flux_sched_wait(tok) == 1, "async task completes after free")) return 1;
            if (!check(__flux_sched_wait(999999) == 0, "invalid task token rejected")) return 1;
            if (!check(__flux_sched_done(999999) == 0, "invalid task done rejected")) return 1;
            if (!check(__flux_sched_task_target(999999) == -1, "invalid task target rejected")) return 1;
            printf("sched-async-free-ok\n");
            return 0;
        }
        if (strcmp(mode, "future_safety") == 0) {
            __flux_gpu_init(kLaunchMsl, 1);
            long h = __flux_gpu_alloc(16, 4);
            uint64_t slots[1] = {0};
            __flux_gpu_launch(0, &h, 1, slots, 1, 4, 4);
            int64_t tok = __flux_gpu_submit();
            if (!check(tok > 0, "gpu.submit returns future token")) return 1;
            __flux_gpu_free(h); // waits only pending/futures touching h
            if (!check(__flux_gpu_future_wait(tok) == 1, "future wait after buffer free")) return 1;
            if (!check(__flux_gpu_future_done(tok) == 1, "future done after completion")) return 1;
            if (!check(__flux_gpu_future_gpu_ns(tok) > 0, "future GPU time reported")) return 1;
            long h2 = __flux_gpu_alloc(16, 4);
            __flux_gpu_launch(0, &h2, 1, slots, 1, 4, 4);
            int64_t tok2 = __flux_gpu_submit();
            if (!check(__flux_gpu_future_wait(tok2) == 1, "second future wait")) return 1;
            if (!check(__flux_gpu_future_wait(tok) == 0, "stale future token rejected")) return 1;
            if (!check(__flux_gpu_future_wait(999999) == 0, "invalid future rejected")) return 1;
            __flux_gpu_free(h2);
            printf("gpu-future-safety-ok\n");
            return 0;
        }
        if (strcmp(mode, "churn") == 0) {
            __flux_gpu_init(kLaunchMsl, 1);
            for (int i = 0; i < 2000; i++) {
                long h = __flux_gpu_alloc(4, 4);
                if (h <= 0) return 2;
                uint64_t slots[1] = {0};
                __flux_gpu_launch(0, &h, 1, slots, 1, 4, 4);
                __flux_gpu_sync();
                if (!check(__flux_gpu_read_i32(h, 0) == 42 && __flux_gpu_read_i32(h, 3) == 42, "churn launch result")) return 1;
                __flux_gpu_free(h);
            }
            printf("gpu-churn-safety-ok\n");
            return 0;
        }

        int ok = 1;
        long h = __flux_gpu_alloc(16, 4);
        ok &= check(h > 0, "alloc 64 bytes");
        __flux_gpu_fill_f32(h, 16, 7.0f);
        ok &= check(__flux_gpu_read_f32(h, 0) == 7.0f && __flux_gpu_read_f32(h, 15) == 7.0f,
                    "fill/read before free");
        __flux_gpu_free(h);
        ok &= check(__flux_gpu_bytes(h) == 0, "freed handle is invalid");

        // 70 distinct sizes: exercises the distinct-key cap (64) and cache hits.
        for (uint64_t i = 1; i <= 70; i++) {
            long b = __flux_gpu_alloc(i, 4);
            if (!check(b > 0, "alloc distinct size")) {
                ok = 0;
                break;
            }
            float v = (float)i;
            __flux_gpu_fill_f32(b, i, v);
            if (!check(__flux_gpu_read_f32(b, 0) == v && __flux_gpu_read_f32(b, i - 1) == v,
                       "distinct size fill/read")) {
                ok = 0;
                break;
            }
            __flux_gpu_free(b);
        }

        // Five live same-size buffers: exercises slot/generation reuse and the
        // per-size cache cap (only four are retained).
        long hs[5];
        for (int i = 0; i < 5; i++) {
            hs[i] = __flux_gpu_alloc(64, 4);
            if (!check(hs[i] > 0, "alloc five")) ok = 0;
            if (hs[i] > 0) __flux_gpu_fill_f32(hs[i], 64, (float)(i + 1));
        }
        for (int i = 0; i < 5; i++) {
            if (hs[i] > 0) {
                if (!check(__flux_gpu_read_f32(hs[i], 63) == (float)(i + 1), "five read")) ok = 0;
                __flux_gpu_free(hs[i]);
            }
        }
        for (int i = 0; i < 5; i++) {
            long b = __flux_gpu_alloc(64, 4);
            if (!check(b > 0, "realloc five")) {
                ok = 0;
                break;
            }
            __flux_gpu_fill_f32(b, 64, (float)(10 + i));
            if (!check(__flux_gpu_read_f32(b, 0) == (float)(10 + i), "reuse overwrite")) ok = 0;
            __flux_gpu_free(b);
        }

        // Logical zero-length buffer: allocation/fill/free remain safe.
        long z = __flux_gpu_alloc(0, 4);
        ok &= check(z > 0, "zero count alloc");
        __flux_gpu_fill_f32(z, 0, 1.0f);
        __flux_gpu_free(z);

        if (!ok) return 1;
        printf("gpu-runtime-safety-ok\n");
        return 0;
    }
}
