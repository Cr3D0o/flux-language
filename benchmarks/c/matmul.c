#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>

int main(void) {
    size_t n = 256;
    size_t total = n * n;
    double *a = (double *)malloc(total * sizeof(double));
    double *b = (double *)malloc(total * sizeof(double));
    double *c = (double *)calloc(total, sizeof(double));
    if (!a || !b || !c) return 1;
    for (size_t i = 0; i < total; i++) {
        a[i] = (double)((i * 17 + 3) % 100) * 0.01;
        b[i] = (double)((i * 31 + 7) % 100) * 0.01;
    }
    for (size_t i = 0; i < n; i++) {
        size_t row = i * n;
        for (size_t k = 0; k < n; k++) {
            double aik = a[row + k];
            size_t brow = k * n;
            for (size_t j = 0; j < n; j++) {
                c[row + j] += aik * b[brow + j];
            }
        }
    }
    int64_t chk = (int64_t)(c[0] * 1000000.0);
    printf("%lld\n", (long long)chk);
    free(a); free(b); free(c);
    return 0;
}
