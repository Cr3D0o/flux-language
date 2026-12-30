// Runtime-level concurrency safety and race-stress harness. Build with
// -DFLUX_RUNTIME_TEST so worker-creation failure can be injected.
// Strict -std=c11 hides POSIX helpers on glibc unless asked for explicitly.
#define _DEFAULT_SOURCE
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

extern void *__flux_task_spawn(void *entry, const void *args, uint64_t args_size, uint64_t result_size);
extern void *__flux_task_spawn_ex(void *entry, const void *args, uint64_t args_size, uint64_t result_size,
                                  void *args_drop, void *result_drop);
extern void __flux_task_join(void *handle, void *result_out);
extern void __flux_task_cancel(void *handle);
extern void __flux_task_drop(void *handle);
extern uint64_t __flux_threads(void);
extern void __flux_pool_shutdown(void);
extern uint64_t __flux_par_sum_range(const void *data, uint64_t start, uint64_t end, uint64_t len, uint64_t esz, uint64_t flags);
extern uint64_t __flux_par_sum_range_repeat(const void *data, uint64_t start, uint64_t end, uint64_t len,
                                            uint64_t esz, uint64_t flags,
                                            uint64_t outer_start, uint64_t outer_end, uint64_t outer_flags);
extern void __flux_par_map_repeat(
    uint64_t op0_kind, void *op0_dst, uint64_t op0_dst_len, const void *op0_a, uint64_t op0_a_len,
    const void *op0_b, uint64_t op0_b_len, uint64_t op0_code, uint64_t op0_scalar,
    uint64_t op1_kind, void *op1_dst, uint64_t op1_dst_len, const void *op1_a, uint64_t op1_a_len,
    const void *op1_b, uint64_t op1_b_len, uint64_t op1_code, uint64_t op1_scalar,
    uint64_t esz, uint64_t float_elems,
    uint64_t start, uint64_t end, uint64_t flags,
    uint64_t outer_start, uint64_t outer_end, uint64_t outer_flags);
extern void __flux_par_map_scalar(void *dst, uint64_t dst_len, const void *src, uint64_t src_len,
                                   uint64_t start, uint64_t end, uint64_t esz,
                                   uint64_t float_elems, uint64_t op, uint64_t scalar, uint64_t flags);
extern void __flux_par_map2(void *dst, uint64_t dst_len, const void *a, uint64_t a_len,
                             const void *b, uint64_t b_len, uint64_t start, uint64_t end,
                             uint64_t esz, uint64_t float_elems, uint64_t op, uint64_t flags);
extern void __flux_par_add_collections(void *dst, uint64_t dst_len, const void *a, uint64_t a_len,
                                        const void *b, uint64_t b_len, uint64_t esz, uint64_t float_elems);
extern void __flux_par_scale_whole(void *data, uint64_t len, uint64_t esz, uint64_t float_elems, uint64_t scalar);
extern void __flux_par_fill_whole(void *data, uint64_t len, uint64_t esz, uint64_t float_elems, uint64_t scalar);
extern void __flux_par_matmul(void *c, uint64_t c_len, const void *a, uint64_t a_len,
                               const void *b, uint64_t b_len, uint64_t n);
extern uint64_t __flux_channel_new(uint64_t capacity);
extern void __flux_channel_send(uint64_t handle, int64_t value);
extern int64_t __flux_channel_recv(uint64_t handle);
extern void __flux_channel_close(uint64_t handle);
extern void *__flux_completion_new(void);
extern void __flux_completion_signal(void *event);
extern void __flux_completion_wait(void *event);
extern void __flux_completion_free(void *event);
extern void __flux_test_fail_create_after(int count);
extern int __flux_test_tls_cache_flushes(void);

typedef struct {
    int64_t a;
    int64_t b;
    int64_t depth;
} Args;

static void entry_add(const void *args, void *result) {
    const Args *in = (const Args *)args;
    *(int64_t *)result = in->a + in->b;
}

static void entry_nested(const void *args, void *result) {
    const Args *in = (const Args *)args;
    int64_t sum = in->a;
    if (in->depth > 0) {
        int64_t left = in->depth - 1;
        int64_t right = in->depth - 1;
        Args la = { in->a, in->b, left };
        Args ra = { in->a + 1, in->b + 1, right };
        void *tl = __flux_task_spawn((void *)entry_nested, &la, sizeof(la), sizeof(int64_t));
        void *tr = __flux_task_spawn((void *)entry_nested, &ra, sizeof(ra), sizeof(int64_t));
        int64_t lv = 0, rv = 0;
        __flux_task_join(tl, &lv);
        __flux_task_join(tr, &rv);
        sum += lv + rv;
    }
    *(int64_t *)result = sum;
}

static atomic_int g_ran = 0;

static void entry_cancel(const void *args, void *result) {
    const Args *in = (const Args *)args;
    atomic_fetch_add_explicit(&g_ran, 1, memory_order_relaxed);
    *(int64_t *)result = in->a * 10;
}

static void entry_signal(const void *args, void *result) {
    void *event = (void *)(uintptr_t)((const uint64_t *)args)[0];
    __flux_completion_signal(event);
    *(int64_t *)result = 77;
}

static void entry_par_nested(const void *args, void *result) {
    (void)args;
    const uint64_t n = 200000;
    uint64_t *data = (uint64_t *)malloc((size_t)n * sizeof(uint64_t));
    if (!data) abort();
    for (uint64_t i = 0; i < n; i++) data[i] = i & 15u;
    uint64_t s = 2;
    for (int rep = 0; rep < 4; rep++) {
        s += __flux_par_sum_range(data, 0, n, n, sizeof(uint64_t), 0);
    }
    free(data);
    *(uint64_t *)result = s;
}

static int check_result(void *handle, int64_t expected, const char *what) {
    int64_t got = -1;
    __flux_task_join(handle, &got);
    if (got != expected) {
        fprintf(stderr, "%s: expected %lld, got %lld\n", what, (long long)expected, (long long)got);
        return 1;
    }
    return 0;
}

static int mode_basic(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "8", 1);
    for (int round = 0; round < 3; round++) {
        if (__flux_threads() != 8) {
            fprintf(stderr, "basic: expected 8 workers, got %llu\n", (unsigned long long)__flux_threads());
            return 1;
        }
        for (int i = 0; i < 2000; i++) {
            Args a = { i, i * 2, 0 };
            void *t = __flux_task_spawn((void *)entry_add, &a, sizeof(a), sizeof(int64_t));
            failures += check_result(t, i * 3, "basic spawn");
        }
        uint64_t n = 1000000;
        uint64_t *data = (uint64_t *)malloc((size_t)n * sizeof(uint64_t));
        for (uint64_t i = 0; i < n; i++) data[i] = (i * 7u) & 1023u;
        uint64_t got = __flux_par_sum_range(data, 0, n, n, sizeof(uint64_t), 0);
        uint64_t expected = 0;
        for (uint64_t i = 0; i < n; i++) expected += (i * 7u) & 1023u;
        free(data);
        if (got != expected) {
            fprintf(stderr, "basic par_sum: expected %llu, got %llu\n",
                    (unsigned long long)expected, (unsigned long long)got);
            failures++;
        }
        __flux_pool_shutdown();
    }
    return failures;
}

static int mode_nested(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "8", 1);
    for (int round = 0; round < 10; round++) {
        Args a = { 1, 1, 9 };
        void *t = __flux_task_spawn((void *)entry_nested, &a, sizeof(a), sizeof(int64_t));
        int64_t got = 0;
        __flux_task_join(t, &got);
        if (got <= 0) {
            fprintf(stderr, "nested: bad sum %lld\n", (long long)got);
            failures++;
        }
        /* One nested task that itself calls the parallel reduction runtimes. */
        void *p = __flux_task_spawn((void *)entry_par_nested, NULL, 0, sizeof(uint64_t));
        uint64_t ps = 0;
        __flux_task_join(p, &ps);
        uint64_t expected = 2 + 4 * ((200000u / 16u) * 120u);
        if (ps != expected) {
            fprintf(stderr, "nested par_sum: expected %llu, got %llu\n",
                    (unsigned long long)expected, (unsigned long long)ps);
            failures++;
        }
    }
    __flux_pool_shutdown();
    return failures;
}

static int mode_cancel(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "8", 1);
    atomic_store(&g_ran, 0);
    for (int i = 0; i < 5000; i++) {
        Args a = { i, 0, 0 };
        void *t = __flux_task_spawn((void *)entry_cancel, &a, sizeof(a), sizeof(int64_t));
        if (i & 1) __flux_task_cancel(t);
        else failures += check_result(t, i * 10, "cancel peer join");
    }
    /* Cancelling an already completed task must discard its result safely. */
    Args a = { 9, 0, 0 };
    void *t = __flux_task_spawn((void *)entry_cancel, &a, sizeof(a), sizeof(int64_t));
    usleep(10000);
    __flux_task_cancel(t);
    /* Result of a completed task can be fetched normally. */
    void *t2 = __flux_task_spawn((void *)entry_cancel, &a, sizeof(a), sizeof(int64_t));
    failures += check_result(t2, 90, "cancel completed peer");
    __flux_pool_shutdown();
    return failures;
}

static void entry_running_forever_until(const void *args, void *result) {
    (void)args;
    usleep(5000);
    *(int64_t *)result = 5;
}

static int mode_cancel_running(void) {
    setenv("FLUX_THREADS", "8", 1);
    for (int i = 0; i < 100; i++) {
        void *t = __flux_task_spawn((void *)entry_running_forever_until, NULL, 0, sizeof(int64_t));
        __flux_task_cancel(t);
    }
    __flux_pool_shutdown();
    return 0;
}

static atomic_int g_drop_args_calls = 0;
static atomic_int g_drop_result_calls = 0;
static atomic_int g_drop_entries = 0;

static void drop_args_callback(void *value) {
    atomic_fetch_add_explicit(&g_drop_args_calls, 1, memory_order_relaxed);
    if (value) ((int64_t *)value)[0] = -77;
}

static void drop_result_callback(void *value) {
    atomic_fetch_add_explicit(&g_drop_result_calls, 1, memory_order_relaxed);
    if (value) ((int64_t *)value)[0] = -88;
}

static void entry_drop_record(const void *args, void *result) {
    atomic_fetch_add_explicit(&g_drop_entries, 1, memory_order_relaxed);
    *(int64_t *)result = ((const int64_t *)args)[0] + 5;
}

typedef struct {
    void *started;
    void *release;
} BlockArgs;

static void entry_drop_block(const void *args, void *result) {
    const BlockArgs *in = (const BlockArgs *)args;
    __flux_completion_signal(in->started);
    __flux_completion_wait(in->release);
    *(int64_t *)result = 1;
}

typedef struct {
    int64_t value;
    void *done;
} DropSignalArgs;

static void entry_drop_signal(const void *args, void *result) {
    const DropSignalArgs *in = (const DropSignalArgs *)args;
    atomic_fetch_add_explicit(&g_drop_entries, 1, memory_order_relaxed);
    *(int64_t *)result = in->value + 5;
    __flux_completion_signal(in->done);
}

static int mode_task_drop(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "1", 1);
    if (__flux_threads() != 1) {
        fprintf(stderr, "task_drop: expected 1 worker, got %llu\n", (unsigned long long)__flux_threads());
        return 1;
    }
    void *started = __flux_completion_new();
    void *release = __flux_completion_new();
    BlockArgs ba = { started, release };
    void *blocker = __flux_task_spawn((void *)entry_drop_block, &ba, sizeof(ba), sizeof(int64_t));
    __flux_completion_wait(started);

    /* Worker is blocked: the dropped pending job is skipped, drops its args,
       and never calls the entry or the result destructor. */
    atomic_store(&g_drop_args_calls, 0);
    atomic_store(&g_drop_result_calls, 0);
    atomic_store(&g_drop_entries, 0);
    int64_t pending_arg = 5;
    void *pending = __flux_task_spawn_ex((void *)entry_drop_record, &pending_arg,
                                         sizeof(pending_arg), sizeof(int64_t),
                                         (void *)drop_args_callback, (void *)drop_result_callback);
    __flux_task_drop(pending);
    if (atomic_load(&g_drop_args_calls) != 1 || atomic_load(&g_drop_result_calls) != 0
        || atomic_load(&g_drop_entries) != 0) {
        fprintf(stderr, "task_drop: pending drop counts args=%d result=%d entries=%d\n",
                atomic_load(&g_drop_args_calls), atomic_load(&g_drop_result_calls), atomic_load(&g_drop_entries));
        failures++;
    }

    __flux_completion_signal(release);
    int64_t blocked = 0;
    __flux_task_join(blocker, &blocked);
    if (blocked != 1) {
        fprintf(stderr, "task_drop: blocked task result %lld\n", (long long)blocked);
        failures++;
    }

    /* Dropping a completed task destroys its unclaimed result only; the entry
       already consumed and dropped its own arguments. */
    atomic_store(&g_drop_args_calls, 0);
    atomic_store(&g_drop_result_calls, 0);
    atomic_store(&g_drop_entries, 0);
    void *done = __flux_completion_new();
    DropSignalArgs da = { 7, done };
    void *completed = __flux_task_spawn_ex((void *)entry_drop_signal, &da,
                                           sizeof(da), sizeof(int64_t),
                                           (void *)drop_args_callback, (void *)drop_result_callback);
    __flux_completion_wait(done);
    __flux_task_drop(completed);
    if (atomic_load(&g_drop_args_calls) != 0 || atomic_load(&g_drop_result_calls) != 1
        || atomic_load(&g_drop_entries) != 1) {
        fprintf(stderr, "task_drop: completed drop counts args=%d result=%d entries=%d\n",
                atomic_load(&g_drop_args_calls), atomic_load(&g_drop_result_calls), atomic_load(&g_drop_entries));
        failures++;
    }
    __flux_completion_free(done);

    /* Joining transfers the result to the caller and suppresses both hooks. */
    atomic_store(&g_drop_args_calls, 0);
    atomic_store(&g_drop_result_calls, 0);
    atomic_store(&g_drop_entries, 0);
    int64_t join_arg = 9;
    void *joined = __flux_task_spawn_ex((void *)entry_drop_record, &join_arg,
                                        sizeof(join_arg), sizeof(int64_t),
                                        (void *)drop_args_callback, (void *)drop_result_callback);
    int64_t joined_value = 0;
    __flux_task_join(joined, &joined_value);
    if (joined_value != 14 || atomic_load(&g_drop_args_calls) != 0
        || atomic_load(&g_drop_result_calls) != 0 || atomic_load(&g_drop_entries) != 1) {
        fprintf(stderr, "task_drop: join result=%lld counts args=%d result=%d entries=%d\n",
                (long long)joined_value, atomic_load(&g_drop_args_calls),
                atomic_load(&g_drop_result_calls), atomic_load(&g_drop_entries));
        failures++;
    }

    __flux_pool_shutdown();
    __flux_completion_free(started);
    __flux_completion_free(release);
    return failures;
}

typedef struct {
    int id;
    int iterations;
    atomic_int *failures;
} HostArgs;

static void *host_thread(void *arg) {
    HostArgs *ha = (HostArgs *)arg;
    for (int i = 0; i < ha->iterations; i++) {
        Args a = { ha->id, i, 0 };
        void *t = __flux_task_spawn((void *)entry_add, &a, sizeof(a), sizeof(int64_t));
        if ((i % 17) == 0) {
            __flux_task_cancel(t);
        } else {
            int64_t got = 0;
            __flux_task_join(t, &got);
            if (got != (int64_t)ha->id + i) {
                atomic_fetch_add(ha->failures, 1);
            }
        }
        if ((i % 500) == 0) {
            Args n = { ha->id, i, 4 };
            void *nt = __flux_task_spawn((void *)entry_nested, &n, sizeof(n), sizeof(int64_t));
            int64_t got = 0;
            __flux_task_join(nt, &got);
            if (got <= 0) atomic_fetch_add(ha->failures, 1);
        }
    }
    return NULL;
}

static int mode_stress(void) {
    setenv("FLUX_THREADS", "8", 1);
    enum { HOSTS = 4, ITERS = 2500 };
    pthread_t threads[HOSTS];
    HostArgs args[HOSTS];
    atomic_int failures = 0;
    int flushes_before = __flux_test_tls_cache_flushes();
    for (int i = 0; i < HOSTS; i++) {
        args[i].id = i + 1;
        args[i].iterations = ITERS;
        args[i].failures = &failures;
        if (pthread_create(&threads[i], NULL, host_thread, &args[i]) != 0) return 1;
    }
    for (int i = 0; i < HOSTS; i++) pthread_join(threads[i], NULL);
    if (__flux_test_tls_cache_flushes() <= flushes_before) {
        fprintf(stderr, "stress: host thread TLS job cache was not flushed on exit\n");
        atomic_fetch_add(&failures, 1);
    }
    __flux_pool_shutdown();
    return atomic_load(&failures) ? 1 : 0;
}

static int mode_event(void) {
    setenv("FLUX_THREADS", "4", 1);
    for (int i = 0; i < 200; i++) {
        void *ev = __flux_completion_new();
        uint64_t arg = (uint64_t)(uintptr_t)ev;
        void *t = __flux_task_spawn((void *)entry_signal, &arg, sizeof(arg), sizeof(int64_t));
        __flux_completion_wait(ev);
        int64_t got = 0;
        __flux_task_join(t, &got);
        if (got != 77) {
            fprintf(stderr, "event: bad result %lld\n", (long long)got);
            __flux_completion_free(ev);
            return 1;
        }
        __flux_completion_free(ev);
        void *ev2 = __flux_completion_new();
        __flux_completion_signal(ev2);
        __flux_completion_wait(ev2);
        __flux_completion_wait(ev2);
        __flux_completion_free(ev2);
    }
    __flux_pool_shutdown();
    return 0;
}

typedef struct {
    uint64_t handle;
    int64_t count;
    int64_t base;
} ChannelArgs;

static void entry_produce(const void *args, void *result) {
    const ChannelArgs *a = (const ChannelArgs *)args;
    int64_t sum = 0;
    for (int64_t i = 0; i < a->count; i++) {
        int64_t v = a->base + i;
        __flux_channel_send(a->handle, v);
        sum += v;
    }
    *(int64_t *)result = sum;
}

static void entry_consume(const void *args, void *result) {
    const ChannelArgs *a = (const ChannelArgs *)args;
    int64_t sum = 0;
    for (int64_t i = 0; i < a->count; i++) sum += __flux_channel_recv(a->handle);
    *(int64_t *)result = sum;
}

static int mode_channel(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "8", 1);
    // Multiple live channels must have distinct handles and independent data.
    {
        enum { LIVE = 64 };
        uint64_t handles[LIVE];
        for (int i = 0; i < LIVE; i++) {
            handles[i] = __flux_channel_new(4);
            for (int j = 0; j < i; j++) {
                if (handles[i] == handles[j]) {
                    fprintf(stderr, "channel: duplicate live handle at %d/%d\n", i, j);
                    failures++;
                }
            }
        }
        for (int i = 0; i < LIVE; i++) __flux_channel_send(handles[i], 1000 + i);
        for (int i = 0; i < LIVE; i++) {
            int64_t got = __flux_channel_recv(handles[i]);
            if (got != 1000 + i) {
                fprintf(stderr, "channel: independent traffic mismatch %d got %lld\n", i, (long long)got);
                failures++;
            }
        }
        for (int i = 0; i < LIVE; i += 2) __flux_channel_close(handles[i]);
        // Remaining odd channels are still live after even channels closed.
        for (int i = 1; i < LIVE; i += 2) {
            __flux_channel_send(handles[i], -i);
            if (__flux_channel_recv(handles[i]) != -i) failures++;
        }
        for (int i = 1; i < LIVE; i += 2) __flux_channel_close(handles[i]);
    }
    // Reuse more slots than the table holds to exercise close/reclaim.
    for (int i = 0; i < 200; i++) {
        uint64_t ch = __flux_channel_new(4);
        __flux_channel_close(ch);
    }
    for (int round = 0; round < 8; round++) {
        int64_t items = 500;
        uint64_t ch = __flux_channel_new(32);
        ChannelArgs p1 = { ch, items, 0 };
        ChannelArgs p2 = { ch, items, 1000000 };
        ChannelArgs c1 = { ch, items, 0 };
        ChannelArgs c2 = { ch, items, 0 };
        void *tp1 = __flux_task_spawn((void *)entry_produce, &p1, sizeof(p1), sizeof(int64_t));
        void *tp2 = __flux_task_spawn((void *)entry_produce, &p2, sizeof(p2), sizeof(int64_t));
        void *tc1 = __flux_task_spawn((void *)entry_consume, &c1, sizeof(c1), sizeof(int64_t));
        void *tc2 = __flux_task_spawn((void *)entry_consume, &c2, sizeof(c2), sizeof(int64_t));
        int64_t sent1 = 0, sent2 = 0, got1 = 0, got2 = 0;
        __flux_task_join(tp1, &sent1);
        __flux_task_join(tp2, &sent2);
        __flux_task_join(tc1, &got1);
        __flux_task_join(tc2, &got2);
        __flux_channel_close(ch);
        int64_t expected_sent = items * (items - 1) / 2 + (1000000 * items) + items * (items - 1) / 2;
        if (sent1 + sent2 != expected_sent || got1 + got2 != expected_sent) {
            fprintf(stderr, "channel: round %d sent %lld/%lld got %lld/%lld expected %lld\n",
                    round, (long long)(sent1 + sent2), (long long)expected_sent,
                    (long long)(got1 + got2), (long long)expected_sent, (long long)expected_sent);
            failures++;
        }
    }
    __flux_pool_shutdown();
    return failures;
}

static uint64_t f64_bits(double v) { uint64_t u; memcpy(&u, &v, 8); return u; }

static int mode_par_ops(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "8", 1);
    enum { N = 50000 };
    double *a = (double *)malloc(sizeof(double) * N);
    double *b = (double *)malloc(sizeof(double) * N);
    double *c = (double *)malloc(sizeof(double) * N);
    int64_t *iv = (int64_t *)malloc(sizeof(int64_t) * N);
    int64_t *io = (int64_t *)malloc(sizeof(int64_t) * N);
    if (!a || !b || !c || !iv || !io) abort();
    for (int i = 0; i < N; i++) {
        a[i] = (double)(i % 97) * 0.25;
        b[i] = (double)(i % 41) * 0.5;
        c[i] = -1.0;
        iv[i] = i % 101;
        io[i] = 0;
    }
    __flux_par_map_scalar(c, N, a, N, 0, N, 8, 1, 2, f64_bits(3.0), 0); // c = a * 3
    for (int i = 0; i < N; i++) if (c[i] != a[i] * 3.0) failures++;
    __flux_par_map_scalar(c, N, a, N, 100, N - 10, 8, 1, 0, f64_bits(2.5), 0); // partial c = a + 2.5
    for (int i = 0; i < N; i++) {
        double want = (i >= 100 && i < N - 10) ? a[i] + 2.5 : a[i] * 3.0;
        if (c[i] != want) failures++;
    }
    __flux_par_map_scalar(c, N, NULL, N, 0, N, 8, 1, 6, f64_bits(4.5), 0); // fill
    for (int i = 0; i < N; i++) if (c[i] != 4.5) failures++;
    __flux_par_map2(c, N, a, N, b, N, 0, N, 8, 1, 2, 0); // c = a * b
    for (int i = 0; i < N; i++) if (c[i] != a[i] * b[i]) failures++;
    __flux_par_add_collections(c, N, a, N, b, N, 8, 1);
    for (int i = 0; i < N; i++) if (c[i] != a[i] + b[i]) failures++;
    __flux_par_scale_whole(a, N, 8, 1, f64_bits(2.0));
    for (int i = 0; i < N; i++) if (a[i] != (double)(i % 97) * 0.25 * 2.0) failures++;
    __flux_par_fill_whole(b, N, 8, 1, f64_bits(1.0));
    for (int i = 0; i < N; i++) if (b[i] != 1.0) failures++;
    __flux_par_map_scalar(io, N, iv, N, 0, N, 8, 0, 2, 7, 0);
    for (int i = 0; i < N; i++) if (io[i] != (i % 101) * 7) failures++;
    __flux_par_map_scalar(io, N, iv, N, 0, N, 8, 0, 5, 15, 0); // xor
    for (int i = 0; i < N; i++) if (io[i] != ((i % 101) ^ 15)) failures++;
    uint64_t s = __flux_par_sum_range(iv, 50, N - 50, N, 8, 0);
    uint64_t want_sum = 0;
    for (int i = 50; i < N - 50; i++) want_sum += (uint64_t)(i % 101);
    if (s != want_sum) failures++;
    uint64_t srep = __flux_par_sum_range_repeat(iv, 50, N - 50, N, 8, 0, 0, 3, 0);
    if (srep != want_sum * 3u) failures++;
    if (__flux_par_sum_range_repeat(iv, 50, N - 50, N, 8, 0, 0, 0, 0) != 0) failures++;
    for (int i = 0; i < N; i++) io[i] = 0;
    __flux_par_map_repeat(
        0, io, N, io, N, io, N, 0, 1,
        2, io, 0, io, 0, io, 0, 0, 0,
        8, 0,
        0, N, 0,
        0, 4, 0);
    for (int i = 0; i < N; i++) if (io[i] != 4) failures++;
    __flux_par_map_repeat(
        1, io, N, iv, N, iv, N, 0, 0,
        0, io, N, io, N, io, N, 2, 3,
        8, 0,
        0, N, 0,
        0, 2, 0);
    for (int i = 0; i < N; i++) if (io[i] != iv[i] * 6) failures++;
    free(a); free(b); free(c); free(iv); free(io);
    __flux_pool_shutdown();
    return failures;
}

static int mode_matmul(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "8", 1);
    int n = 64;
    size_t total = (size_t)n * (size_t)n;
    double *a = (double *)malloc(total * sizeof(double));
    double *b = (double *)malloc(total * sizeof(double));
    double *c = (double *)malloc(total * sizeof(double));
    double *ref = (double *)malloc(total * sizeof(double));
    if (!a || !b || !c || !ref) abort();
    for (size_t i = 0; i < total; i++) {
        a[i] = (double)((int)((i * 17u + 3u) % 100u)) * 0.01;
        b[i] = (double)((int)((i * 31u + 7u) % 100u)) * 0.01;
        c[i] = 0.0;
    }
    __flux_par_matmul(c, total, a, total, b, total, (uint64_t)n);
    for (int i = 0; i < n; i++) {
        for (int j = 0; j < n; j++) {
            double sum = 0.0;
            for (int k = 0; k < n; k++) sum += a[(size_t)i * n + k] * b[(size_t)k * n + j];
            ref[(size_t)i * n + j] = sum;
            if (c[(size_t)i * n + j] != sum) failures++;
        }
    }
    // n == 1 and n == 0 are valid edge cases.
    double a1 = 2.0, b1 = 3.0, c1 = 0.0;
    __flux_par_matmul(&c1, 1, &a1, 1, &b1, 1, 1);
    if (c1 != 6.0) failures++;
    __flux_par_matmul(c, total, a, total, b, total, 0);
    free(a); free(b); free(c); free(ref);
    __flux_pool_shutdown();
    return failures;
}

static int mode_worker_fail(void) {
    setenv("FLUX_THREADS", "8", 1);
    __flux_test_fail_create_after(0);
    if (__flux_threads() != 0) {
        fprintf(stderr, "worker_fail: expected 0 workers, got %llu\n", (unsigned long long)__flux_threads());
        return 1;
    }
    for (int i = 0; i < 50; i++) {
        Args a = { i, 5, 0 };
        void *t = __flux_task_spawn((void *)entry_add, &a, sizeof(a), sizeof(int64_t));
        if (check_result(t, i + 5, "worker_fail inline")) return 1;
    }
    __flux_pool_shutdown();

    __flux_test_fail_create_after(2);
    if (__flux_threads() != 2) {
        fprintf(stderr, "worker_fail: expected 2 workers, got %llu\n", (unsigned long long)__flux_threads());
        return 1;
    }
    for (int i = 0; i < 500; i++) {
        Args a = { i, 11, 0 };
        void *t = __flux_task_spawn((void *)entry_add, &a, sizeof(a), sizeof(int64_t));
        if (check_result(t, i + 11, "worker_fail partial")) return 1;
    }
    __flux_pool_shutdown();

    __flux_test_fail_create_after(-1);
    if (__flux_threads() != 8) {
        fprintf(stderr, "worker_fail: expected 8 workers after reset, got %llu\n", (unsigned long long)__flux_threads());
        return 1;
    }
    __flux_pool_shutdown();
    return 0;
}

enum { PAR_FB_N = 50000 };

static atomic_int g_par_fb_ready = 0;
static atomic_int g_par_fb_go = 0;

typedef struct {
    const uint64_t *data;
    uint64_t expected;
    int failures;
} ParFallbackArgs;

static void *par_fallback_thread(void *arg) {
    ParFallbackArgs *p = (ParFallbackArgs *)arg;
    atomic_fetch_add_explicit(&g_par_fb_ready, 1, memory_order_relaxed);
    while (!atomic_load_explicit(&g_par_fb_go, memory_order_acquire)) usleep(50);
    for (int r = 0; r < 30; r++) {
        uint64_t got = __flux_par_sum_range(p->data, 0, PAR_FB_N, PAR_FB_N, sizeof(uint64_t), 0);
        if (got != p->expected) p->failures++;
    }
    return NULL;
}

static int mode_par_fallback(void) {
    int failures = 0;
    setenv("FLUX_THREADS", "8", 1);
    uint64_t *a = (uint64_t *)malloc(sizeof(uint64_t) * PAR_FB_N);
    uint64_t *b = (uint64_t *)malloc(sizeof(uint64_t) * PAR_FB_N);
    uint64_t *c = (uint64_t *)malloc(sizeof(uint64_t) * PAR_FB_N);
    if (!a || !b || !c) abort();
    uint64_t ea = 0, eb = 0;
    for (int i = 0; i < PAR_FB_N; i++) {
        a[i] = (uint64_t)(i % 13) + 1u;
        b[i] = (uint64_t)(i % 7) + 2u;
        c[i] = 0;
        ea += a[i];
        eb += b[i];
    }
    // Zero-worker pools use the sequential range path for plain and repeat ops.
    __flux_test_fail_create_after(0);
    if (__flux_threads() != 0) failures++;
    if (__flux_par_sum_range(a, 0, PAR_FB_N, PAR_FB_N, 8, 0) != ea) failures++;
    if (__flux_par_sum_range_repeat(a, 0, PAR_FB_N, PAR_FB_N, 8, 0, 0, 2, 0) != ea * 2u) failures++;
    __flux_par_map_repeat(
        0, c, PAR_FB_N, c, PAR_FB_N, c, PAR_FB_N, 0, 1,
        2, c, 0, c, 0, c, 0, 0, 0,
        8, 0,
        0, PAR_FB_N, 0,
        0, 3, 0);
    for (int i = 0; i < PAR_FB_N; i++) if (c[i] != 3) failures++;
    __flux_pool_shutdown();
    __flux_test_fail_create_after(-1);
    // Two host threads enter parallel regions together; one gets the fast slot
    // and the other must complete through the job fallback without deadlock.
    atomic_store(&g_par_fb_ready, 0);
    atomic_store(&g_par_fb_go, 0);
    ParFallbackArgs p1 = { a, ea, 0 };
    ParFallbackArgs p2 = { b, eb, 0 };
    pthread_t t1, t2;
    if (pthread_create(&t1, NULL, par_fallback_thread, &p1) != 0) abort();
    if (pthread_create(&t2, NULL, par_fallback_thread, &p2) != 0) abort();
    while (atomic_load_explicit(&g_par_fb_ready, memory_order_acquire) < 2) usleep(50);
    atomic_store_explicit(&g_par_fb_go, 1, memory_order_release);
    pthread_join(t1, NULL);
    pthread_join(t2, NULL);
    failures += p1.failures + p2.failures;
    __flux_pool_shutdown();
    free(a); free(b); free(c);
    return failures;
}

int main(int argc, char **argv) {
    const char *mode = argc > 1 ? argv[1] : "basic";
    int failures = 0;
    if (strcmp(mode, "basic") == 0) failures = mode_basic();
    else if (strcmp(mode, "nested") == 0) failures = mode_nested();
    else if (strcmp(mode, "cancel") == 0) failures = mode_cancel();
    else if (strcmp(mode, "cancel_running") == 0) failures = mode_cancel_running();
    else if (strcmp(mode, "task_drop") == 0) failures = mode_task_drop();
    else if (strcmp(mode, "stress") == 0) failures = mode_stress();
    else if (strcmp(mode, "event") == 0) failures = mode_event();
    else if (strcmp(mode, "worker_fail") == 0) failures = mode_worker_fail();
    else if (strcmp(mode, "channel") == 0) failures = mode_channel();
    else if (strcmp(mode, "par_ops") == 0) failures = mode_par_ops();
    else if (strcmp(mode, "par_fallback") == 0) failures = mode_par_fallback();
    else if (strcmp(mode, "matmul") == 0) failures = mode_matmul();
    else {
        fprintf(stderr, "unknown mode: %s\n", mode);
        return 2;
    }
    if (failures) {
        fprintf(stderr, "concurrency runtime safety failed: %s (%d)\n", mode, failures);
        return 1;
    }
    printf("concurrency-runtime-%s-ok\n", mode);
    return 0;
}
