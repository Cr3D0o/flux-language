#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>

int main(void) {
    size_t n = 5000000;
    int32_t *flags = (int32_t *)malloc(n * sizeof(int32_t));
    if (!flags) return 1;
    for (size_t i = 0; i < n; i++) flags[i] = 1;
    flags[0] = 0;
    flags[1] = 0;
    size_t p = 2;
    while (p * p < n) {
        if (flags[p] != 0) {
            size_t j = p * p;
            while (j < n) {
                flags[j] = 0;
                j += p;
            }
        }
        p++;
    }
    int64_t count = 0;
    for (size_t i = 0; i < n; i++) count += flags[i];
    printf("%lld\n", (long long)count);
    free(flags);
    return 0;
}
