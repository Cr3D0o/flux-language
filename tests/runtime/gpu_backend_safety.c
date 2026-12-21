// Backend ABI safety tests for the unified FLUX GPU dispatcher.
// The Vulkan modes take a SPIR-V module path with one kernel, flux_kernel_0,
// that writes 42 into every output element. Other backends are covered by
// tests/runtime/gpu_runtime_safety.m (Metal) and FLUX runtime tests.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void __flux_gpu_set_backend(int kind);
int __flux_gpu_backend_id(void);
void __flux_gpu_init_text(int kind, const char *source, int count);
void __flux_gpu_init_binary(int kind, const unsigned char *data, uint64_t len, int count);
long __flux_gpu_available(void);
int64_t __flux_gpu_device_count(void);
int64_t __flux_gpu_device_index(void);
int32_t __flux_gpu_select_device(int64_t index);
int64_t __flux_gpu_cap_max_threads(void);
int64_t __flux_gpu_cap_shared_bytes(void);
int64_t __flux_gpu_cap_subgroup_size(void);
int64_t __flux_gpu_cap_global_bytes(void);
void __flux_gpu_cleanup(void);
long __flux_gpu_alloc(uint64_t count, uint64_t elem_size);
void __flux_gpu_free(long handle);
void __flux_gpu_fill_f32(long handle, uint64_t count, float value);
int32_t __flux_gpu_read_i32(long handle, uint64_t index);
void __flux_gpu_launch(int kernel_id, const long *handles, int nbufs,
                       const uint64_t *slots, int nslots, long grid, long group);
void __flux_gpu_sync(void);
int64_t __flux_gpu_last_gpu_ns(void);
int64_t __flux_gpu_submit(void);
int32_t __flux_gpu_future_wait(int64_t token);
int32_t __flux_gpu_future_done(int64_t token);
int64_t __flux_gpu_future_gpu_ns(int64_t token);
uint64_t __flux_gpu_bytes(long handle);

static int check(int cond, const char *msg) {
    if (!cond) {
        fprintf(stderr, "FAIL: %s\n", msg);
        return 0;
    }
    return 1;
}

static int init_vulkan_from_file(const char *path) {
    if (!path) {
        fprintf(stderr, "missing SPIR-V path\n");
        return 0;
    }
    FILE *f = fopen(path, "rb");
    if (!f) {
        fprintf(stderr, "cannot open SPIR-V file %s\n", path);
        return 0;
    }
    fseek(f, 0, SEEK_END);
    long size = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (size <= 0) {
        fclose(f);
        fprintf(stderr, "empty SPIR-V file\n");
        return 0;
    }
    unsigned char *buf = (unsigned char *)malloc((size_t)size);
    if (!buf) {
        fclose(f);
        return 0;
    }
    size_t got = fread(buf, 1, (size_t)size, f);
    fclose(f);
    if (got != (size_t)size) {
        free(buf);
        return 0;
    }
    __flux_gpu_init_binary(3, buf, (uint64_t)size, 1);
    free(buf);
    return 1;
}

static void launch_kernel(long h, long grid, long group) {
    uint64_t slots[1] = {0};
    __flux_gpu_launch(0, &h, 1, slots, 1, grid, group);
}

int main(int argc, char **argv) {
    const char *mode = argc > 1 ? argv[1] : "vk_launch_valid";
    const char *spv = argc > 2 ? argv[2] : NULL;

    if (strcmp(mode, "vk_backend_queries") == 0) {
        __flux_gpu_set_backend(3);
        if (!check(__flux_gpu_backend_id() == 3, "backend id is vulkan")) return 1;
        long avail = __flux_gpu_available();
        if (!check(avail == 1, "Vulkan backend is available")) return 1;
        if (!check(__flux_gpu_device_count() >= 1, "Vulkan device count")) return 1;
        int64_t before = __flux_gpu_device_index();
        if (!check(before == 0, "default Vulkan device index")) return 1;
        if (!check(__flux_gpu_select_device(0) == 1, "select Vulkan device 0")) return 1;
        if (!check(__flux_gpu_select_device(-1) == 0, "reject negative device index")) return 1;
        if (!check(__flux_gpu_select_device(__flux_gpu_device_count()) == 0, "reject out-of-range device index")) return 1;
        if (!check(__flux_gpu_device_index() == 0, "device index stays zero")) return 1;
        if (!check(__flux_gpu_cap_max_threads() > 0, "Vulkan max threads capability")) return 1;
        if (!check(__flux_gpu_cap_shared_bytes() > 0, "Vulkan shared bytes capability")) return 1;
        if (!check(__flux_gpu_cap_subgroup_size() > 0, "Vulkan subgroup size capability")) return 1;
        if (!check(__flux_gpu_cap_global_bytes() > 0, "Vulkan global bytes capability")) return 1;
        printf("gpu-vulkan-caps-ok\n");
        return 0;
    }
    if (strcmp(mode, "vk_select_after_init") == 0) {
        // Kernel registration is validated immediately, but backend context
        // creation is deferred until the first launch, so device selection can
        // still run between registration and buffer allocation/launch.
        if (!init_vulkan_from_file(spv)) return 2;
        if (!check(__flux_gpu_select_device(0) == 1, "select Vulkan device after kernel init")) return 1;
        long h = __flux_gpu_alloc(4, 4);
        if (h <= 0) return 2;
        launch_kernel(h, 4, 4);
        __flux_gpu_sync();
        for (int i = 0; i < 4; i++) {
            if (!check(__flux_gpu_read_i32(h, (uint64_t)i) == 42, "deferred kernel init launch result")) return 1;
        }
        __flux_gpu_free(h);
        printf("gpu-vulkan-select-after-init-ok\n");
        return 0;
    }
    if (strcmp(mode, "cuda_deferred_unavailable") == 0) {
        // Without a CUDA driver, registering text kernels must not fail before
        // the program can query devices or select one; initialization runs at
        // the first launch instead.
        __flux_gpu_set_backend(2);
        __flux_gpu_init_text(2, "__global__ void flux_kernel_0(void) {}", 1);
        int64_t n = __flux_gpu_device_count();
        int64_t idx = __flux_gpu_device_index();
        if (!check(n == 0 && idx == -1, "CUDA remains unavailable after deferred kernel init")) return 1;
        if (!check(__flux_gpu_select_device(0) == 0, "CUDA device selection rejected without hardware")) return 1;
        printf("gpu-cuda-deferred-init-ok\n");
        return 0;
    }
    if (strcmp(mode, "rocm_deferred_unavailable") == 0) {
        __flux_gpu_set_backend(4);
        __flux_gpu_init_text(4, "__global__ void flux_kernel_0(void) {}", 1);
        int64_t n = __flux_gpu_device_count();
        int64_t idx = __flux_gpu_device_index();
        if (!check(n == 0 && idx == -1, "ROCm remains unavailable after deferred kernel init")) return 1;
        if (!check(__flux_gpu_select_device(0) == 0, "ROCm device selection rejected without hardware")) return 1;
        printf("gpu-rocm-deferred-init-ok\n");
        return 0;
    }
    if (strcmp(mode, "vk_invalid_free") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(16, 4);
        if (h <= 0) return 2;
        __flux_gpu_free(h);
        __flux_gpu_free(h); // double free must be rejected (exit 1)
        return 3;
    }
    if (strcmp(mode, "vk_stale_after_reuse") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h1 = __flux_gpu_alloc(16, 4);
        if (h1 <= 0) return 2;
        __flux_gpu_free(h1);
        long h2 = __flux_gpu_alloc(16, 4);
        if (h2 <= 0) return 2;
        __flux_gpu_free(h1); // old generation must be rejected (exit 1)
        return 3;
    }
    if (strcmp(mode, "vk_alloc_overflow") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(UINT64_MAX, 4);
        (void)h;
        return 3;
    }
    if (strcmp(mode, "vk_launch_invalid_handle") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long bad = 0x123456789L;
        uint64_t slots[1] = {0};
        __flux_gpu_launch(0, &bad, 1, slots, 1, 1, 1);
        return 3;
    }
    if (strcmp(mode, "vk_launch_bad_grid") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(4, 4);
        if (h <= 0) return 2;
        launch_kernel(h, -1, 0);
        return 3;
    }
    if (strcmp(mode, "vk_launch_bad_group") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(4, 4);
        if (h <= 0) return 2;
        launch_kernel(h, 1, 1000000);
        return 3;
    }
    if (strcmp(mode, "vk_launch_stale") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(4, 4);
        if (h <= 0) return 2;
        __flux_gpu_free(h);
        launch_kernel(h, 1, 1);
        return 3;
    }
    if (strcmp(mode, "vk_read_oob") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(4, 4);
        if (h <= 0) return 2;
        (void)__flux_gpu_read_i32(h, 4);
        return 3;
    }
    if (strcmp(mode, "vk_fill_oob") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(4, 4);
        if (h <= 0) return 2;
        __flux_gpu_fill_f32(h, 5, 1.0f);
        return 3;
    }
    if (strcmp(mode, "vk_init_text") == 0) {
        __flux_gpu_init_text(3, "kernel void fake() {}", 1);
        return 3;
    }
    if (strcmp(mode, "vk_invalid_binary") == 0) {
        unsigned char junk[20] = {1, 2, 3, 4};
        __flux_gpu_init_binary(3, junk, sizeof(junk), 1);
        return 3;
    }
    if (strcmp(mode, "vk_launch_valid") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(4, 4);
        if (h <= 0) return 2;
        if (!check(__flux_gpu_bytes(h) == 16, "buffer byte size")) return 1;
        launch_kernel(h, 4, 4);
        __flux_gpu_sync();
        for (int i = 0; i < 4; i++) {
            if (!check(__flux_gpu_read_i32(h, (uint64_t)i) == 42, "launch hidden length result")) return 1;
        }
        for (int i = 0; i < 1000; i++) {
            launch_kernel(h, 1, 1);
        }
        __flux_gpu_sync();
        if (!check(__flux_gpu_read_i32(h, 0) == 42, "repeated launch result")) return 1;
        if (!check(__flux_gpu_last_gpu_ns() > 0, "last GPU time is reported")) return 1;
        __flux_gpu_cleanup();
        __flux_gpu_cleanup();
        long h2 = __flux_gpu_alloc(8, 4);
        if (h2 <= 0) return 2;
        launch_kernel(h2, 8, 8);
        __flux_gpu_sync();
        if (!check(__flux_gpu_read_i32(h2, 7) == 42, "launch after cleanup")) return 1;
        __flux_gpu_free(h);
        __flux_gpu_free(h2);
        __flux_gpu_cleanup();
        printf("gpu-vulkan-launch-safety-ok\n");
        return 0;
    }
    if (strcmp(mode, "vk_future_safety") == 0) {
        if (!init_vulkan_from_file(spv)) return 2;
        long h = __flux_gpu_alloc(64, 4);
        if (h <= 0) return 2;
        launch_kernel(h, 64, 64);
        int64_t t1 = __flux_gpu_submit();
        if (!check(t1 > 0, "submit returns a future token")) return 1;
        if (!check(__flux_gpu_future_wait(999999) == 0, "stale future wait is rejected")) return 1;
        if (!check(__flux_gpu_future_done(999999) == 0, "stale future done is rejected")) return 1;
        if (!check(__flux_gpu_future_gpu_ns(999999) == 0, "stale future time is zero")) return 1;
        if (!check(__flux_gpu_future_wait(0) == 1, "zero future is complete")) return 1;
        if (!check(__flux_gpu_future_wait(t1) == 1, "future wait completes")) return 1;
        if (!check(__flux_gpu_future_gpu_ns(t1) > 0, "future GPU time is reported")) return 1;
        launch_kernel(h, 64, 64);
        int64_t t2 = __flux_gpu_submit();
        if (!check(t2 > 0, "second submit returns a token")) return 1;
        if (!check(__flux_gpu_future_wait(t2) == 1, "second future wait completes")) return 1;
        if (!check(__flux_gpu_future_wait(t1) == 0, "recycled future token is stale")) return 1;
        __flux_gpu_cleanup();
        if (!check(__flux_gpu_read_i32(h, 63) == 42, "result after async cleanup")) return 1;
        __flux_gpu_free(h);
        printf("gpu-vulkan-future-safety-ok\n");
        return 0;
    }
    fprintf(stderr, "unknown mode %s\n", mode);
    return 2;
}
