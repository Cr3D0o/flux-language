/*
 * Process-wide allocation and copy tracker for the benchmarks.
 *
 * Build on macOS:
 *   clang -O2 -dynamiclib -fPIC -Wno-deprecated-declarations \
 *         benchmarks/mem_track.c -o benchmarks/build/libmemtrack.dylib
 * Run a binary with:
 *   DYLD_INSERT_LIBRARIES=.../libmemtrack.dylib MEMTRACK_OUT=/tmp/stats.json ./program
 *
 * The tracker interposes the libc allocation and copy entry points and records
 * counts plus bytes for one complete process run. It writes the stats when the
 * process exits (if MEMTRACK_OUT is set). It does not change program output.
 *
 * Notes:
 *  - Counts include process/runtime startup allocations before main().
 *  - realloc_moved_bytes counts bytes in buffers whose address changed during
 *    realloc (min(old_usable_size, new_size)); realloc that extends in place
 *    counts zero moved bytes.
 *  - copied_bytes counts explicit libc memcpy/memmove calls. Small copies that
 *    the compiler inlines into loads/stores are not visible here. A libc
 *    realloc that moves a block can call the interposed memmove, so
 *    realloc_moved_bytes may overlap copied_bytes; do not sum them.
 */
#define _GNU_SOURCE
#include <malloc/malloc.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static malloc_zone_t *mt_zone;
static _Atomic uint64_t n_alloc, n_realloc, n_free, n_memalign;
static _Atomic uint64_t bytes_alloc, bytes_realloc, bytes_moved;
static _Atomic uint64_t n_memcpy, n_memmove, bytes_copied;
static char out_path[512];
static int out_ready;

__attribute__((constructor)) static void mt_ctor(void) {
    mt_zone = malloc_default_zone();
    const char *e = getenv("MEMTRACK_OUT");
    if (e) {
        snprintf(out_path, sizeof(out_path), "%s", e);
        out_ready = 1;
    }
}

__attribute__((noinline)) void *mt_malloc(size_t n) {
    if (!mt_zone) mt_zone = malloc_default_zone();
    void *p = malloc_zone_malloc(mt_zone, n);
    atomic_fetch_add(&n_alloc, 1);
    atomic_fetch_add(&bytes_alloc, n);
    return p;
}

__attribute__((noinline)) void *mt_calloc(size_t a, size_t b) {
    if (!mt_zone) mt_zone = malloc_default_zone();
    void *p = malloc_zone_calloc(mt_zone, a, b);
    atomic_fetch_add(&n_alloc, 1);
    atomic_fetch_add(&bytes_alloc, a * b);
    return p;
}

__attribute__((noinline)) void *mt_realloc(void *ptr, size_t n) {
    if (!mt_zone) mt_zone = malloc_default_zone();
    size_t old = ptr ? malloc_size(ptr) : 0;
    void *p = malloc_zone_realloc(mt_zone, ptr, n);
    atomic_fetch_add(&n_realloc, 1);
    atomic_fetch_add(&bytes_realloc, n);
    if (p && p != ptr && old) {
        atomic_fetch_add(&bytes_moved, old < n ? old : n);
    }
    return p;
}

__attribute__((noinline)) void mt_free(void *p) {
    if (!mt_zone) mt_zone = malloc_default_zone();
    if (p) atomic_fetch_add(&n_free, 1);
    malloc_zone_free(mt_zone, p);
}

__attribute__((noinline)) int mt_posix_memalign(void **m, size_t align, size_t size) {
    if (!mt_zone) mt_zone = malloc_default_zone();
    if (!m) return 22;
    if (align < sizeof(void *)) align = sizeof(void *);
    void *p = malloc_zone_memalign(mt_zone, align, size);
    if (!p) return 12;
    *m = p;
    atomic_fetch_add(&n_memalign, 1);
    atomic_fetch_add(&bytes_alloc, size);
    return 0;
}

__attribute__((noinline, optnone)) void *mt_memcpy(void *dst, const void *src, size_t n) {
    atomic_fetch_add(&n_memcpy, 1);
    atomic_fetch_add(&bytes_copied, n);
    volatile unsigned char *d = (volatile unsigned char *)dst;
    const unsigned char *s = (const unsigned char *)src;
    for (size_t i = 0; i < n; i++) d[i] = s[i];
    return dst;
}

__attribute__((noinline, optnone)) void *mt_memmove(void *dst, const void *src, size_t n) {
    atomic_fetch_add(&n_memmove, 1);
    atomic_fetch_add(&bytes_copied, n);
    unsigned char *d = (unsigned char *)dst;
    const unsigned char *s = (const unsigned char *)src;
    if ((uintptr_t)d < (uintptr_t)s) {
        for (size_t i = 0; i < n; i++) d[i] = s[i];
    } else if ((uintptr_t)d > (uintptr_t)s) {
        for (size_t i = n; i > 0; i--) d[i - 1] = s[i - 1];
    }
    return dst;
}

__attribute__((destructor)) static void mt_fini(void) {
    if (!out_ready) return;
    uint64_t alloc_calls = atomic_load(&n_alloc) + atomic_load(&n_memalign);
    uint64_t realloc_calls = atomic_load(&n_realloc);
    uint64_t free_calls = atomic_load(&n_free);
    uint64_t memalign_calls = atomic_load(&n_memalign);
    uint64_t alloc_bytes = atomic_load(&bytes_alloc);
    uint64_t realloc_bytes = atomic_load(&bytes_realloc);
    uint64_t moved_bytes = atomic_load(&bytes_moved);
    uint64_t memcpy_calls = atomic_load(&n_memcpy);
    uint64_t memmove_calls = atomic_load(&n_memmove);
    uint64_t copied_bytes = atomic_load(&bytes_copied);
    out_ready = 0;
    FILE *f = fopen(out_path, "w");
    if (!f) return;
    fprintf(f,
            "{\"alloc_calls\":%llu,\"realloc_calls\":%llu,\"free_calls\":%llu,\"memalign_calls\":%llu,"
            "\"alloc_bytes\":%llu,\"realloc_bytes\":%llu,\"realloc_moved_bytes\":%llu,"
            "\"memcpy_calls\":%llu,\"memmove_calls\":%llu,\"copied_bytes\":%llu}\n",
            (unsigned long long)alloc_calls, (unsigned long long)realloc_calls,
            (unsigned long long)free_calls, (unsigned long long)memalign_calls,
            (unsigned long long)alloc_bytes, (unsigned long long)realloc_bytes,
            (unsigned long long)moved_bytes, (unsigned long long)memcpy_calls,
            (unsigned long long)memmove_calls, (unsigned long long)copied_bytes);
    fclose(f);
}

// Global function symbols are required so dyld resolves the interpose entries
// to the wrappers above. The table uses the __DATA,__interpose section format.
__asm__(
    ".section __DATA,__interpose\n"
    ".p2align 3\n"
    ".quad _mt_malloc\n.quad _malloc\n"
    ".quad _mt_calloc\n.quad _calloc\n"
    ".quad _mt_realloc\n.quad _realloc\n"
    ".quad _mt_free\n.quad _free\n"
    ".quad _mt_posix_memalign\n.quad _posix_memalign\n"
    ".quad _mt_memcpy\n.quad _memcpy\n"
    ".quad _mt_memmove\n.quad _memmove\n"
    ".previous\n");
