#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    const size_t n = 192;
    const size_t total = n * n;
    float *a = (float *)malloc(total * sizeof(float));
    float *b = (float *)malloc(total * sizeof(float));
    float *c = (float *)calloc(total, sizeof(float));
    if (!a || !b || !c) return 1;
    for (size_t i = 0; i < total; i++) {
        a[i] = (float)((i * 17 + 3) % 100) * 0.01f;
        b[i] = (float)((i * 31 + 7) % 100) * 0.01f;
    }
    for (size_t i = 0; i < n; i++) {
        size_t row = i * n;
        for (size_t j = 0; j < n; j++) c[row + j] = 0.0f;
        for (size_t k = 0; k < n; k++) {
            float aik = a[row + k];
            size_t brow = k * n;
            for (size_t j = 0; j < n; j++) c[row + j] += aik * b[brow + j];
        }
    }
    printf("%lld\n", (long long)((double)c[0] * 100.0 + 0.5));
    printf("%lld\n", (long long)((double)c[total - 1] * 100.0 + 0.5));
    free(a);
    free(b);
    free(c);
    return 0;
}
