// FLUX runtime: allocator, strings, vectors, I/O, tasks and work-stealing scheduler.
#define _GNU_SOURCE
#include "flux_prof.h"
#include <errno.h>
#include <inttypes.h>
#include <math.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

// Weak no-op profiler hooks for normal builds. These keep the runtime
// self-contained without a profiler object; strong definitions in flux_prof.o
// override them in --profile binaries.
#if defined(__GNUC__) || defined(__clang__)
#define FLUX_PROF_DEFAULT __attribute__((weak))
#else
#define FLUX_PROF_DEFAULT
#endif
FLUX_PROF_DEFAULT void __flux_prof_alloc_hook(void *p, uint64_t r, uint64_t u) { (void)p; (void)r; (void)u; }
FLUX_PROF_DEFAULT void __flux_prof_realloc_hook(void *a, void *b, uint64_t c, uint64_t d, uint64_t e) { (void)a; (void)b; (void)c; (void)d; (void)e; }
FLUX_PROF_DEFAULT void __flux_prof_free_hook(void *p) { (void)p; }
FLUX_PROF_DEFAULT void __flux_prof_thread_role(const char *r, int i) { (void)r; (void)i; }
FLUX_PROF_DEFAULT void __flux_prof_task_spawn(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_task_exec(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_task_join(uint64_t w, uint64_t n, uint64_t s) { (void)w; (void)n; (void)s; }
FLUX_PROF_DEFAULT void __flux_prof_task_idle(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_task_steal(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_info(int b, int a, const char *d) { (void)b; (void)a; (void)d; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_alloc(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_free(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_launch(uint64_t e, uint64_t w, uint64_t n) { (void)e; (void)w; (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_kernel(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_submit(uint64_t n) { (void)n; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_sync(uint64_t w, uint64_t g) { (void)w; (void)g; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_future_wait(uint64_t w, uint64_t g) { (void)w; (void)g; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_transfer(int d, uint64_t b, uint64_t w) { (void)d; (void)b; (void)w; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_dep_wait(uint64_t n, uint64_t h) { (void)n; (void)h; }
FLUX_PROF_DEFAULT void __flux_prof_sched_task(int t, int s, uint64_t c, uint64_t g) { (void)t; (void)s; (void)c; (void)g; }
FLUX_PROF_DEFAULT void __flux_prof_gpu_cleanup(uint64_t n) { (void)n; }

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
static void *raw_alloc(uint64_t size, uint64_t align) {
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

static void raw_free(void *ptr) {
    if (!ptr) return;
    if (__flux_prof_free_hook) __flux_prof_free_hook(ptr);
    free(ptr);
}

void *__flux_alloc(uint64_t size, uint64_t align) {
    if (size == 0) size = 1;
    if (align < sizeof(void *)) align = sizeof(void *);
    void *p = raw_alloc(size, align);
    if (__flux_prof_alloc_hook) __flux_prof_alloc_hook(p, size, 0);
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
        if (__flux_prof_realloc_hook) __flux_prof_realloc_hook(ptr, p, old_size, new_size, 0);
        return p;
    }
    void *p = raw_alloc(new_size, align);
    if (ptr && old_size) memcpy(p, ptr, (size_t)(old_size < new_size ? old_size : new_size));
    free(ptr);
    if (__flux_prof_realloc_hook) __flux_prof_realloc_hook(ptr, p, old_size, new_size, 0);
    return p;
}

void __flux_free(void *ptr) {
    raw_free(ptr);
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

static void flux_string_push_bytes(FluxString *s, const char *src, uint64_t len) {
    if (len == 0) return;
    flux_string_reserve(s, len);
    memcpy(s->ptr + s->len, src, (size_t)len);
    s->len += len;
    s->ptr[s->len] = '\0';
}

void __flux_string_push_str(void *obj, const char *src, uint64_t len) {
    flux_string_push_bytes((FluxString *)obj, src, len);
}

void __flux_string_free(void *obj) {
    FluxString *s = (FluxString *)obj;
    raw_free(s->ptr);
    s->ptr = NULL;
    s->len = 0;
    s->cap = 0;
}

// ---------------------------------------------------------------------------
// Process arguments, files and environment
// ---------------------------------------------------------------------------

typedef struct FluxVec {
    void *ptr;
    uint64_t len;
    uint64_t cap;
} FluxVec;

static int32_t g_flux_argc = 0;
static char **g_flux_argv = NULL;

void __flux_set_args(int32_t argc, char **argv) {
    g_flux_argc = argc > 0 ? argc : 0;
    g_flux_argv = argv;
}

void __flux_args_vec(void *out_vec) {
    FluxVec *v = (FluxVec *)out_vec;
    v->ptr = NULL;
    v->len = 0;
    v->cap = 0;
    if (g_flux_argc <= 0) return;
    uint64_t n = (uint64_t)g_flux_argc;
    if (n > UINT64_MAX / sizeof(FluxString)) __flux_panic("argument list too large");
    FluxString *items = (FluxString *)__flux_alloc(n * sizeof(FluxString), _Alignof(FluxString));
    for (uint64_t i = 0; i < n; i++) {
        const char *arg = (g_flux_argv && g_flux_argv[i]) ? g_flux_argv[i] : "";
        __flux_string_from(arg, (uint64_t)strlen(arg), &items[i]);
    }
    v->ptr = items;
    v->len = n;
    v->cap = n;
}

// Convert a FLUX byte slice to a NUL-terminated C string. Embedded NUL bytes
// are rejected instead of silently truncating paths or variable names.
static char *flux_cstring(const char *ptr, uint64_t len, const char *what) {
    if (len > (uint64_t)SIZE_MAX - 1) __flux_panic("string too long");
    if (len != 0 && memchr(ptr, '\0', (size_t)len) != NULL) {
        fprintf(stderr, "FLUX runtime panic: %s contains a NUL byte\n", what);
        fflush(stderr);
        abort();
    }
    char *s = (char *)malloc((size_t)len + 1);
    if (!s) __flux_panic("out of memory");
    if (len != 0) memcpy(s, ptr, (size_t)len);
    s[len] = '\0';
    return s;
}

_Noreturn static void flux_io_panic(const char *what, const char *path, int err) {
    fprintf(stderr, "FLUX runtime panic: %s '%s': %s\n", what, path, strerror(err));
    fflush(stderr);
    abort();
}

void __flux_read_file(const char *path_ptr, uint64_t path_len, void *out) {
    char *path = flux_cstring(path_ptr, path_len, "file path");
    FILE *f = fopen(path, "rb");
    if (!f) {
        int err = errno;
        flux_io_panic("cannot read file", path, err);
    }
    FluxString *s = (FluxString *)out;
    s->ptr = NULL;
    s->len = 0;
    s->cap = 0;
    char buf[8192];
    for (;;) {
        size_t n = fread(buf, 1, sizeof(buf), f);
        if (n != 0) {
            flux_string_push_bytes(s, buf, (uint64_t)n);
        }
        if (n < sizeof(buf)) {
            if (ferror(f)) {
                int err = errno ? errno : EIO;
                fclose(f);
                flux_io_panic("cannot read file", path, err);
            }
            break;
        }
    }
    if (fclose(f) != 0) {
        int err = errno;
        flux_io_panic("cannot read file", path, err);
    }
    free(path);
}

void __flux_write_file(const char *path_ptr, uint64_t path_len,
                       const char *data, uint64_t data_len) {
    char *path = flux_cstring(path_ptr, path_len, "file path");
    FILE *f = fopen(path, "wb");
    if (!f) {
        int err = errno;
        flux_io_panic("cannot write file", path, err);
    }
    uint64_t remaining = data_len;
    const char *cursor = data;
    while (remaining != 0) {
        uint64_t want = remaining > 1048576u ? 1048576u : remaining;
        size_t n = fwrite(cursor, 1, (size_t)want, f);
        if (n == 0) {
            int err = errno ? errno : EIO;
            fclose(f);
            flux_io_panic("cannot write file", path, err);
        }
        cursor += n;
        remaining -= (uint64_t)n;
    }
    if (fclose(f) != 0) {
        int err = errno;
        flux_io_panic("cannot write file", path, err);
    }
    free(path);
}

static int flux_env_lookup(const char *name, uint64_t name_len, const char **value) {
    char *cname = flux_cstring(name, name_len, "environment variable name");
    const char *v = getenv(cname);
    free(cname);
    if (value) *value = v;
    return v != NULL;
}

void __flux_env_get(const char *name, uint64_t name_len, void *out) {
    const char *value = NULL;
    if (flux_env_lookup(name, name_len, &value)) {
        __flux_string_from(value, (uint64_t)strlen(value), out);
    } else {
        __flux_string_new(out);
    }
}

void __flux_env_or(const char *name, uint64_t name_len,
                   const char *def, uint64_t def_len, void *out) {
    const char *value = NULL;
    if (flux_env_lookup(name, name_len, &value)) {
        __flux_string_from(value, (uint64_t)strlen(value), out);
    } else {
        __flux_string_from(def, def_len, out);
    }
}

int32_t __flux_env_has(const char *name, uint64_t name_len) {
    return flux_env_lookup(name, name_len, NULL) ? 1 : 0;
}

int32_t __flux_set_env(const char *name, uint64_t name_len,
                       const char *value, uint64_t value_len) {
    char *cname = flux_cstring(name, name_len, "environment variable name");
    char *cvalue = flux_cstring(value, value_len, "environment variable value");
    int rc = setenv(cname, cvalue, 1);
    free(cname);
    free(cvalue);
    return rc == 0 ? 1 : 0;
}

// ---------------------------------------------------------------------------
// Vectors: { void *ptr; uint64_t len; uint64_t cap; }
// ---------------------------------------------------------------------------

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
    raw_free(v->ptr);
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
    raw_free(v->ptr);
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

void __flux_string_push_i64(void *obj, int64_t v) {
    char buf[32];
    int n = snprintf(buf, sizeof(buf), "%" PRId64, v);
    flux_string_push_bytes((FluxString *)obj, buf, (uint64_t)n);
}

void __flux_string_push_u64(void *obj, uint64_t v) {
    char buf[32];
    int n = snprintf(buf, sizeof(buf), "%" PRIu64, v);
    flux_string_push_bytes((FluxString *)obj, buf, (uint64_t)n);
}

void __flux_string_push_f64(void *obj, double v) {
    if (v != v) {
        flux_string_push_bytes((FluxString *)obj, "NaN", 3);
        return;
    }
    char buf[64];
    int n = snprintf(buf, sizeof(buf), "%.15g", v);
    flux_string_push_bytes((FluxString *)obj, buf, (uint64_t)n);
}

void __flux_string_push_bool(void *obj, int32_t v) {
    flux_string_push_bytes((FluxString *)obj, v ? "true" : "false", v ? 4 : 5);
}

typedef struct FluxSlice {
    const char *ptr;
    uint64_t len;
} FluxSlice;

void __flux_format(const char *fmt, uint64_t fmt_len,
                   const FluxSlice *parts, uint64_t nparts, void *out) {
    FluxString *s = (FluxString *)out;
    s->ptr = NULL;
    s->len = 0;
    s->cap = 0;
    uint64_t arg = 0;
    uint64_t i = 0;
    while (i < fmt_len) {
        char c = fmt[i];
        if (c == '{') {
            if (i + 1 < fmt_len && fmt[i + 1] == '{') {
                flux_string_push_bytes(s, "{", 1);
                i += 2;
                continue;
            }
            if (i + 1 < fmt_len && fmt[i + 1] == '}') {
                if (arg >= nparts) {
                    __flux_panic("format string has more '{}' placeholders than arguments");
                }
                flux_string_push_bytes(s, parts[arg].ptr, parts[arg].len);
                arg += 1;
                i += 2;
                continue;
            }
            __flux_panic("invalid format string: '{' must be followed by '{' or '}'");
        }
        if (c == '}') {
            if (i + 1 < fmt_len && fmt[i + 1] == '}') {
                flux_string_push_bytes(s, "}", 1);
                i += 2;
                continue;
            }
            __flux_panic("invalid format string: unmatched '}' (use '}}' for a literal '}')");
        }
        flux_string_push_bytes(s, &c, 1);
        i += 1;
    }
    if (arg != nparts) {
        __flux_panic("format string has fewer '{}' placeholders than arguments");
    }
}

void __flux_print_i64(int64_t v) { printf("%" PRId64, v); }
void __flux_print_u64(uint64_t v) { printf("%" PRIu64, v); }
void __flux_print_f64(double v) {
    if (v != v) { fputs("NaN", stdout); return; }
    printf("%.15g", v);
}
void __flux_print_bool(int32_t v) { fputs(v ? "true" : "false", stdout); }
void __flux_print_newline(void) { fputc('\n', stdout); fflush(stdout); }

// ---------------------------------------------------------------------------
// Number parsing
// ---------------------------------------------------------------------------

_Noreturn static void flux_parse_panic(const char *kind, const char *ptr, uint64_t len) {
    fprintf(stderr, "FLUX runtime panic: invalid %s value '", kind);
    uint64_t show = len > 64 ? 64 : len;
    if (show != 0) fwrite(ptr, 1, (size_t)show, stderr);
    if (len > show) fputs("...", stderr);
    fputs("'\n", stderr);
    fflush(stderr);
    abort();
}

int64_t __flux_parse_i64(const char *ptr, uint64_t len) {
    uint64_t i = 0;
    int neg = 0;
    if (len == 0) flux_parse_panic("i64", ptr, len);
    if (ptr[i] == '+' || ptr[i] == '-') {
        neg = ptr[i] == '-';
        i += 1;
    }
    if (i == len) flux_parse_panic("i64", ptr, len);
    uint64_t limit = neg ? ((uint64_t)INT64_MAX + 1u) : (uint64_t)INT64_MAX;
    uint64_t acc = 0;
    for (; i < len; i++) {
        unsigned char c = (unsigned char)ptr[i];
        if (c < '0' || c > '9') flux_parse_panic("i64", ptr, len);
        uint64_t d = (uint64_t)(c - '0');
        if (acc > (limit - d) / 10u) flux_parse_panic("i64", ptr, len);
        acc = acc * 10u + d;
    }
    if (neg) {
        if (acc == (uint64_t)INT64_MAX + 1u) return INT64_MIN;
        return -(int64_t)acc;
    }
    return (int64_t)acc;
}

uint64_t __flux_parse_u64(const char *ptr, uint64_t len) {
    uint64_t i = 0;
    if (len == 0) flux_parse_panic("u64", ptr, len);
    if (ptr[i] == '+') i += 1;
    if (i == len) flux_parse_panic("u64", ptr, len);
    uint64_t acc = 0;
    for (; i < len; i++) {
        unsigned char c = (unsigned char)ptr[i];
        if (c < '0' || c > '9') flux_parse_panic("u64", ptr, len);
        uint64_t d = (uint64_t)(c - '0');
        if (acc > (UINT64_MAX - d) / 10u) flux_parse_panic("u64", ptr, len);
        acc = acc * 10u + d;
    }
    return acc;
}

double __flux_parse_f64(const char *ptr, uint64_t len) {
    uint64_t i = 0;
    if (len == 0) flux_parse_panic("f64", ptr, len);
    if (ptr[i] == '+' || ptr[i] == '-') i += 1;
    uint64_t int_digits = 0;
    while (i < len && ptr[i] >= '0' && ptr[i] <= '9') { i += 1; int_digits += 1; }
    uint64_t frac_digits = 0;
    if (i < len && ptr[i] == '.') {
        i += 1;
        while (i < len && ptr[i] >= '0' && ptr[i] <= '9') { i += 1; frac_digits += 1; }
    }
    if (int_digits == 0 && frac_digits == 0) flux_parse_panic("f64", ptr, len);
    if (i < len && (ptr[i] == 'e' || ptr[i] == 'E')) {
        i += 1;
        if (i < len && (ptr[i] == '+' || ptr[i] == '-')) i += 1;
        uint64_t exp_digits = 0;
        while (i < len && ptr[i] >= '0' && ptr[i] <= '9') { i += 1; exp_digits += 1; }
        if (exp_digits == 0) flux_parse_panic("f64", ptr, len);
    }
    if (i != len) flux_parse_panic("f64", ptr, len);
    char *text = flux_cstring(ptr, len, "number");
    char *end = NULL;
    errno = 0;
    double value = strtod(text, &end);
    if (end != text + len || !isfinite(value)) {
        free(text);
        flux_parse_panic("f64", ptr, len);
    }
    free(text);
    return value;
}

int64_t __flux_time_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

// ---------------------------------------------------------------------------
// Task handles, parallel execution and work-stealing scheduler
// ---------------------------------------------------------------------------

typedef void (*FluxTaskEntry)(const void *args, void *result);
typedef void (*FluxTaskDropFn)(void *value);

#define FLUX_DEQUE_CAP 4096u
#define FLUX_MAX_WORKERS 32
#define FLUX_JOB_INLINE_ARGS 64u
#define FLUX_JOB_INLINE_RESULT 8u
#define FLUX_JOB_TLS_CACHE 32
#define FLUX_PAR_MIN_ELEMS 32768u
#define FLUX_PAR_CHUNK_ELEMS 16384u
#define FLUX_CACHELINE 64

typedef struct FluxJob {
    FluxTaskEntry entry;
    unsigned char *args;
    void *result;
    size_t args_size;
    size_t result_size;
    FluxTaskDropFn args_drop_fn;
    FluxTaskDropFn result_drop_fn;
    int ran;                // entry ran and initialized the result (producer-owned until completion)
    _Atomic int state;      // 0 = pending, 1 = running, 2 = done
    _Atomic int cancelled;
    _Atomic int waiter;
    struct FluxJob *next;
    int heap_alloc;
    _Alignas(8) unsigned char inline_payload[FLUX_JOB_INLINE_ARGS + FLUX_JOB_INLINE_RESULT];
} FluxJob;

_Static_assert(_Alignof(FluxJob) <= 8, "FluxJob alignment must fit 8-byte task slots");
_Static_assert(sizeof(FluxJob) % 8 == 0, "FluxJob size must keep payloads 8-byte aligned");
_Static_assert(offsetof(FluxJob, inline_payload) % 8 == 0, "inline task payload must be 8-byte aligned");

// Small task blocks are recycled through a bounded thread-local cache. The
// cache needs no locks, so workers and joiners never contend for task memory;
// overflow blocks return to libc's per-thread allocator. Large payloads keep
// one malloc/free pair.
typedef struct FluxJobCache {
    FluxJob *head;
    int count;
} FluxJobCache;

// The cache object is owned by a pthread-specific slot, not only by
// _Thread_local storage: macOS tears down _Thread_local before pthread key
// destructors, so the destructor must receive the cache pointer directly.
static _Thread_local FluxJobCache *tls_job_cache = NULL;
static pthread_key_t g_job_cache_key;
static int g_job_cache_key_ok = 0;
static pthread_once_t g_job_cache_once = PTHREAD_ONCE_INIT;
#ifdef FLUX_RUNTIME_TEST
static _Atomic int g_test_thread_exit_flushes = 0;
int __flux_test_tls_cache_flushes(void) {
    return atomic_load_explicit(&g_test_thread_exit_flushes, memory_order_relaxed);
}
#endif

static void job_cache_destroy(FluxJobCache *cache) {
    if (!cache) return;
    FluxJob *j = cache->head;
    while (j) {
        FluxJob *next = j->next;
        free(j);
        j = next;
    }
    free(cache);
}

static void flush_tls_job_cache(void) {
    if (!tls_job_cache) return;
    FluxJob *j = tls_job_cache->head;
    while (j) {
        FluxJob *next = j->next;
        free(j);
        j = next;
    }
    tls_job_cache->head = NULL;
    tls_job_cache->count = 0;
}

static void job_cache_thread_exit(void *ptr) {
    FluxJobCache *cache = (FluxJobCache *)ptr;
    if (!cache) return;
#ifdef FLUX_RUNTIME_TEST
    if (cache->count > 0) atomic_fetch_add_explicit(&g_test_thread_exit_flushes, 1, memory_order_relaxed);
#endif
    job_cache_destroy(cache);
}

static void job_cache_atexit(void) {
    if (g_job_cache_key_ok) {
        FluxJobCache *cache = (FluxJobCache *)pthread_getspecific(g_job_cache_key);
        if (cache) {
            (void)pthread_setspecific(g_job_cache_key, NULL);
            job_cache_destroy(cache);
            return;
        }
    }
    flush_tls_job_cache();
}

static void job_cache_key_init(void) {
    g_job_cache_key_ok = pthread_key_create(&g_job_cache_key, job_cache_thread_exit) == 0;
    (void)atexit(job_cache_atexit);
}

// Register a cache object and destructor once per host thread so cached jobs
// are freed when the thread exits without shutdown_threads(); atexit covers main.
static int job_cache_register_thread(void) {
    if (tls_job_cache) return 1;
    pthread_once(&g_job_cache_once, job_cache_key_init);
    if (!g_job_cache_key_ok) return 0;
    FluxJobCache *cache = (FluxJobCache *)calloc(1, sizeof(FluxJobCache));
    if (!cache) return 0;
    if (pthread_setspecific(g_job_cache_key, cache) != 0) {
        free(cache);
        return 0;
    }
    tls_job_cache = cache;
    return 1;
}

static FluxJob *job_pool_alloc_small(void) {
    if (tls_job_cache && tls_job_cache->head) {
        FluxJob *j = tls_job_cache->head;
        tls_job_cache->head = j->next;
        tls_job_cache->count--;
        return j;
    }
    return (FluxJob *)malloc(sizeof(FluxJob));
}

static void job_release(FluxJob *job) {
    // Detached arguments (cancelled before entry ran) and an unclaimed result
    // (cancel/drop or Task destructor) are destroyed before the block is reused
    // or freed. A joined result is cleared in join_job because the caller owns it.
    if (job->args_drop_fn && job->args) job->args_drop_fn(job->args);
    if (job->ran && job->result_drop_fn && job->result) job->result_drop_fn(job->result);
    job->args_drop_fn = NULL;
    job->result_drop_fn = NULL;
    job->ran = 0;
    if (job->heap_alloc) {
        free(job);
        return;
    }
    if (job_cache_register_thread()) {
        FluxJobCache *cache = tls_job_cache;
        if (cache && cache->count < FLUX_JOB_TLS_CACHE) {
            job->next = cache->head;
            cache->head = job;
            cache->count++;
            return;
        }
    }
    free(job);
}

static FluxJob *job_create_ex(FluxTaskEntry entry, const void *args, size_t args_size, size_t result_size,
                             FluxTaskDropFn args_drop_fn, FluxTaskDropFn result_drop_fn) {
    if (args_size > UINT64_MAX - 7) __flux_panic("out of memory for task");
    size_t aligned_args = (args_size + 7u) & ~(size_t)7u;
    size_t result_bytes = result_size ? result_size : 1u;
    if (aligned_args > UINT64_MAX - sizeof(FluxJob) ||
        result_bytes > UINT64_MAX - sizeof(FluxJob) - aligned_args) {
        __flux_panic("out of memory for task");
    }
    size_t total = aligned_args + result_bytes;
    FluxJob *job;
    int heap = 0;
    unsigned char *payload;
    if (total <= sizeof(job->inline_payload)) {
        job = job_pool_alloc_small();
        if (!job) __flux_panic("out of memory for task");
        payload = job->inline_payload;
    } else {
        size_t bytes = sizeof(FluxJob) + total;
        job = (FluxJob *)malloc(bytes);
        if (!job) __flux_panic("out of memory for task");
        heap = 1;
        payload = (unsigned char *)(job + 1);
    }
    job->entry = entry;
    job->args_size = args_size;
    job->result_size = result_size;
    job->args_drop_fn = args_drop_fn;
    job->result_drop_fn = result_drop_fn;
    job->ran = 0;
    job->args = args_size ? payload : NULL;
    job->result = payload + aligned_args;
    job->next = NULL;
    job->heap_alloc = heap;
    atomic_init(&job->state, 0);
    atomic_init(&job->cancelled, 0);
    atomic_init(&job->waiter, 0);
    if (args_size) memcpy(job->args, args, args_size);
    return job;
}

static FluxJob *job_create(FluxTaskEntry entry, const void *args, size_t args_size, size_t result_size) {
    return job_create_ex(entry, args, args_size, result_size, NULL, NULL);
}

// Separate lock stripes keep idle-worker wakeups, global queue access and
// completion waiting independent. Per-task mutexes and condition variables are
// gone: only a join that actually sleeps touches the completion lock.
static pthread_mutex_t g_pool_init_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t g_global_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t g_idle_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_idle_cv = PTHREAD_COND_INITIALIZER;
#define FLUX_JOIN_STRIPES 64

typedef struct FluxJoinStripe {
    _Alignas(FLUX_CACHELINE) pthread_mutex_t mu;
    pthread_cond_t cv;
} FluxJoinStripe;

static pthread_once_t g_join_once = PTHREAD_ONCE_INIT;
static FluxJoinStripe g_join_stripes[FLUX_JOIN_STRIPES];
static pthread_mutex_t g_completion_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_completion_cv = PTHREAD_COND_INITIALIZER;

static void join_stripes_init(void) {
    for (int i = 0; i < FLUX_JOIN_STRIPES; i++) {
        pthread_mutex_init(&g_join_stripes[i].mu, NULL);
        pthread_cond_init(&g_join_stripes[i].cv, NULL);
    }
}

static FluxJoinStripe *join_stripe_for(const FluxJob *job) {
    pthread_once(&g_join_once, join_stripes_init);
    uintptr_t h = ((uintptr_t)job >> 4) ^ ((uintptr_t)job >> 12);
    return &g_join_stripes[h & (FLUX_JOIN_STRIPES - 1u)];
}

typedef struct FluxWorker {
    _Alignas(FLUX_CACHELINE) _Atomic uint64_t top;
    _Alignas(FLUX_CACHELINE) _Atomic uint64_t bottom;
    _Alignas(FLUX_CACHELINE)     FluxJob *ring[FLUX_DEQUE_CAP];
    pthread_t thread;
    int index;
    uint64_t rng;
    uint32_t spawn_tick;
    uint64_t par_fast_gen;
} FluxWorker;

typedef struct FluxPool {
    FluxWorker workers[FLUX_MAX_WORKERS];
    _Atomic int worker_count;
    _Atomic int initialized;
    FluxJob *global_head;
    FluxJob *global_tail;
} FluxPool;

static FluxPool g_pool;
static _Atomic int g_global_queued = 0;
static _Atomic int g_idle_count = 0;
static _Atomic int g_shutdown = 0;
typedef struct FluxParCtx FluxParCtx;
static _Atomic int g_par_fast_busy = 0;
static _Atomic int g_par_fast_readers = 0;
static _Atomic(FluxParCtx *) g_par_fast_ctx = NULL;
static _Atomic uint64_t g_par_fast_gen = 0;
static pthread_mutex_t g_par_fast_done_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_par_fast_done_cv = PTHREAD_COND_INITIALIZER;
static void par_fast_worker_poll(FluxWorker *self);
static _Thread_local FluxWorker *tls_worker = NULL;

#ifdef FLUX_RUNTIME_TEST
static int g_test_fail_create_after = -1;
void __flux_test_fail_create_after(int count) {
    pthread_mutex_lock(&g_pool_init_mu);
    g_test_fail_create_after = count;
    pthread_mutex_unlock(&g_pool_init_mu);
}
#endif

static void pool_init(void);

// Chase-Lev deque: the owner pushes/pops at the bottom in LIFO order, and
// stealers take from the top in FIFO order. Ring capacity is a power of two.
static int deque_push(FluxWorker *w, FluxJob *job) {
    uint64_t b = atomic_load_explicit(&w->bottom, memory_order_relaxed);
    uint64_t t = atomic_load_explicit(&w->top, memory_order_acquire);
    if (b < t || b - t >= FLUX_DEQUE_CAP) return 0;
    w->ring[b & (FLUX_DEQUE_CAP - 1u)] = job;
    // seq_cst publishes the push against the idle-worker work scan protocol.
    atomic_store_explicit(&w->bottom, b + 1u, memory_order_seq_cst);
    return (int)(b - t + 1u);
}

static FluxJob *deque_pop(FluxWorker *w) {
    uint64_t b = atomic_load_explicit(&w->bottom, memory_order_relaxed);
    if (b == 0) return NULL;
    uint64_t t = atomic_load_explicit(&w->top, memory_order_acquire);
    if (t >= b) return NULL;
    b--;
    atomic_store_explicit(&w->bottom, b, memory_order_relaxed);
    atomic_thread_fence(memory_order_seq_cst);
    t = atomic_load_explicit(&w->top, memory_order_relaxed);
    if (t <= b) {
        FluxJob *job = w->ring[b & (FLUX_DEQUE_CAP - 1u)];
        if (t == b) {
            if (!atomic_compare_exchange_strong_explicit(
                    &w->top, &t, t + 1u,
                    memory_order_seq_cst, memory_order_relaxed)) {
                atomic_store_explicit(&w->bottom, b + 1u, memory_order_relaxed);
                return NULL;
            }
            // Advance bottom with top after popping the last element so the
            // deque returns to top == bottom (not bottom < top) when empty.
            atomic_store_explicit(&w->bottom, b + 1u, memory_order_relaxed);
        }
        return job;
    }
    atomic_store_explicit(&w->bottom, b + 1u, memory_order_relaxed);
    return NULL;
}

static FluxJob *deque_steal(FluxWorker *w) {
    uint64_t t = atomic_load_explicit(&w->top, memory_order_acquire);
    atomic_thread_fence(memory_order_seq_cst);
    uint64_t b = atomic_load_explicit(&w->bottom, memory_order_acquire);
    if (t >= b) return NULL;
    FluxJob *job = w->ring[t & (FLUX_DEQUE_CAP - 1u)];
    if (!atomic_compare_exchange_strong_explicit(
            &w->top, &t, t + 1u,
            memory_order_seq_cst, memory_order_acquire)) {
        return NULL;
    }
    return job;
}

static void global_push_locked(FluxJob *job) {
    job->next = NULL;
    if (g_pool.global_tail) g_pool.global_tail->next = job;
    else g_pool.global_head = job;
    g_pool.global_tail = job;
    // seq_cst pairs with the worker's idle_count++ -> global_queued scan so
    // a spawn and a worker going to sleep cannot both miss each other.
    atomic_fetch_add_explicit(&g_global_queued, 1, memory_order_seq_cst);
}

static FluxJob *global_pop(void) {
    if (atomic_load_explicit(&g_global_queued, memory_order_seq_cst) == 0) return NULL;
    pthread_mutex_lock(&g_global_mu);
    FluxJob *job = g_pool.global_head;
    if (job) {
        g_pool.global_head = job->next;
        if (!g_pool.global_head) g_pool.global_tail = NULL;
        job->next = NULL;
        atomic_fetch_sub_explicit(&g_global_queued, 1, memory_order_seq_cst);
    }
    pthread_mutex_unlock(&g_global_mu);
    return job;
}

static void wake_idle(int count) {
    if (count <= 0) return;
    if (atomic_load_explicit(&g_idle_count, memory_order_seq_cst) == 0) return;
    pthread_mutex_lock(&g_idle_mu);
    for (int i = 0; i < count; i++) {
        if (atomic_load_explicit(&g_idle_count, memory_order_relaxed) == 0) break;
        pthread_cond_signal(&g_idle_cv);
    }
    pthread_mutex_unlock(&g_idle_mu);
}

static FluxJob *find_job(FluxWorker *self) {
    if (self) {
        FluxJob *job = deque_pop(self);
        if (job) return job;
    }
    int n = atomic_load_explicit(&g_pool.worker_count, memory_order_acquire);
    if (n > 1) {
        int start = 0;
        if (self) start = (int)(self->rng++ % (uint64_t)n);
        for (int k = 0; k < n; k++) {
            int idx = (start + k) % n;
            FluxWorker *v = &g_pool.workers[idx];
            if (v == self) continue;
            FluxJob *job = deque_steal(v);
            if (job) {
                if (__flux_prof_task_steal) __flux_prof_task_steal(1);
                return job;
            }
        }
    }
    return global_pop();
}

// Completion protocol: the completer reads the waiter flag before the final
// state store so it never touches the job after publishing completion. A
// waiter that races with that load uses a short timed wait and rechecks state,
// so a missed wakeup can add one short timeout but can never deadlock. This
// also means a fast join can free the job immediately after observing state 2.
static void job_complete(FluxJob *job) {
    int notify = atomic_load_explicit(&job->waiter, memory_order_acquire);
    atomic_store_explicit(&job->state, 2, memory_order_release);
    if (notify) {
        FluxJoinStripe *stripe = join_stripe_for(job);
        pthread_mutex_lock(&stripe->mu);
        pthread_cond_broadcast(&stripe->cv);
        pthread_mutex_unlock(&stripe->mu);
    }
}

static void execute_job(FluxJob *job) {
    int expected = 0;
    if (!atomic_compare_exchange_strong_explicit(
            &job->state, &expected, 1,
            memory_order_acq_rel, memory_order_acquire)) {
        return;
    }
    if (atomic_load_explicit(&job->cancelled, memory_order_acquire)) {
        job_complete(job);
        return;
    }
    // The outline target consumes and drops aggregate arguments; ownership
    // transfers to the entry call, so a release after completion must not run
    // the argument destructors again.
    job->args_drop_fn = NULL;
    int64_t prof_t0 = 0;
    if (__flux_prof_task_exec) prof_t0 = __flux_time_ns();
    job->entry(job->args, job->result);
    job->ran = 1;
    if (prof_t0) {
        int64_t dt = __flux_time_ns() - prof_t0;
        __flux_prof_task_exec(dt > 0 ? (uint64_t)dt : 0);
    }
    job_complete(job);
}

static void join_job(FluxJob *job, void *result_out) {
    FluxWorker *self = tls_worker;
    if (!job) return;
    int64_t prof_t0 = 0;
    uint64_t prof_worked = 0;
    uint64_t prof_slept = 0;
    if (__flux_prof_task_join) prof_t0 = __flux_time_ns();
    for (;;) {
        if (atomic_load_explicit(&job->state, memory_order_acquire) == 2) break;
        // Pool workers always help. A non-worker host thread helps only when
        // little global work is queued: this keeps sequential spawn/join
        // fast without pulling a whole parallel tree onto the host thread.
        if (self || atomic_load_explicit(&g_global_queued, memory_order_acquire) <= 1) {
            FluxJob *other = find_job(self);
            if (other) {
                int64_t wt0 = __flux_prof_task_join ? __flux_time_ns() : 0;
                execute_job(other);
                if (wt0) {
                    int64_t wdt = __flux_time_ns() - wt0;
                    if (wdt > 0) prof_worked += (uint64_t)wdt;
                }
                continue;
            }
        }
        atomic_store_explicit(&job->waiter, 1, memory_order_release);
        FluxJoinStripe *stripe = join_stripe_for(job);
        struct timespec ts;
        clock_gettime(CLOCK_REALTIME, &ts);
        ts.tv_nsec += 200000L; // 200 microseconds
        if (ts.tv_nsec >= 1000000000L) {
            ts.tv_sec++;
            ts.tv_nsec -= 1000000000L;
        }
        pthread_mutex_lock(&stripe->mu);
        if (atomic_load_explicit(&job->state, memory_order_acquire) != 2) {
            prof_slept = 1;
            pthread_cond_timedwait(&stripe->cv, &stripe->mu, &ts);
        }
        pthread_mutex_unlock(&stripe->mu);
    }
    if (result_out && job->result_size) memcpy(result_out, job->result, job->result_size);
    if (result_out) job->result_drop_fn = NULL;
    if (prof_t0) {
        int64_t total = __flux_time_ns() - prof_t0;
        uint64_t wall = total > 0 ? (uint64_t)total : 0;
        uint64_t wait = wall > prof_worked ? wall - prof_worked : 0;
        __flux_prof_task_join(wall, wait, prof_slept);
    }
    job_release(job);
}

#ifdef __linux__
static void maybe_pin_worker(int index);
#endif

static void *worker_main(void *arg) {
    FluxWorker *self = (FluxWorker *)arg;
    tls_worker = self;
    if (__flux_prof_thread_role) __flux_prof_thread_role("worker", self->index);
#ifdef __linux__
    maybe_pin_worker(self->index);
#endif
    for (;;) {
        par_fast_worker_poll(self);
        FluxJob *job = find_job(self);
        if (job) {
            execute_job(job);
            continue;
        }
        if (atomic_load_explicit(&g_shutdown, memory_order_acquire)) break;
        pthread_mutex_lock(&g_idle_mu);
        if (atomic_load_explicit(&g_shutdown, memory_order_acquire)) {
            pthread_mutex_unlock(&g_idle_mu);
            break;
        }
        atomic_fetch_add_explicit(&g_idle_count, 1, memory_order_seq_cst);
        // Re-scan the queues while holding idle_mu. This replaces a global
        // per-job queued counter on the hot path; a spawn before this scan
        // either increments idle_count (and wakes us) or is visible through
        // the seq_cst deque bottom/global queue publication.
        int have_work = 0;
        int nworkers = atomic_load_explicit(&g_pool.worker_count, memory_order_acquire);
        for (int i = 0; i < nworkers; i++) {
            FluxWorker *w = &g_pool.workers[i];
            uint64_t t = atomic_load_explicit(&w->top, memory_order_seq_cst);
            uint64_t b = atomic_load_explicit(&w->bottom, memory_order_seq_cst);
            if (t < b) { have_work = 1; break; }
        }
        if (!have_work) {
            have_work = atomic_load_explicit(&g_global_queued, memory_order_seq_cst) > 0;
        }
        if (!have_work &&
            atomic_load_explicit(&g_par_fast_busy, memory_order_seq_cst) &&
            atomic_load_explicit(&g_par_fast_gen, memory_order_seq_cst) != self->par_fast_gen) {
            have_work = 1;
        }
        if (have_work) {
            atomic_fetch_sub_explicit(&g_idle_count, 1, memory_order_seq_cst);
            pthread_mutex_unlock(&g_idle_mu);
            continue;
        }
        int64_t idle_t0 = __flux_prof_task_idle ? __flux_time_ns() : 0;
        pthread_cond_wait(&g_idle_cv, &g_idle_mu);
        if (idle_t0) {
            int64_t idt = __flux_time_ns() - idle_t0;
            if (idt > 0) __flux_prof_task_idle((uint64_t)idt);
        }
        atomic_fetch_sub_explicit(&g_idle_count, 1, memory_order_seq_cst);
        pthread_mutex_unlock(&g_idle_mu);
    }
    flush_tls_job_cache();
    tls_worker = NULL;
    return NULL;
}

#ifdef __linux__
static void maybe_pin_worker(int index) {
    const char *aff = getenv("FLUX_AFFINITY");
    if (!aff || atoi(aff) == 0) return;
    long cpus = sysconf(_SC_NPROCESSORS_ONLN);
    if (cpus <= 0) return;
    cpu_set_t set;
    CPU_ZERO(&set);
    CPU_SET(index % (int)cpus, &set);
    (void)pthread_setaffinity_np(pthread_self(), sizeof(set), &set);
}
#endif

static void pool_init(void) {
    if (atomic_load_explicit(&g_pool.initialized, memory_order_acquire)) return;
    pthread_mutex_lock(&g_pool_init_mu);
    if (atomic_load_explicit(&g_pool.initialized, memory_order_relaxed)) {
        pthread_mutex_unlock(&g_pool_init_mu);
        return;
    }
    g_pool.global_head = NULL;
    g_pool.global_tail = NULL;
    atomic_store_explicit(&g_pool.worker_count, 0, memory_order_release);
    atomic_store_explicit(&g_global_queued, 0, memory_order_seq_cst);
    atomic_store_explicit(&g_idle_count, 0, memory_order_seq_cst);
    atomic_store_explicit(&g_shutdown, 0, memory_order_seq_cst);

    long n = sysconf(_SC_NPROCESSORS_ONLN);
    const char *env = getenv("FLUX_THREADS");
    if (env && atoi(env) > 0) n = atoi(env);
    if (n < 1) n = 1;
    if (n > FLUX_MAX_WORKERS) n = FLUX_MAX_WORKERS;
    int attempted = (int)n;
    int started = 0;
    // Initialise every slot before publishing the worker count so workers can
    // start immediately without spinning on a global ready flag.
    for (int i = 0; i < attempted; i++) {
        FluxWorker *w = &g_pool.workers[i];
        atomic_init(&w->top, 0);
        atomic_init(&w->bottom, 0);
        w->index = i;
        w->rng = (uint64_t)i * 0x9e3779b97f4a7c15ULL + 1u;
        w->spawn_tick = 0;
        w->par_fast_gen = 0;
    }
    atomic_store_explicit(&g_pool.worker_count, attempted, memory_order_release);
    for (int i = 0; i < attempted; i++) {
        FluxWorker *w = &g_pool.workers[i];
        pthread_attr_t attr;
        pthread_attr_init(&attr);
        pthread_attr_setstacksize(&attr, 512 * 1024);
#ifdef FLUX_RUNTIME_TEST
        int force_fail = (g_test_fail_create_after >= 0 && i >= g_test_fail_create_after);
#else
        int force_fail = 0;
#endif
        int rc = force_fail ? EAGAIN : pthread_create(&w->thread, &attr, worker_main, w);
        pthread_attr_destroy(&attr);
        if (rc != 0) {
            fprintf(stderr, "FLUX: failed to create worker thread: %s\n", strerror(rc));
            break;
        }
        started++;
    }
    atomic_store_explicit(&g_pool.worker_count, started, memory_order_release);
    atomic_store_explicit(&g_pool.initialized, 1, memory_order_release);
    pthread_mutex_unlock(&g_pool_init_mu);
}

void *__flux_task_spawn_ex(void *entry_ptr, const void *args, uint64_t args_size, uint64_t result_size,
                           void *args_drop, void *result_drop) {
    if (__flux_prof_task_spawn) __flux_prof_task_spawn(1);
    pool_init();
    FluxJob *job = job_create_ex(
        (FluxTaskEntry)entry_ptr, args, (size_t)args_size, (size_t)result_size,
        (FluxTaskDropFn)args_drop, (FluxTaskDropFn)result_drop);
    if (atomic_load_explicit(&g_pool.worker_count, memory_order_acquire) == 0) {
        execute_job(job);
        return job;
    }
    FluxWorker *self = tls_worker;
    if (self) {
        int depth = deque_push(self, job);
        if (!depth) {
            pthread_mutex_lock(&g_global_mu);
            global_push_locked(job);
            pthread_mutex_unlock(&g_global_mu);
        }
        self->spawn_tick++;
        // Waking sleepers on every spawn is costly when the same worker pops
        // and joins the child immediately. Wake eagerly for a real backlog or
        // the first child, then poll idle workers periodically.
        if (depth > 1) wake_idle(2);
        else if (self->spawn_tick <= 1u || (self->spawn_tick & 31u) == 0u) wake_idle(1);
    } else {
        pthread_mutex_lock(&g_global_mu);
        global_push_locked(job);
        pthread_mutex_unlock(&g_global_mu);
        wake_idle(1);
    }
    return job;
}

void *__flux_task_spawn(void *entry_ptr, const void *args, uint64_t args_size, uint64_t result_size) {
    return __flux_task_spawn_ex(entry_ptr, args, args_size, result_size, NULL, NULL);
}

void __flux_task_join(void *handle, void *result_out) {
    join_job((FluxJob *)handle, result_out);
}

void __flux_task_drop(void *handle) {
    FluxJob *job = (FluxJob *)handle;
    if (!job) return;
    // A dropped handle cancels a pending job (the worker skips it and runs its
    // argument destructors) and waits for a running job. Any unclaimed result
    // is destroyed by job_release.
    atomic_store_explicit(&job->cancelled, 1, memory_order_release);
    join_job(job, NULL);
}

void __flux_task_cancel(void *handle) {
    __flux_task_drop(handle);
}

uint64_t __flux_threads(void) {
    pool_init();
    return (uint64_t)g_pool.worker_count;
}

void __flux_pool_shutdown(void) {
    pthread_mutex_lock(&g_pool_init_mu);
    if (!atomic_load_explicit(&g_pool.initialized, memory_order_relaxed)) {
        pthread_mutex_unlock(&g_pool_init_mu);
        return;
    }
    if (tls_worker) {
        pthread_mutex_unlock(&g_pool_init_mu);
        __flux_panic("cannot shut down the worker pool from inside a worker");
    }
    atomic_store_explicit(&g_shutdown, 1, memory_order_release);
    pthread_mutex_lock(&g_idle_mu);
    pthread_cond_broadcast(&g_idle_cv);
    pthread_mutex_unlock(&g_idle_mu);
    for (int i = 0; i < g_pool.worker_count; i++) {
        pthread_join(g_pool.workers[i].thread, NULL);
    }
    atomic_store_explicit(&g_pool.worker_count, 0, memory_order_release);
    atomic_store_explicit(&g_pool.initialized, 0, memory_order_release);
    g_pool.global_head = NULL;
    g_pool.global_tail = NULL;
    atomic_store_explicit(&g_global_queued, 0, memory_order_seq_cst);
    atomic_store_explicit(&g_idle_count, 0, memory_order_seq_cst);
    flush_tls_job_cache();
    pthread_mutex_unlock(&g_pool_init_mu);
}

// ---------------------------------------------------------------------------
// Runtime parallel helpers (native loops and parallel collection builtins)
// ---------------------------------------------------------------------------

typedef struct FluxParOp {
    unsigned char *dst;
    const unsigned char *a;
    const unsigned char *b;
    uint64_t op;
    uint64_t scalar;
    int is_map2;
} FluxParOp;

struct FluxParCtx {
    int fn_kind; // 0 = sum, 1 = map scalar, 2 = map two inputs, 3 = matmul, 4 = repeated maps
    int float_elems;
    uint64_t esz;
    uint64_t op;
    uint64_t scalar;
    const unsigned char *a;
    const unsigned char *b;
    unsigned char *dst;
    uint64_t start;
    uint64_t end;
    uint64_t chunk;
    uint64_t nchunks;
    uint64_t mat_n;
    _Atomic uint64_t next_chunk;
    uint64_t gen;
    _Atomic uint64_t done_chunks;
    _Atomic uint64_t total_sum;
    int rep_nops;
    uint64_t rep_count;
    FluxParOp rep_ops[2];
};

typedef struct FluxParTaskArgs {
    FluxParCtx *ctx;
} FluxParTaskArgs;

static int par_validate_range(uint64_t start_bits, uint64_t end_bits, uint64_t len, uint64_t flags, uint64_t *lo, uint64_t *hi) {
    int is_signed = (int)(flags & 1u);
    if (is_signed) {
        int64_t s = (int64_t)start_bits;
        int64_t e = (int64_t)end_bits;
        if (s >= e) return 0;
        if (s < 0 || (uint64_t)s >= len) __flux_bounds_fail((uint64_t)s, len);
        if ((uint64_t)e > len) __flux_bounds_fail(len, len);
        *lo = (uint64_t)s;
        *hi = (uint64_t)e;
        return 1;
    }
    if (start_bits >= end_bits) return 0;
    if (start_bits >= len) __flux_bounds_fail(start_bits, len);
    if (end_bits > len) __flux_bounds_fail(len, len);
    *lo = start_bits;
    *hi = end_bits;
    return 1;
}

static uint64_t par_sum_range(const FluxParCtx *ctx, uint64_t lo, uint64_t hi) {
    uint64_t sum = 0;
    if (ctx->esz == 8) {
        const uint64_t *p = (const uint64_t *)ctx->a;
        for (uint64_t i = lo; i < hi; i++) sum += p[i];
    } else {
        const uint32_t *p = (const uint32_t *)ctx->a;
        for (uint64_t i = lo; i < hi; i++) sum += p[i];
    }
    return sum;
}

// The operation is selected outside the element loop so the compiler sees a
// simple vectorisable loop for every arithmetic operation.
static void par_map_scalar_apply(uint64_t esz, int float_elems, uint64_t op, uint64_t scalar,
                                 unsigned char *dst_bytes, const unsigned char *src_bytes,
                                 uint64_t lo, uint64_t hi) {
        if (float_elems) {
        if (esz == 8) {
            double *dst = (double *)dst_bytes;
            const double *src = (const double *)src_bytes;
            double s;
            memcpy(&s, &scalar, 8);
            switch (op) {
                case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] + s; break;
                case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] - s; break;
                case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] * s; break;
                default: for (uint64_t i = lo; i < hi; i++) dst[i] = s; break;
            }
        } else {
            float *dst = (float *)dst_bytes;
            const float *src = (const float *)src_bytes;
            uint32_t sb = (uint32_t)scalar;
            float s;
            memcpy(&s, &sb, 4);
            switch (op) {
                case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] + s; break;
                case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] - s; break;
                case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] * s; break;
                default: for (uint64_t i = lo; i < hi; i++) dst[i] = s; break;
            }
        }
        return;
    }
    if (esz == 8) {
        uint64_t *dst = (uint64_t *)dst_bytes;
        const uint64_t *src = (const uint64_t *)src_bytes;
        switch (op) {
            case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] + scalar; break;
            case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] - scalar; break;
            case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] * scalar; break;
            case 3: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] & scalar; break;
            case 4: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] | scalar; break;
            case 5: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] ^ scalar; break;
            default: for (uint64_t i = lo; i < hi; i++) dst[i] = scalar; break;
        }
    } else {
        uint32_t *dst = (uint32_t *)dst_bytes;
        const uint32_t *src = (const uint32_t *)src_bytes;
        uint32_t s = (uint32_t)scalar;
        switch (op) {
            case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] + s; break;
            case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] - s; break;
            case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] * s; break;
            case 3: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] & s; break;
            case 4: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] | s; break;
            case 5: for (uint64_t i = lo; i < hi; i++) dst[i] = src[i] ^ s; break;
            default: for (uint64_t i = lo; i < hi; i++) dst[i] = s; break;
        }
    }
}

static void par_map_range(const FluxParCtx *ctx, uint64_t lo, uint64_t hi) {
    par_map_scalar_apply(ctx->esz, ctx->float_elems, ctx->op, ctx->scalar, ctx->dst, ctx->a, lo, hi);
}

static void par_map2_apply(uint64_t esz, int float_elems, uint64_t op,
                           unsigned char *dst_bytes, const unsigned char *a_bytes,
                           const unsigned char *b_bytes, uint64_t lo, uint64_t hi) {
    if (float_elems) {
        if (esz == 8) {
            double *dst = (double *)dst_bytes;
            const double *a = (const double *)a_bytes;
            const double *b = (const double *)b_bytes;
            switch (op) {
                case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] + b[i]; break;
                case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] - b[i]; break;
                case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] * b[i]; break;
                default: for (uint64_t i = lo; i < hi; i++) dst[i] = b[i]; break;
            }
        } else {
            float *dst = (float *)dst_bytes;
            const float *a = (const float *)a_bytes;
            const float *b = (const float *)b_bytes;
            switch (op) {
                case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] + b[i]; break;
                case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] - b[i]; break;
                case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] * b[i]; break;
                default: for (uint64_t i = lo; i < hi; i++) dst[i] = b[i]; break;
            }
        }
        return;
    }
    if (esz == 8) {
        uint64_t *dst = (uint64_t *)dst_bytes;
        const uint64_t *a = (const uint64_t *)a_bytes;
        const uint64_t *b = (const uint64_t *)b_bytes;
        switch (op) {
            case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] + b[i]; break;
            case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] - b[i]; break;
            case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] * b[i]; break;
            case 3: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] & b[i]; break;
            case 4: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] | b[i]; break;
            case 5: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] ^ b[i]; break;
            default: for (uint64_t i = lo; i < hi; i++) dst[i] = b[i]; break;
        }
    } else {
        uint32_t *dst = (uint32_t *)dst_bytes;
        const uint32_t *a = (const uint32_t *)a_bytes;
        const uint32_t *b = (const uint32_t *)b_bytes;
        switch (op) {
            case 0: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] + b[i]; break;
            case 1: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] - b[i]; break;
            case 2: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] * b[i]; break;
            case 3: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] & b[i]; break;
            case 4: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] | b[i]; break;
            case 5: for (uint64_t i = lo; i < hi; i++) dst[i] = a[i] ^ b[i]; break;
            default: for (uint64_t i = lo; i < hi; i++) dst[i] = b[i]; break;
        }
    }
}

static void par_map2_range(const FluxParCtx *ctx, uint64_t lo, uint64_t hi) {
    par_map2_apply(ctx->esz, ctx->float_elems, ctx->op, ctx->dst, ctx->a, ctx->b, lo, hi);
}

static void par_matmul_rows(const FluxParCtx *ctx, uint64_t lo, uint64_t hi) {
    const uint64_t n = ctx->mat_n;
    double *c = (double *)ctx->dst;
    const double *a = (const double *)ctx->a;
    const double *b = (const double *)ctx->b;
    for (uint64_t i = lo; i < hi; i++) {
        double *crow = c + i * n;
        const double *arow = a + i * n;
        for (uint64_t j = 0; j < n; j++) crow[j] = 0.0;
        for (uint64_t k = 0; k < n; k++) {
            double aik = arow[k];
            const double *brow = b + k * n;
            for (uint64_t j = 0; j < n; j++) crow[j] += aik * brow[j];
        }
    }
}

static uint64_t par_process_range(FluxParCtx *ctx, uint64_t lo, uint64_t hi) {
    switch (ctx->fn_kind) {
        case 0:
            return par_sum_range(ctx, lo, hi);
        case 1:
            par_map_range(ctx, lo, hi);
            return 0;
        case 2:
            par_map2_range(ctx, lo, hi);
            return 0;
        case 4:
            for (uint64_t r = 0; r < ctx->rep_count; r++) {
                for (int k = 0; k < ctx->rep_nops; k++) {
                    const FluxParOp *op = &ctx->rep_ops[k];
                    if (op->is_map2) {
                        par_map2_apply(ctx->esz, ctx->float_elems, op->op, op->dst, op->a, op->b, lo, hi);
                    } else {
                        par_map_scalar_apply(ctx->esz, ctx->float_elems, op->op, op->scalar, op->dst, op->a, lo, hi);
                    }
                }
            }
            return 0;
        default:
            par_matmul_rows(ctx, lo, hi);
            return 0;
    }
}

static uint64_t par_fast_process(FluxParCtx *ctx) {
    uint64_t acc = 0;
    for (;;) {
        uint64_t c = atomic_fetch_add_explicit(&ctx->next_chunk, 1, memory_order_relaxed);
        if (c >= ctx->nchunks) break;
        uint64_t lo = ctx->start + c * ctx->chunk;
        uint64_t hi = lo + ctx->chunk;
        if (hi > ctx->end) hi = ctx->end;
        acc += par_process_range(ctx, lo, hi);
        atomic_fetch_add_explicit(&ctx->done_chunks, 1, memory_order_release);
    }
    return acc;
}

static void par_fast_worker_poll(FluxWorker *self) {
    if (!atomic_load_explicit(&g_par_fast_busy, memory_order_acquire)) return;
    uint64_t gen = atomic_load_explicit(&g_par_fast_gen, memory_order_acquire);
    if (gen == self->par_fast_gen) return;
    atomic_fetch_add_explicit(&g_par_fast_readers, 1, memory_order_seq_cst);
    FluxParCtx *ctx = atomic_load_explicit(&g_par_fast_ctx, memory_order_seq_cst);
    if (ctx) {
        uint64_t acc = par_fast_process(ctx);
        if (acc) atomic_fetch_add_explicit(&ctx->total_sum, acc, memory_order_relaxed);
        self->par_fast_gen = ctx->gen;
    } else {
        self->par_fast_gen = gen;
    }
    atomic_fetch_sub_explicit(&g_par_fast_readers, 1, memory_order_seq_cst);
    if (atomic_load_explicit(&g_par_fast_readers, memory_order_seq_cst) == 0) {
        pthread_mutex_lock(&g_par_fast_done_mu);
        pthread_cond_signal(&g_par_fast_done_cv);
        pthread_mutex_unlock(&g_par_fast_done_mu);
    }
}

static void par_task_entry(const void *args, void *result) {
    FluxParCtx *ctx = ((const FluxParTaskArgs *)args)->ctx;
    uint64_t acc = 0;
    for (;;) {
        uint64_t c = atomic_fetch_add_explicit(&ctx->next_chunk, 1, memory_order_relaxed);
        if (c >= ctx->nchunks) break;
        uint64_t lo = ctx->start + c * ctx->chunk;
        uint64_t hi = lo + ctx->chunk;
        if (hi > ctx->end) hi = ctx->end;
        acc += par_process_range(ctx, lo, hi);
    }
    if (result) memcpy(result, &acc, sizeof(acc));
}

static uint64_t par_run(FluxParCtx *ctx) {
    uint64_t count = ctx->end > ctx->start ? ctx->end - ctx->start : 0;
    if (count == 0) return 0;
    pool_init();
    if (ctx->fn_kind == 3) {
        if (g_pool.worker_count <= 1 || count < 64) {
            return par_process_range(ctx, ctx->start, ctx->end);
        }
        ctx->chunk = 4;
        ctx->nchunks = (count + ctx->chunk - 1u) / ctx->chunk;
    } else {
        if (g_pool.worker_count <= 1 || count < FLUX_PAR_MIN_ELEMS) {
            return par_process_range(ctx, ctx->start, ctx->end);
        }
        uint64_t target = (uint64_t)g_pool.worker_count * 8u;
        uint64_t chunk = (count + target - 1u) / target;
        if (chunk < FLUX_PAR_CHUNK_ELEMS) chunk = FLUX_PAR_CHUNK_ELEMS;
        ctx->chunk = chunk;
        ctx->nchunks = (count + chunk - 1u) / chunk;
    }
    atomic_init(&ctx->next_chunk, 0);
    atomic_init(&ctx->done_chunks, 0);
    atomic_init(&ctx->total_sum, 0);
    int ntasks = g_pool.worker_count;
    if ((uint64_t)ntasks > ctx->nchunks) ntasks = (int)ctx->nchunks;
    if (ntasks < 2) return par_process_range(ctx, ctx->start, ctx->end);

    int expected_busy = 0;
    if (atomic_compare_exchange_strong_explicit(
            &g_par_fast_busy, &expected_busy, 1,
            memory_order_acq_rel, memory_order_relaxed)) {
        ctx->gen = atomic_load_explicit(&g_par_fast_gen, memory_order_relaxed) + 1u;
        atomic_store_explicit(&g_par_fast_ctx, ctx, memory_order_release);
        atomic_store_explicit(&g_par_fast_gen, ctx->gen, memory_order_release);
        wake_idle(ntasks);
        uint64_t local = 0;
        if (tls_worker) {
            local = par_fast_process(ctx);
        } else {
            int need_help = 0;
            pthread_mutex_lock(&g_par_fast_done_mu);
            if (atomic_load_explicit(&g_par_fast_readers, memory_order_seq_cst) == 0 &&
                atomic_load_explicit(&ctx->done_chunks, memory_order_acquire) < ctx->nchunks) {
                struct timespec ts;
                clock_gettime(CLOCK_REALTIME, &ts);
                ts.tv_nsec += 200000L;
                if (ts.tv_nsec >= 1000000000L) {
                    ts.tv_sec++;
                    ts.tv_nsec -= 1000000000L;
                }
                pthread_cond_timedwait(&g_par_fast_done_cv, &g_par_fast_done_mu, &ts);
                if (atomic_load_explicit(&g_par_fast_readers, memory_order_seq_cst) == 0 &&
                    atomic_load_explicit(&ctx->done_chunks, memory_order_acquire) < ctx->nchunks) {
                    need_help = 1;
                }
            }
            pthread_mutex_unlock(&g_par_fast_done_mu);
            if (need_help) local = par_fast_process(ctx);
        }
        if (atomic_load_explicit(&ctx->done_chunks, memory_order_acquire) < ctx->nchunks ||
            atomic_load_explicit(&g_par_fast_readers, memory_order_seq_cst) != 0) {
            pthread_mutex_lock(&g_par_fast_done_mu);
            while (atomic_load_explicit(&ctx->done_chunks, memory_order_acquire) < ctx->nchunks ||
                   atomic_load_explicit(&g_par_fast_readers, memory_order_seq_cst) != 0) {
                pthread_cond_wait(&g_par_fast_done_cv, &g_par_fast_done_mu);
            }
            pthread_mutex_unlock(&g_par_fast_done_mu);
        }
        if (local) atomic_fetch_add_explicit(&ctx->total_sum, local, memory_order_relaxed);
        atomic_store_explicit(&g_par_fast_ctx, NULL, memory_order_seq_cst);
        if (atomic_load_explicit(&g_par_fast_readers, memory_order_seq_cst) != 0) {
            pthread_mutex_lock(&g_par_fast_done_mu);
            while (atomic_load_explicit(&g_par_fast_readers, memory_order_seq_cst) != 0) {
                pthread_cond_wait(&g_par_fast_done_cv, &g_par_fast_done_mu);
            }
            pthread_mutex_unlock(&g_par_fast_done_mu);
        }
        uint64_t total = atomic_load_explicit(&ctx->total_sum, memory_order_relaxed);
        atomic_store_explicit(&g_par_fast_busy, 0, memory_order_release);
        return total;
    }

    FluxJob *jobs[FLUX_MAX_WORKERS];
    for (int i = 0; i < ntasks; i++) {
        FluxParTaskArgs targs = { ctx };
        jobs[i] = job_create(par_task_entry, &targs, sizeof(targs), sizeof(uint64_t));
    }
    if (__flux_prof_task_spawn) __flux_prof_task_spawn((uint64_t)ntasks);
    pthread_mutex_lock(&g_global_mu);
    for (int i = 0; i < ntasks; i++) global_push_locked(jobs[i]);
    pthread_mutex_unlock(&g_global_mu);
    wake_idle(ntasks);

    uint64_t total = 0;
    for (int i = 0; i < ntasks; i++) {
        uint64_t part = 0;
        join_job(jobs[i], &part);
        total += part;
    }
    return total;
}

static uint64_t par_repeat_count(uint64_t start_bits, uint64_t end_bits, uint64_t flags) {
    if (flags & 1u) {
        int64_t s = (int64_t)start_bits;
        int64_t e = (int64_t)end_bits;
        if (s >= e) return 0;
        return (uint64_t)e - (uint64_t)s;
    }
    if (start_bits >= end_bits) return 0;
    return end_bits - start_bits;
}

uint64_t __flux_par_sum_range_repeat(const void *data, uint64_t start_bits, uint64_t end_bits,
                                     uint64_t len, uint64_t esz, uint64_t flags,
                                     uint64_t outer_start_bits, uint64_t outer_end_bits,
                                     uint64_t outer_flags) {
    uint64_t reps = par_repeat_count(outer_start_bits, outer_end_bits, outer_flags);
    if (reps == 0) return 0;
    uint64_t lo = 0, hi = 0;
    if (!par_validate_range(start_bits, end_bits, len, flags, &lo, &hi)) return 0;
    if (esz != 4 && esz != 8) __flux_panic("parallel sum supports 4-byte and 8-byte integers");
    FluxParCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.fn_kind = 0;
    ctx.esz = esz;
    ctx.a = (const unsigned char *)data;
    ctx.start = lo;
    ctx.end = hi;
    return par_run(&ctx) * reps;
}

void __flux_par_map_repeat(
    uint64_t op0_kind, void *op0_dst, uint64_t op0_dst_len, const void *op0_a, uint64_t op0_a_len,
    const void *op0_b, uint64_t op0_b_len, uint64_t op0_code, uint64_t op0_scalar,
    uint64_t op1_kind, void *op1_dst, uint64_t op1_dst_len, const void *op1_a, uint64_t op1_a_len,
    const void *op1_b, uint64_t op1_b_len, uint64_t op1_code, uint64_t op1_scalar,
    uint64_t esz, uint64_t float_elems,
    uint64_t start_bits, uint64_t end_bits, uint64_t flags,
    uint64_t outer_start_bits, uint64_t outer_end_bits, uint64_t outer_flags) {
    uint64_t reps = par_repeat_count(outer_start_bits, outer_end_bits, outer_flags);
    if (reps == 0) return;
    if (esz != 4 && esz != 8) __flux_panic("parallel map supports 4-byte and 8-byte elements");
    uint64_t lo = 0, hi = 0;
    int have_range = 0;
    int nops = 0;
    FluxParOp ops[2];
    struct { uint64_t kind; void *dst; uint64_t dst_len; const void *a; uint64_t a_len; const void *b; uint64_t b_len; uint64_t code; uint64_t scalar; } in[2] = {
        { op0_kind, op0_dst, op0_dst_len, op0_a, op0_a_len, op0_b, op0_b_len, op0_code, op0_scalar },
        { op1_kind, op1_dst, op1_dst_len, op1_a, op1_a_len, op1_b, op1_b_len, op1_code, op1_scalar },
    };
    for (int i = 0; i < 2; i++) {
        if (in[i].kind > 1) continue;
        uint64_t dlo = 0, dhi = 0;
        if (!par_validate_range(start_bits, end_bits, in[i].dst_len, flags, &dlo, &dhi)) return;
        if (!have_range) { lo = dlo; hi = dhi; have_range = 1; }
        if (in[i].kind == 0) {
            if (in[i].code != 6) {
                uint64_t slo = 0, shi = 0;
                if (!par_validate_range(start_bits, end_bits, in[i].a_len, flags, &slo, &shi)) return;
            }
        } else {
            uint64_t alo = 0, ahi = 0, blo = 0, bhi = 0;
            if (!par_validate_range(start_bits, end_bits, in[i].a_len, flags, &alo, &ahi)) return;
            if (!par_validate_range(start_bits, end_bits, in[i].b_len, flags, &blo, &bhi)) return;
        }
        FluxParOp *op = &ops[nops++];
        op->dst = (unsigned char *)in[i].dst;
        op->a = (const unsigned char *)in[i].a;
        op->b = (const unsigned char *)in[i].b;
        op->op = in[i].code;
        op->scalar = in[i].scalar;
        op->is_map2 = in[i].kind == 1;
    }
    if (!have_range || nops == 0) return;
    FluxParCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.fn_kind = 4;
    ctx.float_elems = (int)float_elems;
    ctx.esz = esz;
    ctx.start = lo;
    ctx.end = hi;
    ctx.rep_nops = nops;
    ctx.rep_count = reps;
    for (int i = 0; i < nops; i++) ctx.rep_ops[i] = ops[i];
    (void)par_run(&ctx);
}

uint64_t __flux_par_sum_range(const void *data, uint64_t start_bits, uint64_t end_bits,
                              uint64_t len, uint64_t esz, uint64_t flags) {
    uint64_t lo = 0, hi = 0;
    if (!par_validate_range(start_bits, end_bits, len, flags, &lo, &hi)) return 0;
    if (esz != 4 && esz != 8) __flux_panic("parallel sum supports 4-byte and 8-byte integers");
    FluxParCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.fn_kind = 0;
    ctx.esz = esz;
    ctx.a = (const unsigned char *)data;
    ctx.start = lo;
    ctx.end = hi;
    return par_run(&ctx);
}

uint64_t __flux_par_sum_whole(const void *data, uint64_t len, uint64_t esz) {
    return __flux_par_sum_range(data, 0, len, len, esz, 0);
}

void __flux_par_map_scalar(void *dst, uint64_t dst_len, const void *src, uint64_t src_len,
                           uint64_t start_bits, uint64_t end_bits, uint64_t esz,
                           uint64_t float_elems, uint64_t op, uint64_t scalar, uint64_t flags) {
    uint64_t lo = 0, hi = 0;
    if (!par_validate_range(start_bits, end_bits, dst_len, flags, &lo, &hi)) return;
    if (op != 6) {
        uint64_t slo = 0, shi = 0;
        if (!par_validate_range(start_bits, end_bits, src_len, flags, &slo, &shi)) return;
    }
    if (esz != 4 && esz != 8) __flux_panic("parallel map supports 4-byte and 8-byte elements");
    FluxParCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.fn_kind = 1;
    ctx.float_elems = (int)float_elems;
    ctx.esz = esz;
    ctx.op = op;
    ctx.scalar = scalar;
    ctx.a = (const unsigned char *)src;
    ctx.dst = (unsigned char *)dst;
    ctx.start = lo;
    ctx.end = hi;
    (void)par_run(&ctx);
}

void __flux_par_map2(void *dst, uint64_t dst_len, const void *a, uint64_t a_len,
                     const void *b, uint64_t b_len, uint64_t start_bits, uint64_t end_bits,
                     uint64_t esz, uint64_t float_elems, uint64_t op, uint64_t flags) {
    uint64_t lo = 0, hi = 0;
    if (!par_validate_range(start_bits, end_bits, dst_len, flags, &lo, &hi)) return;
    uint64_t alo = 0, ahi = 0, blo = 0, bhi = 0;
    if (!par_validate_range(start_bits, end_bits, a_len, flags, &alo, &ahi)) return;
    if (!par_validate_range(start_bits, end_bits, b_len, flags, &blo, &bhi)) return;
    if (esz != 4 && esz != 8) __flux_panic("parallel map supports 4-byte and 8-byte elements");
    FluxParCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.fn_kind = 2;
    ctx.float_elems = (int)float_elems;
    ctx.esz = esz;
    ctx.op = op;
    ctx.a = (const unsigned char *)a;
    ctx.b = (const unsigned char *)b;
    ctx.dst = (unsigned char *)dst;
    ctx.start = lo;
    ctx.end = hi;
    (void)par_run(&ctx);
}

void __flux_par_scale_whole(void *data, uint64_t len, uint64_t esz, uint64_t float_elems, uint64_t scalar) {
    __flux_par_map_scalar(data, len, data, len, 0, len, esz, float_elems, 2, scalar, 0);
}

void __flux_par_fill_whole(void *data, uint64_t len, uint64_t esz, uint64_t float_elems, uint64_t scalar) {
    __flux_par_map_scalar(data, len, NULL, len, 0, len, esz, float_elems, 6, scalar, 0);
}

void __flux_par_add_collections(void *dst, uint64_t dst_len, const void *a, uint64_t a_len,
                                const void *b, uint64_t b_len, uint64_t esz, uint64_t float_elems) {
    if (dst_len != a_len || dst_len != b_len) {
        __flux_panic("parallel collection length mismatch");
    }
    __flux_par_map2(dst, dst_len, a, a_len, b, b_len, 0, dst_len, esz, float_elems, 0, 0);
}

void __flux_par_matmul(void *c, uint64_t c_len, const void *a, uint64_t a_len,
                       const void *b, uint64_t b_len, uint64_t n) {
    if (n == 0) return;
    if (n > UINT64_MAX / n) __flux_panic("parallel matrix size overflow");
    uint64_t total = n * n;
    if (c_len != total || a_len != total || b_len != total) {
        __flux_panic("parallel matrix length mismatch (expected n*n elements)");
    }
    FluxParCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.fn_kind = 3;
    ctx.float_elems = 1;
    ctx.esz = 8;
    ctx.a = (const unsigned char *)a;
    ctx.b = (const unsigned char *)b;
    ctx.dst = (unsigned char *)c;
    ctx.start = 0;
    ctx.end = n;
    ctx.mat_n = n;
    (void)par_run(&ctx);
}

// ---------------------------------------------------------------------------
// Bounded MPMC channels and completion events
// ---------------------------------------------------------------------------

#define FLUX_MAX_CHANNELS 64
#define CH_ACTIVE (1ULL << 31)
#define CH_REFS_MASK (CH_ACTIVE - 1ULL)

// The channel table lock is used only when a slot is created or reclaimed.
// Send/recv validate the handle and take a reference with one atomic CAS on
// the slot state, so the common path does not touch a process-wide lock.
typedef struct FluxChannel {
    _Alignas(FLUX_CACHELINE) _Atomic uint64_t state;
    _Atomic uint64_t pad[7];
    int closed;
    int64_t *buf;
    uint64_t cap;
    uint64_t head;
    uint64_t tail;
    uint64_t count;
    pthread_mutex_t mu;
    pthread_cond_t not_empty;
    pthread_cond_t not_full;
} FluxChannel;

static pthread_mutex_t g_channel_table_mu = PTHREAD_MUTEX_INITIALIZER;
static FluxChannel g_channels[FLUX_MAX_CHANNELS];

static uint64_t channel_handle(int slot, uint32_t gen) {
    return ((uint64_t)gen << 16) | (uint64_t)(slot + 1u);
}

static FluxChannel *channel_acquire(uint64_t handle) {
    uint64_t slot_plus = handle & 0xffffu;
    uint64_t want_gen = (handle >> 16) & 0xffffffffULL;
    if (slot_plus == 0 || slot_plus > FLUX_MAX_CHANNELS) {
        __flux_panic("invalid channel handle");
    }
    FluxChannel *ch = &g_channels[slot_plus - 1u];
    for (;;) {
        uint64_t s = atomic_load_explicit(&ch->state, memory_order_acquire);
        if ((s & CH_ACTIVE) == 0 || (s >> 32) != want_gen ||
            (s & CH_REFS_MASK) == CH_REFS_MASK) {
            __flux_panic("invalid or closed channel handle");
        }
        if (atomic_compare_exchange_weak_explicit(
                &ch->state, &s, s + 1u,
                memory_order_acq_rel, memory_order_acquire)) {
            return ch;
        }
    }
}

static void channel_release(FluxChannel *ch) {
    uint64_t s = atomic_fetch_sub_explicit(&ch->state, 1u, memory_order_acq_rel);
    if ((s & CH_ACTIVE) == 0 && (s & CH_REFS_MASK) == 1u) {
        // Last reference to a closed channel: reclaim resources. The table
        // lock serialises this with a future create on the same slot; buf is
        // set to NULL last so a creator never observes half-freed state.
        pthread_mutex_lock(&g_channel_table_mu);
        uint64_t cur = atomic_load_explicit(&ch->state, memory_order_acquire);
        if ((cur & CH_ACTIVE) == 0 && (cur & CH_REFS_MASK) == 0 && ch->buf) {
            pthread_cond_destroy(&ch->not_empty);
            pthread_cond_destroy(&ch->not_full);
            pthread_mutex_destroy(&ch->mu);
            free(ch->buf);
            ch->buf = NULL;
        }
        pthread_mutex_unlock(&g_channel_table_mu);
    }
}

uint64_t __flux_channel_new(uint64_t capacity) {
    if (capacity == 0) __flux_panic("channel capacity must be at least 1");
    if (capacity > UINT64_MAX / sizeof(int64_t)) __flux_panic("channel capacity overflow");
    int64_t *buf = (int64_t *)malloc((size_t)capacity * sizeof(int64_t));
    if (!buf) __flux_panic("out of memory for channel");
    pthread_mutex_lock(&g_channel_table_mu);
    int slot = -1;
    for (int i = 0; i < FLUX_MAX_CHANNELS; i++) {
        FluxChannel *c = &g_channels[i];
        uint64_t s = atomic_load_explicit(&c->state, memory_order_acquire);
        if (c->buf == NULL && (s & CH_ACTIVE) == 0 && (s & CH_REFS_MASK) == 0) {
            slot = i;
            break;
        }
    }
    if (slot < 0) {
        pthread_mutex_unlock(&g_channel_table_mu);
        free(buf);
        __flux_panic("too many channels");
    }
    FluxChannel *ch = &g_channels[slot];
    uint32_t gen = (uint32_t)(atomic_load_explicit(&ch->state, memory_order_relaxed) >> 32) + 1u;
    if (gen == 0) gen = 1;
    ch->closed = 0;
    ch->buf = buf;
    ch->cap = capacity;
    ch->head = 0;
    ch->tail = 0;
    ch->count = 0;
    pthread_mutex_init(&ch->mu, NULL);
    pthread_cond_init(&ch->not_empty, NULL);
    pthread_cond_init(&ch->not_full, NULL);
    atomic_store_explicit(&ch->state, ((uint64_t)gen << 32) | CH_ACTIVE, memory_order_release);
    uint64_t handle = channel_handle(slot, gen);
    pthread_mutex_unlock(&g_channel_table_mu);
    return handle;
}

void __flux_channel_send(uint64_t handle, int64_t value) {
    FluxChannel *ch = channel_acquire(handle);
    pthread_mutex_lock(&ch->mu);
    while (ch->count == ch->cap && !ch->closed) {
        pthread_cond_wait(&ch->not_full, &ch->mu);
    }
    if (ch->closed) {
        pthread_mutex_unlock(&ch->mu);
        channel_release(ch);
        __flux_panic("channel is closed");
    }
    ch->buf[ch->tail] = value;
    ch->tail = (ch->tail + 1u) % ch->cap;
    ch->count++;
    pthread_cond_signal(&ch->not_empty);
    pthread_mutex_unlock(&ch->mu);
    channel_release(ch);
}

int64_t __flux_channel_recv(uint64_t handle) {
    FluxChannel *ch = channel_acquire(handle);
    pthread_mutex_lock(&ch->mu);
    if (ch->closed) {
        pthread_mutex_unlock(&ch->mu);
        channel_release(ch);
        __flux_panic("channel is closed");
    }
    while (ch->count == 0 && !ch->closed) {
        pthread_cond_wait(&ch->not_empty, &ch->mu);
    }
    if (ch->closed) {
        pthread_mutex_unlock(&ch->mu);
        channel_release(ch);
        __flux_panic("channel is closed");
    }
    int64_t value = ch->buf[ch->head];
    ch->head = (ch->head + 1u) % ch->cap;
    ch->count--;
    pthread_cond_signal(&ch->not_full);
    pthread_mutex_unlock(&ch->mu);
    channel_release(ch);
    return value;
}

void __flux_channel_close(uint64_t handle) {
    FluxChannel *ch = channel_acquire(handle);
    pthread_mutex_lock(&ch->mu);
    ch->closed = 1;
    pthread_cond_broadcast(&ch->not_empty);
    pthread_cond_broadcast(&ch->not_full);
    pthread_mutex_unlock(&ch->mu);
    for (;;) {
        uint64_t s = atomic_load_explicit(&ch->state, memory_order_acquire);
        if ((s & CH_ACTIVE) == 0) break;
        if (atomic_compare_exchange_weak_explicit(
                &ch->state, &s, s & ~(uint64_t)CH_ACTIVE,
                memory_order_acq_rel, memory_order_acquire)) break;
    }
    channel_release(ch);
}

// ---------------------------------------------------------------------------
// Completion events for future CPU/GPU task scheduling
// ---------------------------------------------------------------------------

typedef struct FluxCompletion {
    _Atomic int done;
} FluxCompletion;

void *__flux_completion_new(void) {
    FluxCompletion *c = (FluxCompletion *)malloc(sizeof(FluxCompletion));
    if (!c) __flux_panic("out of memory for completion event");
    atomic_init(&c->done, 0);
    return c;
}

void __flux_completion_signal(void *event) {
    FluxCompletion *c = (FluxCompletion *)event;
    if (!c) return;
    pthread_mutex_lock(&g_completion_mu);
    atomic_store_explicit(&c->done, 1, memory_order_release);
    pthread_cond_broadcast(&g_completion_cv);
    pthread_mutex_unlock(&g_completion_mu);
}

void __flux_completion_wait(void *event) {
    FluxCompletion *c = (FluxCompletion *)event;
    if (!c) return;
    if (atomic_load_explicit(&c->done, memory_order_acquire)) return;
    pthread_mutex_lock(&g_completion_mu);
    while (!atomic_load_explicit(&c->done, memory_order_acquire)) {
        pthread_cond_wait(&g_completion_cv, &g_completion_mu);
    }
    pthread_mutex_unlock(&g_completion_mu);
}

void __flux_completion_free(void *event) {
    free(event);
}

// ---------------------------------------------------------------------------
// Generic range-parallel helper used by the CPU/GPU workload scheduler
// ---------------------------------------------------------------------------

typedef struct FluxRangeCtx {
    void (*fn)(void *ctx, uint64_t lo, uint64_t hi);
    void *ctx;
    uint64_t count;
    uint64_t chunk;
    uint64_t nchunks;
    _Atomic uint64_t next_chunk;
} FluxRangeCtx;

typedef struct FluxRangeArgs {
    FluxRangeCtx *ctx;
} FluxRangeArgs;

static void range_task_entry(const void *args, void *result) {
    (void)result;
    FluxRangeCtx *ctx = ((const FluxRangeArgs *)args)->ctx;
    for (;;) {
        uint64_t c = atomic_fetch_add_explicit(&ctx->next_chunk, 1, memory_order_relaxed);
        if (c >= ctx->nchunks) break;
        uint64_t lo = c * ctx->chunk;
        uint64_t hi = lo + ctx->chunk;
        if (hi > ctx->count) hi = ctx->count;
        ctx->fn(ctx->ctx, lo, hi);
    }
}

// Splits [0, count) into chunks of at least min_chunk elements and runs the
// callback on the work-stealing pool. The caller participates via join_job,
// so this is safe from both host code and runtime worker tasks.
void __flux_rt_parallel_for(uint64_t count, uint64_t min_chunk,
                            void (*fn)(void *ctx, uint64_t lo, uint64_t hi), void *ctx) {
    if (count == 0 || !fn) return;
    if (min_chunk == 0) min_chunk = 65536u;
    if (min_chunk > count) min_chunk = count;
    pool_init();
    int nworkers = atomic_load_explicit(&g_pool.worker_count, memory_order_acquire);
    if (nworkers <= 1 || count < min_chunk * 2u) {
        fn(ctx, 0, count);
        return;
    }
    FluxRangeCtx rctx;
    rctx.fn = fn;
    rctx.ctx = ctx;
    rctx.count = count;
    rctx.chunk = min_chunk;
    rctx.nchunks = (count + min_chunk - 1u) / min_chunk;
    atomic_init(&rctx.next_chunk, 0);
    int ntasks = nworkers;
    if ((uint64_t)ntasks > rctx.nchunks) ntasks = (int)rctx.nchunks;
    if (ntasks < 2) {
        fn(ctx, 0, count);
        return;
    }
    FluxJob *jobs[FLUX_MAX_WORKERS];
    for (int i = 0; i < ntasks; i++) {
        FluxRangeArgs a = { &rctx };
        jobs[i] = job_create(range_task_entry, &a, sizeof(a), 0);
    }
    if (__flux_prof_task_spawn) __flux_prof_task_spawn((uint64_t)ntasks);
    pthread_mutex_lock(&g_global_mu);
    for (int i = 0; i < ntasks; i++) global_push_locked(jobs[i]);
    pthread_mutex_unlock(&g_global_mu);
    wake_idle(ntasks);
    for (int i = 0; i < ntasks; i++) join_job(jobs[i], NULL);
}
