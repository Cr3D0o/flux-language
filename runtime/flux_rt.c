// FLUX runtime: allocator, strings, vectors, I/O, tasks and work-stealing scheduler.
#define _GNU_SOURCE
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
#include <time.h>
#include <unistd.h>

// ---------------------------------------------------------------------------
// Panic and allocation
// ---------------------------------------------------------------------------

_Noreturn void __flux_panic(const char *msg) {
    fprintf(stderr, "FLUX runtime panic: %s\n", msg);
    fflush(stderr);
    abort();
}

_Noreturn void __flux_bounds_fail(uint64_t index, uint64_t len) {
    fprintf(stderr, "FLUX bounds check failed: index %" PRIu64 " is not below length %" PRIu64 "\n", index, len);
    fflush(stderr);
    abort();
}

_Noreturn void __flux_exit(int32_t code) {
    fflush(stdout);
    fflush(stderr);
    exit((int)code);
}

// Use the normal malloc/realloc path when the requested alignment fits
// max_align_t (the common case: all FLUX scalar and aggregate alignments are
// at most 8). This lets realloc extend buffers in place instead of always
// allocating a new block and copying. Larger alignments keep the portable
// posix_memalign + copy fallback.
void *__flux_alloc(uint64_t size, uint64_t align) {
    if (size == 0) size = 1;
    if (align < sizeof(void *)) align = sizeof(void *);
    if (align <= (uint64_t)_Alignof(max_align_t)) {
        void *p = malloc((size_t)size);
        if (!p) __flux_panic("out of memory");
        return p;
    }
    void *p = NULL;
    if (posix_memalign(&p, (size_t)align, (size_t)size) != 0 || !p) {
        __flux_panic("out of memory");
    }
    return p;
}

void *__flux_realloc(void *ptr, uint64_t old_size, uint64_t new_size, uint64_t align) {
    // Callers must pass the same alignment used to allocate ptr, so the libc
    // realloc fast path never sees a pointer from the posix_memalign fallback.
    if (new_size == 0) new_size = 1;
    if (align < sizeof(void *)) align = sizeof(void *);
    if (align <= (uint64_t)_Alignof(max_align_t)) {
        // The libc allocator may grow or shrink the block in place. When it
        // moves it, it copies the old bytes itself.
        void *p = realloc(ptr, (size_t)new_size);
        if (!p) __flux_panic("out of memory");
        return p;
    }
    void *p = __flux_alloc(new_size, align);
    if (ptr && old_size) memcpy(p, ptr, (size_t)(old_size < new_size ? old_size : new_size));
    free(ptr);
    return p;
}

void __flux_free(void *ptr) {
    free(ptr);
}

// ---------------------------------------------------------------------------
// Strings: { char *ptr; uint64_t len; uint64_t cap; }
// ---------------------------------------------------------------------------

typedef struct FluxString {
    char *ptr;
    uint64_t len;
    uint64_t cap;
} FluxString;

static void flux_string_reserve(FluxString *s, uint64_t extra) {
    if (s->len >= UINT64_MAX || extra > UINT64_MAX - s->len - 1) __flux_panic("string capacity overflow");
    uint64_t need = s->len + extra + 1;
    if (need <= s->cap) return;
    uint64_t cap = s->cap ? s->cap : 8;
    while (cap < need) {
        if (cap > (UINT64_MAX / 2)) __flux_panic("string capacity overflow");
        cap *= 2;
    }
    // Reallocate in place when the allocator can; old_size is the live bytes
    // including the terminating NUL, so the larger-alignment fallback copies
    // only initialized data.
    char *np = (char *)__flux_realloc(s->ptr, s->len + 1, cap, 1);
    s->ptr = np;
    s->cap = cap;
    s->ptr[s->len] = '\0';
}

void __flux_string_new(void *out) {
    FluxString *s = (FluxString *)out;
    s->ptr = NULL;
    s->len = 0;
    s->cap = 0;
}

void __flux_string_from(const char *src, uint64_t len, void *out) {
    FluxString *s = (FluxString *)out;
    s->ptr = NULL;
    s->len = 0;
    s->cap = 0;
    flux_string_reserve(s, len);
    if (len) memcpy(s->ptr, src, (size_t)len);
    s->len = len;
    s->ptr[len] = '\0';
}

void __flux_string_push_str(void *obj, const char *src, uint64_t len) {
    FluxString *s = (FluxString *)obj;
    if (len == 0) return;
    flux_string_reserve(s, len);
    memcpy(s->ptr + s->len, src, (size_t)len);
    s->len += len;
    s->ptr[s->len] = '\0';
}

void __flux_string_free(void *obj) {
    FluxString *s = (FluxString *)obj;
    free(s->ptr);
    s->ptr = NULL;
    s->len = 0;
    s->cap = 0;
}

// ---------------------------------------------------------------------------
// Vectors: { void *ptr; uint64_t len; uint64_t cap; }
// ---------------------------------------------------------------------------

typedef struct FluxVec {
    void *ptr;
    uint64_t len;
    uint64_t cap;
} FluxVec;

void __flux_vec_new(void *out) {
    FluxVec *v = (FluxVec *)out;
    v->ptr = NULL;
    v->len = 0;
    v->cap = 0;
}

// Next capacity for a push/reserve: double, minimum 4, always greater than
// len, and reject capacities that would overflow during doubling.
static uint64_t vec_next_capacity(uint64_t len, uint64_t cap) {
    if (cap > UINT64_MAX / 2) __flux_panic("vector capacity overflow");
    uint64_t next = cap ? cap * 2 : 4;
    if (next < 4) next = 4;
    while (next <= len) {
        if (next > UINT64_MAX / 2) __flux_panic("vector capacity overflow");
        next *= 2;
    }
    return next;
}

void __flux_vec_reserve(void *obj, uint64_t elem_size, uint64_t align) {
    FluxVec *v = (FluxVec *)obj;
    if (v->len < v->cap) return;
    uint64_t cap = vec_next_capacity(v->len, v->cap);
    if (elem_size && cap > UINT64_MAX / elem_size) __flux_panic("vector capacity overflow");
    uint64_t old_bytes = v->len * elem_size;
    uint64_t new_bytes = cap * elem_size;
    void *np = __flux_realloc(v->ptr, old_bytes, new_bytes, align);
    v->ptr = np;
    v->cap = cap;
}

void __flux_vec_with_capacity(void *out, uint64_t cap, uint64_t elem_size, uint64_t align) {
    FluxVec *v = (FluxVec *)out;
    v->ptr = NULL;
    v->len = 0;
    v->cap = 0;
    if (cap == 0) return;
    if (elem_size && cap > UINT64_MAX / elem_size) __flux_panic("vector capacity overflow");
    v->ptr = __flux_alloc(cap * elem_size, align);
    v->cap = cap;
}

void __flux_vec_push(void *obj, const void *elem, uint64_t elem_size, uint64_t align) {
    FluxVec *v = (FluxVec *)obj;
    if (v->len == v->cap) __flux_vec_reserve(obj, elem_size, align);
    if (elem_size) memcpy((char *)v->ptr + v->len * elem_size, elem, (size_t)elem_size);
    v->len++;
}

// Field-based vector ABI used by the compiler. Taking the fields by value and
// writing the result to a separate out slot keeps the user's Vec alloca from
// escaping to runtime calls, so LLVM can promote ptr/len/cap into registers.
void *__flux_vec_alloc(uint64_t cap, uint64_t elem_size, uint64_t align) {
    if (cap == 0) return NULL;
    if (elem_size && cap > UINT64_MAX / elem_size) __flux_panic("vector capacity overflow");
    return __flux_alloc(cap * elem_size, align);
}

void __flux_vec_push_grow(void *out, const void *old_ptr, uint64_t len, uint64_t cap,
                          const void *elem, uint64_t elem_size, uint64_t align) {
    uint64_t new_cap = vec_next_capacity(len, cap);
    if (elem_size && new_cap > UINT64_MAX / elem_size) __flux_panic("vector capacity overflow");
    uint64_t old_bytes = len * elem_size;
    uint64_t new_bytes = new_cap * elem_size;
    void *np = __flux_realloc((void *)old_ptr, old_bytes, new_bytes, align);
    if (elem_size) memcpy((char *)np + len * elem_size, elem, (size_t)elem_size);
    FluxVec *v = (FluxVec *)out;
    v->ptr = np;
    v->len = len + 1;
    v->cap = new_cap;
}

void __flux_vec_clear(void *obj) {
    FluxVec *v = (FluxVec *)obj;
    v->len = 0;
}

void __flux_vec_free(void *obj) {
    FluxVec *v = (FluxVec *)obj;
    free(v->ptr);
    v->ptr = NULL;
    v->len = 0;
    v->cap = 0;
}

// Used by drop glue when a vector stores owned values. The element destructor
// is generated by the compiler as a function pointer.
void __flux_vec_drop_slow(void *obj, uint64_t elem_size, void *drop_fn_ptr) {
    FluxVec *v = (FluxVec *)obj;
    typedef void (*DropFn)(void *);
    DropFn drop_fn = (DropFn)drop_fn_ptr;
    for (uint64_t i = 0; i < v->len; i++) {
        drop_fn((char *)v->ptr + i * elem_size);
    }
    free(v->ptr);
    v->ptr = NULL;
    v->len = 0;
    v->cap = 0;
}

// ---------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------

void __flux_write(const char *ptr, uint64_t len) {
    if (len) fwrite(ptr, 1, (size_t)len, stdout);
}

void __flux_print_i64(int64_t v) { printf("%" PRId64, v); }
void __flux_print_u64(uint64_t v) { printf("%" PRIu64, v); }
void __flux_print_f64(double v) {
    if (v != v) { fputs("NaN", stdout); return; }
    printf("%.15g", v);
}
void __flux_print_bool(int32_t v) { fputs(v ? "true" : "false", stdout); }
void __flux_print_newline(void) { fputc('\n', stdout); fflush(stdout); }

int64_t __flux_time_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

// ---------------------------------------------------------------------------
// Task handles and work-stealing scheduler
// ---------------------------------------------------------------------------

typedef void (*FluxTaskEntry)(const void *args, void *result);

typedef struct FluxJob {
    FluxTaskEntry entry;
    void *args;
    size_t args_size;
    void *result;
    size_t result_size;
    atomic_int state; // 0 = pending, 1 = running, 2 = done
    pthread_mutex_t mu;
    pthread_cond_t cv;
    struct FluxJob *next;
} FluxJob;

// Task slots hold 8-byte scalars and the payload starts after the struct.
_Static_assert(_Alignof(FluxJob) <= 8, "FluxJob alignment must fit 8-byte task slots");
_Static_assert(sizeof(FluxJob) % 8 == 0, "FluxJob size must keep the payload 8-byte aligned");

#define FLUX_DEQUE_CAP 1024
#define FLUX_MAX_WORKERS 16

typedef struct FluxWorker {
    pthread_t thread;
    FluxJob *ring[FLUX_DEQUE_CAP];
    uint64_t top;
    uint64_t bottom;
    pthread_mutex_t mu;
    int index;
} FluxWorker;

typedef struct FluxPool {
    FluxWorker workers[FLUX_MAX_WORKERS];
    int worker_count;
    pthread_mutex_t global_mu;
    pthread_cond_t global_cv;
    FluxJob *global_head;
    FluxJob *global_tail;
    int initialized;
    int idle;
} FluxPool;

static FluxPool g_pool;
static pthread_mutex_t g_pool_init_mu = PTHREAD_MUTEX_INITIALIZER;
static _Thread_local FluxWorker *tls_worker = NULL;

static void pool_init(void);

static void dequeue_push(FluxWorker *w, FluxJob *job) {
    pthread_mutex_lock(&w->mu);
    if (w->bottom - w->top >= FLUX_DEQUE_CAP) {
        pthread_mutex_unlock(&w->mu);
        pthread_mutex_lock(&g_pool.global_mu);
        job->next = NULL;
        if (g_pool.global_tail) g_pool.global_tail->next = job;
        else g_pool.global_head = job;
        g_pool.global_tail = job;
        pthread_cond_signal(&g_pool.global_cv);
        pthread_mutex_unlock(&g_pool.global_mu);
        return;
    }
    w->ring[w->bottom % FLUX_DEQUE_CAP] = job;
    w->bottom++;
    pthread_mutex_unlock(&w->mu);
}

static FluxJob *dequeue_pop(FluxWorker *w) {
    pthread_mutex_lock(&w->mu);
    if (w->bottom == w->top) {
        pthread_mutex_unlock(&w->mu);
        return NULL;
    }
    w->bottom--;
    FluxJob *job = w->ring[w->bottom % FLUX_DEQUE_CAP];
    pthread_mutex_unlock(&w->mu);
    return job;
}

static FluxJob *dequeue_steal(FluxWorker *w) {
    pthread_mutex_lock(&w->mu);
    if (w->bottom == w->top) {
        pthread_mutex_unlock(&w->mu);
        return NULL;
    }
    FluxJob *job = w->ring[w->top % FLUX_DEQUE_CAP];
    w->top++;
    pthread_mutex_unlock(&w->mu);
    return job;
}

static FluxJob *global_pop(void) {
    pthread_mutex_lock(&g_pool.global_mu);
    FluxJob *job = g_pool.global_head;
    if (job) {
        g_pool.global_head = job->next;
        if (!g_pool.global_head) g_pool.global_tail = NULL;
        job->next = NULL;
    }
    pthread_mutex_unlock(&g_pool.global_mu);
    return job;
}

static void execute_job(FluxJob *job) {
    atomic_store_explicit(&job->state, 1, memory_order_release);
    job->entry(job->args, job->result);
    pthread_mutex_lock(&job->mu);
    atomic_store_explicit(&job->state, 2, memory_order_release);
    pthread_cond_signal(&job->cv);
    pthread_mutex_unlock(&job->mu);
}

static FluxJob *worker_find_job(FluxWorker *self) {
    FluxJob *job = dequeue_pop(self);
    if (job) return job;
    for (int i = 0; i < g_pool.worker_count; i++) {
        if (&g_pool.workers[i] == self) continue;
        job = dequeue_steal(&g_pool.workers[i]);
        if (job) return job;
    }
    return global_pop();
}

static void *worker_main(void *arg) {
    FluxWorker *self = (FluxWorker *)arg;
    tls_worker = self;
    for (;;) {
        FluxJob *job = worker_find_job(self);
        if (job) {
            execute_job(job);
            continue;
        }
        pthread_mutex_lock(&g_pool.global_mu);
        g_pool.idle++;
        // Re-check under the lock to avoid a lost wakeup.
        while (!g_pool.global_head) {
            int woke = 0;
            for (int i = 0; i < g_pool.worker_count; i++) {
                FluxWorker *w = &g_pool.workers[i];
                pthread_mutex_lock(&w->mu);
                int nonempty = w->bottom != w->top;
                pthread_mutex_unlock(&w->mu);
                if (nonempty) { woke = 1; break; }
            }
            if (woke) break;
            pthread_cond_wait(&g_pool.global_cv, &g_pool.global_mu);
        }
        g_pool.idle--;
        pthread_mutex_unlock(&g_pool.global_mu);
    }
    return NULL;
}

static void pool_init(void) {
    pthread_mutex_lock(&g_pool_init_mu);
    if (g_pool.initialized) {
        pthread_mutex_unlock(&g_pool_init_mu);
        return;
    }
    memset(&g_pool, 0, sizeof(g_pool));
    pthread_mutex_init(&g_pool.global_mu, NULL);
    pthread_cond_init(&g_pool.global_cv, NULL);
    long n = sysconf(_SC_NPROCESSORS_ONLN);
    const char *env = getenv("FLUX_THREADS");
    if (env && atoi(env) > 0) n = atoi(env);
    if (n < 1) n = 1;
    if (n > FLUX_MAX_WORKERS) n = FLUX_MAX_WORKERS;
    g_pool.worker_count = (int)n;
    for (int i = 0; i < g_pool.worker_count; i++) {
        FluxWorker *w = &g_pool.workers[i];
        w->top = 0;
        w->bottom = 0;
        w->index = i;
        pthread_mutex_init(&w->mu, NULL);
        pthread_attr_t attr;
        pthread_attr_init(&attr);
        pthread_attr_setstacksize(&attr, 512 * 1024);
        int rc = pthread_create(&w->thread, &attr, worker_main, w);
        pthread_attr_destroy(&attr);
        if (rc != 0) {
            fprintf(stderr, "FLUX: failed to create worker thread: %s\n", strerror(rc));
            g_pool.worker_count = i;
            break;
        }
        pthread_detach(w->thread);
    }
    g_pool.initialized = 1;
    pthread_mutex_unlock(&g_pool_init_mu);
}

void *__flux_task_spawn(void *entry_ptr, const void *args, uint64_t args_size, uint64_t result_size) {
    pool_init();
    // One allocation holds the job, argument bytes, and result slot. Task
    // arguments/results are 8-byte scalar slots; align the payload to 8.
    if (args_size > UINT64_MAX - 7) __flux_panic("out of memory for task");
    uint64_t aligned_args = (args_size + 7) & ~(uint64_t)7;
    uint64_t result_bytes = result_size ? result_size : 1;
    if (aligned_args > UINT64_MAX - sizeof(FluxJob) ||
        result_bytes > UINT64_MAX - sizeof(FluxJob) - aligned_args) {
        __flux_panic("out of memory for task");
    }
    size_t total = (size_t)(sizeof(FluxJob) + aligned_args + result_bytes);
    FluxJob *job = (FluxJob *)calloc(1, total);
    if (!job) __flux_panic("out of memory for task");
    unsigned char *payload = (unsigned char *)(job + 1);
    job->entry = (FluxTaskEntry)entry_ptr;
    job->args_size = (size_t)args_size;
    job->result_size = (size_t)result_size;
    job->args = args_size ? payload : NULL;
    job->result = payload + aligned_args;
    if (args_size) memcpy(job->args, args, (size_t)args_size);
    atomic_init(&job->state, 0);
    pthread_mutex_init(&job->mu, NULL);
    pthread_cond_init(&job->cv, NULL);

    FluxWorker *self = tls_worker;
    if (self) {
        dequeue_push(self, job);
        // Wake idle workers so they can steal.
        if (g_pool.idle > 0) {
            pthread_mutex_lock(&g_pool.global_mu);
            pthread_cond_broadcast(&g_pool.global_cv);
            pthread_mutex_unlock(&g_pool.global_mu);
        }
    } else {
        pthread_mutex_lock(&g_pool.global_mu);
        job->next = NULL;
        if (g_pool.global_tail) g_pool.global_tail->next = job;
        else g_pool.global_head = job;
        g_pool.global_tail = job;
        pthread_cond_signal(&g_pool.global_cv);
        pthread_mutex_unlock(&g_pool.global_mu);
    }
    return job;
}

void __flux_task_join(void *handle, void *result_out) {
    FluxJob *job = (FluxJob *)handle;
    if (!job) return;
    for (;;) {
        pthread_mutex_lock(&job->mu);
        int done = atomic_load_explicit(&job->state, memory_order_acquire) == 2;
        if (done) {
            pthread_mutex_unlock(&job->mu);
            break;
        }
        FluxWorker *self = tls_worker;
        if (self) {
            pthread_mutex_unlock(&job->mu);
            FluxJob *other = worker_find_job(self);
            if (other) {
                execute_job(other);
                continue;
            }
            struct timespec ts;
            clock_gettime(CLOCK_REALTIME, &ts);
            ts.tv_nsec += 200000;
            if (ts.tv_nsec >= 1000000000) { ts.tv_sec++; ts.tv_nsec -= 1000000000; }
            pthread_mutex_lock(&job->mu);
            if (atomic_load_explicit(&job->state, memory_order_acquire) != 2)
                pthread_cond_timedwait(&job->cv, &job->mu, &ts);
            pthread_mutex_unlock(&job->mu);
        } else {
            pthread_cond_wait(&job->cv, &job->mu);
            pthread_mutex_unlock(&job->mu);
        }
    }
    if (result_out && job->result_size) memcpy(result_out, job->result, job->result_size);
    pthread_mutex_destroy(&job->mu);
    pthread_cond_destroy(&job->cv);
    free(job);
}

uint64_t __flux_threads(void) {
    pool_init();
    return (uint64_t)g_pool.worker_count;
}
