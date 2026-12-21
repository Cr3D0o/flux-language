#include "common.h"

typedef struct {
    int id;
    int threads;
    size_t n;
    double *v;
} Work;

static void *worker(void *arg) {
    Work *w = (Work *)arg;
    size_t lo = w->n * (size_t)w->id / (size_t)w->threads;
    size_t hi = w->n * (size_t)(w->id + 1) / (size_t)w->threads;
    for (int pass = 0; pass < 8; pass++) {
        for (size_t i = lo; i < hi; i++) w->v[i] *= 1.0001;
    }
    return NULL;
}

int main(void) {
    size_t n = bench_small() ? 100000u : 4000000u;
    int nt = bench_threads();
    double *v = (double *)malloc(n * sizeof(double));
    check_alloc(v);
    for (size_t i = 0; i < n; i++) v[i] = (double)(i % 1000u) * 0.001;
    pthread_t threads[32];
    Work works[32];
    for (int t = 0; t < nt; t++) {
        works[t].id = t;
        works[t].threads = nt;
        works[t].n = n;
        works[t].v = v;
        if (pthread_create(&threads[t], NULL, worker, &works[t]) != 0) return 1;
    }
    for (int t = 0; t < nt; t++) pthread_join(threads[t], NULL);
    printf("%lld\n", (long long)(v[0] * 1000000.0));
    printf("%lld\n", (long long)(v[n - 1] * 1000000.0));
    free(v);
    return 0;
}
