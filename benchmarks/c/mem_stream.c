#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>

int main(void) {
    size_t n = 4000000;
    size_t passes = 10;
    double *a = (double *)malloc(n * sizeof(double));
    double *b = (double *)malloc(n * sizeof(double));
    double *c = (double *)calloc(n, sizeof(double));
    if (!a || !b || !c) return 1;
    for (size_t i = 0; i < n; i++) {
        a[i] = (double)(i % 1024) * 0.5;
        b[i] = 1.0;
    }
    for (size_t pass = 0; pass < passes; pass++) {
        for (size_t i = 0; i < n; i++) {
            c[i] += a[i] + b[i];
        }
    }
    printf("%lld\n", (long long)(int64_t)c[0]);
    printf("%lld\n", (long long)(int64_t)c[n - 1]);
    free(a);
    free(b);
    free(c);
    return 0;
}
