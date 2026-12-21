#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    const size_t iters = 500000;
    int64_t total = 0;
    for (size_t k = 0; k < iters; k++) {
        int64_t *v = (int64_t *)malloc(8 * sizeof(int64_t));
        if (!v) return 1;
        int64_t j = 0;
        while (j < 8) {
            v[j] = (int64_t)k + j;
            j++;
        }
        __asm__ __volatile__("" : : "r"(v) : "memory");
        total += v[0] + v[7];
        free(v);
    }
    printf("%" PRId64 "\n", total);
    return 0;
}
