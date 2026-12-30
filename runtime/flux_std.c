// FLUX standard library runtime: collections, algorithms, numeric kernels,
// byte buffers and compression primitives.
//
// Collections store arbitrary FLUX values inline. Copy scalar/str values use
// the shared kind codes below; owned values carry compiler-generated drop and
// clone callbacks so collection runtime code never needs their field layout.
// Unsigned/signed ordering and floating-point behaviour are shared with the
// compiler's type checks; see docs/LANGUAGE.md for the public contracts.
#define _GNU_SOURCE
#include "flux_prof.h"
#include <inttypes.h>
#include <math.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

_Noreturn void __flux_panic(const char *msg);
_Noreturn void __flux_bounds_fail(uint64_t index, uint64_t len);
extern void __flux_rt_parallel_for(uint64_t count, uint64_t min_chunk,
                                   void (*fn)(void *ctx, uint64_t lo, uint64_t hi), void *ctx);
extern void __flux_par_matmul(void *c, uint64_t c_len, const void *a, uint64_t a_len,
                              const void *b, uint64_t b_len, uint64_t n);

// ---------------------------------------------------------------------------
// Allocation with optional test-only failure injection
// ---------------------------------------------------------------------------

#ifdef FLUX_RUNTIME_TEST
static _Atomic long g_std_alloc_countdown = -1;
void __flux_test_std_fail_alloc_after(long allowed) {
    atomic_store_explicit(&g_std_alloc_countdown, allowed, memory_order_relaxed);
}
static int std_should_fail(void) {
    long v = atomic_load_explicit(&g_std_alloc_countdown, memory_order_relaxed);
    if (v < 0) return 0;
    if (v == 0) return 1;
    atomic_store_explicit(&g_std_alloc_countdown, v - 1, memory_order_relaxed);
    return 0;
}
#else
static int std_should_fail(void) { return 0; }
#endif

static void *std_alloc_raw(size_t n) {
    if (std_should_fail()) __flux_panic("out of memory");
    size_t req = n ? n : 1;
    void *p = malloc(req);
    if (p && __flux_prof_alloc_hook) __flux_prof_alloc_hook(p, req, 0);
    return p;
}

static void *std_alloc(size_t n) {
    void *p = std_alloc_raw(n);
    if (!p) __flux_panic("out of memory");
    return p;
}

static void *std_realloc(void *old, size_t n) {
    if (std_should_fail()) __flux_panic("out of memory");
    size_t req = n ? n : 1;
    void *p = realloc(old, req);
    if (!p) __flux_panic("out of memory");
    if (__flux_prof_realloc_hook) __flux_prof_realloc_hook(old, p, 0, req, 0);
    return p;
}

static void std_free(void *p) {
    if (p && __flux_prof_free_hook) __flux_prof_free_hook(p);
    free(p);
}

// ---------------------------------------------------------------------------
// Shared value kinds and comparators
// ---------------------------------------------------------------------------

enum {
    FK_I32 = 0,
    FK_I64 = 1,
    FK_U64 = 2,
    FK_USIZE = 3,
    FK_F32 = 4,
    FK_F64 = 5,
    FK_BOOL = 6,
    FK_STR = 7,
    FK_STRING = 8,
    FK_OWNED = 9
};

typedef void (*FluxDropFn)(void *);
typedef void (*FluxCloneFn)(void *, const void *);

static uint64_t kind_size(int kind) {
    switch (kind) {
        case FK_I32: return 4;
        case FK_I64: case FK_U64: case FK_USIZE: case FK_F64: return 8;
        case FK_F32: return 4;
        case FK_BOOL: return 1;
        case FK_STR: return 16;
        case FK_STRING: return 24;
        default: __flux_panic("invalid standard library value kind");
    }
}

static int kind_is_orderable(int kind) {
    return kind >= FK_I32 && kind <= FK_F64;
}

static inline int flux_cmp_i32(int32_t a, int32_t b) { return (a > b) - (a < b); }
static inline int flux_cmp_i64(int64_t a, int64_t b) { return (a > b) - (a < b); }
static inline int flux_cmp_u64(uint64_t a, uint64_t b) { return (a > b) - (a < b); }

// Total order used by sort/binary search/min-heap: -0.0 equals +0.0, every
// non-NaN value is less than NaN, and all NaNs compare equal.
static inline int flux_cmp_f64(double a, double b) {
    if (isnan(a)) return isnan(b) ? 0 : 1;
    if (isnan(b)) return -1;
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
}

static inline int flux_cmp_f32(float a, float b) {
    if (isnan(a)) return isnan(b) ? 0 : 1;
    if (isnan(b)) return -1;
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
}

static int elem_cmp(int kind, const void *a, const void *b) {
    switch (kind) {
        case FK_I32: { int32_t x, y; memcpy(&x, a, 4); memcpy(&y, b, 4); return flux_cmp_i32(x, y); }
        case FK_I64: { int64_t x, y; memcpy(&x, a, 8); memcpy(&y, b, 8); return flux_cmp_i64(x, y); }
        case FK_U64: case FK_USIZE: { uint64_t x, y; memcpy(&x, a, 8); memcpy(&y, b, 8); return flux_cmp_u64(x, y); }
        case FK_F32: { float x, y; memcpy(&x, a, 4); memcpy(&y, b, 4); return flux_cmp_f32(x, y); }
        case FK_F64: { double x, y; memcpy(&x, a, 8); memcpy(&y, b, 8); return flux_cmp_f64(x, y); }
        default: __flux_panic("invalid ordered value kind");
    }
}

static int elem_eq(int kind, const void *a, const void *b) {
    switch (kind) {
        case FK_I32: return memcmp(a, b, 4) == 0;
        case FK_F32: { float x, y; memcpy(&x, a, 4); memcpy(&y, b, 4); return x == y; }
        case FK_I64: case FK_U64: case FK_USIZE: return memcmp(a, b, 8) == 0;
        case FK_F64: { double x, y; memcpy(&x, a, 8); memcpy(&y, b, 8); return x == y; }
        case FK_BOOL: return memcmp(a, b, 1) == 0;
        case FK_STR:
        case FK_STRING: {
            const char *pa, *pb;
            uint64_t la, lb;
            memcpy(&pa, a, 8); memcpy(&la, a + 8, 8);
            memcpy(&pb, b, 8); memcpy(&lb, b + 8, 8);
            if (la != lb) return 0;
            return la == 0 || memcmp(pa, pb, (size_t)la) == 0;
        }
        default: __flux_panic("invalid equality value kind");
    }
}

// Small value copies are common in collection hot paths. Dispatching on the
// small set of supported value sizes lets the compiler emit direct loads and
// stores instead of calling libc memcpy for every key/value/element move.
static inline void copy_val(void *dst, const void *src, uint64_t n) {
    unsigned char *d = (unsigned char *)dst;
    const unsigned char *s = (const unsigned char *)src;
    switch (n) {
        case 0: return;
        case 1: d[0] = s[0]; return;
        case 4: { uint32_t v; memcpy(&v, s, 4); memcpy(d, &v, 4); return; }
        case 8: { uint64_t v; memcpy(&v, s, 8); memcpy(d, &v, 8); return; }
        case 16: {
            uint64_t v0, v1;
            memcpy(&v0, s, 8); memcpy(&v1, s + 8, 8);
            memcpy(d, &v0, 8); memcpy(d + 8, &v1, 8);
            return;
        }
        default: memcpy(d, s, (size_t)n); return;
    }
}

static inline void swap_bytes(unsigned char *a, unsigned char *b, uint64_t n) {
    unsigned char tmp[16];
    while (n > 16) {
        unsigned char c = *a; *a = *b; *b = c;
        a++; b++; n--;
    }
    copy_val(tmp, a, n);
    copy_val(a, b, n);
    copy_val(b, tmp, n);
}

// ---------------------------------------------------------------------------
// Hashing
// ---------------------------------------------------------------------------

static inline uint64_t flux_mix(uint64_t x) {
    x ^= x >> 30;
    x *= UINT64_C(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x *= UINT64_C(0x94d049bb133111eb);
    x ^= x >> 31;
    return x;
}

static uint64_t flux_hash_bytes(const unsigned char *p, uint64_t len) {
    uint64_t h = UINT64_C(0x9e3779b97f4a7c15) ^ flux_mix(len);
    uint64_t i = 0;
    while (i + 8 <= len) {
        uint64_t w = 0;
        for (int k = 0; k < 8; k++) w |= (uint64_t)p[i + (uint64_t)k] << (8 * k);
        h = flux_mix(h ^ flux_mix(w + UINT64_C(0x9e3779b97f4a7c15)));
        i += 8;
    }
    if (i < len) {
        uint64_t w = 0;
        uint64_t shift = 0;
        while (i < len) { w |= (uint64_t)p[i] << shift; shift += 8; i++; }
        h = flux_mix(h ^ w);
    }
    return h;
}

uint64_t __flux_hash_i64(int64_t v) {
    uint64_t h = flux_mix((uint64_t)v);
    return h ? h : 1;
}

uint64_t __flux_hash_str(const char *ptr, uint64_t len) {
    uint64_t h = flux_hash_bytes((const unsigned char *)ptr, len);
    return h ? h : 1;
}

static uint64_t key_hash(int kind, const void *k) {
    uint64_t h;
    switch (kind) {
        case FK_I32: { int32_t v; memcpy(&v, k, 4); h = flux_mix((uint64_t)(int64_t)v); break; }
        case FK_I64: { int64_t v; memcpy(&v, k, 8); h = flux_mix((uint64_t)v); break; }
        case FK_U64: case FK_USIZE: { uint64_t v; memcpy(&v, k, 8); h = flux_mix(v); break; }
        case FK_BOOL: { unsigned char v; memcpy(&v, k, 1); h = flux_mix(v ? 1u : 0u); break; }
        case FK_STR:
        case FK_STRING: {
            const char *p; uint64_t len;
            memcpy(&p, k, 8); memcpy(&len, k + 8, 8);
            h = flux_hash_bytes((const unsigned char *)p, len);
            break;
        }
        default: __flux_panic("unsupported hash map key type");
    }
    return h ? h : 1;
}

static int key_kind_valid(int kind) {
    return kind == FK_I32 || kind == FK_I64 || kind == FK_U64 || kind == FK_USIZE ||
           kind == FK_BOOL || kind == FK_STR || kind == FK_STRING;
}

static int value_kind_valid(int kind) {
    return kind >= FK_I32 && kind <= FK_STRING;
}

// ---------------------------------------------------------------------------
// Sorting (stable merge sort and unstable introsort with heapsort fallback)
// ---------------------------------------------------------------------------

#define STABLE_SORT_BLOCK 16u
#define DEFINE_SORTS(SUFFIX, TYPE, CMP)                                                        \
static void flux_stable_##SUFFIX(TYPE *a, uint64_t n) {                                        \
    if (n < 2) return;                                                                         \
    if (n > UINT64_MAX / sizeof(TYPE)) __flux_panic("sort capacity overflow");                 \
    for (uint64_t lo = 0; lo < n; lo += STABLE_SORT_BLOCK) {                                   \
        uint64_t hi = lo + STABLE_SORT_BLOCK < n ? lo + STABLE_SORT_BLOCK : n;                 \
        for (uint64_t i = lo + 1; i < hi; i++) {                                               \
            TYPE v = a[i];                                                                     \
            uint64_t j = i;                                                                    \
            while (j > lo && CMP(v, a[j - 1]) < 0) { a[j] = a[j - 1]; j--; }                  \
            a[j] = v;                                                                          \
        }                                                                                      \
    }                                                                                          \
    if (n <= STABLE_SORT_BLOCK) return;                                                        \
    TYPE *tmp = (TYPE *)std_alloc((size_t)(n * sizeof(TYPE)));                                 \
    TYPE *src = a, *dst = tmp;                                                                 \
    uint64_t width = STABLE_SORT_BLOCK;                                                        \
    while (width < n) {                                                                        \
        for (uint64_t left = 0; left < n; left += width * 2) {                                 \
            uint64_t mid = left + width < n ? left + width : n;                                \
            uint64_t right = left + width * 2 < n ? left + width * 2 : n;                      \
            uint64_t i = left, j = mid, k = left;                                              \
            while (i < mid && j < right) {                                                     \
                if (CMP(src[j], src[i]) < 0) dst[k++] = src[j++];                              \
                else dst[k++] = src[i++];                                                      \
            }                                                                                  \
            if (i < mid) memcpy(dst + k, src + i, (size_t)(mid - i) * sizeof(TYPE));           \
            else if (j < right) memcpy(dst + k, src + j, (size_t)(right - j) * sizeof(TYPE));  \
        }                                                                                      \
        TYPE *t = src; src = dst; dst = t;                                                     \
        if (width > UINT64_MAX / 2) __flux_panic("sort capacity overflow");                    \
        width *= 2;                                                                            \
    }                                                                                          \
    if (src != a) memcpy(a, src, (size_t)(n * sizeof(TYPE)));                                  \
    std_free(tmp);                                                                             \
}                                                                                              \
static void flux_unstable_##SUFFIX##_insertion(TYPE *a, int64_t lo, int64_t hi) {              \
    for (int64_t i = lo + 1; i < hi; i++) {                                                    \
        TYPE v = a[i];                                                                         \
        int64_t j = i;                                                                         \
        while (j > lo && CMP(v, a[j - 1]) < 0) { a[j] = a[j - 1]; j--; }                      \
        a[j] = v;                                                                              \
    }                                                                                          \
}                                                                                              \
static void flux_unstable_##SUFFIX##_sift(TYPE *a, int64_t lo, int64_t n, int64_t root) {      \
    for (;;) {                                                                                 \
        int64_t child = root * 2 + 1;                                                          \
        if (child >= n) return;                                                                \
        if (child + 1 < n && CMP(a[lo + child], a[lo + child + 1]) < 0) child++;               \
        if (CMP(a[lo + root], a[lo + child]) < 0) {                                            \
            TYPE t = a[lo + root]; a[lo + root] = a[lo + child]; a[lo + child] = t;            \
            root = child;                                                                      \
        } else return;                                                                         \
    }                                                                                          \
}                                                                                              \
static void flux_unstable_##SUFFIX##_heapsort(TYPE *a, int64_t lo, int64_t n) {                \
    for (int64_t start = n / 2 - 1; start >= 0; start--)                                       \
        flux_unstable_##SUFFIX##_sift(a, lo, n, start);                                        \
    for (int64_t end = n - 1; end > 0; end--) {                                                \
        TYPE t = a[lo]; a[lo] = a[lo + end]; a[lo + end] = t;                                  \
        flux_unstable_##SUFFIX##_sift(a, lo, end, 0);                                          \
    }                                                                                          \
}                                                                                              \
static int64_t flux_unstable_##SUFFIX##_partition(TYPE *a, int64_t lo, int64_t hi) {           \
    int64_t mid = lo + (hi - lo) / 2;                                                          \
    if (CMP(a[mid], a[lo]) < 0) { TYPE t = a[mid]; a[mid] = a[lo]; a[lo] = t; }                \
    if (CMP(a[hi - 1], a[mid]) < 0) {                                                          \
        TYPE t = a[mid]; a[mid] = a[hi - 1]; a[hi - 1] = t;                                    \
        if (CMP(a[mid], a[lo]) < 0) { TYPE u = a[mid]; a[mid] = a[lo]; a[lo] = u; }            \
    }                                                                                          \
    TYPE pivot = a[mid];                                                                       \
    int64_t i = lo, j = hi - 1;                                                                \
    for (;;) {                                                                                 \
        while (CMP(a[i], pivot) < 0) i++;                                                      \
        while (CMP(pivot, a[j]) < 0) j--;                                                      \
        if (i >= j) return j + 1;                                                              \
        TYPE t = a[i]; a[i] = a[j]; a[j] = t;                                                  \
        i++; j--;                                                                              \
    }                                                                                          \
}                                                                                              \
static void flux_unstable_##SUFFIX##_rec(TYPE *a, int64_t lo, int64_t hi, int depth) {         \
    while (hi - lo > 24) {                                                                     \
        if (depth <= 0) { flux_unstable_##SUFFIX##_heapsort(a, lo, hi - lo); return; }         \
        depth--;                                                                               \
        int64_t split = flux_unstable_##SUFFIX##_partition(a, lo, hi);                         \
        if (split - lo < hi - split) {                                                         \
            flux_unstable_##SUFFIX##_rec(a, lo, split, depth);                                 \
            lo = split;                                                                        \
        } else {                                                                               \
            flux_unstable_##SUFFIX##_rec(a, split, hi, depth);                                 \
            hi = split;                                                                        \
        }                                                                                      \
    }                                                                                          \
    flux_unstable_##SUFFIX##_insertion(a, lo, hi);                                             \
}                                                                                              \
static void flux_unstable_##SUFFIX(TYPE *a, uint64_t n) {                                      \
    if (n < 2) return;                                                                         \
    if (n > (uint64_t)INT64_MAX) __flux_panic("sort capacity overflow");                       \
    int depth = 0;                                                                             \
    for (uint64_t t = n; t > 1; t >>= 1) depth += 2;                                           \
    flux_unstable_##SUFFIX##_rec(a, 0, (int64_t)n, depth);                                     \
}

DEFINE_SORTS(i32, int32_t, flux_cmp_i32)
DEFINE_SORTS(i64, int64_t, flux_cmp_i64)
DEFINE_SORTS(u64, uint64_t, flux_cmp_u64)
DEFINE_SORTS(f32, float, flux_cmp_f32)
DEFINE_SORTS(f64, double, flux_cmp_f64)

// Stable LSD radix sort for integer elements. Constant 11-bit digits are
// skipped using a difference mask, so narrow integer ranges need few passes;
// the count scatter is stable and produces the same total order as the
// comparators above. Floats keep the merge sort because of NaN/-0.0 rules.
#define DEFINE_RADIX(SUFFIX, TYPE, KEY)                                                         \
static void flux_radix_##SUFFIX(TYPE *a, uint64_t n) {                                          \
    if (n < 2) return;                                                                          \
    if (n <= STABLE_SORT_BLOCK) { flux_stable_##SUFFIX(a, n); return; }                         \
    if (n > UINT64_MAX / sizeof(TYPE)) __flux_panic("sort capacity overflow");                  \
    uint64_t first = (uint64_t)(KEY(a[0]));                                                      \
    uint64_t diff = 0;                                                                           \
    for (uint64_t i = 1; i < n; i++) diff |= (uint64_t)(KEY(a[i])) ^ first;                     \
    if (diff == 0) return;                                                                       \
    TYPE *tmp = (TYPE *)std_alloc((size_t)(n * sizeof(TYPE)));                                  \
    TYPE *src = a, *dst = tmp;                                                                   \
    for (uint64_t shift = 0; shift < 64; shift += 11) {                                         \
        uint64_t bits = shift == 55 ? 9 : 11;                                                   \
        uint64_t mask = (UINT64_C(1) << bits) - 1;                                              \
        if (((diff >> shift) & mask) == 0) continue;                                            \
        uint64_t count[2048];                                                                   \
        memset(count, 0, (size_t)((mask + 1) * sizeof(uint64_t)));                              \
        for (uint64_t i = 0; i < n; i++) count[((uint64_t)(KEY(src[i])) >> shift) & mask]++;    \
        uint64_t sum = 0;                                                                       \
        for (uint64_t d = 0; d <= mask; d++) { uint64_t c = count[d]; count[d] = sum; sum += c; }\
        for (uint64_t i = 0; i < n; i++) {                                                      \
            uint64_t key = (uint64_t)(KEY(src[i]));                                             \
            dst[count[(key >> shift) & mask]++] = src[i];                                       \
        }                                                                                       \
        TYPE *t = src; src = dst; dst = t;                                                      \
    }                                                                                           \
    if (src != a) memcpy(a, src, (size_t)(n * sizeof(TYPE)));                                   \
    std_free(tmp);                                                                              \
}
#define RADIX_KEY_I32(v) ((uint64_t)((uint32_t)(v) ^ UINT32_C(0x80000000)))
#define RADIX_KEY_I64(v) ((uint64_t)(v) ^ (UINT64_C(1) << 63))
#define RADIX_KEY_U64(v) ((uint64_t)(v))
DEFINE_RADIX(i32, int32_t, RADIX_KEY_I32)
DEFINE_RADIX(i64, int64_t, RADIX_KEY_I64)
DEFINE_RADIX(u64, uint64_t, RADIX_KEY_U64)

typedef struct FluxVec {
    void *ptr;
    uint64_t len;
    uint64_t cap;
} FluxVec;

static void sort_dispatch(void *data, uint64_t len, int kind, int stable) {
    if (len < 2) return;
    switch (kind) {
        case FK_I32: if (stable) flux_radix_i32((int32_t *)data, len); else flux_unstable_i32((int32_t *)data, len); break;
        case FK_I64: if (stable) flux_radix_i64((int64_t *)data, len); else flux_unstable_i64((int64_t *)data, len); break;
        case FK_U64: case FK_USIZE:
            if (stable) flux_radix_u64((uint64_t *)data, len); else flux_unstable_u64((uint64_t *)data, len);
            break;
        case FK_F32: if (stable) flux_stable_f32((float *)data, len); else flux_unstable_f32((float *)data, len); break;
        case FK_F64: if (stable) flux_stable_f64((double *)data, len); else flux_unstable_f64((double *)data, len); break;
        default: __flux_panic("sort requires a numeric element type");
    }
}

void __flux_sort_data(void *data, uint64_t len, int kind) {
    sort_dispatch(data, len, kind, 1);
}

void __flux_sort_unstable_data(void *data, uint64_t len, int kind) {
    sort_dispatch(data, len, kind, 0);
}

void __flux_sort(void *obj, int kind) {
    FluxVec *v = (FluxVec *)obj;
    sort_dispatch(v->ptr, v->len, kind, 1);
}

void __flux_sort_unstable(void *obj, int kind) {
    FluxVec *v = (FluxVec *)obj;
    sort_dispatch(v->ptr, v->len, kind, 0);
}

int64_t __flux_binary_search(const void *data, uint64_t len, int kind, const void *value) {
    if (!kind_is_orderable(kind)) __flux_panic("binary_search requires a numeric element type");
    const unsigned char *base = (const unsigned char *)data;
    uint64_t esz = kind_size(kind);
    uint64_t lo = 0, hi = len;
    while (lo < hi) {
        uint64_t mid = lo + (hi - lo) / 2;
        int c = elem_cmp(kind, base + mid * esz, value);
        if (c < 0) lo = mid + 1;
        else if (c > 0) hi = mid;
        else return (int64_t)mid;
    }
    return -1;
}

uint64_t __flux_vec_dedup(void *obj, int kind) {
    FluxVec *v = (FluxVec *)obj;
    if (v->len < 2) return v->len;
    if (!value_kind_valid(kind)) __flux_panic("dedup requires a copyable element type");
    uint64_t esz = kind_size(kind);
    unsigned char *base = (unsigned char *)v->ptr;
    uint64_t w = 1;
    for (uint64_t r = 1; r < v->len; r++) {
        if (!elem_eq(kind, base + (r - 1) * esz, base + r * esz)) {
            if (w != r) copy_val(base + w * esz, base + r * esz, esz);
            w++;
        }
    }
    v->len = w;
    return w;
}

// ---------------------------------------------------------------------------
// Vector helpers for copyable elements and capacity management
// ---------------------------------------------------------------------------

static void vec_ensure_total(FluxVec *v, uint64_t need, uint64_t esz) {
    if (need <= v->cap) return;
    uint64_t cap = v->cap ? v->cap : 4;
    while (cap < need) {
        if (cap > UINT64_MAX / 2) __flux_panic("vector capacity overflow");
        cap *= 2;
    }
    if (esz && cap > UINT64_MAX / esz) __flux_panic("vector capacity overflow");
    v->ptr = std_realloc(v->ptr, (size_t)(cap * esz));
    v->cap = cap;
}

void __flux_vec_reserve_more(void *obj, uint64_t extra, uint64_t esz) {
    FluxVec *v = (FluxVec *)obj;
    if (extra > UINT64_MAX - v->len) __flux_panic("vector capacity overflow");
    vec_ensure_total(v, v->len + extra, esz);
}

void __flux_vec_shrink_to_fit(void *obj, uint64_t esz) {
    FluxVec *v = (FluxVec *)obj;
    if (v->cap <= v->len) return;
    if (v->len == 0) {
        std_free(v->ptr);
        v->ptr = NULL;
        v->cap = 0;
        return;
    }
    if (esz && v->len > UINT64_MAX / esz) __flux_panic("vector capacity overflow");
    v->ptr = std_realloc(v->ptr, (size_t)(v->len * esz));
    v->cap = v->len;
}

void __flux_vec_pop_or(void *obj, const void *def, void *out, uint64_t esz) {
    FluxVec *v = (FluxVec *)obj;
    if (v->len == 0) {
        copy_val(out, def, esz);
        return;
    }
    v->len--;
    copy_val(out, (unsigned char *)v->ptr + v->len * esz, esz);
}

void __flux_vec_truncate(void *obj, uint64_t newlen) {
    FluxVec *v = (FluxVec *)obj;
    if (newlen < v->len) v->len = newlen;
}

void __flux_vec_swap_remove(void *obj, uint64_t index, void *out, uint64_t esz) {
    FluxVec *v = (FluxVec *)obj;
    if (index >= v->len) __flux_bounds_fail(index, v->len);
    unsigned char *base = (unsigned char *)v->ptr;
    copy_val(out, base + index * esz, esz);
    v->len--;
    if (index < v->len) copy_val(base + index * esz, base + v->len * esz, esz);
}

void __flux_vec_insert(void *obj, uint64_t index, const void *value, uint64_t esz) {
    FluxVec *v = (FluxVec *)obj;
    if (index > v->len) __flux_bounds_fail(index, v->len);
    if (v->len == UINT64_MAX) __flux_panic("vector capacity overflow");
    vec_ensure_total(v, v->len + 1, esz);
    unsigned char *base = (unsigned char *)v->ptr;
    if (index < v->len) {
        memmove(base + (index + 1) * esz, base + index * esz, (size_t)((v->len - index) * esz));
    }
    copy_val(base + index * esz, value, esz);
    v->len++;
}

void __flux_vec_remove(void *obj, uint64_t index, void *out, uint64_t esz) {
    FluxVec *v = (FluxVec *)obj;
    if (index >= v->len) __flux_bounds_fail(index, v->len);
    unsigned char *base = (unsigned char *)v->ptr;
    copy_val(out, base + index * esz, esz);
    v->len--;
    if (index < v->len) {
        memmove(base + index * esz, base + (index + 1) * esz, (size_t)((v->len - index) * esz));
    }
}

// ---------------------------------------------------------------------------
// String capacity helpers
// ---------------------------------------------------------------------------

typedef struct FluxString {
    char *ptr;
    uint64_t len;
    uint64_t cap;
} FluxString;

void __flux_string_reserve_more(void *obj, uint64_t extra) {
    FluxString *s = (FluxString *)obj;
    if (s->len >= UINT64_MAX || extra > UINT64_MAX - s->len - 1) __flux_panic("string capacity overflow");
    uint64_t need = s->len + extra + 1;
    if (need <= s->cap) return;
    uint64_t cap = s->cap ? s->cap : 8;
    while (cap < need) {
        if (cap > UINT64_MAX / 2) __flux_panic("string capacity overflow");
        cap *= 2;
    }
    s->ptr = (char *)std_realloc(s->ptr, (size_t)cap);
    s->cap = cap;
    s->ptr[s->len] = '\0';
}

void __flux_string_shrink(void *obj) {
    FluxString *s = (FluxString *)obj;
    if (s->cap <= s->len + 1) return;
    if (s->len == 0) {
        std_free(s->ptr);
        s->ptr = NULL;
        s->cap = 0;
        return;
    }
    s->ptr = (char *)std_realloc(s->ptr, (size_t)(s->len + 1));
    s->cap = s->len + 1;
}

void __flux_string_clear(void *obj) {
    FluxString *s = (FluxString *)obj;
    s->len = 0;
    if (s->ptr) s->ptr[0] = '\0';
}

// ---------------------------------------------------------------------------
// Bytes
// ---------------------------------------------------------------------------

typedef struct FluxBytes {
    unsigned char *ptr;
    uint64_t len;
    uint64_t cap;
} FluxBytes;

static void bytes_reserve_extra(FluxBytes *b, uint64_t extra) {
    if (extra > UINT64_MAX - b->len) __flux_panic("bytes capacity overflow");
    uint64_t need = b->len + extra;
    if (need <= b->cap) return;
    uint64_t cap = b->cap ? b->cap : 8;
    while (cap < need) {
        if (cap > UINT64_MAX / 2) __flux_panic("bytes capacity overflow");
        cap *= 2;
    }
    b->ptr = (unsigned char *)std_realloc(b->ptr, (size_t)cap);
    b->cap = cap;
}

void __flux_bytes_new(void *out) {
    FluxBytes *b = (FluxBytes *)out;
    b->ptr = NULL; b->len = 0; b->cap = 0;
}

void __flux_bytes_with_capacity(void *out, uint64_t cap) {
    FluxBytes *b = (FluxBytes *)out;
    b->ptr = NULL; b->len = 0; b->cap = 0;
    if (cap == 0) return;
    b->ptr = (unsigned char *)std_alloc((size_t)cap);
    b->cap = cap;
}

void __flux_bytes_from_str(void *out, const char *src, uint64_t len) {
    FluxBytes *b = (FluxBytes *)out;
    b->ptr = NULL; b->len = 0; b->cap = 0;
    if (len == 0) return;
    b->ptr = (unsigned char *)std_alloc((size_t)len);
    b->cap = len;
    memcpy(b->ptr, src, (size_t)len);
    b->len = len;
}

void __flux_bytes_free(void *obj) {
    FluxBytes *b = (FluxBytes *)obj;
    std_free(b->ptr);
    b->ptr = NULL; b->len = 0; b->cap = 0;
}

void __flux_bytes_clone(void *dst, const void *src) {
    const FluxBytes *s = (const FluxBytes *)src;
    FluxBytes *d = (FluxBytes *)dst;
    d->ptr = NULL; d->len = 0; d->cap = 0;
    if (s->len == 0) return;
    d->ptr = (unsigned char *)std_alloc((size_t)s->len);
    d->cap = s->len;
    d->len = s->len;
    memcpy(d->ptr, s->ptr, (size_t)s->len);
}

void __flux_bytes_reserve(void *obj, uint64_t extra) {
    bytes_reserve_extra((FluxBytes *)obj, extra);
}

void __flux_bytes_push_byte(void *obj, int64_t v) {
    FluxBytes *b = (FluxBytes *)obj;
    if (b->len == UINT64_MAX) __flux_panic("bytes capacity overflow");
    bytes_reserve_extra(b, 1);
    b->ptr[b->len++] = (unsigned char)((uint64_t)v & 0xFFu);
}

void __flux_bytes_push_str(void *obj, const char *src, uint64_t len) {
    FluxBytes *b = (FluxBytes *)obj;
    if (len == 0) return;
    bytes_reserve_extra(b, len);
    memcpy(b->ptr + b->len, src, (size_t)len);
    b->len += len;
}

void __flux_bytes_clear(void *obj) {
    FluxBytes *b = (FluxBytes *)obj;
    b->len = 0;
}

void __flux_bytes_truncate(void *obj, uint64_t newlen) {
    FluxBytes *b = (FluxBytes *)obj;
    if (newlen < b->len) b->len = newlen;
}

void __flux_bytes_shrink(void *obj) {
    FluxBytes *b = (FluxBytes *)obj;
    if (b->cap <= b->len) return;
    if (b->len == 0) {
        std_free(b->ptr);
        b->ptr = NULL; b->cap = 0;
        return;
    }
    b->ptr = (unsigned char *)std_realloc(b->ptr, (size_t)b->len);
    b->cap = b->len;
}

int64_t __flux_bytes_get(const void *obj, uint64_t index) {
    const FluxBytes *b = (const FluxBytes *)obj;
    if (index >= b->len) __flux_bounds_fail(index, b->len);
    return (int64_t)b->ptr[index];
}

void __flux_bytes_to_string(const void *obj, void *out_string) {
    const FluxBytes *b = (const FluxBytes *)obj;
    FluxString *s = (FluxString *)out_string;
    s->ptr = NULL; s->len = 0; s->cap = 8;
    s->ptr = (char *)std_alloc((size_t)(b->len + 1));
    s->cap = b->len + 1;
    if (b->len) memcpy(s->ptr, b->ptr, (size_t)b->len);
    s->len = b->len;
    s->ptr[b->len] = '\0';
}

static uint32_t crc32_bytes(const unsigned char *p, uint64_t len) {
    uint32_t crc = UINT32_MAX;
    for (uint64_t i = 0; i < len; i++) {
        crc ^= p[i];
        for (int k = 0; k < 8; k++) {
            crc = (crc >> 1) ^ (UINT32_C(0xEDB88320) & (0u - (crc & 1u)));
        }
    }
    return ~crc;
}

int64_t __flux_crc32(const void *obj) {
    const FluxBytes *b = (const FluxBytes *)obj;
    return (int64_t)crc32_bytes(b->ptr, b->len);
}

void __flux_rle_encode(const void *in_obj, void *out_obj) {
    const FluxBytes *in = (const FluxBytes *)in_obj;
    FluxBytes *out = (FluxBytes *)out_obj;
    out->ptr = NULL; out->len = 0; out->cap = 0;
    const unsigned char *p = in->ptr;
    uint64_t total = 0;
    for (uint64_t i = 0; i < in->len;) {
        unsigned char v = p[i];
        uint64_t run = 1;
        i++;
        while (i < in->len && p[i] == v && run < 255) { i++; run++; }
        if (total > UINT64_MAX - 2) __flux_panic("RLE capacity overflow");
        total += 2;
    }
    if (total == 0) return;
    out->ptr = (unsigned char *)std_alloc((size_t)total);
    out->cap = total;
    uint64_t w = 0;
    for (uint64_t i = 0; i < in->len;) {
        unsigned char v = p[i];
        uint64_t run = 1;
        i++;
        while (i < in->len && p[i] == v && run < 255) { i++; run++; }
        out->ptr[w++] = (unsigned char)run;
        out->ptr[w++] = v;
    }
    out->len = w;
}

void __flux_rle_decode(const void *in_obj, void *out_obj) {
    const FluxBytes *in = (const FluxBytes *)in_obj;
    FluxBytes *out = (FluxBytes *)out_obj;
    out->ptr = NULL; out->len = 0; out->cap = 0;
    if (in->len % 2 != 0) __flux_panic("invalid RLE data: truncated block");
    uint64_t total = 0;
    for (uint64_t i = 0; i < in->len; i += 2) {
        unsigned char count = in->ptr[i];
        if (count == 0) __flux_panic("invalid RLE data: zero run length");
        if (total > UINT64_MAX - count) __flux_panic("RLE capacity overflow");
        total += count;
    }
    if (total == 0) return;
    out->ptr = (unsigned char *)std_alloc((size_t)total);
    out->cap = total;
    uint64_t w = 0;
    for (uint64_t i = 0; i < in->len; i += 2) {
        unsigned char count = in->ptr[i];
        unsigned char v = in->ptr[i + 1];
        for (unsigned j = 0; j < count; j++) out->ptr[w++] = v;
    }
    out->len = w;
}

// ---------------------------------------------------------------------------
// HashMap (open addressing, linear probing, backward-shift deletion)
// ---------------------------------------------------------------------------

typedef struct FluxHashMap {
    uint64_t len;
    uint64_t cap;
    uint64_t mask;
    int kkind;
    int vkind;
    uint64_t ksize;
    uint64_t vsize;
    uint64_t voff;   /* value offset inside an entry (8-byte aligned) */
    uint64_t stride; /* hash (8 bytes) + key + value, padded to 8 bytes */
    unsigned char *entries;
    FluxDropFn kdrop;
    FluxDropFn vdrop;
    FluxCloneFn kclone;
    FluxCloneFn vclone;
} FluxHashMap;

typedef struct FluxI64Entry {
    uint64_t hash;
    int64_t key;
    int64_t value;
} FluxI64Entry;

static inline unsigned char *map_entry(const FluxHashMap *m, uint64_t idx) {
    return m->entries + idx * m->stride;
}

static inline uint64_t map_entry_hash(const FluxHashMap *m, uint64_t idx) {
    uint64_t h;
    memcpy(&h, map_entry(m, idx), 8);
    return h;
}

static inline void map_set_hash(FluxHashMap *m, uint64_t idx, uint64_t h) {
    memcpy(map_entry(m, idx), &h, 8);
}

static inline unsigned char *map_entry_key(const FluxHashMap *m, uint64_t idx) {
    return map_entry(m, idx) + 8;
}

static inline unsigned char *map_entry_val(const FluxHashMap *m, uint64_t idx) {
    return map_entry(m, idx) + m->voff;
}

static void map_drop_entry(FluxHashMap *m, uint64_t idx) {
    if (m->kdrop) m->kdrop(map_entry_key(m, idx));
    if (m->vdrop) m->vdrop(map_entry_val(m, idx));
}

static void map_copy_entry(const FluxHashMap *m, uint64_t dst_idx, uint64_t src_idx) {
    unsigned char *d = map_entry(m, dst_idx);
    const unsigned char *src = map_entry(m, src_idx);
    for (uint64_t off = 0; off < m->stride; off += 8) {
        copy_val(d + off, src + off, 8);
    }
}

static void map_alloc_table(const FluxHashMap *m, uint64_t cap, unsigned char **out) {
    if (cap == 0) {
        *out = NULL;
        return;
    }
    if (m->stride && cap > UINT64_MAX / m->stride) __flux_panic("hash map capacity overflow");
    uint64_t total = cap * m->stride;
    unsigned char *st = (unsigned char *)std_alloc((size_t)total);
    memset(st, 0, (size_t)total);
    *out = st;
}

static uint64_t map_pow2_for(uint64_t hint) {
    // Keep at most a 75% load: threshold is cap - cap/4.
    if (hint == 0) return 0;
    if (hint > UINT64_MAX / 4 * 3 - 4) __flux_panic("hash map capacity overflow");
    uint64_t need = hint + (hint + 2) / 3 + 1;
    if (need < 8) need = 8;
    if (need > (UINT64_C(1) << 63)) __flux_panic("hash map capacity overflow");
    uint64_t cap = 8;
    while (cap < need) {
        if (cap > UINT64_MAX / 2) __flux_panic("hash map capacity overflow");
        cap *= 2;
    }
    return cap;
}

static void map_rehash(FluxHashMap *m, uint64_t newcap) {
    unsigned char *nstorage;
    map_alloc_table(m, newcap, &nstorage);
    uint64_t newmask = newcap - 1;
    for (uint64_t i = 0; i < m->cap; i++) {
        uint64_t h = map_entry_hash(m, i);
        if (h == 0) continue;
        uint64_t idx = h & newmask;
        for (;;) {
            uint64_t nh;
            memcpy(&nh, nstorage + idx * m->stride, 8);
            if (nh == 0) break;
            idx = (idx + 1) & newmask;
        }
        unsigned char *ne = nstorage + idx * m->stride;
        const unsigned char *oe = map_entry(m, i);
        for (uint64_t off = 0; off < m->stride; off += 8) {
            copy_val(ne + off, oe + off, 8);
        }
    }
    std_free(m->entries);
    m->entries = nstorage;
    m->cap = newcap;
    m->mask = newmask;
}

static uint64_t map_find_slot(const FluxHashMap *m, const void *k, uint64_t h) {
    if (m->cap == 0) return UINT64_MAX;
    uint64_t idx = h & m->mask;
    int int64_fast = (m->kkind == FK_I64);
    for (;;) {
        unsigned char *e = m->entries + idx * m->stride;
        uint64_t sh;
        memcpy(&sh, e, 8);
        if (sh == 0) return UINT64_MAX;
        if (sh == h) {
            if (int64_fast) {
                int64_t kk, kv;
                memcpy(&kk, e + 8, 8);
                memcpy(&kv, k, 8);
                if (kk == kv) return idx;
            } else if (elem_eq(m->kkind, e + 8, k)) {
                return idx;
            }
        }
        idx = (idx + 1) & m->mask;
    }
}

static void map_delete_at(FluxHashMap *m, uint64_t idx) {
    uint64_t mask = m->mask;
    uint64_t hole = idx;
    uint64_t cur = (hole + 1) & mask;
    while (map_entry_hash(m, cur) != 0) {
        uint64_t h = map_entry_hash(m, cur);
        uint64_t ideal = h & mask;
        uint64_t dist_cur = (cur - ideal) & mask;
        uint64_t dist_hole = (hole - ideal) & mask;
        if (dist_hole < dist_cur) {
            map_copy_entry(m, hole, cur);
            hole = cur;
        }
        cur = (cur + 1) & mask;
    }
    map_set_hash(m, hole, 0);
    m->len--;
}

static void map_grow_for_insert(FluxHashMap *m) {
    if (m->cap == 0) {
        map_rehash(m, 8);
        return;
    }
    uint64_t threshold = m->cap - m->cap / 4;
    if (m->len + 1 <= threshold) return;
    if (m->cap > (UINT64_C(1) << 62)) __flux_panic("hash map capacity overflow");
    map_rehash(m, m->cap * 2);
}

void *__flux_hashmap_new_ex(int kkind, int vkind, uint64_t ksize, uint64_t vsize,
                            FluxDropFn kdrop, FluxCloneFn kclone,
                            FluxDropFn vdrop, FluxCloneFn vclone, uint64_t cap_hint) {
    if (!key_kind_valid(kkind)) __flux_panic("unsupported hash map key type");
    if (ksize == 0) __flux_panic("unsupported hash map key size");
    if (ksize > UINT64_MAX - 7) __flux_panic("unsupported hash map entry size");
    uint64_t kpad = (ksize + 7) & ~UINT64_C(7);
    if (kpad > UINT64_MAX - 8) __flux_panic("unsupported hash map entry size");
    uint64_t voff = 8 + kpad;
    if (vsize > UINT64_MAX - 7) __flux_panic("unsupported hash map entry size");
    uint64_t vpad = (vsize + 7) & ~UINT64_C(7);
    if (voff > UINT64_MAX - vpad) __flux_panic("unsupported hash map entry size");
    uint64_t stride = voff + vpad;
    if (stride < 8) __flux_panic("unsupported hash map entry size");
    FluxHashMap *m = (FluxHashMap *)std_alloc(sizeof(FluxHashMap));
    memset(m, 0, sizeof(*m));
    m->kkind = kkind;
    m->vkind = vkind;
    m->ksize = ksize;
    m->vsize = vsize;
    m->voff = voff;
    m->stride = stride;
    m->kdrop = kdrop;
    m->vdrop = vdrop;
    m->kclone = kclone;
    m->vclone = vclone;
    uint64_t cap = map_pow2_for(cap_hint);
    if (cap) {
        map_alloc_table(m, cap, &m->entries);
        m->cap = cap;
        m->mask = cap - 1;
    }
    return m;
}

void *__flux_hashmap_new(int kkind, int vkind, uint64_t cap_hint) {
    if (!key_kind_valid(kkind) || !value_kind_valid(vkind)) __flux_panic("unsupported hash map key or value type");
    return __flux_hashmap_new_ex(kkind, vkind, kind_size(kkind), kind_size(vkind),
                                 NULL, NULL, NULL, NULL, cap_hint);
}

static void map_drop_all(FluxHashMap *m) {
    if (m->cap && (m->kdrop || m->vdrop)) {
        for (uint64_t i = 0; i < m->cap; i++) {
            if (map_entry_hash(m, i) != 0) map_drop_entry(m, i);
        }
    }
}

void __flux_hashmap_free(void *obj) {
    FluxHashMap *m = (FluxHashMap *)obj;
    if (!m) return;
    map_drop_all(m);
    std_free(m->entries);
    std_free(m);
}

int32_t __flux_hashmap_insert(void *obj, const void *k, const void *v) {
    FluxHashMap *m = (FluxHashMap *)obj;
    uint64_t h = key_hash(m->kkind, k);
    uint64_t idx = UINT64_MAX;
    if (m->cap != 0) {
        int int64_fast = (m->kkind == FK_I64);
        uint64_t probe = h & m->mask;
        for (;;) {
            unsigned char *e = m->entries + probe * m->stride;
            uint64_t sh;
            memcpy(&sh, e, 8);
            if (sh == 0) { idx = probe; break; }
            if (sh == h) {
                int match = 0;
                if (int64_fast) {
                    int64_t kk, kv;
                    memcpy(&kk, e + 8, 8);
                    memcpy(&kv, k, 8);
                    match = kk == kv;
                } else {
                    match = elem_eq(m->kkind, e + 8, k);
                }
                if (match) {
                    if (m->vdrop) m->vdrop(map_entry_val(m, probe));
                    if (m->kdrop) m->kdrop(k);
                    copy_val(map_entry_val(m, probe), v, m->vsize);
                    return 0;
                }
            }
            probe = (probe + 1) & m->mask;
        }
    }
    uint64_t threshold = m->cap ? m->cap - m->cap / 4 : 0;
    if (m->cap == 0 || m->len + 1 > threshold) {
        map_grow_for_insert(m);
        idx = h & m->mask;
        while (map_entry_hash(m, idx) != 0) idx = (idx + 1) & m->mask;
    }
    unsigned char *e = map_entry(m, idx);
    memcpy(e, &h, 8);
    copy_val(map_entry_key(m, idx), k, m->ksize);
    copy_val(map_entry_val(m, idx), v, m->vsize);
    m->len++;
    return 1;
}

void __flux_hashmap_get_or(const void *obj, const void *k, const void *def, void *out) {
    const FluxHashMap *m = (const FluxHashMap *)obj;
    uint64_t h = key_hash(m->kkind, k);
    uint64_t idx = map_find_slot(m, k, h);
    if (idx == UINT64_MAX) {
        copy_val(out, def, m->vsize);
    } else {
        const unsigned char *src = map_entry_val(m, idx);
        if (m->vclone) m->vclone(out, src);
        else copy_val(out, src, m->vsize);
        if (m->vdrop) m->vdrop((void *)def);
    }
    if (m->kdrop) m->kdrop((void *)k);
}

void __flux_hashmap_remove_or(void *obj, const void *k, const void *def, void *out) {
    FluxHashMap *m = (FluxHashMap *)obj;
    uint64_t h = key_hash(m->kkind, k);
    uint64_t idx = map_find_slot(m, k, h);
    if (idx == UINT64_MAX) {
        copy_val(out, def, m->vsize);
        if (m->kdrop) m->kdrop((void *)k);
        return;
    }
    copy_val(out, map_entry_val(m, idx), m->vsize);
    if (m->kdrop) m->kdrop(map_entry_key(m, idx));
    if (m->vdrop) m->vdrop((void *)def);
    map_delete_at(m, idx);
    if (m->kdrop) m->kdrop((void *)k);
}

int32_t __flux_hashmap_contains(const void *obj, const void *k) {
    const FluxHashMap *m = (const FluxHashMap *)obj;
    int32_t found = map_find_slot(m, k, key_hash(m->kkind, k)) != UINT64_MAX;
    if (m->kdrop) m->kdrop((void *)k);
    return found;
}

// Direct scalar fast paths for HashMap<i64, i64>: keys and values travel in
// registers, entries use the fixed 24-byte i64 layout, and the hot probes avoid
// kind dispatch and callback checks.
static inline uint64_t map_i64_hash(int64_t k) {
    uint64_t h = flux_mix((uint64_t)k);
    return h ? h : 1;
}

int32_t __flux_hashmap_insert_i64(void *obj, int64_t k, int64_t v) {
    FluxHashMap *m = (FluxHashMap *)obj;
    uint64_t h = map_i64_hash(k);
    if (m->cap != 0) {
        uint64_t mask = m->mask;
        FluxI64Entry *entries = (FluxI64Entry *)m->entries;
        uint64_t probe = h & mask;
        for (;;) {
            FluxI64Entry *e = entries + probe;
            if (e->hash == 0) {
                if (m->len + 1 <= m->cap - m->cap / 4) {
                    e->hash = h; e->key = k; e->value = v;
                    m->len++;
                    return 1;
                }
                break;
            }
            if (e->hash == h && e->key == k) {
                e->value = v;
                return 0;
            }
            probe = (probe + 1) & mask;
        }
    }
    map_grow_for_insert(m);
    uint64_t mask = m->mask;
    FluxI64Entry *entries = (FluxI64Entry *)m->entries;
    uint64_t probe = h & mask;
    while (entries[probe].hash != 0) probe = (probe + 1) & mask;
    entries[probe].hash = h;
    entries[probe].key = k;
    entries[probe].value = v;
    m->len++;
    return 1;
}

int64_t __flux_hashmap_get_or_i64(const void *obj, int64_t k, int64_t def) {
    const FluxHashMap *m = (const FluxHashMap *)obj;
    if (m->cap == 0) return def;
    uint64_t h = map_i64_hash(k);
    uint64_t mask = m->mask;
    const FluxI64Entry *entries = (const FluxI64Entry *)m->entries;
    uint64_t probe = h & mask;
    for (;;) {
        const FluxI64Entry *e = entries + probe;
        if (e->hash == 0) return def;
        if (e->hash == h && e->key == k) return e->value;
        probe = (probe + 1) & mask;
    }
}

int64_t __flux_hashmap_remove_or_i64(void *obj, int64_t k, int64_t def) {
    FluxHashMap *m = (FluxHashMap *)obj;
    if (m->cap == 0) return def;
    uint64_t h = map_i64_hash(k);
    uint64_t mask = m->mask;
    FluxI64Entry *entries = (FluxI64Entry *)m->entries;
    uint64_t probe = h & mask;
    for (;;) {
        FluxI64Entry *e = entries + probe;
        if (e->hash == 0) return def;
        if (e->hash == h && e->key == k) break;
        probe = (probe + 1) & mask;
    }
    int64_t removed = entries[probe].value;
    uint64_t hole = probe;
    uint64_t cur = (hole + 1) & mask;
    for (;;) {
        FluxI64Entry *ce = entries + cur;
        uint64_t ch = ce->hash;
        if (ch == 0) break;
        uint64_t ideal = ch & mask;
        if (((hole - ideal) & mask) < ((cur - ideal) & mask)) {
            entries[hole] = *ce;
            hole = cur;
        }
        cur = (cur + 1) & mask;
    }
    entries[hole].hash = 0;
    m->len--;
    return removed;
}

uint64_t __flux_hashmap_len(const void *obj) {
    return ((const FluxHashMap *)obj)->len;
}

void __flux_hashmap_clear(void *obj) {
    FluxHashMap *m = (FluxHashMap *)obj;
    map_drop_all(m);
    if (m->cap) memset(m->entries, 0, (size_t)(m->cap * m->stride));
    m->len = 0;
}

void __flux_hashmap_reserve(void *obj, uint64_t extra) {
    FluxHashMap *m = (FluxHashMap *)obj;
    if (extra > UINT64_MAX - m->len) __flux_panic("hash map capacity overflow");
    uint64_t need = m->len + extra;
    uint64_t want = map_pow2_for(need);
    if (want > m->cap) map_rehash(m, want);
}

static void map_copy_field_to_vec(const FluxHashMap *m, void *out_vec, int use_keys) {
    uint64_t esz = use_keys ? m->ksize : m->vsize;
    FluxVec *v = (FluxVec *)out_vec;
    v->ptr = NULL; v->len = 0; v->cap = 0;
    if (m->len == 0) return;
    if (esz && m->len > UINT64_MAX / esz) __flux_panic("vector capacity overflow");
    unsigned char *dst = (unsigned char *)std_alloc((size_t)(m->len * esz));
    uint64_t w = 0;
    FluxCloneFn clone = use_keys ? m->kclone : m->vclone;
    for (uint64_t i = 0; i < m->cap; i++) {
        if (map_entry_hash(m, i) == 0) continue;
        const unsigned char *src = use_keys ? map_entry_key(m, i) : map_entry_val(m, i);
        if (clone) clone(dst + w * esz, src);
        else copy_val(dst + w * esz, src, esz);
        w++;
    }
    v->ptr = dst;
    v->len = w;
    v->cap = w;
}

void __flux_hashmap_keys_to_vec(const void *obj, void *out_vec) {
    map_copy_field_to_vec((const FluxHashMap *)obj, out_vec, 1);
}

void __flux_hashmap_values_to_vec(const void *obj, void *out_vec) {
    map_copy_field_to_vec((const FluxHashMap *)obj, out_vec, 0);
}

// ---------------------------------------------------------------------------
// HashSet (wraps HashMap with a one-byte dummy value)
// ---------------------------------------------------------------------------

void *__flux_hashset_new(int kkind, uint64_t cap_hint) {
    return __flux_hashmap_new(kkind, FK_BOOL, cap_hint);
}

void __flux_hashset_free(void *obj) { __flux_hashmap_free(obj); }

int32_t __flux_hashset_insert(void *obj, const void *k) {
    unsigned char dummy = 0;
    return __flux_hashmap_insert(obj, k, &dummy);
}

int32_t __flux_hashset_contains(const void *obj, const void *k) {
    return __flux_hashmap_contains(obj, k);
}

int32_t __flux_hashset_remove(void *obj, const void *k) {
    const FluxHashMap *m = (const FluxHashMap *)obj;
    uint64_t idx = map_find_slot(m, k, key_hash(m->kkind, k));
    if (idx == UINT64_MAX) return 0;
    if (m->kdrop) m->kdrop(map_entry_key(m, idx));
    map_delete_at((FluxHashMap *)obj, idx);
    return 1;
}

uint64_t __flux_hashset_len(const void *obj) { return __flux_hashmap_len(obj); }
void __flux_hashset_clear(void *obj) { __flux_hashmap_clear(obj); }
void __flux_hashset_reserve(void *obj, uint64_t extra) { __flux_hashmap_reserve(obj, extra); }
void __flux_hashset_to_vec(const void *obj, void *out_vec) { __flux_hashmap_keys_to_vec(obj, out_vec); }

// ---------------------------------------------------------------------------
// Deque and Queue (power-of-two ring buffer)
// ---------------------------------------------------------------------------

typedef struct FluxRing {
    unsigned char *data;
    uint64_t head;
    uint64_t len;
    uint64_t cap;
    uint64_t esz;
    FluxDropFn drop;
    FluxCloneFn clone;
} FluxRing;

// The compiler's Deque<T> layout and lowering offsets (src/layout.rs,
// src/lower.rs) must match this struct.
_Static_assert(sizeof(FluxRing) == 56, "FluxRing size must match compiler Deque layout");
_Static_assert(offsetof(FluxRing, data) == 0, "FluxRing.data offset");
_Static_assert(offsetof(FluxRing, head) == 8, "FluxRing.head offset");
_Static_assert(offsetof(FluxRing, len) == 16, "FluxRing.len offset");
_Static_assert(offsetof(FluxRing, cap) == 24, "FluxRing.cap offset");
_Static_assert(offsetof(FluxRing, esz) == 32, "FluxRing.esz offset");
_Static_assert(offsetof(FluxRing, drop) == 40, "FluxRing.drop offset");
_Static_assert(offsetof(FluxRing, clone) == 48, "FluxRing.clone offset");

static uint64_t ring_pow2_for(uint64_t hint) {
    if (hint == 0) return 0;
    if (hint > (UINT64_C(1) << 62)) __flux_panic("deque capacity overflow");
    uint64_t cap = 8;
    while (cap < hint) cap *= 2;
    return cap;
}

static void ring_alloc(FluxRing *r, uint64_t cap) {
    if (r->esz == 0) __flux_panic("unsupported element size");
    if (cap > UINT64_MAX / r->esz) __flux_panic("deque capacity overflow");
    r->data = (unsigned char *)std_alloc((size_t)(cap * r->esz));

    r->cap = cap;
    r->head = 0;
    r->len = 0;
}

uint64_t __flux_deque_cap_for(uint64_t hint) {
    return ring_pow2_for(hint);
}

void *__flux_deque_alloc_data(uint64_t cap, uint64_t esz, uint64_t eal) {
    (void)eal;
    if (cap == 0) return NULL;
    if (esz == 0) __flux_panic("unsupported element size");
    if (cap > UINT64_MAX / esz) __flux_panic("deque capacity overflow");
    return std_alloc((size_t)(cap * esz));
}

// Field-based growth for inline Deque<i64>: the ring struct stays in the
// caller's stack slot and never escapes to this call.
void __flux_deque_grow_i64(void *out, void *old_data, uint64_t head, uint64_t len, uint64_t cap) {
    if (cap > UINT64_MAX / 2) __flux_panic("deque capacity overflow");
    uint64_t newcap = cap ? cap * 2 : 8;
    if (newcap > UINT64_MAX / 8) __flux_panic("deque capacity overflow");
    int64_t *nd;
    uint64_t newhead;
    if (cap != 0 && head + len <= cap) {
        nd = (int64_t *)std_realloc(old_data, (size_t)(newcap * 8));
        newhead = head;
    } else {
        nd = (int64_t *)std_alloc((size_t)(newcap * 8));
        uint64_t mask = cap ? cap - 1 : 0;
        for (uint64_t i = 0; i < len; i++) {
            uint64_t src = cap ? ((head + i) & mask) : 0;
            nd[i] = ((int64_t *)old_data)[src];
        }
        std_free(old_data);
        newhead = 0;
    }
    unsigned char *o = (unsigned char *)out;
    memcpy(o, &nd, 8);
    memcpy(o + 8, &newcap, 8);
    memcpy(o + 16, &newhead, 8);
}

void __flux_deque_drop_elements(void *data, uint64_t head, uint64_t len, uint64_t cap, uint64_t esz, FluxDropFn drop) {
    if (!drop || len == 0) return;
    uint64_t mask = cap - 1;
    for (uint64_t i = 0; i < len; i++) {
        uint64_t idx = (head + i) & mask;
        drop((unsigned char *)data + idx * esz);
    }
}

static void ring_drop_all(FluxRing *r) {
    if (r->drop && r->len > 0) {
        uint64_t mask = r->cap - 1;
        for (uint64_t i = 0; i < r->len; i++) {
            uint64_t idx = (r->head + i) & mask;
            r->drop(r->data + idx * r->esz);
        }
    }
    r->len = 0;
    r->head = 0;
}

static void ring_clone_elem(const FluxRing *r, const unsigned char *src, void *dst) {
    if (r->clone) r->clone(dst, src);
    else copy_val(dst, src, r->esz);
}

static void ring_grow(FluxRing *r) {
    if (r->cap > UINT64_MAX / 2) __flux_panic("deque capacity overflow");
    uint64_t newcap = r->cap ? r->cap * 2 : 8;
    if (newcap > UINT64_MAX / r->esz) __flux_panic("deque capacity overflow");
    if (r->cap != 0 && r->head + r->len <= r->cap) {
        r->data = (unsigned char *)std_realloc(r->data, (size_t)(newcap * r->esz));
        r->cap = newcap;
        return;
    }
    unsigned char *nd = (unsigned char *)std_alloc((size_t)(newcap * r->esz));
    uint64_t mask = r->cap - 1;
    for (uint64_t i = 0; i < r->len; i++) {
        uint64_t src = r->cap ? ((r->head + i) & mask) : 0;
        copy_val(nd + i * r->esz, r->data + src * r->esz, r->esz);
    }
    std_free(r->data);
    r->data = nd;
    r->head = 0;
    r->cap = newcap;
}

void *__flux_deque_new_ex(uint64_t esz, uint64_t eal, FluxDropFn drop, FluxCloneFn clone, uint64_t cap_hint) {
    (void)eal;
    if (esz == 0) __flux_panic("unsupported element size");
    FluxRing *r = (FluxRing *)std_alloc(sizeof(FluxRing));
    memset(r, 0, sizeof(*r));
    r->esz = esz;
    r->drop = drop;
    r->clone = clone;
    uint64_t cap = ring_pow2_for(cap_hint);
    if (cap) ring_alloc(r, cap);
    return r;
}

void *__flux_deque_new(uint64_t esz, uint64_t eal, uint64_t cap_hint) {
    if (esz == 0 || esz > 16) __flux_panic("unsupported element size");
    return __flux_deque_new_ex(esz, eal, NULL, NULL, cap_hint);
}

void __flux_deque_free(void *obj) {
    FluxRing *r = (FluxRing *)obj;
    if (!r) return;
    ring_drop_all(r);
    std_free(r->data);
    std_free(r);
}

static void ring_push_back(FluxRing *r, const void *v) {
    if (r->len == r->cap) ring_grow(r);
    uint64_t idx = r->cap ? ((r->head + r->len) & (r->cap - 1)) : 0;
    copy_val(r->data + idx * r->esz, v, r->esz);
    r->len++;
}

static void ring_push_front(FluxRing *r, const void *v) {
    if (r->len == r->cap) ring_grow(r);
    r->head = (r->head + r->cap - 1) & (r->cap - 1);
    copy_val(r->data + r->head * r->esz, v, r->esz);
    r->len++;
}

static void ring_pop_front_or(FluxRing *r, const void *def, void *out) {
    if (r->len == 0) { copy_val(out, def, r->esz); return; }
    copy_val(out, r->data + r->head * r->esz, r->esz);
    r->head = (r->head + 1) & (r->cap - 1);
    r->len--;
    if (r->len == 0) r->head = 0;
    if (r->drop) r->drop((void *)def);
}

static void ring_pop_back_or(FluxRing *r, const void *def, void *out) {
    if (r->len == 0) { copy_val(out, def, r->esz); return; }
    uint64_t idx = (r->head + r->len - 1) & (r->cap - 1);
    copy_val(out, r->data + idx * r->esz, r->esz);
    r->len--;
    if (r->len == 0) r->head = 0;
    if (r->drop) r->drop((void *)def);
}

static void ring_front_or(const FluxRing *r, const void *def, void *out) {
    if (r->len == 0) { copy_val(out, def, r->esz); return; }
    ring_clone_elem(r, r->data + r->head * r->esz, out);
    if (r->drop) r->drop((void *)def);
}

static void ring_back_or(const FluxRing *r, const void *def, void *out) {
    if (r->len == 0) { copy_val(out, def, r->esz); return; }
    uint64_t idx = (r->head + r->len - 1) & (r->cap - 1);
    ring_clone_elem(r, r->data + idx * r->esz, out);
    if (r->drop) r->drop((void *)def);
}

static void ring_to_vec(const FluxRing *r, void *out_vec) {
    FluxVec *v = (FluxVec *)out_vec;
    v->ptr = NULL; v->len = 0; v->cap = 0;
    if (r->len == 0) return;
    if (r->len > UINT64_MAX / r->esz) __flux_panic("vector capacity overflow");
    unsigned char *dst = (unsigned char *)std_alloc((size_t)(r->len * r->esz));
    uint64_t mask = r->cap - 1;
    for (uint64_t i = 0; i < r->len; i++) {
        uint64_t src = (r->head + i) & mask;
        ring_clone_elem(r, r->data + src * r->esz, dst + i * r->esz);
    }
    v->ptr = dst;
    v->len = r->len;
    v->cap = r->len;
}

void __flux_deque_push_back(void *obj, const void *v) { ring_push_back((FluxRing *)obj, v); }
void __flux_deque_push_front(void *obj, const void *v) { ring_push_front((FluxRing *)obj, v); }
void __flux_deque_pop_front_or(void *obj, const void *def, void *out) { ring_pop_front_or((FluxRing *)obj, def, out); }
void __flux_deque_pop_back_or(void *obj, const void *def, void *out) { ring_pop_back_or((FluxRing *)obj, def, out); }
void __flux_deque_front_or(const void *obj, const void *def, void *out) { ring_front_or((const FluxRing *)obj, def, out); }
void __flux_deque_back_or(const void *obj, const void *def, void *out) { ring_back_or((const FluxRing *)obj, def, out); }

void __flux_deque_get(const void *obj, uint64_t index, void *out) {
    const FluxRing *r = (const FluxRing *)obj;
    if (index >= r->len) __flux_bounds_fail(index, r->len);
    uint64_t idx = (r->head + index) & (r->cap - 1);
    ring_clone_elem(r, r->data + idx * r->esz, out);
}

uint64_t __flux_deque_len(const void *obj) { return ((const FluxRing *)obj)->len; }

void __flux_deque_clear(void *obj) {
    FluxRing *r = (FluxRing *)obj;
    ring_drop_all(r);
}

void __flux_deque_to_vec(const void *obj, void *out_vec) { ring_to_vec((const FluxRing *)obj, out_vec); }

void *__flux_queue_new(uint64_t esz, uint64_t eal, uint64_t cap_hint) {
    return __flux_deque_new(esz, eal, cap_hint);
}
void __flux_queue_free(void *obj) { __flux_deque_free(obj); }
void __flux_queue_push(void *obj, const void *v) { ring_push_back((FluxRing *)obj, v); }
void __flux_queue_pop_or(void *obj, const void *def, void *out) { ring_pop_front_or((FluxRing *)obj, def, out); }
void __flux_queue_front_or(const void *obj, const void *def, void *out) { ring_front_or((const FluxRing *)obj, def, out); }
uint64_t __flux_queue_len(const void *obj) { return __flux_deque_len(obj); }
void __flux_queue_clear(void *obj) { __flux_deque_clear(obj); }
void __flux_queue_to_vec(const void *obj, void *out_vec) { __flux_deque_to_vec(obj, out_vec); }

// ---------------------------------------------------------------------------
// PriorityQueue (binary min-heap)
// ---------------------------------------------------------------------------

typedef struct FluxPq {
    unsigned char *data;
    uint64_t len;
    uint64_t cap;
    int kind;
    uint64_t esz;
} FluxPq;

static void pq_ensure(FluxPq *q) {
    if (q->len < q->cap) return;
    if (q->cap > UINT64_MAX / 2) __flux_panic("priority queue capacity overflow");
    uint64_t cap = q->cap ? q->cap * 2 : 8;
    if (cap > UINT64_MAX / q->esz) __flux_panic("priority queue capacity overflow");
    q->data = (unsigned char *)std_realloc(q->data, (size_t)(cap * q->esz));
    q->cap = cap;
}

void *__flux_pq_new(int kind, uint64_t esz, uint64_t cap_hint) {
    if (!kind_is_orderable(kind)) __flux_panic("priority queue requires a numeric element type");
    if (esz == 0 || esz > 16 || esz != kind_size(kind)) __flux_panic("unsupported element size");
    FluxPq *q = (FluxPq *)std_alloc(sizeof(FluxPq));
    memset(q, 0, sizeof(*q));
    q->kind = kind;
    q->esz = esz;
    if (cap_hint) {
        if (cap_hint > (UINT64_C(1) << 62)) __flux_panic("priority queue capacity overflow");
        uint64_t cap = 8;
        while (cap < cap_hint) cap *= 2;
        if (cap > UINT64_MAX / esz) __flux_panic("priority queue capacity overflow");
        q->data = (unsigned char *)std_alloc((size_t)(cap * esz));
        q->cap = cap;
    }
    return q;
}

void __flux_pq_free(void *obj) {
    FluxPq *q = (FluxPq *)obj;
    if (!q) return;
    std_free(q->data);
    std_free(q);
}

void __flux_pq_push(void *obj, const void *v) {
    FluxPq *q = (FluxPq *)obj;
    pq_ensure(q);
    copy_val(q->data + q->len * q->esz, v, q->esz);
    uint64_t i = q->len;
    q->len++;
    while (i > 0) {
        uint64_t parent = (i - 1) / 2;
        if (elem_cmp(q->kind, q->data + i * q->esz, q->data + parent * q->esz) >= 0) break;
        swap_bytes(q->data + i * q->esz, q->data + parent * q->esz, q->esz);
        i = parent;
    }
}

static void pq_sift_down(FluxPq *q, uint64_t i) {
    for (;;) {
        uint64_t left = i * 2 + 1;
        if (left >= q->len) return;
        uint64_t best = left;
        uint64_t right = left + 1;
        if (right < q->len && elem_cmp(q->kind, q->data + right * q->esz, q->data + left * q->esz) < 0) best = right;
        if (elem_cmp(q->kind, q->data + best * q->esz, q->data + i * q->esz) >= 0) return;
        swap_bytes(q->data + i * q->esz, q->data + best * q->esz, q->esz);
        i = best;
    }
}

void __flux_pq_pop_or(void *obj, const void *def, void *out) {
    FluxPq *q = (FluxPq *)obj;
    if (q->len == 0) { copy_val(out, def, q->esz); return; }
    copy_val(out, q->data, q->esz);
    q->len--;
    if (q->len > 0) {
        copy_val(q->data, q->data + q->len * q->esz, q->esz);
        pq_sift_down(q, 0);
    }
}

void __flux_pq_peek_or(const void *obj, const void *def, void *out) {
    const FluxPq *q = (const FluxPq *)obj;
    if (q->len == 0) { copy_val(out, def, q->esz); return; }
    copy_val(out, q->data, q->esz);
}

uint64_t __flux_pq_len(const void *obj) { return ((const FluxPq *)obj)->len; }

void __flux_pq_clear(void *obj) {
    ((FluxPq *)obj)->len = 0;
}

void __flux_pq_to_vec(const void *obj, void *out_vec) {
    const FluxPq *q = (const FluxPq *)obj;
    FluxVec *v = (FluxVec *)out_vec;
    v->ptr = NULL; v->len = 0; v->cap = 0;
    if (q->len == 0) return;
    if (q->len > UINT64_MAX / q->esz) __flux_panic("vector capacity overflow");
    unsigned char *dst = (unsigned char *)std_alloc((size_t)(q->len * q->esz));
    memcpy(dst, q->data, (size_t)(q->len * q->esz));
    v->ptr = dst;
    v->len = q->len;
    v->cap = q->len;
}

// ---------------------------------------------------------------------------
// LinkedList (doubly linked arena blocks with node recycling)
// ---------------------------------------------------------------------------

#define LL_BLOCK_NODES 64

typedef struct LlNode {
    struct LlNode *prev;
    struct LlNode *next;
    unsigned char data[];
} LlNode;

typedef struct LlBlock {
    struct LlBlock *next;
    unsigned char storage[];
} LlBlock;

typedef struct FluxLinkedList {
    LlNode *head;
    LlNode *tail;
    LlNode *free_list;
    LlBlock *blocks;
    uint64_t len;
    uint64_t esz;
    uint64_t node_stride;
    FluxDropFn drop;
    FluxCloneFn clone;
} FluxLinkedList;

static void ll_add_block(FluxLinkedList *l) {
    if (l->node_stride > (UINT64_MAX - sizeof(LlBlock)) / LL_BLOCK_NODES) __flux_panic("linked list capacity overflow");
    size_t block_size = sizeof(LlBlock) + (size_t)(LL_BLOCK_NODES * l->node_stride);
    LlBlock *b = (LlBlock *)std_alloc(block_size);
    b->next = l->blocks;
    l->blocks = b;
    for (int i = LL_BLOCK_NODES - 1; i >= 0; i--) {
        LlNode *n = (LlNode *)(b->storage + (uint64_t)i * l->node_stride);
        n->next = l->free_list;
        n->prev = NULL;
        l->free_list = n;
    }
}

static LlNode *ll_node_alloc(FluxLinkedList *l) {
    if (!l->free_list) ll_add_block(l);
    LlNode *n = l->free_list;
    l->free_list = n->next;
    n->prev = NULL;
    n->next = NULL;
    return n;
}

static void ll_node_release(FluxLinkedList *l, LlNode *n) {
    n->prev = NULL;
    n->next = l->free_list;
    l->free_list = n;
}

void *__flux_linked_list_new_ex(uint64_t esz, uint64_t eal, FluxDropFn drop, FluxCloneFn clone) {
    (void)eal;
    if (esz == 0 || esz > UINT64_MAX - 16 - 7) __flux_panic("unsupported element size");
    FluxLinkedList *l = (FluxLinkedList *)std_alloc(sizeof(FluxLinkedList));
    memset(l, 0, sizeof(*l));
    l->esz = esz;
    l->node_stride = (16 + esz + 7) & ~UINT64_C(7);
    l->drop = drop;
    l->clone = clone;
    return l;
}

void *__flux_linked_list_new(uint64_t esz, uint64_t eal) {
    if (esz == 0 || esz > 16) __flux_panic("unsupported element size");
    return __flux_linked_list_new_ex(esz, eal, NULL, NULL);
}

static void ll_drop_all(FluxLinkedList *l) {
    if (l->drop) {
        for (LlNode *n = l->head; n; n = n->next) {
            l->drop(n->data);
        }
    }
    l->head = NULL;
    l->tail = NULL;
    l->len = 0;
}

void __flux_linked_list_free(void *obj) {
    FluxLinkedList *l = (FluxLinkedList *)obj;
    if (!l) return;
    if (l->drop) ll_drop_all(l);
    LlBlock *b = l->blocks;
    while (b) {
        LlBlock *next = b->next;
        std_free(b);
        b = next;
    }
    std_free(l);
}

void __flux_linked_list_push_back(void *obj, const void *v) {
    FluxLinkedList *l = (FluxLinkedList *)obj;
    LlNode *n = ll_node_alloc(l);
    copy_val(n->data, v, l->esz);
    n->prev = l->tail;
    n->next = NULL;
    if (l->tail) l->tail->next = n;
    else l->head = n;
    l->tail = n;
    l->len++;
}

void __flux_linked_list_push_front(void *obj, const void *v) {
    FluxLinkedList *l = (FluxLinkedList *)obj;
    LlNode *n = ll_node_alloc(l);
    copy_val(n->data, v, l->esz);
    n->prev = NULL;
    n->next = l->head;
    if (l->head) l->head->prev = n;
    else l->tail = n;
    l->head = n;
    l->len++;
}

static void ll_clone_elem(const FluxLinkedList *l, const LlNode *n, void *dst) {
    if (l->clone) l->clone(dst, n->data);
    else copy_val(dst, n->data, l->esz);
}

void __flux_linked_list_pop_front_or(void *obj, const void *def, void *out) {
    FluxLinkedList *l = (FluxLinkedList *)obj;
    if (!l->head) { copy_val(out, def, l->esz); return; }
    LlNode *n = l->head;
    copy_val(out, n->data, l->esz);
    l->head = n->next;
    if (l->head) l->head->prev = NULL;
    else l->tail = NULL;
    l->len--;
    ll_node_release(l, n);
    if (l->drop) l->drop((void *)def);
}

void __flux_linked_list_pop_back_or(void *obj, const void *def, void *out) {
    FluxLinkedList *l = (FluxLinkedList *)obj;
    if (!l->tail) { copy_val(out, def, l->esz); return; }
    LlNode *n = l->tail;
    copy_val(out, n->data, l->esz);
    l->tail = n->prev;
    if (l->tail) l->tail->next = NULL;
    else l->head = NULL;
    l->len--;
    ll_node_release(l, n);
    if (l->drop) l->drop((void *)def);
}

void __flux_linked_list_front_or(const void *obj, const void *def, void *out) {
    const FluxLinkedList *l = (const FluxLinkedList *)obj;
    if (!l->head) { copy_val(out, def, l->esz); return; }
    ll_clone_elem(l, l->head, out);
    if (l->drop) l->drop((void *)def);
}

void __flux_linked_list_back_or(const void *obj, const void *def, void *out) {
    const FluxLinkedList *l = (const FluxLinkedList *)obj;
    if (!l->tail) { copy_val(out, def, l->esz); return; }
    ll_clone_elem(l, l->tail, out);
    if (l->drop) l->drop((void *)def);
}

uint64_t __flux_linked_list_len(const void *obj) {
    return ((const FluxLinkedList *)obj)->len;
}

void __flux_linked_list_clear(void *obj) {
    FluxLinkedList *l = (FluxLinkedList *)obj;
    if (l->drop) {
        for (LlNode *n = l->head; n; n = n->next) {
            l->drop(n->data);
        }
    }
    LlNode *n = l->head;
    while (n) {
        LlNode *next = n->next;
        ll_node_release(l, n);
        n = next;
    }
    l->head = NULL;
    l->tail = NULL;
    l->len = 0;
}

void __flux_linked_list_to_vec(const void *obj, void *out_vec) {
    const FluxLinkedList *l = (const FluxLinkedList *)obj;
    FluxVec *v = (FluxVec *)out_vec;
    v->ptr = NULL; v->len = 0; v->cap = 0;
    if (l->len == 0) return;
    if (l->len > UINT64_MAX / l->esz) __flux_panic("vector capacity overflow");
    unsigned char *dst = (unsigned char *)std_alloc((size_t)(l->len * l->esz));
    uint64_t i = 0;
    for (const LlNode *n = l->head; n; n = n->next, i++) {
        ll_clone_elem(l, n, dst + i * l->esz);
    }
    v->ptr = dst;
    v->len = l->len;
    v->cap = l->len;
}

// ---------------------------------------------------------------------------
// Numerical operations
// ---------------------------------------------------------------------------

static const double *as_c_f64(const void *p) { return (const double *)p; }
static const float *as_c_f32(const void *p) { return (const float *)p; }

double __flux_dot_f64(const void *a, uint64_t alen, const void *b, uint64_t blen) {
    if (alen != blen) __flux_panic("dot product length mismatch");
    const double *x = as_c_f64(a), *y = as_c_f64(b);
    double acc = 0.0;
    for (uint64_t i = 0; i < alen; i++) acc += x[i] * y[i];
    return acc;
}

float __flux_dot_f32(const void *a, uint64_t alen, const void *b, uint64_t blen) {
    if (alen != blen) __flux_panic("dot product length mismatch");
    const float *x = as_c_f32(a), *y = as_c_f32(b);
    float acc = 0.0f;
    for (uint64_t i = 0; i < alen; i++) acc += x[i] * y[i];
    return acc;
}

double __flux_sum_f64(const void *data, uint64_t len) {
    const double *x = as_c_f64(data);
    double acc = 0.0;
    for (uint64_t i = 0; i < len; i++) acc += x[i];
    return acc;
}

float __flux_sum_f32(const void *data, uint64_t len) {
    const float *x = as_c_f32(data);
    float acc = 0.0f;
    for (uint64_t i = 0; i < len; i++) acc += x[i];
    return acc;
}

double __flux_mean_f64(const void *data, uint64_t len) {
    if (len == 0) __flux_panic("mean of empty collection");
    const double *x = as_c_f64(data);
    double scale = 0.0;
    for (uint64_t i = 0; i < len; i++) {
        double v = x[i];
        double a = fabs(v);
        if (isnan(a)) return v;
        if (a > scale) scale = a;
    }
    if (scale == 0.0) return 0.0;
    if (isinf(scale)) {
        int has_pos = 0, has_neg = 0;
        for (uint64_t i = 0; i < len; i++) {
            if (isinf(x[i])) {
                if (x[i] > 0.0) has_pos = 1;
                else has_neg = 1;
            }
        }
        if (has_pos && has_neg) return NAN;
        return has_pos ? INFINITY : -INFINITY;
    }
    double acc = 0.0;
    for (uint64_t i = 0; i < len; i++) acc += x[i] / scale;
    return (acc / (double)len) * scale;
}

double __flux_variance_f64(const void *data, uint64_t len) {
    if (len == 0) __flux_panic("variance of empty collection");
    const double *x = as_c_f64(data);
    /* Center deviations on the first element so a large common offset does
       not erase the small differences; each deviation is scaled before it is
       summed to reduce overflow. */
    double x0 = x[0];
    double mean_dev = 0.0;
    for (uint64_t i = 0; i < len; i++) {
        mean_dev += (x[i] - x0) / (double)len;
    }
    double acc = 0.0;
    for (uint64_t i = 0; i < len; i++) {
        double d = (x[i] - x0) - mean_dev;
        acc += d * d;
    }
    return acc / (double)len;
}

double __flux_stddev_f64(const void *data, uint64_t len) {
    return sqrt(__flux_variance_f64(data, len));
}

double __flux_min_f64(const void *data, uint64_t len) {
    if (len == 0) __flux_panic("min of empty collection");
    const double *x = as_c_f64(data);
    double m = x[0];
    if (isnan(m)) return m;
    for (uint64_t i = 1; i < len; i++) {
        if (isnan(x[i])) return x[i];
        if (x[i] < m) m = x[i];
    }
    return m;
}

double __flux_max_f64(const void *data, uint64_t len) {
    if (len == 0) __flux_panic("max of empty collection");
    const double *x = as_c_f64(data);
    double m = x[0];
    if (isnan(m)) return m;
    for (uint64_t i = 1; i < len; i++) {
        if (isnan(x[i])) return x[i];
        if (x[i] > m) m = x[i];
    }
    return m;
}

// Deterministic parallel reductions: fixed 16384-element chunks write to
// per-chunk slots and the main thread combines slots in chunk order. Chunk
// boundaries and combine order do not depend on worker scheduling.
enum { PRED_SUM = 0, PRED_DOT = 1, PRED_MIN = 2, PRED_MAX = 3 };
#define PAR_REDUCE_CHUNK 16384u

typedef struct ParReduceF64Ctx {
    const double *a;
    const double *b;
    double *parts;
    uint64_t len;
    uint64_t chunk;
    int mode;
} ParReduceF64Ctx;

/* Each callback works on whole fixed-size chunk indices, so the number of
   chunks and their boundaries do not depend on the worker count. */
static void par_reduce_f64_chunks(void *vctx, uint64_t clo, uint64_t chi) {
    ParReduceF64Ctx *c = (ParReduceF64Ctx *)vctx;
    for (uint64_t ci = clo; ci < chi; ci++) {
        uint64_t lo = ci * c->chunk;
        uint64_t hi = lo + c->chunk;
        if (hi > c->len) hi = c->len;
        double acc;
        if (c->mode == PRED_MIN) acc = INFINITY;
        else if (c->mode == PRED_MAX) acc = -INFINITY;
        else acc = 0.0;
        if (c->mode == PRED_SUM) {
            for (uint64_t i = lo; i < hi; i++) acc += c->a[i];
        } else if (c->mode == PRED_DOT) {
            for (uint64_t i = lo; i < hi; i++) acc += c->a[i] * c->b[i];
        } else if (c->mode == PRED_MIN) {
            for (uint64_t i = lo; i < hi; i++) {
                double v = c->a[i];
                if (isnan(v)) acc = NAN;
                else if (isnan(acc)) continue;
                else if (v < acc) acc = v;
            }
        } else {
            for (uint64_t i = lo; i < hi; i++) {
                double v = c->a[i];
                if (isnan(v)) acc = NAN;
                else if (isnan(acc)) continue;
                else if (v > acc) acc = v;
            }
        }
        c->parts[ci] = acc;
    }
}

static double par_reduce_f64_impl(const void *a, uint64_t alen, const void *b, uint64_t blen, int mode) {
    if (mode == PRED_DOT && alen != blen) __flux_panic("dot product length mismatch");
    if ((mode == PRED_MIN || mode == PRED_MAX) && alen == 0) {
        __flux_panic(mode == PRED_MIN ? "min of empty collection" : "max of empty collection");
    }
    uint64_t len = alen;
    double init;
    if (mode == PRED_MIN) init = INFINITY;
    else if (mode == PRED_MAX) init = -INFINITY;
    else init = 0.0;
    if (len == 0) return init;
    uint64_t chunk = PAR_REDUCE_CHUNK;
    uint64_t nchunks = len / chunk + (len % chunk != 0);
    double *parts = (double *)std_alloc((size_t)(nchunks * sizeof(double)));
    for (uint64_t i = 0; i < nchunks; i++) parts[i] = init;
    ParReduceF64Ctx ctx = { as_c_f64(a), b ? as_c_f64(b) : NULL, parts, len, chunk, mode };
    __flux_rt_parallel_for(nchunks, 1, par_reduce_f64_chunks, &ctx);
    double acc = init;
    for (uint64_t i = 0; i < nchunks; i++) {
        double p = parts[i];
        if (mode == PRED_MIN || mode == PRED_MAX) {
            if (isnan(acc)) continue;
            if (isnan(p)) acc = NAN;
            else if (mode == PRED_MIN ? p < acc : p > acc) acc = p;
        } else {
            acc += p;
        }
    }
    std_free(parts);
    return acc;
}

typedef struct ParReduceF32Ctx {
    const float *a;
    const float *b;
    float *parts;
    uint64_t len;
    uint64_t chunk;
    int mode;
} ParReduceF32Ctx;

static void par_reduce_f32_chunks(void *vctx, uint64_t clo, uint64_t chi) {
    ParReduceF32Ctx *c = (ParReduceF32Ctx *)vctx;
    for (uint64_t ci = clo; ci < chi; ci++) {
        uint64_t lo = ci * c->chunk;
        uint64_t hi = lo + c->chunk;
        if (hi > c->len) hi = c->len;
        float acc = 0.0f;
        if (c->mode == PRED_SUM) {
            for (uint64_t i = lo; i < hi; i++) acc += c->a[i];
        } else {
            for (uint64_t i = lo; i < hi; i++) acc += c->a[i] * c->b[i];
        }
        c->parts[ci] = acc;
    }
}

static float par_reduce_f32_impl(const void *a, uint64_t alen, const void *b, uint64_t blen, int dot) {
    if (dot && alen != blen) __flux_panic("dot product length mismatch");
    if (alen == 0) return 0.0f;
    uint64_t chunk = PAR_REDUCE_CHUNK;
    uint64_t nchunks = alen / chunk + (alen % chunk != 0);
    float *parts = (float *)std_alloc((size_t)(nchunks * sizeof(float)));
    for (uint64_t i = 0; i < nchunks; i++) parts[i] = 0.0f;
    ParReduceF32Ctx ctx = { as_c_f32(a), b ? as_c_f32(b) : NULL, parts, alen, chunk, dot ? PRED_DOT : PRED_SUM };
    __flux_rt_parallel_for(nchunks, 1, par_reduce_f32_chunks, &ctx);
    float acc = 0.0f;
    for (uint64_t i = 0; i < nchunks; i++) acc += parts[i];
    std_free(parts);
    return acc;
}

double __flux_par_sum_f64(const void *data, uint64_t len) {
    return par_reduce_f64_impl(data, len, NULL, len, PRED_SUM);
}
double __flux_par_dot_f64(const void *a, uint64_t alen, const void *b, uint64_t blen) {
    return par_reduce_f64_impl(a, alen, b, blen, PRED_DOT);
}
double __flux_par_min_f64(const void *data, uint64_t len) {
    return par_reduce_f64_impl(data, len, NULL, len, PRED_MIN);
}
double __flux_par_max_f64(const void *data, uint64_t len) {
    return par_reduce_f64_impl(data, len, NULL, len, PRED_MAX);
}
float __flux_par_sum_f32(const void *data, uint64_t len) {
    return par_reduce_f32_impl(data, len, NULL, len, 0);
}
float __flux_par_dot_f32(const void *a, uint64_t alen, const void *b, uint64_t blen) {
    return par_reduce_f32_impl(a, alen, b, blen, 1);
}

void __flux_matmul_f64(void *c, uint64_t clen, const void *a, uint64_t alen,
                       const void *b, uint64_t blen, uint64_t n) {
    if (n > 0 && n > UINT64_MAX / n) __flux_panic("matrix size overflow");
    uint64_t need = n * n;
    if (clen != need || alen != need || blen != need) {
        __flux_panic("matrix length mismatch (expected n*n elements)");
    }
    if (n == 0) return;
    __flux_par_matmul(c, clen, a, alen, b, blen, n);
}

typedef struct MatmulF32Ctx {
    float *c;
    const float *a;
    const float *b;
    uint64_t n;
} MatmulF32Ctx;

static void matmul_f32_rows(void *vctx, uint64_t lo, uint64_t hi) {
    MatmulF32Ctx *ctx = (MatmulF32Ctx *)vctx;
    uint64_t n = ctx->n;
    for (uint64_t i = lo; i < hi; i++) {
        float *ci = ctx->c + i * n;
        const float *ai = ctx->a + i * n;
        for (uint64_t j = 0; j < n; j++) ci[j] = 0.0f;
        for (uint64_t k = 0; k < n; k++) {
            float aik = ai[k];
            const float *bk = ctx->b + k * n;
            for (uint64_t j = 0; j < n; j++) ci[j] += aik * bk[j];
        }
    }
}

void __flux_matmul_f32(void *c, uint64_t clen, const void *a, uint64_t alen,
                       const void *b, uint64_t blen, uint64_t n) {
    if (n > 0 && n > UINT64_MAX / n) __flux_panic("matrix size overflow");
    uint64_t need = n * n;
    if (clen != need || alen != need || blen != need) {
        __flux_panic("matrix length mismatch (expected n*n elements)");
    }
    if (n == 0) return;
    MatmulF32Ctx ctx = { (float *)c, (const float *)a, (const float *)b, n };
    __flux_rt_parallel_for(n, 8, matmul_f32_rows, &ctx);
}
