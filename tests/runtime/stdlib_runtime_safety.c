/*
 * Runtime-level safety and stress checks for the Part 8 standard library.
 * Modes: basic, alloc, threads. Build with -DFLUX_RUNTIME_TEST and link
 * runtime/flux_rt.c and runtime/flux_std.c (plus -pthread -lm on Linux).
 */
#define _GNU_SOURCE
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

void __flux_panic(const char *msg);
void __flux_bounds_fail(uint64_t index, uint64_t len);
void *__flux_vec_alloc(uint64_t cap, uint64_t elem_size, uint64_t align);
void __flux_free(void *ptr);
void __flux_vec_push_grow(void *out, const void *old_ptr, uint64_t len, uint64_t cap,
                          const void *elem, uint64_t elem_size, uint64_t align);
extern void __flux_rt_parallel_for(uint64_t count, uint64_t min_chunk,
                                   void (*fn)(void *ctx, uint64_t lo, uint64_t hi), void *ctx);

enum { FK_I32 = 0, FK_I64 = 1, FK_U64 = 2, FK_USIZE = 3, FK_F32 = 4, FK_F64 = 5, FK_BOOL = 6, FK_STR = 7 };

typedef struct { void *ptr; uint64_t len; uint64_t cap; } FluxVec;
typedef struct { char *ptr; uint64_t len; uint64_t cap; } FluxString;
typedef struct { unsigned char *ptr; uint64_t len; uint64_t cap; } FluxBytes;

uint64_t __flux_hash_i64(int64_t v);
uint64_t __flux_hash_str(const char *ptr, uint64_t len);
void __flux_sort_data(void *data, uint64_t len, int kind);
void __flux_sort_unstable_data(void *data, uint64_t len, int kind);
int64_t __flux_binary_search(const void *data, uint64_t len, int kind, const void *value);
uint64_t __flux_vec_dedup(void *obj, int kind);
void __flux_vec_reserve_more(void *obj, uint64_t extra, uint64_t esz);
void __flux_vec_shrink_to_fit(void *obj, uint64_t esz);
void __flux_vec_pop_or(void *obj, const void *def, void *out, uint64_t esz);
void __flux_vec_truncate(void *obj, uint64_t newlen);
void __flux_vec_swap_remove(void *obj, uint64_t index, void *out, uint64_t esz);
void __flux_vec_insert(void *obj, uint64_t index, const void *value, uint64_t esz);
void __flux_vec_remove(void *obj, uint64_t index, void *out, uint64_t esz);

void *__flux_hashmap_new(int kkind, int vkind, uint64_t cap_hint);
void __flux_hashmap_free(void *obj);
int32_t __flux_hashmap_insert(void *obj, const void *k, const void *v);
void __flux_hashmap_get_or(const void *obj, const void *k, const void *def, void *out);
void __flux_hashmap_remove_or(void *obj, const void *k, const void *def, void *out);
int32_t __flux_hashmap_contains(const void *obj, const void *k);
uint64_t __flux_hashmap_len(const void *obj);
void __flux_hashmap_clear(void *obj);
void __flux_hashmap_reserve(void *obj, uint64_t extra);
void __flux_hashmap_keys_to_vec(const void *obj, void *out_vec);
void __flux_hashmap_values_to_vec(const void *obj, void *out_vec);
void *__flux_hashset_new(int kkind, uint64_t cap_hint);
void __flux_hashset_free(void *obj);
int32_t __flux_hashset_insert(void *obj, const void *k);
int32_t __flux_hashset_contains(void *obj, const void *k);
int32_t __flux_hashset_remove(void *obj, const void *k);
uint64_t __flux_hashset_len(const void *obj);
void __flux_hashset_clear(void *obj);
void __flux_hashset_to_vec(const void *obj, void *out_vec);

void *__flux_deque_new(uint64_t esz, uint64_t eal, uint64_t cap_hint);
void __flux_deque_free(void *obj);
void __flux_deque_push_back(void *obj, const void *v);
void __flux_deque_push_front(void *obj, const void *v);
void __flux_deque_pop_front_or(void *obj, const void *def, void *out);
void __flux_deque_pop_back_or(void *obj, const void *def, void *out);
void __flux_deque_front_or(const void *obj, const void *def, void *out);
void __flux_deque_back_or(const void *obj, const void *def, void *out);
void __flux_deque_get(const void *obj, uint64_t index, void *out);
uint64_t __flux_deque_len(const void *obj);
void __flux_deque_clear(void *obj);
void __flux_deque_to_vec(const void *obj, void *out_vec);
void *__flux_queue_new(uint64_t esz, uint64_t eal, uint64_t cap_hint);
void __flux_queue_free(void *obj);
void __flux_queue_push(void *obj, const void *v);
void __flux_queue_pop_or(void *obj, const void *def, void *out);
void __flux_queue_front_or(const void *obj, const void *def, void *out);
void __flux_queue_clear(void *obj);
void __flux_queue_to_vec(const void *obj, void *out_vec);

void *__flux_pq_new(int kind, uint64_t esz, uint64_t cap_hint);
void __flux_pq_free(void *obj);
void __flux_pq_push(void *obj, const void *v);
void __flux_pq_pop_or(void *obj, const void *def, void *out);
void __flux_pq_peek_or(const void *obj, const void *def, void *out);
uint64_t __flux_pq_len(const void *obj);
void __flux_pq_clear(void *obj);
void __flux_pq_to_vec(const void *obj, void *out_vec);

void *__flux_linked_list_new(uint64_t esz, uint64_t eal);
void __flux_linked_list_free(void *obj);
void __flux_linked_list_push_back(void *obj, const void *v);
void __flux_linked_list_push_front(void *obj, const void *v);
void __flux_linked_list_pop_front_or(void *obj, const void *def, void *out);
void __flux_linked_list_pop_back_or(void *obj, const void *def, void *out);
void __flux_linked_list_front_or(const void *obj, const void *def, void *out);
void __flux_linked_list_back_or(const void *obj, const void *def, void *out);
uint64_t __flux_linked_list_len(const void *obj);
void __flux_linked_list_clear(void *obj);
void __flux_linked_list_to_vec(const void *obj, void *out_vec);

void __flux_bytes_new(void *out);
void __flux_bytes_with_capacity(void *out, uint64_t cap);
void __flux_bytes_from_str(void *out, const char *src, uint64_t len);
void __flux_bytes_free(void *obj);
void __flux_bytes_reserve(void *obj, uint64_t extra);
void __flux_bytes_push_byte(void *obj, int64_t v);
void __flux_bytes_clear(void *obj);
void __flux_bytes_truncate(void *obj, uint64_t newlen);
void __flux_bytes_shrink(void *obj);
int64_t __flux_bytes_get(const void *obj, uint64_t index);
void __flux_rle_encode(const void *in_obj, void *out_obj);
void __flux_rle_decode(const void *in_obj, void *out_obj);
int64_t __flux_crc32(const void *obj);
void __flux_string_reserve_more(void *obj, uint64_t extra);
void __flux_string_shrink(void *obj);
void __flux_string_clear(void *obj);

double __flux_sum_f64(const void *data, uint64_t len);
float __flux_sum_f32(const void *data, uint64_t len);
double __flux_mean_f64(const void *data, uint64_t len);
double __flux_variance_f64(const void *data, uint64_t len);
double __flux_stddev_f64(const void *data, uint64_t len);
double __flux_min_f64(const void *data, uint64_t len);
double __flux_max_f64(const void *data, uint64_t len);
double __flux_dot_f64(const void *a, uint64_t alen, const void *b, uint64_t blen);
float __flux_dot_f32(const void *a, uint64_t alen, const void *b, uint64_t blen);
double __flux_par_sum_f64(const void *data, uint64_t len);
float __flux_par_sum_f32(const void *data, uint64_t len);
double __flux_par_dot_f64(const void *a, uint64_t alen, const void *b, uint64_t blen);
float __flux_par_dot_f32(const void *a, uint64_t alen, const void *b, uint64_t blen);
double __flux_par_min_f64(const void *data, uint64_t len);
double __flux_par_max_f64(const void *data, uint64_t len);
void __flux_matmul_f64(void *c, uint64_t clen, const void *a, uint64_t alen,
                       const void *b, uint64_t blen, uint64_t n);
void __flux_matmul_f32(void *c, uint64_t clen, const void *a, uint64_t alen,
                       const void *b, uint64_t blen, uint64_t n);

#ifdef FLUX_RUNTIME_TEST
void __flux_test_std_fail_alloc_after(long allowed);
#endif

static int g_failures = 0;
#define CHECK(cond, msg) do { if (!(cond)) { fprintf(stderr, "FAIL: %s (line %d)\n", msg, __LINE__); g_failures++; } } while (0)

static uint64_t g_rng = 0x123456789abcdef0ULL;
static uint64_t rng_next(void) {
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return g_rng;
}

static int cmp_i64(const void *a, const void *b) {
    int64_t x = *(const int64_t *)a, y = *(const int64_t *)b;
    return (x > y) - (x < y);
}
static int cmp_f64_total(const void *a, const void *b) {
    double x = *(const double *)a, y = *(const double *)b;
    if (isnan(x)) return isnan(y) ? 0 : 1;
    if (isnan(y)) return -1;
    if (x < y) return -1;
    if (x > y) return 1;
    return 0;
}
static int cmp_i64_total(const void *a, const void *b) { return cmp_i64(a, b); }
static int cmp_i32_total(const void *a, const void *b) {
    int32_t x = *(const int32_t *)a, y = *(const int32_t *)b;
    return (x > y) - (x < y);
}

static double tab(const double *t, int i) { return t[i]; }

static void test_map_random(void) {
    for (int round = 0; round < 3; round++) {
        const int K = 1024;
        int64_t model_val[1024];
        unsigned char present[1024];
        memset(present, 0, sizeof(present));
        void *m = __flux_hashmap_new(FK_I64, FK_I64, round == 1 ? 3 : 0);
        uint64_t model_len = 0;
        const int N = 20000;
        for (int i = 0; i < N; i++) {
            int64_t k = (int64_t)(rng_next() % (uint64_t)K);
            int op = (int)(rng_next() % 3);
            if (op == 0) {
                int64_t kk = k;
                int64_t val = (int64_t)(rng_next() & 0xffff);
                int32_t inserted = __flux_hashmap_insert(m, &kk, &val);
                CHECK(inserted == (present[k] ? 0 : 1), "map insert flag");
                if (!present[k]) { present[k] = 1; model_len++; }
                model_val[k] = val;
            } else if (op == 1) {
                int64_t kk = k;
                int64_t def = -999, out = 0;
                __flux_hashmap_remove_or(m, &kk, &def, &out);
                int64_t want = present[k] ? model_val[k] : def;
                CHECK(out == want, "map remove value");
                if (present[k]) { present[k] = 0; model_len--; }
            } else {
                int64_t kk = k;
                CHECK(__flux_hashmap_contains(m, &kk) == (present[k] ? 1 : 0), "map contains");
            }
            if (i % 2500 == 0) {
                CHECK(__flux_hashmap_len(m) == model_len, "map len");
                for (int j = 0; j < 64; j++) {
                    int64_t kk = (int64_t)j;
                    int64_t out = 0, def = -1;
                    __flux_hashmap_get_or(m, &kk, &def, &out);
                    CHECK(out == (present[j] ? model_val[j] : def), "map get");
                }
            }
        }
        CHECK(__flux_hashmap_len(m) == model_len, "map final len");
        /* Collision-heavy mapped keys. */
        for (int i = 0; i < 600; i++) {
            int64_t kk = (int64_t)i * 2654435761LL;
            __flux_hashmap_insert(m, &kk, &kk);
        }
        for (int i = 0; i < 600; i += 2) {
            int64_t kk = (int64_t)i * 2654435761LL;
            int64_t out = 0, def = -7;
            __flux_hashmap_remove_or(m, &kk, &def, &out);
            CHECK(out == kk, "collision remove");
        }
        for (int i = 0; i < 600; i++) {
            int64_t kk = (int64_t)i * 2654435761LL;
            CHECK(__flux_hashmap_contains(m, &kk) == (i % 2 == 1 ? 1 : 0), "collision contains");
        }
        /* keys_to_vec / values_to_vec consistency. */
        FluxVec kv = {0}, vv = {0};
        __flux_hashmap_keys_to_vec(m, &kv);
        __flux_hashmap_values_to_vec(m, &vv);
        CHECK(kv.len == vv.len && kv.len == __flux_hashmap_len(m), "map to_vec len");
        __flux_hashmap_clear(m);
        CHECK(__flux_hashmap_len(m) == 0, "map clear");
        __flux_free(kv.ptr);
        __flux_free(vv.ptr);
        __flux_hashmap_clear(m);
        __flux_hashmap_reserve(m, 100);
        for (int i = 0; i < 100; i++) {
            int64_t kk = i;
            __flux_hashmap_insert(m, &kk, &kk);
        }
        CHECK(__flux_hashmap_len(m) == 100, "map reserve refill");
        __flux_hashmap_free(m);
    }
}

static void test_map_string_and_set(void) {
    const char *keys[4] = {"alpha", "beta", "gamma", "delta"};
    void *m = __flux_hashmap_new(FK_STR, FK_I64, 0);
    for (int i = 0; i < 4; i++) {
        struct { const char *p; uint64_t n; } ks = { keys[i], strlen(keys[i]) };
        int64_t v = i * 10;
        __flux_hashmap_insert(m, &ks, &v);
    }
    struct { const char *p; uint64_t n; } q = { "beta", 4 };
    int64_t out = 0, def = -1;
    __flux_hashmap_get_or(m, &q, &def, &out);
    CHECK(out == 10, "string key get");
    struct { const char *p; uint64_t n; } q2 = { "missing", 7 };
    __flux_hashmap_get_or(m, &q2, &def, &out);
    CHECK(out == -1, "string key default");
    int64_t removed = 0;
    __flux_hashmap_remove_or(m, &q, &def, &removed);
    CHECK(removed == 10 && __flux_hashmap_len(m) == 3, "string key remove");
    CHECK(__flux_hashmap_contains(m, &q) == 0, "string key removed contains");
    FluxVec keys_vec = {0};
    __flux_hashmap_keys_to_vec(m, &keys_vec);
    CHECK(keys_vec.len == 3, "string keys vec len");
    __flux_free(keys_vec.ptr);
    __flux_hashmap_free(m);

    void *s = __flux_hashset_new(FK_I64, 2);
    for (int i = 0; i < 2000; i++) {
        int64_t k = (int64_t)(i % 333);
        __flux_hashset_insert(s, &k);
        int64_t existing = (int64_t)(i % 333);
        int32_t was_new = __flux_hashset_insert(s, &existing);
        CHECK(was_new == 0, "set duplicate insert");
    }
    CHECK(__flux_hashset_len(s) == 333, "set len");
    for (int i = 0; i < 333; i += 3) {
        int64_t k = i;
        CHECK(__flux_hashset_remove(s, &k) == 1, "set remove present");
        CHECK(__flux_hashset_remove(s, &k) == 0, "set remove absent");
    }
    for (int i = 0; i < 333; i++) {
        int64_t k = i;
        CHECK(__flux_hashset_contains(s, &k) == (i % 3 == 0 ? 0 : 1), "set contains");
    }
    FluxVec sv = {0};
    __flux_hashset_to_vec(s, &sv);
    CHECK(sv.len == __flux_hashset_len(s), "set to_vec len");
    __flux_free(sv.ptr);
    __flux_hashset_clear(s);
    CHECK(__flux_hashset_len(s) == 0, "set clear");
    __flux_hashset_free(s);
}

static void test_deque_queue(void) {
    int64_t model[4096];
    uint64_t head = 0, len = 0;
    void *dq = __flux_deque_new(8, 8, 4);
    for (int i = 0; i < 20000; i++) {
        int op = (int)(rng_next() % 5);
        if (op == 0 || len == 0) {
            int64_t v = (int64_t)(rng_next() % 100000);
            __flux_deque_push_back(dq, &v);
            model[(head + len) & 4095u] = v;
            len++;
        } else if (op == 1) {
            int64_t v = (int64_t)(rng_next() % 100000);
            __flux_deque_push_front(dq, &v);
            head = (head + 4096 - 1) & 4095u;
            model[head] = v;
            len++;
        } else if (op == 2) {
            int64_t out = 0, def = -1;
            __flux_deque_pop_front_or(dq, &def, &out);
            CHECK(out == model[head], "deque pop_front");
            head = (head + 1) & 4095u;
            len--;
        } else if (op == 3) {
            int64_t out = 0, def = -1;
            __flux_deque_pop_back_or(dq, &def, &out);
            CHECK(out == model[(head + len - 1) & 4095u], "deque pop_back");
            len--;
        } else {
            uint64_t idx = rng_next() % len;
            int64_t out = 0;
            __flux_deque_get(dq, idx, &out);
            CHECK(out == model[(head + idx) & 4095u], "deque get");
            int64_t front = 0, back = 0, def = -2;
            __flux_deque_front_or(dq, &def, &front);
            __flux_deque_back_or(dq, &def, &back);
            CHECK(front == model[head], "deque front");
            CHECK(back == model[(head + len - 1) & 4095u], "deque back");
        }
        CHECK(__flux_deque_len(dq) == len, "deque len");
    }
    FluxVec dv = {0};
    __flux_deque_to_vec(dq, &dv);
    CHECK(dv.len == len, "deque to_vec len");
    int64_t *dp = (int64_t *)dv.ptr;
    for (uint64_t i = 0; i < len; i++) CHECK(dp[i] == model[(head + i) & 4095u], "deque to_vec");
    __flux_free(dv.ptr);
    __flux_deque_clear(dq);
    CHECK(__flux_deque_len(dq) == 0, "deque clear");
    int64_t out = 0, def = 55;
    __flux_deque_pop_front_or(dq, &def, &out);
    CHECK(out == 55, "deque empty pop front default");
    __flux_deque_pop_back_or(dq, &def, &out);
    CHECK(out == 55, "deque empty pop back default");
    __flux_deque_free(dq);

    void *q = __flux_queue_new(4, 4, 2);
    int32_t qmodel[1024];
    uint64_t qh = 0, ql = 0;
    for (int i = 0; i < 10000; i++) {
        if (rng_next() % 2 || ql == 0) {
            int32_t v = (int32_t)i;
            __flux_queue_push(q, &v);
            qmodel[(qh + ql) & 1023u] = v;
            ql++;
        } else {
            int32_t o = 0, d = -1;
            __flux_queue_pop_or(q, &d, &o);
            CHECK(o == qmodel[qh & 1023u], "queue pop");
            qh++;
            ql--;
        }
    }
    FluxVec qv = {0};
    __flux_queue_to_vec(q, &qv);
    CHECK(qv.len == ql, "queue to_vec len");
    int32_t *qp = (int32_t *)qv.ptr;
    for (uint64_t i = 0; i < ql; i++) CHECK(qp[i] == qmodel[(qh + i) & 1023u], "queue to_vec");
    __flux_free(qv.ptr);
    __flux_queue_clear(q);
    __flux_queue_free(q);
}

static void test_priority_queue(void) {
    /* i64 with no capacity hint (grow path). */
    void *pq = __flux_pq_new(FK_I64, 8, 0);
    int64_t vals[2000], expect[2000], out = 0, def = 0, peek = 0;
    for (int i = 0; i < 2000; i++) {
        vals[i] = (int64_t)((rng_next() % 2001) - 1000);
        expect[i] = vals[i];
        __flux_pq_push(pq, &vals[i]);
    }
    qsort(expect, 2000, sizeof(int64_t), cmp_i64_total);
    CHECK(__flux_pq_len(pq) == 2000, "pq len");
    __flux_pq_peek_or(pq, &def, &peek);
    CHECK(peek == expect[0], "pq peek");
    for (int i = 0; i < 2000; i++) {
        __flux_pq_pop_or(pq, &def, &out);
        CHECK(out == expect[i], "pq i64 order");
    }
    __flux_pq_pop_or(pq, &def, &out);
    CHECK(out == def && __flux_pq_len(pq) == 0, "pq empty default");
    __flux_pq_free(pq);

    /* u64 with capacity hint (initial alloc then realloc). */
    void *pu = __flux_pq_new(FK_U64, 8, 2);
    uint64_t uvals[300], uexpect[300], uo = 0, udef = 0;
    for (int i = 0; i < 300; i++) {
        uvals[i] = rng_next();
        if (i % 7 == 0) uvals[i] = UINT64_MAX - (uint64_t)i;
        uexpect[i] = uvals[i];
        __flux_pq_push(pu, &uvals[i]);
    }
    for (int i = 0; i < 300; i++)
        for (int j = i + 1; j < 300; j++)
            if (uexpect[j] < uexpect[i]) { uint64_t t = uexpect[i]; uexpect[i] = uexpect[j]; uexpect[j] = t; }
    for (int i = 0; i < 300; i++) {
        __flux_pq_pop_or(pu, &udef, &uo);
        CHECK(uo == uexpect[i], "pq u64 order");
    }
    __flux_pq_free(pu);

    /* f64 with NaN and signed zero. */
    void *pf = __flux_pq_new(FK_F64, 8, 0);
    double fvals[256], fexpect[256], fo = 0, fdef = 0;
    for (int i = 0; i < 256; i++) {
        double v = (double)((int)(rng_next() % 101) - 50) * 0.5;
        if (i % 17 == 0) v = NAN;
        if (i % 23 == 0) v = -0.0;
        if (i % 29 == 0) v = 0.0;
        fvals[i] = v;
        fexpect[i] = v;
        __flux_pq_push(pf, &fvals[i]);
    }
    qsort(fexpect, 256, sizeof(double), cmp_f64_total);
    for (int i = 0; i < 256; i++) {
        __flux_pq_pop_or(pf, &fdef, &fo);
        CHECK(cmp_f64_total(&fo, &fexpect[i]) == 0, "pq f64 order");
    }
    __flux_pq_free(pf);

    /* f32 and i32. */
    void *p32 = __flux_pq_new(FK_F32, 4, 1);
    float f32v[128], f32o = 0, f32d = 0;
    for (int i = 0; i < 128; i++) {
        f32v[i] = (float)(128 - i);
        __flux_pq_push(p32, &f32v[i]);
    }
    float last = -1e30f;
    for (int i = 0; i < 128; i++) {
        __flux_pq_pop_or(p32, &f32d, &f32o);
        CHECK(f32o >= last, "pq f32 order");
        last = f32o;
    }
    __flux_pq_free(p32);
    void *pi32 = __flux_pq_new(FK_I32, 4, 0);
    int32_t i32v[100], i32o = 0, i32d = 0;
    for (int i = 0; i < 100; i++) { i32v[i] = 1000 - i * 7; __flux_pq_push(pi32, &i32v[i]); }
    int32_t lasti = INT32_MIN;
    for (int i = 0; i < 100; i++) {
        __flux_pq_pop_or(pi32, &i32d, &i32o);
        CHECK(i32o >= lasti, "pq i32 order");
        lasti = i32o;
    }
    __flux_pq_free(pi32);
}

static void test_linked_list(void) {
    const int N = 500;
    int64_t model[2048];
    uint64_t head = 0, len = 0;
    void *ll = __flux_linked_list_new(8, 8);
    for (int i = 0; i < 4000; i++) {
        int op = (int)(rng_next() % 4);
        if (op <= 1 || len == 0) {
            int64_t v = (int64_t)(rng_next() % 10000);
            if (op == 0) {
                __flux_linked_list_push_back(ll, &v);
                model[(head + len) & 2047u] = v;
            } else {
                __flux_linked_list_push_front(ll, &v);
                head = (head + 2047) & 2047u;
                model[head] = v;
            }
            len++;
        } else if (op == 2) {
            int64_t o = 0, d = -1;
            __flux_linked_list_pop_front_or(ll, &d, &o);
            CHECK(o == model[head], "list pop_front");
            head = (head + 1) & 2047u;
            len--;
        } else {
            int64_t o = 0, d = -1;
            __flux_linked_list_pop_back_or(ll, &d, &o);
            CHECK(o == model[(head + len - 1) & 2047u], "list pop_back");
            len--;
        }
        CHECK(__flux_linked_list_len(ll) == len, "list len");
    }
    int64_t front = 0, back = 0, d = -3;
    __flux_linked_list_front_or(ll, &d, &front);
    __flux_linked_list_back_or(ll, &d, &back);
    CHECK(front == model[head], "list front");
    CHECK(back == model[(head + len - 1) & 2047u], "list back");
    FluxVec lv = {0};
    __flux_linked_list_to_vec(ll, &lv);
    CHECK(lv.len == len, "list to_vec len");
    int64_t *lp = (int64_t *)lv.ptr;
    for (uint64_t i = 0; i < len; i++) CHECK(lp[i] == model[(head + i) & 2047u], "list to_vec");
    __flux_free(lv.ptr);
    __flux_linked_list_clear(ll);
    CHECK(__flux_linked_list_len(ll) == 0, "list clear");
    for (int i = 0; i < N; i++) {
        int64_t v = i;
        __flux_linked_list_push_back(ll, &v);
    }
    CHECK(__flux_linked_list_len(ll) == N, "list reuse len");
    __flux_linked_list_clear(ll);
    int64_t empty = 0, def = 77;
    __flux_linked_list_pop_back_or(ll, &def, &empty);
    CHECK(empty == 77, "list empty default");
    __flux_linked_list_free(ll);
}

static void test_bytes_rle_crc(void) {
    FluxBytes b;
    __flux_bytes_from_str(&b, "123456789", 9);
    CHECK(__flux_crc32(&b) == 3421780262LL, "crc32 check vector");
    CHECK(__flux_bytes_get(&b, 0) == '1' && __flux_bytes_get(&b, 8) == '9', "bytes get");
    __flux_bytes_free(&b);
    __flux_bytes_new(&b);
    CHECK(__flux_crc32(&b) == 0, "crc32 empty");
    FluxBytes enc, dec;
    __flux_rle_encode(&b, &enc);
    CHECK(enc.len == 0, "rle empty encode");
    __flux_rle_decode(&enc, &dec);
    CHECK(dec.len == 0, "rle empty decode");
    __flux_bytes_free(&enc);
    __flux_bytes_free(&dec);

    /* Random data with runs up to 1000 and arbitrary bytes. */
    __flux_bytes_with_capacity(&b, 16);
    const uint64_t N = 100000;
    uint64_t seed = 0x9e3779b97f4a7c15ULL;
    uint64_t i = 0;
    while (i < N) {
        uint64_t run = 1 + (seed = seed * 6364136223846793005ULL + 1) % 700;
        unsigned char v = (unsigned char)(seed >> 33);
        for (uint64_t k = 0; k < run && i < N; k++, i++) __flux_bytes_push_byte(&b, v);
    }
    uint64_t original_len = b.len;
    uint32_t original_crc = (uint32_t)__flux_crc32(&b);
    __flux_rle_encode(&b, &enc);
    CHECK(enc.len > 0 && enc.len < b.len, "rle compressed size");
    __flux_rle_decode(&enc, &dec);
    CHECK(dec.len == original_len, "rle roundtrip len");
    CHECK(memcmp(dec.ptr, b.ptr, (size_t)original_len) == 0, "rle roundtrip bytes");
    CHECK((uint32_t)__flux_crc32(&dec) == original_crc, "rle roundtrip crc");
    __flux_bytes_free(&enc);
    __flux_bytes_free(&dec);
    /* Reserve, truncate, shrink, clear. */
    __flux_bytes_reserve(&b, 50);
    __flux_bytes_truncate(&b, 100);
    CHECK(b.len == 100, "bytes truncate");
    __flux_bytes_shrink(&b);
    CHECK(b.cap >= b.len, "bytes shrink cap");
    __flux_bytes_clear(&b);
    CHECK(b.len == 0, "bytes clear");
    __flux_bytes_free(&b);
}

static void test_vec_helpers(void) {
    FluxVec v = {0};
    v.ptr = __flux_vec_alloc(2, 8, 8);
    CHECK(v.ptr != NULL, "vec alloc");
    v.cap = 2;
    v.len = 0;
    for (int64_t i = 0; i < 100; i++) {
        int64_t x = i * 3;
        __flux_vec_insert(&v, v.len, &x, 8);
    }
    CHECK(v.len == 100 && v.cap >= 100, "vec insert growth");
    __flux_vec_reserve_more(&v, 500, 8);
    CHECK(v.cap >= 600, "vec reserve");
    int64_t vals[4] = {10, 11, 12, 13};
    __flux_vec_insert(&v, 5, &vals[0], 8);
    __flux_vec_insert(&v, 5, &vals[1], 8);
    __flux_vec_insert(&v, 5, &vals[2], 8);
    __flux_vec_insert(&v, 5, &vals[3], 8);
    int64_t out = 0, def = -1;
    __flux_vec_remove(&v, 5, &out, 8);
    CHECK(out == 13, "vec remove");
    __flux_vec_swap_remove(&v, 0, &out, 8);
    CHECK(out == 0, "vec swap_remove");
    __flux_vec_truncate(&v, 10);
    CHECK(v.len == 10, "vec truncate");
    __flux_vec_pop_or(&v, &def, &out, 8);
    CHECK(v.len == 9, "vec pop_or");
    __flux_vec_shrink_to_fit(&v, 8);
    CHECK(v.cap >= v.len && v.len == 9, "vec shrink_to_fit");
    __flux_vec_truncate(&v, 0);
    __flux_vec_shrink_to_fit(&v, 8);
    CHECK(v.ptr == NULL && v.cap == 0, "vec shrink empty frees");
    __flux_vec_pop_or(&v, &def, &out, 8);
    CHECK(out == -1, "vec empty pop_or");

    /* Dedup semantics for floats follows IEEE equality (-0 == +0, NaN != NaN). */
    FluxVec fv = {0};
    double fdata[7] = {-0.0, 0.0, NAN, NAN, 1.0, 1.0, -0.0};
    fv.ptr = __flux_vec_alloc(7, 8, 8);
    fv.len = 7; fv.cap = 7;
    memcpy(fv.ptr, fdata, sizeof(fdata));
    uint64_t newlen = __flux_vec_dedup(&fv, FK_F64);
    CHECK(newlen == 5 && fv.len == 5, "vec dedup float len");
    double *fd = (double *)fv.ptr;
    CHECK(fd[0] == 0.0 && isnan(fd[1]) && isnan(fd[2]) && fd[3] == 1.0 && fd[4] == 0.0, "vec dedup float values");
    __flux_free(fv.ptr);
}

static void test_sorts_search(void) {
    const int N = 5000;
    int64_t a[5000], ref[5000];
    for (int i = 0; i < N; i++) { a[i] = (int64_t)(rng_next() % 1000) - 500; ref[i] = a[i]; }
    qsort(ref, N, sizeof(int64_t), cmp_i64_total);
    __flux_sort_data(a, N, FK_I64);
    for (int i = 0; i < N; i++) CHECK(a[i] == ref[i], "stable sort i64");
    int64_t key = 123;
    int found = 0; for (int i = 0; i < N; i++) if (a[i] == key) found = 1;
    int64_t idx = __flux_binary_search(a, N, FK_I64, &key);
    CHECK((idx >= 0) == found, "binary search hit/miss");
    if (idx >= 0) CHECK(a[idx] == key, "binary search value");

    /* Unstable i64 and u64 on random data. */
    for (int i = 0; i < N; i++) { a[i] = (int64_t)(rng_next() % 2001) - 1000; ref[i] = a[i]; }
    qsort(ref, N, sizeof(int64_t), cmp_i64_total);
    __flux_sort_unstable_data(a, N, FK_I64);
    for (int i = 0; i < N; i++) CHECK(a[i] == ref[i], "unstable sort i64");
    uint64_t ua[3000], uref[3000];
    for (int i = 0; i < 3000; i++) { ua[i] = rng_next(); if (i % 5 == 0) ua[i] = UINT64_MAX; uref[i] = ua[i]; }
    for (int i = 0; i < 3000; i++)
        for (int j = i + 1; j < 3000; j++)
            if (uref[j] < uref[i]) { uint64_t t = uref[i]; uref[i] = uref[j]; uref[j] = t; }
    __flux_sort_unstable_data(ua, 3000, FK_U64);
    for (int i = 0; i < 3000; i++) CHECK(ua[i] == uref[i], "unstable sort u64");
    int32_t ia[3000], iref[3000];
    for (int i = 0; i < 3000; i++) { ia[i] = (int32_t)((int)(rng_next() % 2001) - 1000); iref[i] = ia[i]; }
    qsort(iref, 3000, sizeof(int32_t), cmp_i32_total);
    __flux_sort_data(ia, 3000, FK_I32);
    for (int i = 0; i < 3000; i++) CHECK(ia[i] == iref[i], "stable sort i32");
    /* Stable float sort: signed zeros and NaNs must keep their input order
       among values the total order considers equal. */
    uint64_t n1bits = 0x7ff8000000000001ULL, n2bits = 0x7ff8000000001234ULL;
    double n1, n2;
    memcpy(&n1, &n1bits, 8);
    memcpy(&n2, &n2bits, 8);
    double f[8] = {n1, 2.0, 0.0, -0.0, 1.0, n2, 0.0, -0.0};
    __flux_sort_data(f, 8, FK_F64);
    CHECK(f[0] == 0.0 && !signbit(f[0]), "stable float zero1");
    CHECK(f[1] == 0.0 && signbit(f[1]), "stable float zero2");
    CHECK(f[2] == 0.0 && !signbit(f[2]), "stable float zero3");
    CHECK(f[3] == 0.0 && signbit(f[3]), "stable float zero4");
    CHECK(f[4] == 1.0 && f[5] == 2.0, "stable float numbers");
    uint64_t b1, b2;
    CHECK(isnan(f[6]) && isnan(f[7]), "stable float NaNs last");
    memcpy(&b1, &f[6], 8); memcpy(&b2, &f[7], 8);
    CHECK(b1 == n1bits && b2 == n2bits, "stable float NaN order");
    /* Unstable float total order and multiset preservation. */
    double uf[6000], ufref[6000];
    for (int i = 0; i < 6000; i++) {
        double v = (double)((int)(rng_next() % 201) - 100) * 0.25;
        if (i % 97 == 0) v = NAN;
        if (i % 53 == 0) v = -0.0;
        uf[i] = v; ufref[i] = v;
    }
    qsort(ufref, 6000, sizeof(double), cmp_f64_total);
    __flux_sort_unstable_data(uf, 6000, FK_F64);
    for (int i = 0; i < 6000; i++) CHECK(cmp_f64_total(&uf[i], &ufref[i]) == 0, "unstable sort f64");
    double keyd = 1.25;
    int present125 = 0;
    for (int i = 0; i < 6000; i++) if (uf[i] == 1.25) present125 = 1;
    int64_t fi = __flux_binary_search(uf, 6000, FK_F64, &keyd);
    CHECK((fi >= 0) == present125, "binary search f64");
    if (fi >= 0) CHECK(uf[fi] == 1.25, "binary search f64 value");
    double nanv = NAN;
    int64_t ni = __flux_binary_search(uf, 6000, FK_F64, &nanv);
    CHECK(ni >= 0 && isnan(uf[ni]), "binary search NaN");
    /* Large stable integer sort exercises the radix path. */
    int64_t big[40000];
    for (int i = 0; i < 40000; i++) big[i] = (int64_t)(rng_next() % 100000);
    __flux_sort_data(big, 40000, FK_I64);
    for (int i = 1; i < 40000; i++) CHECK(big[i - 1] <= big[i], "large stable sort");
    int64_t empty_key = 1;
    CHECK(__flux_binary_search(big, 0, FK_I64, &empty_key) == -1, "binary search empty");
}

static void test_numeric(void) {
    double a[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    double b[8] = {8, 7, 6, 5, 4, 3, 2, 1};
    CHECK(__flux_sum_f64(a, 8) == 36.0, "sum f64");
    CHECK(__flux_mean_f64(a, 8) == 4.5, "mean f64");
    CHECK(__flux_variance_f64(a, 8) == 5.25, "variance f64");
    CHECK(fabs(__flux_stddev_f64(a, 8) - sqrt(5.25)) < 1e-15, "stddev f64");
    CHECK(__flux_min_f64(a, 8) == 1.0 && __flux_max_f64(a, 8) == 8.0, "min max f64");
    CHECK(__flux_dot_f64(a, 8, b, 8) == 120.0, "dot f64");
    float fa[4] = {0.5f, 1.5f, -2.0f, 4.0f};
    float fb[4] = {2.0f, 4.0f, 1.0f, 0.25f};
    CHECK(__flux_sum_f32(fa, 4) == 4.0f, "sum f32");
    CHECK(__flux_dot_f32(fa, 4, fb, 4) == 1.0f + 6.0f - 2.0f + 1.0f, "dot f32");
    double na[3] = {1.0, NAN, 3.0};
    CHECK(isnan(__flux_sum_f64(na, 3)), "sum NaN");
    CHECK(isnan(__flux_mean_f64(na, 3)), "mean NaN");
    CHECK(isnan(__flux_min_f64(na, 3)) && isnan(__flux_max_f64(na, 3)), "minmax NaN");
    CHECK(isnan(__flux_par_sum_f64(na, 3)), "par sum NaN");

    /* Parallel reductions over multiple 16384-element chunks with exact sums. */
    const uint64_t N = 100000;
    double *x = (double *)malloc(N * sizeof(double));
    double *y = (double *)malloc(N * sizeof(double));
    float *f = (float *)malloc(N * sizeof(float));
    CHECK(x && y && f, "numeric alloc");
    double expect_sum = 0.0, expect_dot = 0.0;
    double fsum = 0.0;
    for (uint64_t i = 0; i < N; i++) {
        double v = (double)(i % 8) * 0.25; /* values 0, .25, ..., 1.75, sums exact binary */
        double w = (double)((i * 3) % 5) * 0.5;
        x[i] = v; y[i] = w;
        f[i] = (float)(i % 8);
        expect_sum += v; expect_dot += v * w; fsum += (double)(i % 8);
    }
    double ps = __flux_par_sum_f64(x, N);
    CHECK(ps == expect_sum, "par_sum f64 exact");
    CHECK(__flux_par_sum_f64(x, N) == ps, "par_sum f64 deterministic");
    double pd = __flux_par_dot_f64(x, N, y, N);
    CHECK(pd == expect_dot, "par_dot f64 exact");
    CHECK(__flux_par_dot_f64(x, N, y, N) == pd, "par_dot f64 deterministic");
    CHECK(__flux_par_min_f64(x, N) == 0.0 && __flux_par_max_f64(x, N) == 1.75, "par min max f64");
    float pfs = __flux_par_sum_f32(f, N);
    CHECK((double)pfs == fsum, "par_sum f32 exact");
    CHECK(__flux_par_sum_f32(f, N) == pfs, "par_sum f32 deterministic");
    float *f2 = (float *)malloc(N * sizeof(float));
    CHECK(f2 != NULL, "f32 alloc");
    float expect_dotf = 0.0f;
    for (uint64_t i = 0; i < N; i++) { f2[i] = (float)((i % 5)); expect_dotf += (float)(i % 8) * (float)(i % 5); }
    float pdf = __flux_par_dot_f32(f, N, f2, N);
    CHECK(pdf == expect_dotf, "par_dot f32 exact");
    CHECK(__flux_par_dot_f32(f, N, f2, N) == pdf, "par_dot f32 deterministic");
    free(f2);
    free(x); free(y); free(f);

    /* Matrix multiplication vs naive reference, including parallel sizes. */
    const uint64_t M = 40; /* > 4 rows triggers parallel path in runtime */
    double *ma = (double *)malloc(M * M * sizeof(double));
    double *mb = (double *)malloc(M * M * sizeof(double));
    double *mc = (double *)calloc(M * M, sizeof(double));
    double *mr = (double *)calloc(M * M, sizeof(double));
    CHECK(ma && mb && mc && mr, "matmul alloc");
    for (uint64_t i = 0; i < M * M; i++) {
        ma[i] = (double)((int)(i % 13) - 6) * 0.5;
        mb[i] = (double)((int)(i % 11) - 5) * 0.25;
    }
    for (uint64_t i = 0; i < M; i++) {
        for (uint64_t k = 0; k < M; k++) {
            double aik = ma[i * M + k];
            for (uint64_t j = 0; j < M; j++) mr[i * M + j] += aik * mb[k * M + j];
        }
    }
    __flux_matmul_f64(mc, M * M, ma, M * M, mb, M * M, M);
    for (uint64_t i = 0; i < M * M; i++) CHECK(mc[i] == mr[i], "matmul f64 exact");
    float *fa2 = (float *)malloc(M * M * sizeof(float));
    float *fb2 = (float *)malloc(M * M * sizeof(float));
    float *fc2 = (float *)malloc(M * M * sizeof(float));
    float *fr2 = (float *)calloc(M * M, sizeof(float));
    CHECK(fa2 && fb2 && fc2 && fr2, "matmul f32 alloc");
    for (uint64_t i = 0; i < M * M; i++) {
        fa2[i] = (float)((int)(i % 7) - 3) * 0.25f;
        fb2[i] = (float)((int)(i % 5) - 2) * 0.5f;
    }
    for (uint64_t i = 0; i < M; i++) {
        for (uint64_t k = 0; k < M; k++) {
            float aik = fa2[i * M + k];
            for (uint64_t j = 0; j < M; j++) fr2[i * M + j] += aik * fb2[k * M + j];
        }
    }
    __flux_matmul_f32(fc2, M * M, fa2, M * M, fb2, M * M, M);
    for (uint64_t i = 0; i < M * M; i++) {
        double diff = (double)fc2[i] - (double)fr2[i];
        if (diff < 0) diff = -diff;
        CHECK(diff < 1e-5, "matmul f32 approximate");
    }
    free(ma); free(mb); free(mc); free(mr);
    free(fa2); free(fb2); free(fc2); free(fr2);
}

static void test_hashing(void) {
    CHECK(__flux_hash_i64(0) != 0, "hash i64 nonzero");
    CHECK(__flux_hash_i64(12345) == 17540659726606785873ULL, "hash i64 known");
    CHECK(__flux_hash_i64(12345) == __flux_hash_i64(12345), "hash i64 deterministic");
    CHECK(__flux_hash_i64(12345) != __flux_hash_i64(12346), "hash i64 distinct");
    CHECK(__flux_hash_str("hello", 5) != 0, "hash str nonzero");
    CHECK(__flux_hash_str("hello", 5) == __flux_hash_str("hello", 5), "hash str deterministic");
    CHECK(__flux_hash_str("", 0) != 0, "hash str empty");
    CHECK(__flux_hash_str("hello", 5) != __flux_hash_str("hellp", 5), "hash str distinct");
}

static void test_string_reserve(void) {
    FluxString s = {0};
    __flux_string_reserve_more(&s, 100);
    CHECK(s.cap >= 101 && s.ptr != NULL, "string reserve");
    memcpy(s.ptr, "abc", 4);
    s.len = 3;
    __flux_string_clear(&s);
    CHECK(s.len == 0 && s.ptr[0] == '\0', "string clear");
    __flux_string_shrink(&s);
    CHECK(s.ptr == NULL && s.cap == 0, "string shrink empty frees");
    __flux_free(s.ptr);
}

#ifdef FLUX_RUNTIME_TEST
static void scenario_map(void) {
    void *m = __flux_hashmap_new(FK_I64, FK_I64, 4);
    for (int64_t i = 0; i < 100; i++) __flux_hashmap_insert(m, &i, &i);
    __flux_hashmap_free(m);
}
static void scenario_set(void) {
    void *s = __flux_hashset_new(FK_I64, 0);
    for (int64_t i = 0; i < 100; i++) __flux_hashset_insert(s, &i);
    __flux_hashset_free(s);
}
static void scenario_deque(void) {
    void *dq = __flux_deque_new(8, 8, 4);
    for (int64_t i = 0; i < 100; i++) __flux_deque_push_back(dq, &i);
    __flux_deque_free(dq);
}
static void scenario_pq(void) {
    void *pq = __flux_pq_new(FK_I64, 8, 0);
    for (int64_t i = 0; i < 100; i++) __flux_pq_push(pq, &i);
    __flux_pq_free(pq);
}
static void scenario_list(void) {
    void *ll = __flux_linked_list_new(8, 8);
    for (int64_t i = 0; i < 100; i++) __flux_linked_list_push_back(ll, &i);
    __flux_linked_list_free(ll);
}
static void scenario_bytes(void) {
    FluxBytes b, e, d;
    __flux_bytes_with_capacity(&b, 4);
    for (int i = 0; i < 300; i++) __flux_bytes_push_byte(&b, i % 7);
    __flux_rle_encode(&b, &e);
    __flux_rle_decode(&e, &d);
    __flux_bytes_free(&d); __flux_bytes_free(&e); __flux_bytes_free(&b);
}
static void scenario_sort(void) {
    double *a = (double *)malloc(5000 * sizeof(double));
    if (!a) __flux_panic("out of memory");
    for (int i = 0; i < 5000; i++) a[i] = (double)((i * 37) % 101);
    __flux_sort_data(a, 5000, FK_F64);
    __flux_sort_unstable_data(a, 5000, FK_F64);
    free(a);
}
static void scenario_par(void) {
    double *a = (double *)malloc(100000 * sizeof(double));
    if (!a) __flux_panic("out of memory");
    for (int i = 0; i < 100000; i++) a[i] = (double)(i % 7);
    volatile double s = __flux_par_sum_f64(a, 100000);
    (void)s;
    free(a);
}
static int expect_alloc_abort(void (*fn)(void), long allowed) {
    pid_t pid = fork();
    if (pid < 0) return 0;
    if (pid == 0) {
        int devnull = open("/dev/null", O_WRONLY);
        if (devnull >= 0) { dup2(devnull, STDERR_FILENO); close(devnull); }
        __flux_test_std_fail_alloc_after(allowed);
        fn();
        _exit(0);
    }
    int status = 0;
    if (waitpid(pid, &status, 0) < 0) return 0;
    if (WIFSIGNALED(status)) return WTERMSIG(status) == SIGABRT ? 1 : 0;
    return 0;
}
static int expect_alloc_success(void (*fn)(void), long allowed) {
    pid_t pid = fork();
    if (pid < 0) return 0;
    if (pid == 0) {
        int devnull = open("/dev/null", O_WRONLY);
        if (devnull >= 0) { dup2(devnull, STDERR_FILENO); close(devnull); }
        __flux_test_std_fail_alloc_after(allowed);
        fn();
        _exit(0);
    }
    int status = 0;
    if (waitpid(pid, &status, 0) < 0) return 0;
    return WIFEXITED(status) && WEXITSTATUS(status) == 0;
}
static void test_allocation_failure(void) {
    struct { const char *name; void (*fn)(void); } cases[] = {
        {"map", scenario_map}, {"set", scenario_set}, {"deque", scenario_deque},
        {"pq", scenario_pq}, {"list", scenario_list}, {"bytes", scenario_bytes},
        {"sort", scenario_sort}, {"par", scenario_par},
    };
    for (size_t i = 0; i < sizeof(cases) / sizeof(cases[0]); i++) {
        int aborts = 0;
        for (long allowed = 0; allowed < 6; allowed++) {
            aborts += expect_alloc_abort(cases[i].fn, allowed);
        }
        CHECK(aborts >= 1, cases[i].name);
        CHECK(expect_alloc_success(cases[i].fn, 100000), cases[i].name);
    }
}
#endif

typedef struct {
    int id;
    int iterations;
    atomic_int *failures;
} ThreadArgs;

static void *worker_thread(void *vp) {
    ThreadArgs *ta = (ThreadArgs *)vp;
    uint64_t seed = (uint64_t)(ta->id + 1) * 0x9e3779b97f4a7c15ULL;
    for (int it = 0; it < ta->iterations; it++) {
        /* Independent collections per thread, local random operations. */
        const int K = 128;
        int64_t vals[128];
        unsigned char present[128];
        memset(present, 0, sizeof(present));
        uint64_t model_len = 0;
        void *m = __flux_hashmap_new(FK_I64, FK_I64, 0);
        for (int step = 0; step < 3000; step++) {
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            int64_t k = (int64_t)(seed % K);
            if ((seed >> 40) % 3 == 0) {
                int64_t def = -1, out = 0;
                __flux_hashmap_remove_or(m, &k, &def, &out);
                if (present[k]) {
                    if (out != vals[k]) atomic_fetch_add(ta->failures, 1);
                    present[k] = 0; model_len--;
                } else if (out != def) atomic_fetch_add(ta->failures, 1);
            } else {
                int64_t v = (int64_t)(seed & 0xffff);
                int32_t was_new = __flux_hashmap_insert(m, &k, &v);
                if (was_new != (present[k] ? 0 : 1)) atomic_fetch_add(ta->failures, 1);
                if (!present[k]) { present[k] = 1; model_len++; }
                vals[k] = v;
            }
        }
        if (__flux_hashmap_len(m) != model_len) atomic_fetch_add(ta->failures, 1);
        for (int k = 0; k < K; k++) {
            int64_t kk = k, def = -7, out = 0;
            __flux_hashmap_get_or(m, &kk, &def, &out);
            if (out != (present[k] ? vals[k] : def)) atomic_fetch_add(ta->failures, 1);
        }
        __flux_hashmap_free(m);

        void *dq = __flux_deque_new(8, 8, 2);
        int64_t ring[512];
        uint64_t head = 0, len = 0;
        for (int step = 0; step < 2000; step++) {
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            if (len == 0 || ((seed >> 20) & 1)) {
                int64_t v = (int64_t)(seed & 0xffff);
                if (((seed >> 21) & 1)) {
                    __flux_deque_push_front(dq, &v);
                    head = (head + 511) & 511u; ring[head] = v;
                } else {
                    __flux_deque_push_back(dq, &v);
                    ring[(head + len) & 511u] = v;
                }
                len++;
            } else {
                int64_t o = 0, d = -1;
                if (((seed >> 22) & 1)) {
                    __flux_deque_pop_front_or(dq, &d, &o);
                    if (o != ring[head]) atomic_fetch_add(ta->failures, 1);
                    head = (head + 1) & 511u;
                } else {
                    __flux_deque_pop_back_or(dq, &d, &o);
                    if (o != ring[(head + len - 1) & 511u]) atomic_fetch_add(ta->failures, 1);
                }
                len--;
            }
        }
        if (__flux_deque_len(dq) != len) atomic_fetch_add(ta->failures, 1);
        __flux_deque_free(dq);

        void *ll = __flux_linked_list_new(8, 8);
        for (int i = 0; i < 200; i++) {
            int64_t v = i + ta->id * 1000;
            if (i & 1) __flux_linked_list_push_front(ll, &v);
            else __flux_linked_list_push_back(ll, &v);
        }
        if (__flux_linked_list_len(ll) != 200) atomic_fetch_add(ta->failures, 1);
        __flux_linked_list_clear(ll);
        __flux_linked_list_free(ll);

        FluxBytes b, e, d2;
        __flux_bytes_new(&b);
        for (int i = 0; i < 500; i++) __flux_bytes_push_byte(&b, (int64_t)((i + ta->id) % 23));
        uint32_t crc = (uint32_t)__flux_crc32(&b);
        __flux_rle_encode(&b, &e);
        __flux_rle_decode(&e, &d2);
        if (d2.len != b.len || memcmp(d2.ptr, b.ptr, (size_t)b.len) != 0 || (uint32_t)__flux_crc32(&d2) != crc)
            atomic_fetch_add(ta->failures, 1);
        __flux_bytes_free(&d2); __flux_bytes_free(&e); __flux_bytes_free(&b);

        int64_t arr[2000];
        for (int i = 0; i < 2000; i++) arr[i] = (int64_t)((seed = seed * 6364136223846793005ULL + 1) >> 33) - 1000;
        __flux_sort_data(arr, 2000, FK_I64);
        for (int i = 1; i < 2000; i++) if (arr[i - 1] > arr[i]) { atomic_fetch_add(ta->failures, 1); break; }

        /* Concurrent calls into the parallel-reduction runtime. */
        const uint64_t N = 50000;
        double *x = (double *)malloc(N * sizeof(double));
        if (!x) { atomic_fetch_add(ta->failures, 1); continue; }
        double expect = 0.0;
        for (uint64_t i = 0; i < N; i++) { x[i] = (double)(i % 8); expect += x[i]; }
        double got = __flux_par_sum_f64(x, N);
        if (got != expect) atomic_fetch_add(ta->failures, 1);
        free(x);
    }
    return NULL;
}

static void test_threads(void) {
    enum { NT = 8, ITERS = 4 };
    pthread_t th[NT];
    ThreadArgs args[NT];
    atomic_int failures = 0;
    for (int i = 0; i < NT; i++) {
        args[i].id = i;
        args[i].iterations = ITERS;
        args[i].failures = &failures;
        if (pthread_create(&th[i], NULL, worker_thread, &args[i]) != 0) {
            fprintf(stderr, "pthread_create failed\n");
            g_failures++;
            return;
        }
    }
    for (int i = 0; i < NT; i++) pthread_join(th[i], NULL);
    CHECK(atomic_load(&failures) == 0, "threaded collections/reductions");
}

int main(int argc, char **argv) {
    const char *mode = argc > 1 ? argv[1] : "basic";
    if (strcmp(mode, "basic") == 0) {
        test_hashing();
        test_string_reserve();
        test_vec_helpers();
        test_map_random();
        test_map_string_and_set();
        test_deque_queue();
        test_priority_queue();
        test_linked_list();
        test_bytes_rle_crc();
        test_sorts_search();
        test_numeric();
    } else if (strcmp(mode, "alloc") == 0) {
#ifdef FLUX_RUNTIME_TEST
        test_allocation_failure();
#else
        fprintf(stderr, "alloc mode requires FLUX_RUNTIME_TEST\n");
        return 1;
#endif
    } else if (strcmp(mode, "threads") == 0) {
        test_threads();
    } else {
        fprintf(stderr, "unknown mode %s\n", mode);
        return 1;
    }
    if (g_failures) {
        fprintf(stderr, "stdlib-runtime-%s-failed (%d)\n", mode, g_failures);
        return 1;
    }
    printf("stdlib-runtime-%s-ok\n", mode);
    return 0;
}
