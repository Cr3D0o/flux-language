// FLUX opt-in profiler core.
//
// This object is only linked into programs compiled with --profile. It records
// function timing/call counts, branch outcomes, allocation lifetimes and
// fragmentation, copy traffic, thread/task scheduling and GPU activity. The
// report is written as JSON at process exit to FLUX_PROF_OUT.
//
// Nothing in this file is referenced by normal release builds. Runtime hook
// calls use weak no-op defaults in flux_rt.c, so non-profiled binaries never
// pull this archive member and pay no timing, locking or memory overhead here.
#define _GNU_SOURCE
#include "flux_prof.h"

#include <errno.h>
#include <inttypes.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <time.h>

#if defined(__APPLE__)
#include <mach/mach.h>
#include <malloc/malloc.h>
#define FLUX_PROF_USABLE(ptr) ((uint64_t)malloc_size(ptr))
#define FLUX_PROF_HAS_USABLE 1
#elif defined(__linux__)
#include <malloc.h>
#include <sys/syscall.h>
#include <unistd.h>
#define FLUX_PROF_USABLE(ptr) ((uint64_t)malloc_usable_size(ptr))
#define FLUX_PROF_HAS_USABLE 1
#else
#define FLUX_PROF_USABLE(ptr) (0)
#define FLUX_PROF_HAS_USABLE 0
#endif

#define PROF_MAX_DEPTH 256
#define PROF_MAX_THREADS 128
#define PROF_MAX_FUNCS 8192
#define PROF_MAX_SITES 16384
#define PROF_LEAK_SAMPLE_MAX 8

// ---------------------------------------------------------------------------
// Basic state
// ---------------------------------------------------------------------------

static int g_enabled = 1;
// Fast-path flag read directly by instrumented branch IR. Zero when disabled.
unsigned char __flux_prof_active = 0;
static int g_initialized = 0;
static int g_flushed = 0;
static char g_out_path[1024];
static uint64_t g_start_ns = 0;
static uint64_t g_start_user_ns = 0;
static uint64_t g_start_sys_ns = 0;

static pthread_mutex_t g_reg_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t g_mem_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t g_gpu_mu = PTHREAD_MUTEX_INITIALIZER;

static uint64_t prof_now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

typedef struct ProfFunc {
    char *name;
    _Atomic uint64_t calls;
    _Atomic uint64_t self_ns;
    _Atomic uint64_t total_ns;
    _Atomic uint64_t max_self_ns;
} ProfFunc;

typedef struct ProfSite {
    int fn_id; // zero-based function index
    int64_t block;
    _Atomic uint64_t taken;
    _Atomic uint64_t not_taken;
    // Instrumented IR branches increment LLVM globals through these pointers;
    // direct C hook callers use the internal counters above.
    _Atomic uint64_t *taken_ptr;
    _Atomic uint64_t *not_taken_ptr;
} ProfSite;

typedef struct ProfThread {
    int used;
    char role[24];
    char name[32];
    int index;
    pthread_t tid;
    _Atomic uint64_t func_ns;
    _Atomic uint64_t busy_ns;
    _Atomic uint64_t top_calls;
} ProfThread;

static ProfFunc *g_funcs = NULL;
static int g_func_count = 0;
static int g_func_cap = 0;
static ProfSite *g_sites = NULL;
static int g_site_count = 0;
static int g_site_cap = 0;
static ProfThread g_threads[PROF_MAX_THREADS];
static int g_thread_count = 0;

typedef struct ProfFrame {
    uint64_t fn_id; // one-based, zero means lost/overflow sentinel
    uint64_t start_ns;
    uint64_t child_ns;
} ProfFrame;

typedef struct ProfTls {
    ProfFrame frames[PROF_MAX_DEPTH];
    int depth;
    int skipped;
    int thread_slot; // one-based index into g_threads, zero = unregistered
} ProfTls;

static _Thread_local ProfTls t_tls;

static int ensure_thread(void) {
    if (t_tls.thread_slot > 0) return 1;
    pthread_t self = pthread_self();
    pthread_mutex_lock(&g_reg_mu);
    for (int i = 0; i < g_thread_count; i++) {
        if (g_threads[i].used && pthread_equal(g_threads[i].tid, self)) {
            t_tls.thread_slot = i + 1;
            pthread_mutex_unlock(&g_reg_mu);
            return 1;
        }
    }
    int slot = -1;
    if (g_thread_count < PROF_MAX_THREADS) {
        slot = g_thread_count++;
    } else {
        for (int i = 0; i < PROF_MAX_THREADS; i++) {
            if (!g_threads[i].used) { slot = i; break; }
        }
    }
    if (slot >= 0) {
        ProfThread *t = &g_threads[slot];
        memset(t, 0, sizeof(*t));
        t->used = 1;
        t->index = slot;
        t->tid = self;
        snprintf(t->role, sizeof(t->role), "thread");
        snprintf(t->name, sizeof(t->name), "thread-%d", slot);
        atomic_init(&t->func_ns, 0);
        atomic_init(&t->busy_ns, 0);
        atomic_init(&t->top_calls, 0);
        t_tls.thread_slot = slot + 1;
    }
    pthread_mutex_unlock(&g_reg_mu);
    return slot >= 0;
}

static int find_or_add_func_locked(const char *name, int *added) {
    if (added) *added = 0;
    if (!name) return -1;
    for (int i = 0; i < g_func_count; i++) {
        if (strcmp(g_funcs[i].name, name) == 0) return i;
    }
    if (g_func_count >= PROF_MAX_FUNCS) return -1;
    if (g_func_count == g_func_cap) {
        int ncap = g_func_cap ? g_func_cap * 2 : 64;
        if (ncap > PROF_MAX_FUNCS) ncap = PROF_MAX_FUNCS;
        ProfFunc *nf = (ProfFunc *)realloc(g_funcs, (size_t)ncap * sizeof(ProfFunc));
        if (!nf) return -1;
        g_funcs = nf;
        g_func_cap = ncap;
    }
    char *copy = strdup(name);
    if (!copy) return -1;
    int idx = g_func_count++;
    g_funcs[idx].name = copy;
    atomic_init(&g_funcs[idx].calls, 0);
    atomic_init(&g_funcs[idx].self_ns, 0);
    atomic_init(&g_funcs[idx].total_ns, 0);
    atomic_init(&g_funcs[idx].max_self_ns, 0);
    if (added) *added = 1;
    return idx;
}

static uint64_t enter_slot(void *slot_ptr, const char *name) {
    uint64_t id = __atomic_load_n((uint64_t *)slot_ptr, __ATOMIC_ACQUIRE);
    if (id != 0) return id;
    if (!name) return 0;
    pthread_mutex_lock(&g_reg_mu);
    int idx = find_or_add_func_locked(name, NULL);
    pthread_mutex_unlock(&g_reg_mu);
    if (idx < 0) return 0;
    id = (uint64_t)idx + 1u;
    __atomic_store_n((uint64_t *)slot_ptr, id, __ATOMIC_RELEASE);
    return id;
}

static void update_max(_Atomic uint64_t *dst, uint64_t value) {
    uint64_t cur = atomic_load_explicit(dst, memory_order_relaxed);
    while (value > cur) {
        if (atomic_compare_exchange_weak_explicit(dst, &cur, value, memory_order_relaxed, memory_order_relaxed)) break;
    }
}

// ---------------------------------------------------------------------------
// Function, branch and copy instrumentation
// ---------------------------------------------------------------------------

void __flux_prof_enter(void *slot, const char *name) {
    if (!g_enabled) return;
    uint64_t id = enter_slot(slot, name);
    if (id == 0) return;
    if (t_tls.depth >= PROF_MAX_DEPTH) {
        t_tls.skipped++;
        return;
    }
    ensure_thread();
    ProfFunc *f = &g_funcs[id - 1u];
    atomic_fetch_add_explicit(&f->calls, 1, memory_order_relaxed);
    ProfFrame *fr = &t_tls.frames[t_tls.depth++];
    fr->fn_id = id;
    fr->start_ns = prof_now_ns();
    fr->child_ns = 0;
}

void __flux_prof_exit(void) {
    if (!g_enabled) return;
    if (t_tls.skipped > 0) {
        t_tls.skipped--;
        return;
    }
    if (t_tls.depth <= 0) return;
    ProfFrame fr = t_tls.frames[--t_tls.depth];
    uint64_t end = prof_now_ns();
    uint64_t inclusive = end >= fr.start_ns ? end - fr.start_ns : 0;
    uint64_t self = inclusive >= fr.child_ns ? inclusive - fr.child_ns : 0;
    if (fr.fn_id >= 1 && fr.fn_id <= (uint64_t)g_func_count) {
        ProfFunc *f = &g_funcs[fr.fn_id - 1u];
        atomic_fetch_add_explicit(&f->self_ns, self, memory_order_relaxed);
        atomic_fetch_add_explicit(&f->total_ns, inclusive, memory_order_relaxed);
        update_max(&f->max_self_ns, self);
    }
    if (t_tls.depth > 0) {
        t_tls.frames[t_tls.depth - 1].child_ns += inclusive;
    } else if (t_tls.thread_slot > 0 && t_tls.thread_slot <= g_thread_count) {
        ProfThread *th = &g_threads[t_tls.thread_slot - 1];
        atomic_fetch_add_explicit(&th->func_ns, inclusive, memory_order_relaxed);
        atomic_fetch_add_explicit(&th->top_calls, 1, memory_order_relaxed);
    }
}

void __flux_prof_branch(void *slot, const char *name, int64_t block, int cond) {
    if (!g_enabled) return;
    uint64_t id = __atomic_load_n((uint64_t *)slot, __ATOMIC_ACQUIRE);
    if (id == 0) {
        pthread_mutex_lock(&g_reg_mu);
        int fn_idx = find_or_add_func_locked(name, NULL);
        if (fn_idx >= 0 && g_site_count < PROF_MAX_SITES) {
            if (g_site_count == g_site_cap) {
                int ncap = g_site_cap ? g_site_cap * 2 : 128;
                if (ncap > PROF_MAX_SITES) ncap = PROF_MAX_SITES;
                ProfSite *ns = (ProfSite *)realloc(g_sites, (size_t)ncap * sizeof(ProfSite));
                if (ns) { g_sites = ns; g_site_cap = ncap; }
            }
            if (g_site_count < g_site_cap) {
                ProfSite *s = &g_sites[g_site_count];
                s->fn_id = fn_idx;
                s->block = block;
                atomic_init(&s->taken, 0);
                atomic_init(&s->not_taken, 0);
                s->taken_ptr = &s->taken;
                s->not_taken_ptr = &s->not_taken;
                id = (uint64_t)g_site_count + 1u;
                g_site_count++;
                __atomic_store_n((uint64_t *)slot, id, __ATOMIC_RELEASE);
            }
        }
        pthread_mutex_unlock(&g_reg_mu);
    }
    if (id == 0 || id > (uint64_t)g_site_count) return;
    ProfSite *s = &g_sites[id - 1u];
    _Atomic uint64_t *ctr = cond ? s->taken_ptr : s->not_taken_ptr;
    if (ctr) atomic_fetch_add_explicit(ctr, 1, memory_order_relaxed);
}

// Registered once from instrumented main; branch counts are then incremented
// inline in LLVM IR (atomicrmw) without a per-branch function call.
void __flux_prof_register_branch(void *taken_ptr, void *not_taken_ptr, const char *name, int64_t block) {
    if (!g_enabled || !taken_ptr || !not_taken_ptr) return;
    pthread_mutex_lock(&g_reg_mu);
    int fn_idx = find_or_add_func_locked(name, NULL);
    if (fn_idx >= 0 && g_site_count < PROF_MAX_SITES) {
        if (g_site_count == g_site_cap) {
            int ncap = g_site_cap ? g_site_cap * 2 : 128;
            if (ncap > PROF_MAX_SITES) ncap = PROF_MAX_SITES;
            ProfSite *ns = (ProfSite *)realloc(g_sites, (size_t)ncap * sizeof(ProfSite));
            if (ns) { g_sites = ns; g_site_cap = ncap; }
        }
        if (g_site_count < g_site_cap) {
            ProfSite *s = &g_sites[g_site_count++];
            s->fn_id = fn_idx;
            s->block = block;
            s->taken_ptr = (_Atomic uint64_t *)taken_ptr;
            s->not_taken_ptr = (_Atomic uint64_t *)not_taken_ptr;
            atomic_init(&s->taken, 0);
            atomic_init(&s->not_taken, 0);
        }
    }
    pthread_mutex_unlock(&g_reg_mu);
}

static _Atomic uint64_t g_memcpy_calls = 0;
static _Atomic uint64_t g_memcpy_bytes = 0;

void __flux_prof_memcpy(uint64_t size) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_memcpy_calls, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_memcpy_bytes, size, memory_order_relaxed);
}

// ---------------------------------------------------------------------------
// Memory allocation tracking and lifetime analysis
// ---------------------------------------------------------------------------

typedef struct AllocEnt {
    void *ptr;
    uint64_t requested;
    uint64_t usable;
    uint64_t alloc_ns;
    uint64_t seq;
    int next;
    int bucket;
    int used;
} AllocEnt;

static AllocEnt *g_allocs = NULL;
static int g_alloc_count = 0;
static int g_alloc_cap = 0;
static int *g_alloc_buckets = NULL;
static int g_alloc_bucket_cap = 0;
static uint64_t g_alloc_seq = 0;

static _Atomic uint64_t g_alloc_calls = 0;
static _Atomic uint64_t g_alloc_bytes = 0;
static _Atomic uint64_t g_realloc_calls = 0;
static _Atomic uint64_t g_realloc_moved = 0;
static _Atomic uint64_t g_free_calls = 0;
static _Atomic uint64_t g_untracked_frees = 0;
static _Atomic uint64_t g_live_bytes = 0;
static _Atomic uint64_t g_live_usable = 0;
static _Atomic uint64_t g_peak_live_bytes = 0;
static _Atomic uint64_t g_live_blocks = 0;
static _Atomic uint64_t g_hist[8];
static _Atomic uint64_t g_lifetime_count = 0;
static _Atomic uint64_t g_lifetime_sum_ns = 0;
static _Atomic uint64_t g_lifetime_max_ns = 0;

static uint64_t hist_bucket(uint64_t size) {
    if (size < 16) return 0;
    if (size < 64) return 1;
    if (size < 256) return 2;
    if (size < 1024) return 3;
    if (size < 4096) return 4;
    if (size < 65536) return 5;
    if (size < 1048576) return 6;
    return 7;
}

static size_t ptr_hash(void *p, size_t cap) {
    uintptr_t x = (uintptr_t)p;
    x ^= x >> 33;
    x *= (uintptr_t)0xff51afd7ed558ccdULL;
    x ^= x >> 33;
    return (size_t)(x & (cap - 1));
}

static int alloc_table_grow_locked(void) {
    int ncap = g_alloc_bucket_cap ? g_alloc_bucket_cap * 2 : 512;
    int *nb = (int *)malloc((size_t)ncap * sizeof(int));
    if (!nb) return 0;
    for (int i = 0; i < ncap; i++) nb[i] = -1;
    for (int i = 0; i < g_alloc_count; i++) {
        if (!g_allocs[i].used) continue;
        size_t b = ptr_hash(g_allocs[i].ptr, (size_t)ncap);
        g_allocs[i].bucket = (int)b;
        g_allocs[i].next = nb[b];
        nb[b] = i;
    }
    free(g_alloc_buckets);
    g_alloc_buckets = nb;
    g_alloc_bucket_cap = ncap;
    return 1;
}

static int alloc_find_locked(void *ptr) {
    if (!ptr || g_alloc_bucket_cap == 0) return -1;
    size_t b = ptr_hash(ptr, (size_t)g_alloc_bucket_cap);
    for (int i = g_alloc_buckets[b]; i >= 0; i = g_allocs[i].next) {
        if (g_allocs[i].used && g_allocs[i].ptr == ptr) return i;
    }
    return -1;
}

static void alloc_remove_locked(int idx, uint64_t now, int count_lifetime) {
    AllocEnt *e = &g_allocs[idx];
    uint64_t requested = e->requested;
    uint64_t usable = e->usable;
    uint64_t lifetime = now >= e->alloc_ns ? now - e->alloc_ns : 0;
    int bucket = e->bucket;
    int prev = -1;
    for (int i = g_alloc_buckets[bucket]; i >= 0; i = g_allocs[i].next) {
        if (i == idx) {
            if (prev < 0) g_alloc_buckets[bucket] = e->next;
            else g_allocs[prev].next = e->next;
            break;
        }
        prev = i;
    }
    e->used = 0;
    e->ptr = NULL;
    uint64_t live = atomic_load_explicit(&g_live_bytes, memory_order_relaxed);
    atomic_store_explicit(&g_live_bytes, live >= requested ? live - requested : 0, memory_order_relaxed);
    uint64_t usable_live = atomic_load_explicit(&g_live_usable, memory_order_relaxed);
    atomic_store_explicit(&g_live_usable, usable_live >= usable ? usable_live - usable : 0, memory_order_relaxed);
    atomic_fetch_sub_explicit(&g_live_blocks, 1, memory_order_relaxed);
    if (count_lifetime) {
        atomic_fetch_add_explicit(&g_lifetime_count, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&g_lifetime_sum_ns, lifetime, memory_order_relaxed);
        update_max(&g_lifetime_max_ns, lifetime);
    }
}

static void alloc_add_locked(void *ptr, uint64_t requested, uint64_t usable, uint64_t now) {
    if (!ptr) return;
    if (g_alloc_bucket_cap == 0 && !alloc_table_grow_locked()) return;
    while (g_alloc_count >= (g_alloc_bucket_cap * 3) / 4) {
        if (!alloc_table_grow_locked()) return;
    }
    int idx = -1;
    for (int i = 0; i < g_alloc_count; i++) {
        if (!g_allocs[i].used) { idx = i; break; }
    }
    if (idx < 0) {
        if (g_alloc_count >= g_alloc_cap) {
            int ncap = g_alloc_cap ? g_alloc_cap * 2 : 256;
            AllocEnt *ne = (AllocEnt *)realloc(g_allocs, (size_t)ncap * sizeof(AllocEnt));
            if (!ne) return;
            g_allocs = ne;
            g_alloc_cap = ncap;
        }
        idx = g_alloc_count++;
    }
    AllocEnt *e = &g_allocs[idx];
    memset(e, 0, sizeof(*e));
    e->ptr = ptr;
    e->requested = requested;
    e->usable = usable;
    e->alloc_ns = now;
    e->seq = ++g_alloc_seq;
    e->used = 1;
    size_t b = ptr_hash(ptr, (size_t)g_alloc_bucket_cap);
    e->bucket = (int)b;
    e->next = g_alloc_buckets[b];
    g_alloc_buckets[b] = idx;

    atomic_fetch_add_explicit(&g_alloc_bytes, requested, memory_order_relaxed);
    uint64_t live = atomic_fetch_add_explicit(&g_live_bytes, requested, memory_order_relaxed) + requested;
    atomic_store_explicit(&g_live_usable,
        atomic_load_explicit(&g_live_usable, memory_order_relaxed) + usable, memory_order_relaxed);
    update_max(&g_peak_live_bytes, live);
    atomic_fetch_add_explicit(&g_live_blocks, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_hist[hist_bucket(requested)], 1, memory_order_relaxed);
}

void __flux_prof_alloc_hook(void *ptr, uint64_t requested, uint64_t usable) {
    if (!g_enabled || !ptr) return;
    if (usable == 0) {
#if FLUX_PROF_HAS_USABLE
        usable = FLUX_PROF_USABLE(ptr);
#else
        usable = requested;
#endif
    }
    if (usable < requested) usable = requested;
    uint64_t now = prof_now_ns();
    pthread_mutex_lock(&g_mem_mu);
    atomic_fetch_add_explicit(&g_alloc_calls, 1, memory_order_relaxed);
    alloc_add_locked(ptr, requested, usable, now);
    pthread_mutex_unlock(&g_mem_mu);
}

void __flux_prof_realloc_hook(void *old_ptr, void *new_ptr, uint64_t old_requested,
                              uint64_t new_requested, uint64_t new_usable) {
    if (!g_enabled || !new_ptr) return;
    (void)old_requested;
    if (new_usable == 0) {
#if FLUX_PROF_HAS_USABLE
        new_usable = FLUX_PROF_USABLE(new_ptr);
#else
        new_usable = new_requested;
#endif
    }
    if (new_usable < new_requested) new_usable = new_requested;
    uint64_t now = prof_now_ns();
    pthread_mutex_lock(&g_mem_mu);
    atomic_fetch_add_explicit(&g_realloc_calls, 1, memory_order_relaxed);
    if (!old_ptr) {
        atomic_fetch_add_explicit(&g_alloc_calls, 1, memory_order_relaxed);
        alloc_add_locked(new_ptr, new_requested, new_usable, now);
    } else if (old_ptr == new_ptr) {
        int idx = alloc_find_locked(old_ptr);
        if (idx >= 0) {
            AllocEnt *e = &g_allocs[idx];
            uint64_t old_req = e->requested;
            uint64_t old_usable = e->usable;
            e->requested = new_requested;
            e->usable = new_usable;
            uint64_t live = atomic_load_explicit(&g_live_bytes, memory_order_relaxed);
            uint64_t nlive = live >= old_req ? live - old_req + new_requested : new_requested;
            atomic_store_explicit(&g_live_bytes, nlive, memory_order_relaxed);
            update_max(&g_peak_live_bytes, nlive);
            uint64_t usable_live = atomic_load_explicit(&g_live_usable, memory_order_relaxed);
            uint64_t nusable = usable_live >= old_usable ? usable_live - old_usable + new_usable : new_usable;
            atomic_store_explicit(&g_live_usable, nusable, memory_order_relaxed);
            // Account for growth the same way as a moved realloc so the
            // reported totals do not depend on the allocator growing in place.
            atomic_fetch_add_explicit(&g_alloc_bytes, new_requested, memory_order_relaxed);
            atomic_fetch_add_explicit(&g_hist[hist_bucket(new_requested)], 1, memory_order_relaxed);
        } else {
            alloc_add_locked(new_ptr, new_requested, new_usable, now);
        }
    } else {
        atomic_fetch_add_explicit(&g_realloc_moved, 1, memory_order_relaxed);
        int idx = alloc_find_locked(old_ptr);
        if (idx >= 0) alloc_remove_locked(idx, now, 1);
        alloc_add_locked(new_ptr, new_requested, new_usable, now);
    }
    pthread_mutex_unlock(&g_mem_mu);
}

void __flux_prof_free_hook(void *ptr) {
    if (!g_enabled || !ptr) return;
    uint64_t now = prof_now_ns();
    pthread_mutex_lock(&g_mem_mu);
    atomic_fetch_add_explicit(&g_free_calls, 1, memory_order_relaxed);
    int idx = alloc_find_locked(ptr);
    if (idx >= 0) alloc_remove_locked(idx, now, 1);
    else atomic_fetch_add_explicit(&g_untracked_frees, 1, memory_order_relaxed);
    pthread_mutex_unlock(&g_mem_mu);
}

// ---------------------------------------------------------------------------
// Threads, tasks and scheduling
// ---------------------------------------------------------------------------

static _Atomic uint64_t g_task_spawned = 0;
static _Atomic uint64_t g_task_executed = 0;
static _Atomic uint64_t g_task_exec_ns = 0;
static _Atomic uint64_t g_task_join_calls = 0;
static _Atomic uint64_t g_task_join_wall_ns = 0;
static _Atomic uint64_t g_task_join_wait_ns = 0;
static _Atomic uint64_t g_task_join_sleeps = 0;
static _Atomic uint64_t g_task_idle_ns = 0;
static _Atomic uint64_t g_task_steals = 0;

void __flux_prof_thread_role(const char *role, int index) {
    if (!g_enabled) return;
    pthread_t self = pthread_self();
    pthread_mutex_lock(&g_reg_mu);
    int found = -1;
    for (int i = 0; i < PROF_MAX_THREADS; i++) {
        if (g_threads[i].used && pthread_equal(g_threads[i].tid, self)) {
            found = i;
            break;
        }
        if (found < 0 && i < g_thread_count && g_threads[i].used &&
            strcmp(g_threads[i].role, role ? role : "thread") == 0 &&
            g_threads[i].index == index && strcmp(g_threads[i].name, "main") != 0) {
            // Worker threads register before their first instrumented call.
            // Reuse a stale role entry only if no live TLS thread owns it;
            // otherwise create a fresh entry.
        }
    }
    if (found < 0) {
        for (int i = 0; i < g_thread_count; i++) {
            if (g_threads[i].used) continue;
            found = i;
            break;
        }
        if (found < 0 && g_thread_count < PROF_MAX_THREADS) found = g_thread_count++;
        if (found >= 0) {
            ProfThread *t = &g_threads[found];
            memset(t, 0, sizeof(*t));
            t->used = 1;
            t->tid = self;
            t->index = index;
            snprintf(t->role, sizeof(t->role), "%s", role ? role : "thread");
            snprintf(t->name, sizeof(t->name), "%s-%d", role ? role : "thread", index);
            atomic_init(&t->func_ns, 0);
            atomic_init(&t->busy_ns, 0);
            atomic_init(&t->top_calls, 0);
        }
    } else {
        ProfThread *t = &g_threads[found];
        t->index = index;
        snprintf(t->role, sizeof(t->role), "%s", role ? role : "thread");
        snprintf(t->name, sizeof(t->name), "%s-%d", role ? role : "thread", index);
    }
    if (found >= 0) t_tls.thread_slot = found + 1;
    pthread_mutex_unlock(&g_reg_mu);
}

void __flux_prof_task_spawn(uint64_t count) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_task_spawned, count, memory_order_relaxed);
}
void __flux_prof_task_exec(uint64_t ns) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_task_executed, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_task_exec_ns, ns, memory_order_relaxed);
    if (t_tls.thread_slot > 0 && t_tls.thread_slot <= g_thread_count) {
        atomic_fetch_add_explicit(&g_threads[t_tls.thread_slot - 1].busy_ns, ns, memory_order_relaxed);
    }
}
void __flux_prof_task_join(uint64_t wall_ns, uint64_t wait_ns, uint64_t sleeper) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_task_join_calls, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_task_join_wall_ns, wall_ns, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_task_join_wait_ns, wait_ns, memory_order_relaxed);
    if (sleeper) atomic_fetch_add_explicit(&g_task_join_sleeps, 1, memory_order_relaxed);
}
void __flux_prof_task_idle(uint64_t ns) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_task_idle_ns, ns, memory_order_relaxed);
}
void __flux_prof_task_steal(uint64_t count) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_task_steals, count, memory_order_relaxed);
}

// ---------------------------------------------------------------------------
// GPU activity (populated by gpu_dispatch.c and Metal hooks, real timings only)
// ---------------------------------------------------------------------------

static _Atomic int g_gpu_backend = 0;
static _Atomic int g_gpu_available = 0;
static char g_gpu_device[128];
static _Atomic uint64_t g_gpu_alloc_calls = 0;
static _Atomic uint64_t g_gpu_alloc_bytes = 0;
static _Atomic uint64_t g_gpu_free_calls = 0;
static _Atomic uint64_t g_gpu_live_bytes = 0;
static _Atomic uint64_t g_gpu_peak_bytes = 0;
static _Atomic uint64_t g_gpu_launches = 0;
static _Atomic uint64_t g_gpu_encode_ns = 0;
static _Atomic uint64_t g_gpu_working_set_bytes = 0;
static _Atomic uint64_t g_gpu_kernel_events = 0;
static _Atomic uint64_t g_gpu_kernel_ns = 0;
static _Atomic uint64_t g_gpu_submit_calls = 0;
static _Atomic uint64_t g_gpu_submit_ns = 0;
static _Atomic uint64_t g_gpu_sync_calls = 0;
static _Atomic uint64_t g_gpu_sync_wall_ns = 0;
static _Atomic uint64_t g_gpu_sync_gpu_ns = 0;
static _Atomic uint64_t g_gpu_future_waits = 0;
static _Atomic uint64_t g_gpu_future_wait_wall_ns = 0;
static _Atomic uint64_t g_gpu_future_wait_gpu_ns = 0;
static _Atomic uint64_t g_gpu_upload_calls = 0;
static _Atomic uint64_t g_gpu_upload_bytes = 0;
static _Atomic uint64_t g_gpu_upload_ns = 0;
static _Atomic uint64_t g_gpu_download_calls = 0;
static _Atomic uint64_t g_gpu_download_bytes = 0;
static _Atomic uint64_t g_gpu_download_ns = 0;
static _Atomic uint64_t g_gpu_dep_waits = 0;
static _Atomic uint64_t g_gpu_dep_wait_ns = 0;
static _Atomic uint64_t g_sched_cpu_jobs = 0;
static _Atomic uint64_t g_sched_gpu_jobs = 0;
static _Atomic uint64_t g_sched_hybrid_jobs = 0;
static _Atomic uint64_t g_sched_skipped_gpu = 0;
static _Atomic uint64_t g_sched_cpu_ns = 0;
static _Atomic uint64_t g_sched_gpu_ns = 0;

void __flux_prof_gpu_info(int backend, int available, const char *device) {
    if (!g_enabled) return;
    atomic_store_explicit(&g_gpu_backend, backend, memory_order_relaxed);
    atomic_store_explicit(&g_gpu_available, available ? 1 : 0, memory_order_relaxed);
    if (device) {
        pthread_mutex_lock(&g_gpu_mu);
        snprintf(g_gpu_device, sizeof(g_gpu_device), "%s", device);
        pthread_mutex_unlock(&g_gpu_mu);
    }
}

void __flux_prof_gpu_alloc(uint64_t bytes) {
    if (!g_enabled) return;
    uint64_t live = atomic_fetch_add_explicit(&g_gpu_live_bytes, bytes, memory_order_relaxed) + bytes;
    update_max(&g_gpu_peak_bytes, live);
    atomic_fetch_add_explicit(&g_gpu_alloc_calls, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_alloc_bytes, bytes, memory_order_relaxed);
}
void __flux_prof_gpu_free(uint64_t bytes) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_gpu_free_calls, 1, memory_order_relaxed);
    uint64_t live = atomic_load_explicit(&g_gpu_live_bytes, memory_order_relaxed);
    uint64_t next = live >= bytes ? live - bytes : 0;
    while (!atomic_compare_exchange_weak_explicit(&g_gpu_live_bytes, &live, next,
                                                  memory_order_relaxed, memory_order_relaxed)) {
        next = live >= bytes ? live - bytes : 0;
    }
}
void __flux_prof_gpu_launch(uint64_t encode_ns, uint64_t working_set_bytes, uint64_t nbufs) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_gpu_launches, nbufs > 0 ? 1 : 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_encode_ns, encode_ns, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_working_set_bytes, working_set_bytes, memory_order_relaxed);
}
void __flux_prof_gpu_kernel(uint64_t gpu_ns) {
    if (!g_enabled || gpu_ns == 0) return;
    atomic_fetch_add_explicit(&g_gpu_kernel_events, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_kernel_ns, gpu_ns, memory_order_relaxed);
}
void __flux_prof_gpu_submit(uint64_t submit_ns) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_gpu_submit_calls, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_submit_ns, submit_ns, memory_order_relaxed);
}
void __flux_prof_gpu_sync(uint64_t wall_ns, uint64_t gpu_ns) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_gpu_sync_calls, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_sync_wall_ns, wall_ns, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_sync_gpu_ns, gpu_ns, memory_order_relaxed);
}
void __flux_prof_gpu_future_wait(uint64_t wall_ns, uint64_t gpu_ns) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_gpu_future_waits, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_future_wait_wall_ns, wall_ns, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_future_wait_gpu_ns, gpu_ns, memory_order_relaxed);
}
void __flux_prof_gpu_transfer(int direction, uint64_t bytes, uint64_t wall_ns) {
    if (!g_enabled) return;
    if (direction == 0) {
        atomic_fetch_add_explicit(&g_gpu_upload_calls, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&g_gpu_upload_bytes, bytes, memory_order_relaxed);
        atomic_fetch_add_explicit(&g_gpu_upload_ns, wall_ns, memory_order_relaxed);
    } else {
        atomic_fetch_add_explicit(&g_gpu_download_calls, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&g_gpu_download_bytes, bytes, memory_order_relaxed);
        atomic_fetch_add_explicit(&g_gpu_download_ns, wall_ns, memory_order_relaxed);
    }
}
void __flux_prof_gpu_dep_wait(uint64_t ns, uint64_t handles) {
    if (!g_enabled) return;
    atomic_fetch_add_explicit(&g_gpu_dep_waits, handles > 0 ? handles : 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_gpu_dep_wait_ns, ns, memory_order_relaxed);
}
void __flux_prof_sched_task(int target, int skipped, uint64_t cpu_ns, uint64_t gpu_ns) {
    if (!g_enabled) return;
    if (target == 0) atomic_fetch_add_explicit(&g_sched_cpu_jobs, 1, memory_order_relaxed);
    else if (target == 1) atomic_fetch_add_explicit(&g_sched_gpu_jobs, 1, memory_order_relaxed);
    else atomic_fetch_add_explicit(&g_sched_hybrid_jobs, 1, memory_order_relaxed);
    if (skipped) atomic_fetch_add_explicit(&g_sched_skipped_gpu, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_sched_cpu_ns, cpu_ns, memory_order_relaxed);
    atomic_fetch_add_explicit(&g_sched_gpu_ns, gpu_ns, memory_order_relaxed);
    if (gpu_ns > 0) {
        atomic_fetch_add_explicit(&g_gpu_kernel_events, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&g_gpu_kernel_ns, gpu_ns, memory_order_relaxed);
    }
}
void __flux_prof_gpu_cleanup(uint64_t gpu_ns) {
    if (!g_enabled) return;
    (void)gpu_ns;
}

// ---------------------------------------------------------------------------
// Hardware counter probe. Never fabricate unavailable metrics.
// ---------------------------------------------------------------------------

typedef struct HwCounters {
    int available;
    int attempted;
    char reason[256];
#if defined(__linux__)
    int fds[6];
    int nfds;
    const char *names[6];
#endif
} HwCounters;

static HwCounters g_hw;

#if defined(__linux__) && (defined(SYS_perf_event_open) || defined(__NR_perf_event_open))
#include <linux/perf_event.h>
static long prof_perf_event_open(struct perf_event_attr *attr, pid_t pid, int cpu, int group, unsigned long flags) {
#ifdef SYS_perf_event_open
    return syscall(SYS_perf_event_open, attr, pid, cpu, group, flags);
#else
    return syscall(__NR_perf_event_open, attr, pid, cpu, group, flags);
#endif
}
#endif

static void hw_counters_init(void) {
    memset(&g_hw, 0, sizeof(g_hw));
    g_hw.attempted = 1;
#if defined(__APPLE__)
    g_hw.available = 0;
    snprintf(g_hw.reason, sizeof(g_hw.reason),
             "macOS does not expose public hardware performance counters to user processes; cache/branch hardware metrics are unavailable");
#elif defined(__linux__) && (defined(SYS_perf_event_open) || defined(__NR_perf_event_open))
    g_hw.nfds = 0;
    struct {
        uint32_t type;
        uint64_t config;
        const char *name;
    } events[6] = {
        { PERF_TYPE_HARDWARE, PERF_COUNT_HW_CPU_CYCLES, "cycles" },
        { PERF_TYPE_HARDWARE, PERF_COUNT_HW_INSTRUCTIONS, "instructions" },
        { PERF_TYPE_HARDWARE, PERF_COUNT_HW_BRANCH_INSTRUCTIONS, "branches" },
        { PERF_TYPE_HARDWARE, PERF_COUNT_HW_BRANCH_MISSES, "branch_misses" },
        { PERF_TYPE_HARDWARE, PERF_COUNT_HW_CACHE_REFERENCES, "cache_references" },
        { PERF_TYPE_HARDWARE, PERF_COUNT_HW_CACHE_MISSES, "cache_misses" },
    };
    for (int i = 0; i < 6; i++) {
        struct perf_event_attr attr;
        memset(&attr, 0, sizeof(attr));
        attr.type = events[i].type;
        attr.size = sizeof(attr);
        attr.config = events[i].config;
        attr.disabled = 0;
        attr.exclude_kernel = 1;
        attr.exclude_hv = 1;
        long fd = prof_perf_event_open(&attr, 0, -1, -1, 0);
        if (fd >= 0) {
            g_hw.fds[g_hw.nfds] = (int)fd;
            g_hw.names[g_hw.nfds] = events[i].name;
            g_hw.nfds++;
        }
    }
    if (g_hw.nfds > 0) {
        g_hw.available = 1;
        g_hw.reason[0] = '\0';
    } else {
        g_hw.available = 0;
        snprintf(g_hw.reason, sizeof(g_hw.reason),
                 "perf_event_open hardware counters are not permitted or unavailable on this host (errno %d)", errno);
    }
#else
    g_hw.available = 0;
    snprintf(g_hw.reason, sizeof(g_hw.reason), "hardware performance counters are not available on this platform");
#endif
}

static uint64_t hw_counter_read(const char *name, int *present) {
    *present = 0;
#if defined(__linux__) && (defined(SYS_perf_event_open) || defined(__NR_perf_event_open))
    for (int i = 0; i < g_hw.nfds; i++) {
        if (strcmp(g_hw.names[i], name) == 0) {
            uint64_t value = 0;
            if (read(g_hw.fds[i], &value, sizeof(value)) == (ssize_t)sizeof(value)) {
                *present = 1;
                return value;
            }
            return 0;
        }
    }
#else
    (void)name;
#endif
    return 0;
}

// ---------------------------------------------------------------------------
// JSON output
// ---------------------------------------------------------------------------

static void json_string(FILE *f, const char *s) {
    fputc('"', f);
    if (s) {
        for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
            unsigned char c = *p;
            if (c == '"') fputs("\\\"", f);
            else if (c == '\\') fputs("\\\\", f);
            else if (c == '\n') fputs("\\n", f);
            else if (c == '\r') fputs("\\r", f);
            else if (c == '\t') fputs("\\t", f);
            else if (c < 0x20) fprintf(f, "\\u%04x", c);
            else fputc(c, f);
        }
    }
    fputc('"', f);
}

static uint64_t getrusage_peak_rss_bytes(void) {
    struct rusage ru;
    if (getrusage(RUSAGE_SELF, &ru) != 0) return 0;
#if defined(__APPLE__)
    return (uint64_t)ru.ru_maxrss;
#else
    return (uint64_t)ru.ru_maxrss * 1024ULL;
#endif
}

static uint64_t getrusage_cpu_ns(uint64_t *user_ns, uint64_t *sys_ns) {
    struct rusage ru;
    if (getrusage(RUSAGE_SELF, &ru) != 0) {
        *user_ns = 0;
        *sys_ns = 0;
        return 0;
    }
    uint64_t u = (uint64_t)ru.ru_utime.tv_sec * 1000000000ULL + (uint64_t)ru.ru_utime.tv_usec * 1000ULL;
    uint64_t s = (uint64_t)ru.ru_stime.tv_sec * 1000000000ULL + (uint64_t)ru.ru_stime.tv_usec * 1000ULL;
    *user_ns = u;
    *sys_ns = s;
    return u + s;
}

typedef struct FuncSnapshot {
    const char *name;
    uint64_t calls;
    uint64_t self_ns;
    uint64_t total_ns;
    uint64_t max_self_ns;
} FuncSnapshot;

static int cmp_func_snapshot(const void *a, const void *b) {
    const FuncSnapshot *x = (const FuncSnapshot *)a;
    const FuncSnapshot *y = (const FuncSnapshot *)b;
    if (x->self_ns < y->self_ns) return 1;
    if (x->self_ns > y->self_ns) return -1;
    return strcmp(x->name, y->name);
}

static const char *gpu_backend_name(int kind) {
    switch (kind) {
        case 1: return "metal";
        case 2: return "cuda";
        case 3: return "vulkan";
        case 4: return "rocm";
        default: return "none";
    }
}

void __flux_prof_flush(void) {
    if (!g_enabled || g_flushed) return;
    g_flushed = 1;
    uint64_t end_ns = prof_now_ns();
    uint64_t wall_ns = end_ns >= g_start_ns ? end_ns - g_start_ns : 0;
    uint64_t user_ns = 0, sys_ns = 0;
    uint64_t raw_cpu_ns = getrusage_cpu_ns(&user_ns, &sys_ns);
    user_ns = user_ns >= g_start_user_ns ? user_ns - g_start_user_ns : 0;
    sys_ns = sys_ns >= g_start_sys_ns ? sys_ns - g_start_sys_ns : 0;
    uint64_t cpu_ns = user_ns + sys_ns;
    if (raw_cpu_ns == 0) cpu_ns = 0;
    uint64_t peak_rss = getrusage_peak_rss_bytes();
    const char *path = g_out_path[0] ? g_out_path : getenv("FLUX_PROF_OUT");
    if (!path || !path[0]) return;
    FILE *f = fopen(path, "w");
    if (!f) {
        fprintf(stderr, "FLUX profiler: cannot write profile to %s: %s\n", path, strerror(errno));
        return;
    }

    // Snapshot function counters and sort by self time for the report.
    int nfuncs = g_func_count;
    FuncSnapshot *snaps = nfuncs > 0 ? (FuncSnapshot *)calloc((size_t)nfuncs, sizeof(FuncSnapshot)) : NULL;
    uint64_t self_sum = 0;
    if (snaps) {
        for (int i = 0; i < nfuncs; i++) {
            snaps[i].name = g_funcs[i].name;
            snaps[i].calls = atomic_load_explicit(&g_funcs[i].calls, memory_order_relaxed);
            snaps[i].self_ns = atomic_load_explicit(&g_funcs[i].self_ns, memory_order_relaxed);
            snaps[i].total_ns = atomic_load_explicit(&g_funcs[i].total_ns, memory_order_relaxed);
            snaps[i].max_self_ns = atomic_load_explicit(&g_funcs[i].max_self_ns, memory_order_relaxed);
            self_sum += snaps[i].self_ns;
        }
        qsort(snaps, (size_t)nfuncs, sizeof(FuncSnapshot), cmp_func_snapshot);
    }

    uint64_t alloc_calls = atomic_load_explicit(&g_alloc_calls, memory_order_relaxed);
    uint64_t alloc_bytes = atomic_load_explicit(&g_alloc_bytes, memory_order_relaxed);
    uint64_t live_bytes = atomic_load_explicit(&g_live_bytes, memory_order_relaxed);
    uint64_t live_usable = atomic_load_explicit(&g_live_usable, memory_order_relaxed);
    uint64_t peak_live = atomic_load_explicit(&g_peak_live_bytes, memory_order_relaxed);
    uint64_t lifetime_count = atomic_load_explicit(&g_lifetime_count, memory_order_relaxed);
    uint64_t lifetime_sum = atomic_load_explicit(&g_lifetime_sum_ns, memory_order_relaxed);
    uint64_t lifetime_max = atomic_load_explicit(&g_lifetime_max_ns, memory_order_relaxed);
    uint64_t frag_bytes = live_usable >= live_bytes ? live_usable - live_bytes : 0;
#if FLUX_PROF_HAS_USABLE
    int frag_measurable = 1;
#else
    int frag_measurable = 0;
#endif

    // Collect current leaks while the table is quiescent.
    int leak_blocks = 0;
    uint64_t leak_bytes = 0;
    typedef struct LeakSample { uint64_t size; uint64_t age_ns; } LeakSample;
    LeakSample leaks[PROF_LEAK_SAMPLE_MAX];
    int nleaks = 0;
    pthread_mutex_lock(&g_mem_mu);
    for (int i = 0; i < g_alloc_count; i++) {
        if (!g_allocs[i].used) continue;
        leak_blocks++;
        leak_bytes += g_allocs[i].requested;
        uint64_t age = end_ns >= g_allocs[i].alloc_ns ? end_ns - g_allocs[i].alloc_ns : 0;
        if (nleaks < PROF_LEAK_SAMPLE_MAX) {
            leaks[nleaks].size = g_allocs[i].requested;
            leaks[nleaks].age_ns = age;
            nleaks++;
        }
    }
    pthread_mutex_unlock(&g_mem_mu);

    int hw_cycles_present = 0, hw_instr_present = 0, hw_br_present = 0, hw_br_miss_present = 0;
    int hw_cache_ref_present = 0, hw_cache_miss_present = 0;
    uint64_t hw_cycles = hw_counter_read("cycles", &hw_cycles_present);
    uint64_t hw_instructions = hw_counter_read("instructions", &hw_instr_present);
    uint64_t hw_branches = hw_counter_read("branches", &hw_br_present);
    uint64_t hw_branch_misses = hw_counter_read("branch_misses", &hw_br_miss_present);
    uint64_t hw_cache_refs = hw_counter_read("cache_references", &hw_cache_ref_present);
    uint64_t hw_cache_misses = hw_counter_read("cache_misses", &hw_cache_miss_present);

    fprintf(f, "{\n");
    fprintf(f, "  \"schema\": \"flux-profile-v1\",\n");
    fprintf(f, "  \"process\": {\n");
    fprintf(f, "    \"wall_ns\": %" PRIu64 ",\n", wall_ns);
    fprintf(f, "    \"cpu_user_ns\": %" PRIu64 ",\n", user_ns);
    fprintf(f, "    \"cpu_system_ns\": %" PRIu64 ",\n", sys_ns);
    fprintf(f, "    \"cpu_ns\": %" PRIu64 ",\n", cpu_ns);
    fprintf(f, "    \"cpu_utilization\": %.6f,\n", wall_ns ? (double)cpu_ns / (double)wall_ns : 0.0);
    fprintf(f, "    \"peak_rss_bytes\": %" PRIu64 ",\n", peak_rss);
    fprintf(f, "    \"live_tracked_bytes\": %" PRIu64 ",\n", live_bytes);
    fprintf(f, "    \"live_tracked_usable_bytes\": %" PRIu64 ",\n", live_usable);
    fprintf(f, "    \"thread_count\": %d\n", g_thread_count);
    fprintf(f, "  },\n");

    fprintf(f, "  \"hardware_counters\": {\n");
    fprintf(f, "    \"requested\": [\"cycles\", \"instructions\", \"branches\", \"branch_misses\", \"cache_references\", \"cache_misses\"],\n");
    fprintf(f, "    \"available\": %s,\n", g_hw.available ? "true" : "false");
    fprintf(f, "    \"reason\": ");
    json_string(f, g_hw.available ? "" : g_hw.reason);
    fprintf(f, ",\n");
    if (hw_cycles_present) fprintf(f, "    \"cycles\": %" PRIu64 ",\n", hw_cycles); else fprintf(f, "    \"cycles\": null,\n");
    if (hw_instr_present) fprintf(f, "    \"instructions\": %" PRIu64 ",\n", hw_instructions); else fprintf(f, "    \"instructions\": null,\n");
    if (hw_br_present) fprintf(f, "    \"branches\": %" PRIu64 ",\n", hw_branches); else fprintf(f, "    \"branches\": null,\n");
    if (hw_br_miss_present) fprintf(f, "    \"branch_misses\": %" PRIu64 ",\n", hw_branch_misses); else fprintf(f, "    \"branch_misses\": null,\n");
    if (hw_cache_ref_present) fprintf(f, "    \"cache_references\": %" PRIu64 ",\n", hw_cache_refs); else fprintf(f, "    \"cache_references\": null,\n");
    if (hw_cache_miss_present) fprintf(f, "    \"cache_misses\": %" PRIu64 ",\n", hw_cache_misses); else fprintf(f, "    \"cache_misses\": null,\n");
    fprintf(f, "    \"present\": {\"cycles\": %s, \"instructions\": %s, \"branches\": %s, \"branch_misses\": %s, \"cache_references\": %s, \"cache_misses\": %s}\n",
            hw_cycles_present ? "true" : "false", hw_instr_present ? "true" : "false",
            hw_br_present ? "true" : "false", hw_br_miss_present ? "true" : "false",
            hw_cache_ref_present ? "true" : "false", hw_cache_miss_present ? "true" : "false");
    fprintf(f, "  },\n");

    fprintf(f, "  \"functions\": [\n");
    for (int i = 0; i < nfuncs; i++) {
        double pct = self_sum ? 100.0 * (double)snaps[i].self_ns / (double)self_sum : 0.0;
        fprintf(f, "    {\"name\": ");
        json_string(f, snaps[i].name);
        fprintf(f, ", \"calls\": %" PRIu64 ", \"self_ns\": %" PRIu64 ", \"total_ns\": %" PRIu64 ", \"max_self_ns\": %" PRIu64 ", \"self_pct\": %.3f}%s\n",
                snaps[i].calls, snaps[i].self_ns, snaps[i].total_ns, snaps[i].max_self_ns, pct,
                i + 1 < nfuncs ? "," : "");
    }
    fprintf(f, "  ],\n");

    fprintf(f, "  \"branches\": [\n");
    for (int i = 0; i < g_site_count; i++) {
        ProfSite *s = &g_sites[i];
        const char *fname = (s->fn_id >= 0 && s->fn_id < g_func_count) ? g_funcs[s->fn_id].name : "";
        fprintf(f, "    {\"function\": ");
        json_string(f, fname);
        fprintf(f, ", \"block\": %" PRId64 ", \"taken\": %" PRIu64 ", \"not_taken\": %" PRIu64 "}%s\n",
                s->block,
                s->taken_ptr ? atomic_load_explicit(s->taken_ptr, memory_order_relaxed) : 0,
                s->not_taken_ptr ? atomic_load_explicit(s->not_taken_ptr, memory_order_relaxed) : 0,
                i + 1 < g_site_count ? "," : "");
    }
    fprintf(f, "  ],\n");

    fprintf(f, "  \"memory\": {\n");
    fprintf(f, "    \"alloc_calls\": %" PRIu64 ",\n", alloc_calls);
    fprintf(f, "    \"alloc_bytes\": %" PRIu64 ",\n", alloc_bytes);
    fprintf(f, "    \"realloc_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_realloc_calls, memory_order_relaxed));
    fprintf(f, "    \"realloc_moved\": %" PRIu64 ",\n", atomic_load_explicit(&g_realloc_moved, memory_order_relaxed));
    fprintf(f, "    \"free_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_free_calls, memory_order_relaxed));
    fprintf(f, "    \"untracked_frees\": %" PRIu64 ",\n", atomic_load_explicit(&g_untracked_frees, memory_order_relaxed));
    fprintf(f, "    \"live_bytes\": %" PRIu64 ",\n", live_bytes);
    fprintf(f, "    \"peak_live_bytes\": %" PRIu64 ",\n", peak_live);
    fprintf(f, "    \"live_blocks\": %" PRIu64 ",\n", atomic_load_explicit(&g_live_blocks, memory_order_relaxed));
    fprintf(f, "    \"alloc_rate_per_sec\": %.3f,\n", wall_ns ? (double)alloc_calls * 1e9 / (double)wall_ns : 0.0);
    fprintf(f, "    \"size_histogram\": [\n");
    static const uint64_t hist_labels[8] = {16, 64, 256, 1024, 4096, 65536, 1048576, 0};
    static const char *hist_names[8] = {"lt_16", "lt_64", "lt_256", "lt_1k", "lt_4k", "lt_64k", "lt_1m", "ge_1m"};
    for (int i = 0; i < 8; i++) {
        fprintf(f, "      {\"bucket\": \"%s\", \"upper_bytes\": %" PRIu64 ", \"count\": %" PRIu64 "}%s\n",
                hist_names[i], hist_labels[i],
                atomic_load_explicit(&g_hist[i], memory_order_relaxed), i < 7 ? "," : "");
    }
    fprintf(f, "    ],\n");
    fprintf(f, "    \"fragmentation\": {\n");
    fprintf(f, "      \"measurable\": %s,\n", frag_measurable ? "true" : "false");
    fprintf(f, "      \"live_usable_bytes\": %" PRIu64 ",\n", live_usable);
    fprintf(f, "      \"internal_fragmentation_bytes\": %" PRIu64 ",\n", frag_bytes);
    fprintf(f, "      \"internal_fragmentation_ratio\": %.6f,\n", live_usable ? (double)frag_bytes / (double)live_usable : 0.0);
    fprintf(f, "      \"method\": \"requested bytes compared with allocator usable size for live tracked blocks\"\n");
    fprintf(f, "    },\n");
    fprintf(f, "    \"lifetime\": {\n");
    fprintf(f, "      \"freed_blocks\": %" PRIu64 ",\n", lifetime_count);
    fprintf(f, "      \"mean_ns\": %.3f,\n", lifetime_count ? (double)lifetime_sum / (double)lifetime_count : 0.0);
    fprintf(f, "      \"max_ns\": %" PRIu64 "\n", lifetime_max);
    fprintf(f, "    },\n");
    fprintf(f, "    \"leaks\": {\n");
    fprintf(f, "      \"blocks\": %d,\n", leak_blocks);
    fprintf(f, "      \"bytes\": %" PRIu64 ",\n", leak_bytes);
    fprintf(f, "      \"samples\": [");
    for (int i = 0; i < nleaks; i++) {
        fprintf(f, "%s{\"size_bytes\": %" PRIu64 ", \"age_ns\": %" PRIu64 "}",
                i ? ", " : "", leaks[i].size, leaks[i].age_ns);
    }
    fprintf(f, "]\n    }\n  },\n");

    fprintf(f, "  \"copies\": {\n");
    fprintf(f, "    \"memcpy_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_memcpy_calls, memory_order_relaxed));
    fprintf(f, "    \"memcpy_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_memcpy_bytes, memory_order_relaxed));
    fprintf(f, "    \"upload_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_upload_calls, memory_order_relaxed));
    fprintf(f, "    \"upload_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_upload_bytes, memory_order_relaxed));
    fprintf(f, "    \"download_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_download_calls, memory_order_relaxed));
    fprintf(f, "    \"download_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_download_bytes, memory_order_relaxed));
    fprintf(f, "    \"total_calls\": %" PRIu64 ",\n",
            atomic_load_explicit(&g_memcpy_calls, memory_order_relaxed) +
            atomic_load_explicit(&g_gpu_upload_calls, memory_order_relaxed) +
            atomic_load_explicit(&g_gpu_download_calls, memory_order_relaxed));
    fprintf(f, "    \"total_bytes\": %" PRIu64 "\n",
            atomic_load_explicit(&g_memcpy_bytes, memory_order_relaxed) +
            atomic_load_explicit(&g_gpu_upload_bytes, memory_order_relaxed) +
            atomic_load_explicit(&g_gpu_download_bytes, memory_order_relaxed));
    fprintf(f, "  },\n");

    fprintf(f, "  \"threads\": {\n");
    int workers = 0;
    for (int i = 0; i < g_thread_count; i++) {
        if (g_threads[i].used && strcmp(g_threads[i].role, "worker") == 0) workers++;
    }
    fprintf(f, "    \"worker_threads\": %d,\n", workers);
    fprintf(f, "    \"count\": %d,\n", g_thread_count);
    fprintf(f, "    \"list\": [\n");
    for (int i = 0; i < g_thread_count; i++) {
        if (!g_threads[i].used) continue;
        uint64_t fn_ns = atomic_load_explicit(&g_threads[i].func_ns, memory_order_relaxed);
        uint64_t busy_ns = atomic_load_explicit(&g_threads[i].busy_ns, memory_order_relaxed);
        uint64_t active_ns = fn_ns > busy_ns ? fn_ns : busy_ns;
        uint64_t top = atomic_load_explicit(&g_threads[i].top_calls, memory_order_relaxed);
        fprintf(f, "      {\"name\": ");
        json_string(f, g_threads[i].name);
        fprintf(f, ", \"role\": ");
        json_string(f, g_threads[i].role);
        fprintf(f, ", \"index\": %d, \"function_ns\": %" PRIu64 ", \"busy_ns\": %" PRIu64 ", \"top_calls\": %" PRIu64 ", \"utilization\": %.6f}%s\n",
                g_threads[i].index, fn_ns, busy_ns, top,
                wall_ns ? (double)active_ns / (double)wall_ns : 0.0,
                i + 1 < g_thread_count ? "," : "");
    }
    fprintf(f, "    ]\n  },\n");

    fprintf(f, "  \"tasks\": {\n");
    fprintf(f, "    \"spawned\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_spawned, memory_order_relaxed));
    fprintf(f, "    \"executed\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_executed, memory_order_relaxed));
    fprintf(f, "    \"exec_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_exec_ns, memory_order_relaxed));
    fprintf(f, "    \"join_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_join_calls, memory_order_relaxed));
    fprintf(f, "    \"join_wall_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_join_wall_ns, memory_order_relaxed));
    fprintf(f, "    \"join_wait_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_join_wait_ns, memory_order_relaxed));
    fprintf(f, "    \"join_sleeps\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_join_sleeps, memory_order_relaxed));
    fprintf(f, "    \"idle_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_task_idle_ns, memory_order_relaxed));
    fprintf(f, "    \"steals\": %" PRIu64 "\n", atomic_load_explicit(&g_task_steals, memory_order_relaxed));
    fprintf(f, "  },\n");

    int gpu_backend = atomic_load_explicit(&g_gpu_backend, memory_order_relaxed);
    int gpu_available = atomic_load_explicit(&g_gpu_available, memory_order_relaxed);
    uint64_t launches = atomic_load_explicit(&g_gpu_launches, memory_order_relaxed);
    uint64_t kernel_events = atomic_load_explicit(&g_gpu_kernel_events, memory_order_relaxed);
    uint64_t kernel_ns = atomic_load_explicit(&g_gpu_kernel_ns, memory_order_relaxed);
    uint64_t sched_gpu_ns = atomic_load_explicit(&g_sched_gpu_ns, memory_order_relaxed);
    uint64_t sched_cpu_ns = atomic_load_explicit(&g_sched_cpu_ns, memory_order_relaxed);
    uint64_t upload_ns = atomic_load_explicit(&g_gpu_upload_ns, memory_order_relaxed);
    uint64_t download_ns = atomic_load_explicit(&g_gpu_download_ns, memory_order_relaxed);
    uint64_t gpu_sync_wall = atomic_load_explicit(&g_gpu_sync_wall_ns, memory_order_relaxed);
    uint64_t gpu_sync_gpu = atomic_load_explicit(&g_gpu_sync_gpu_ns, memory_order_relaxed);
    uint64_t gpu_sync_delay = gpu_sync_wall >= gpu_sync_gpu ? gpu_sync_wall - gpu_sync_gpu : 0;
    uint64_t gpu_launch_count = launches + atomic_load_explicit(&g_sched_gpu_jobs, memory_order_relaxed) +
                                atomic_load_explicit(&g_sched_hybrid_jobs, memory_order_relaxed);
    int gpu_used = gpu_launch_count > 0 || kernel_events > 0 || gpu_sync_wall > 0;
    pthread_mutex_lock(&g_gpu_mu);
    char device_copy[128];
    snprintf(device_copy, sizeof(device_copy), "%s", g_gpu_device);
    pthread_mutex_unlock(&g_gpu_mu);

    fprintf(f, "  \"gpu\": {\n");
    fprintf(f, "    \"backend\": \"%s\",\n", gpu_backend_name(gpu_backend));
    fprintf(f, "    \"available\": %s,\n", gpu_available ? "true" : "false");
    fprintf(f, "    \"device\": ");
    json_string(f, device_copy);
    fprintf(f, ",\n");
    fprintf(f, "    \"used\": %s,\n", gpu_used ? "true" : "false");
    fprintf(f, "    \"kernel_launches\": %" PRIu64 ",\n", gpu_launch_count);
    fprintf(f, "    \"kernel_events\": %" PRIu64 ",\n", kernel_events);
    fprintf(f, "    \"kernel_gpu_ns\": %" PRIu64 ",\n", kernel_ns);
    fprintf(f, "    \"encode_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_encode_ns, memory_order_relaxed));
    fprintf(f, "    \"buffer_working_set_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_working_set_bytes, memory_order_relaxed));
    fprintf(f, "    \"submit_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_submit_calls, memory_order_relaxed));
    fprintf(f, "    \"submit_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_submit_ns, memory_order_relaxed));
    fprintf(f, "    \"sync_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_sync_calls, memory_order_relaxed));
    fprintf(f, "    \"sync_wall_ns\": %" PRIu64 ",\n", gpu_sync_wall);
    fprintf(f, "    \"sync_gpu_ns\": %" PRIu64 ",\n", gpu_sync_gpu);
    fprintf(f, "    \"sync_delay_ns\": %" PRIu64 ",\n", gpu_sync_delay);
    fprintf(f, "    \"future_waits\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_future_waits, memory_order_relaxed));
    fprintf(f, "    \"future_wait_wall_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_future_wait_wall_ns, memory_order_relaxed));
    fprintf(f, "    \"future_wait_gpu_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_future_wait_gpu_ns, memory_order_relaxed));
    fprintf(f, "    \"dependency_waits\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_dep_waits, memory_order_relaxed));
    fprintf(f, "    \"dependency_wait_ns\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_dep_wait_ns, memory_order_relaxed));
    fprintf(f, "    \"upload_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_upload_calls, memory_order_relaxed));
    fprintf(f, "    \"upload_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_upload_bytes, memory_order_relaxed));
    fprintf(f, "    \"upload_ns\": %" PRIu64 ",\n", upload_ns);
    fprintf(f, "    \"download_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_download_calls, memory_order_relaxed));
    fprintf(f, "    \"download_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_download_bytes, memory_order_relaxed));
    fprintf(f, "    \"download_ns\": %" PRIu64 ",\n", download_ns);
    fprintf(f, "    \"alloc_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_alloc_calls, memory_order_relaxed));
    fprintf(f, "    \"alloc_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_alloc_bytes, memory_order_relaxed));
    fprintf(f, "    \"free_calls\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_free_calls, memory_order_relaxed));
    fprintf(f, "    \"live_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_live_bytes, memory_order_relaxed));
    fprintf(f, "    \"peak_live_bytes\": %" PRIu64 ",\n", atomic_load_explicit(&g_gpu_peak_bytes, memory_order_relaxed));
    // Timestamp-derived utilization is only meaningful when a real GPU timer
    // produced kernel time; otherwise emit null instead of a fabricated value.
    if (gpu_used && kernel_ns > 0 && wall_ns > 0) {
        fprintf(f, "    \"kernel_utilization\": %.6f,\n", (double)kernel_ns / (double)wall_ns);
    } else {
        fprintf(f, "    \"kernel_utilization\": null,\n");
    }
    fprintf(f, "    \"hardware_utilization\": {\"available\": false, \"reason\": \"the GPU backend and OS do not expose per-process hardware GPU busy counters; kernel_utilization is derived only from real GPU timestamps when nonzero\"},\n");
    fprintf(f, "    \"memory_bandwidth\": {\"available\": false, \"reason\": \"per-kernel DRAM traffic counters are not exposed; buffer_working_set_bytes and kernel_gpu_ns are reported separately\", \"working_set_bytes_per_sec\": ");
    if (kernel_ns > 0) fprintf(f, "%.3f", (double)atomic_load_explicit(&g_gpu_working_set_bytes, memory_order_relaxed) * 1e9 / (double)kernel_ns);
    else fprintf(f, "null");
    fprintf(f, "},\n");
    fprintf(f, "    \"scheduler\": {\"cpu_jobs\": %" PRIu64 ", \"gpu_jobs\": %" PRIu64 ", \"hybrid_jobs\": %" PRIu64 ", \"skipped_gpu\": %" PRIu64 ", \"cpu_ns\": %" PRIu64 ", \"gpu_ns\": %" PRIu64 "},\n",
            atomic_load_explicit(&g_sched_cpu_jobs, memory_order_relaxed),
            atomic_load_explicit(&g_sched_gpu_jobs, memory_order_relaxed),
            atomic_load_explicit(&g_sched_hybrid_jobs, memory_order_relaxed),
            atomic_load_explicit(&g_sched_skipped_gpu, memory_order_relaxed),
            sched_cpu_ns, sched_gpu_ns);
    fprintf(f, "    \"available_metrics\": {\"kernel_time\": %s, \"transfer_overhead\": %s, \"submission_overhead\": %s, \"sync_delay\": %s, \"gpu_memory\": %s, \"dependencies\": %s}\n",
            kernel_events > 0 ? "true" : "false",
            (atomic_load_explicit(&g_gpu_upload_calls, memory_order_relaxed) + atomic_load_explicit(&g_gpu_download_calls, memory_order_relaxed)) > 0 ? "true" : "false",
            launches > 0 ? "true" : "false",
            atomic_load_explicit(&g_gpu_sync_calls, memory_order_relaxed) > 0 ? "true" : "false",
            atomic_load_explicit(&g_gpu_alloc_calls, memory_order_relaxed) > 0 ? "true" : "false",
            atomic_load_explicit(&g_gpu_dep_waits, memory_order_relaxed) > 0 ? "true" : "false");
    fprintf(f, "  }\n");
    fprintf(f, "}\n");
    fclose(f);
    free(snaps);
}

static void prof_atexit(void) {
    __flux_prof_flush();
}

// Called by instrumented IR at the start of main. Keeping initialisation here
// (instead of a constructor) means the profiler archive member is pulled only
// by strong __flux_prof_init/enter references from --profile builds; normal
// release binaries carry no constructor or profiler state at all.
void __flux_prof_init(void) {
    if (g_initialized) return;
    g_initialized = 1;
    const char *disable = getenv("FLUX_PROF_DISABLE");
    if (disable && disable[0] && atoi(disable) != 0) g_enabled = 0;
    __flux_prof_active = g_enabled ? 1 : 0;
    const char *out = getenv("FLUX_PROF_OUT");
    if (out) snprintf(g_out_path, sizeof(g_out_path), "%s", out);
    g_start_ns = prof_now_ns();
    (void)getrusage_cpu_ns(&g_start_user_ns, &g_start_sys_ns);
    hw_counters_init();
    if (g_enabled) {
        ensure_thread();
        if (t_tls.thread_slot > 0 && t_tls.thread_slot <= g_thread_count) {
            ProfThread *t = &g_threads[t_tls.thread_slot - 1];
            snprintf(t->role, sizeof(t->role), "main");
            snprintf(t->name, sizeof(t->name), "main");
        }
    }
    (void)atexit(prof_atexit);
}
