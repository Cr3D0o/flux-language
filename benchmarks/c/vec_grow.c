#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    size_t n = 4000000;
    int64_t *v = NULL;
    size_t len = 0, cap = 0;
    int64_t s = 0;
    for (size_t i = 0; i < n; i++) {
        int64_t x = (int64_t)i * 3 + 1;
        if (len == cap) {
            size_t nc = cap ? cap * 2 : 4;
            while (nc <= len) {
                if (nc > SIZE_MAX / 2) return 1;
                nc *= 2;
            }
            if (nc > SIZE_MAX / sizeof(int64_t)) return 1;
            int64_t *nv = (int64_t *)realloc(v, nc * sizeof(int64_t));
            if (!nv) return 1;
            v = nv;
            cap = nc;
        }
        v[len++] = x;
        s += x;
    }
    printf("%" PRId64 "\n", s);
    printf("%zu\n", len);
    free(v);
    return 0;
}
