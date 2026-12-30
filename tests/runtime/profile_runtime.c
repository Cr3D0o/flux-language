// Runtime harness for the FLUX profiler core. It drives the instrumentation
// hooks directly, including allocations, a deliberate leak, lifetime tracking,
// threads, tasks and GPU counters, then writes a JSON profile via FLUX_PROF_OUT.
#include "flux_prof.h"
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint64_t g_fn_slot = 0;
static uint64_t g_br_slot = 0;
static uint64_t g_worker_fn_slot = 0;
static uint64_t g_worker_br_slot = 0;
static volatile uint64_t g_worker_spin_sink = 0;

static void *worker(void *arg) {
    (void)arg;
    __flux_prof_thread_role("worker", 0);
    for (int i = 0; i < 50; i++) {
        __flux_prof_enter(&g_worker_fn_slot, "worker_fn");
        __flux_prof_branch(&g_worker_br_slot, "worker_fn", 1, i % 2 == 0);
        // Keep each instrumented call longer than timer granularity so the
        // recorded function time cannot legitimately round to zero.
        for (int k = 0; k < 1000; k++) g_worker_spin_sink += (uint64_t)(k ^ i);
        __flux_prof_exit();
    }
    void *p = malloc(32);
    __flux_prof_alloc_hook(p, 32, 0);
    __flux_prof_free_hook(p);
    free(p);
    __flux_prof_task_exec(1000);
    return NULL;
}

int main(void) {
    __flux_prof_init();
    // Instrumented function with nested calls and branch outcomes.
    for (int i = 0; i < 100; i++) {
        __flux_prof_enter(&g_fn_slot, "harness_main");
        __flux_prof_enter(&g_fn_slot, "harness_main"); // recursive-style nesting
        __flux_prof_branch(&g_br_slot, "harness_main", 3, i < 80);
        __flux_prof_exit();
        __flux_prof_exit();
    }

    // Allocation, realloc (in place and moving), free, lifetime and leak.
    void *a = malloc(64);
    __flux_prof_alloc_hook(a, 64, 0);
    void *b = malloc(100);
    __flux_prof_alloc_hook(b, 100, 0);
    // Keep the following chunk occupied so realloc must move the block,
    // matching the expected lifecycle on every allocator. Use volatile
    // accesses and blocks outside the tcache size range so the optimizer
    // cannot drop the guards and glibc cannot satisfy them from tcache.
    volatile unsigned char *guard_b = (volatile unsigned char *)malloc(2048);
    if (!guard_b) return 3;
    guard_b[0] = 1;
    void *c = realloc(b, 200);
    __flux_prof_realloc_hook(b, c, 100, 200, 0);
    free(c);
    __flux_prof_free_hook(c);
    free(a);
    __flux_prof_free_hook(a);
    void *d = malloc(128);
    __flux_prof_alloc_hook(d, 128, 0);
    volatile unsigned char *guard_d = (volatile unsigned char *)malloc(2048);
    if (!guard_d) return 3;
    guard_d[0] = 1;
    void *e = realloc(d, 300);
    __flux_prof_realloc_hook(d, e, 128, 300, 0);
    free(e);
    __flux_prof_free_hook(e);
    if (guard_b[0] != 1 || guard_d[0] != 1) return 3;
    free((void *)guard_b);
    free((void *)guard_d);
    // Deliberate leak: 77 bytes remains live at flush.
    void *leak = malloc(77);
    size_t touch = 77;
    memset(leak, 1, touch);
    __flux_prof_alloc_hook(leak, 77, 0);
    (void)touch;

    __flux_prof_memcpy(4096);
    __flux_prof_memcpy(256);

    __flux_prof_task_spawn(4);
    __flux_prof_task_join(2000, 500, 1);
    __flux_prof_task_idle(300);
    __flux_prof_task_steal(2);

    __flux_prof_gpu_info(1, 1, "Test GPU");
    __flux_prof_gpu_alloc(4096);
    __flux_prof_gpu_free(1024);
    __flux_prof_gpu_launch(100, 4096, 2);
    __flux_prof_gpu_submit(50);
    __flux_prof_gpu_kernel(5000);
    __flux_prof_gpu_sync(4000, 2000);
    __flux_prof_gpu_future_wait(1500, 1000);
    __flux_prof_gpu_transfer(0, 4096, 800);
    __flux_prof_gpu_transfer(1, 2048, 400);
    __flux_prof_gpu_dep_wait(700, 1);
    __flux_prof_sched_task(1, 0, 0, 3000);

    pthread_t th;
    if (pthread_create(&th, NULL, worker, NULL) != 0) return 2;
    pthread_join(th, NULL);

    __flux_prof_flush();
    // Keep the leak reachable so the compiler does not remove it.
    printf("profile harness ok %d\n", ((volatile unsigned char *)leak)[0]);
    return 0;
}
