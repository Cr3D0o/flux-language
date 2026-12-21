// Weak profiling hooks shared by the FLUX runtime and the optional profiler.
//
// The profiler object (flux_prof.c) is only pulled into a link when an
// instrumented program references __flux_prof_enter/exit/branch. Normal release
// builds leave these weak references unresolved (NULL), so the runtime pays
// only one predicted branch on allocation and GPU entry points.
#ifndef FLUX_PROF_H
#define FLUX_PROF_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Compiler-instrumented hooks (strong references from LLVM IR only in
// --profile builds).
void __flux_prof_enter(void *slot, const char *name);
void __flux_prof_exit(void);
void __flux_prof_branch(void *slot, const char *name, int64_t block, int cond);
void __flux_prof_memcpy(uint64_t size);

// Runtime hooks. Weak no-op defaults live in flux_rt.c (always linked), so a
// normal binary has no profiler dependency, lock, timing or memory cost. In a
// profiled link the strong definitions in flux_prof.o override the defaults.
void __flux_prof_alloc_hook(void *ptr, uint64_t requested, uint64_t usable);
void __flux_prof_realloc_hook(void *old_ptr, void *new_ptr, uint64_t old_requested,
                              uint64_t new_requested, uint64_t new_usable);
void __flux_prof_free_hook(void *ptr);
void __flux_prof_thread_role(const char *role, int index);
void __flux_prof_task_spawn(uint64_t count);
void __flux_prof_task_exec(uint64_t ns);
void __flux_prof_task_join(uint64_t wall_ns, uint64_t wait_ns, uint64_t sleeper);
void __flux_prof_task_idle(uint64_t ns);
void __flux_prof_task_steal(uint64_t count);
void __flux_prof_gpu_info(int backend, int available, const char *device);
void __flux_prof_gpu_alloc(uint64_t bytes);
void __flux_prof_gpu_free(uint64_t bytes);
void __flux_prof_gpu_launch(uint64_t encode_ns, uint64_t working_set_bytes, uint64_t nbufs);
void __flux_prof_gpu_kernel(uint64_t gpu_ns);
void __flux_prof_gpu_submit(uint64_t submit_ns);
void __flux_prof_gpu_sync(uint64_t wall_ns, uint64_t gpu_ns);
void __flux_prof_gpu_future_wait(uint64_t wall_ns, uint64_t gpu_ns);
void __flux_prof_gpu_transfer(int direction, uint64_t bytes, uint64_t wall_ns);
void __flux_prof_gpu_dep_wait(uint64_t ns, uint64_t handles);
void __flux_prof_sched_task(int target, int skipped, uint64_t cpu_ns, uint64_t gpu_ns);
void __flux_prof_gpu_cleanup(uint64_t gpu_ns);

// Fast-path branch profiling: instrumented IR reads this flag and increments
// registered LLVM counter globals directly with atomicrmw.
extern unsigned char __flux_prof_active;
void __flux_prof_register_branch(void *taken, void *not_taken, const char *name, int64_t block);
void __flux_prof_init(void);
void __flux_prof_flush(void);

#ifdef __cplusplus
}
#endif

#endif
