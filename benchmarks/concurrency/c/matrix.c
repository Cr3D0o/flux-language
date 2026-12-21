#include "common.h"

typedef struct {
    int id;
    int threads;
    int n;
    const double *a;
    const double *b;
    double *c;
} Work;

static void *worker(void *arg) {
    Work *w = (Work *)arg;
    int n = w->n;
    for (int i = w->id; i < n; i += w->threads) {
        double *crow = w->c + (size_t)i * (size_t)n;
        const double *arow = w->a + (size_t)i * (size_t)n;
        for (int j = 0; j < n; j++) crow[j] = 0.0;
        for (int k = 0; k < n; k++) {
            double aik = arow[k];
            const double *brow = w->b + (size_t)k * (size_t)n;
            for (int j = 0; j < n; j++) crow[j] += aik * brow[j];
        }
    }
    return NULL;
}

int main(void) {
    int n = bench_small() ? 128 : 512;
    int nt = bench_threads();
    size_t total = (size_t)n * (size_t)n;
    double *a = (double *)malloc(total * sizeof(double));
    double *b = (double *)malloc(total * sizeof(double));
    double *c = (double *)calloc(total, sizeof(double));
    check_alloc(a); check_alloc(b); check_alloc(c);
    for (size_t i = 0; i < total; i++) {
        a[i] = (double)((int)((i * 17u + 3u) % 100u)) * 0.01;
        b[i] = (double)((int)((i * 31u + 7u) % 100u)) * 0.01;
    }
    pthread_t threads[32];
    Work works[32];
    if (nt > 32) nt = 32;
    for (int t = 0; t < nt; t++) {
        works[t].id = t;
        works[t].threads = nt;
        works[t].n = n;
        works[t].a = a;
        works[t].b = b;
        works[t].c = c;
        if (pthread_create(&threads[t], NULL, worker, &works[t]) != 0) return 1;
    }
    for (int t = 0; t < nt; t++) pthread_join(threads[t], NULL);
    printf("%lld\n", (long long)(c[0] * 1000000.0));
    printf("%lld\n", (long long)(c[total - 1] * 1000000.0));
    free(a); free(b); free(c);
    return 0;
}
