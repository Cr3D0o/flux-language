#include "common.h"

typedef struct {
    int id;
    int threads;
    size_t n;
    const double *a;
    const double *b;
    double *c;
} Work;

static void *worker(void *arg) {
    Work *w = (Work *)arg;
    size_t lo = w->n * (size_t)w->id / (size_t)w->threads;
    size_t hi = w->n * (size_t)(w->id + 1) / (size_t)w->threads;
    for (int pass = 0; pass < 4; pass++) {
        for (size_t i = lo; i < hi; i++) w->c[i] = w->a[i] * w->b[i];
        for (size_t i = lo; i < hi; i++) w->c[i] = w->c[i] + w->a[i];
    }
    return NULL;
}

int main(void) {
    size_t n = bench_small() ? 20000u : 2000000u;
    int nt = bench_threads();
    double *a = (double *)malloc(n * sizeof(double));
    double *b = (double *)malloc(n * sizeof(double));
    double *c = (double *)calloc(n, sizeof(double));
    check_alloc(a); check_alloc(b); check_alloc(c);
    for (size_t i = 0; i < n; i++) {
        a[i] = (double)((int)((i * 17u + 3u) % 100u)) * 0.01;
        b[i] = (double)((int)((i * 31u + 7u) % 100u)) * 0.01;
    }
    pthread_t threads[32];
    Work works[32];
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
    printf("%lld\n", (long long)(c[n - 1] * 1000000.0));
    free(a); free(b); free(c);
    return 0;
}
