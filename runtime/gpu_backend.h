// Unified FLUX GPU backend interface.
//
// The compiler selects one backend per executable and emits a backend-specific
// kernel artifact (MSL source, CUDA source, SPIR-V binary or HIP source). The
// runtime dispatcher in gpu_dispatch.c routes the stable __flux_gpu_* ABI to
// the selected backend's FluxGpuBackendOps table. Each backend owns its own
// device discovery, capabilities, device selection, kernel compilation, buffer
// table, command submission, synchronisation, futures, error reporting and
// cleanup.
#ifndef FLUX_GPU_BACKEND_H
#define FLUX_GPU_BACKEND_H

#include <stddef.h>
#include <stdint.h>

enum {
    FLUX_GPU_BACKEND_NONE = 0,
    FLUX_GPU_BACKEND_METAL = 1,
    FLUX_GPU_BACKEND_CUDA = 2,
    FLUX_GPU_BACKEND_VULKAN = 3,
    FLUX_GPU_BACKEND_ROCM = 4,
};

typedef struct FluxGpuCaps {
    int available;
    int unified_memory;
    int64_t max_threads_per_group;
    int64_t max_shared_bytes;
    int64_t subgroup_size;
    int64_t global_bytes;
    int64_t device_count;
    int64_t selected_device;
    int64_t compute_capability_major;
    int64_t compute_capability_minor;
    int64_t max_threads_dim[3];
    int64_t api_version;
    int64_t multiprocessor_count;
    char device_name[128];
} FluxGpuCaps;

typedef struct FluxSchedOps {
    void (*add_f32)(long out_h, long a_h, long b_h);
    int64_t (*add_f32_async)(long out_h, long a_h, long b_h);
    void (*scale_f32)(long out_h, long a_h, float alpha);
    int64_t (*scale_f32_async)(long out_h, long a_h, float alpha);
    void (*stencil_i32)(long out_h, long in_h, uint64_t width, uint64_t height);
    int64_t (*stencil_i32_async)(long out_h, long in_h, uint64_t width, uint64_t height);
    void (*matmul_f32)(long out_h, long a_h, long b_h, uint64_t n);
    int64_t (*matmul_f32_async)(long out_h, long a_h, long b_h, uint64_t n);
    int64_t (*reduce_i32)(long a_h);
    void (*set_mode)(int32_t mode);
    int32_t (*get_mode)(void);
    int32_t (*available)(void);
    void (*calibrate)(void);
    void (*set_memory_budget)(int64_t bytes);
    int32_t (*memory_pressure)(void);
    void (*set_latency_mode)(int32_t on);
    int32_t (*latency_mode)(void);
    int32_t (*last_target)(void);
    int64_t (*last_cpu_elems)(void);
    int64_t (*last_gpu_elems)(void);
    int64_t (*last_cpu_ns)(void);
    int64_t (*last_gpu_ns)(void);
    int64_t (*last_sync_ns)(void);
    int64_t (*last_transfer_bytes)(void);
    void (*stats_reset)(void);
    int64_t (*stats_cpu_jobs)(void);
    int64_t (*stats_gpu_jobs)(void);
    int64_t (*stats_hybrid_jobs)(void);
    int64_t (*stats_skipped_gpu)(void);
    int64_t (*stats_copies_bytes)(void);
    int64_t (*stats_syncs)(void);
    int64_t (*stats_sync_ns)(void);
    int64_t (*cpu_bw_mbps)(void);
    int64_t (*gpu_bw_mbps)(void);
    int64_t (*gpu_launch_ns)(void);
    int32_t (*wait)(int64_t token);
    int32_t (*done)(int64_t token);
    int32_t (*task_target)(int64_t token);
    int64_t (*task_gpu_ns)(int64_t token);
} FluxSchedOps;

typedef struct FluxGpuBackendOps {
    int kind;
    const char *name;
    int (*available)(void);
    int64_t (*device_count)(void);
    int (*select_device)(int64_t index);
    int64_t (*device_index)(void);
    int (*caps)(FluxGpuCaps *out);
    void (*init_text)(const char *source, int count);
    void (*init_binary)(const uint8_t *data, uint64_t len, int count);
    long (*alloc)(uint64_t count, uint64_t elem_size);
    void (*free)(long handle);
    void (*fill_f32)(long handle, uint64_t count, float value);
    void (*fill_f64)(long handle, uint64_t count, double value);
    void (*fill_i32)(long handle, uint64_t count, int32_t value);
    void (*fill_u32)(long handle, uint64_t count, uint32_t value);
    float (*read_f32)(long handle, uint64_t index);
    double (*read_f64)(long handle, uint64_t index);
    int32_t (*read_i32)(long handle, uint64_t index);
    uint32_t (*read_u32)(long handle, uint64_t index);
    void (*write_f32)(long handle, uint64_t index, float value);
    void (*write_f64)(long handle, uint64_t index, double value);
    void (*write_i32)(long handle, uint64_t index, int32_t value);
    void (*write_u32)(long handle, uint64_t index, uint32_t value);
    void (*upload)(long handle, const void *src, uint64_t count, uint64_t elem_size);
    void (*download)(long handle, void *dst, uint64_t count, uint64_t elem_size);
    void (*launch)(int kernel_id, const long *handles, int nbufs, const uint64_t *slots, int nslots, long grid, long group);
    void (*sync)(void);
    int64_t (*submit)(void);
    int32_t (*future_wait)(int64_t token);
    int32_t (*future_done)(int64_t token);
    int64_t (*future_gpu_ns)(int64_t token);
    int64_t (*last_gpu_ns)(void);
    uint64_t (*bytes)(long handle);
    void (*cleanup)(void);
    void (*validate_init_text)(const char *source, int count);
    void (*validate_init_binary)(const uint8_t *data, uint64_t len, int count);
    const FluxSchedOps *sched_ops;
} FluxGpuBackendOps;

#endif
