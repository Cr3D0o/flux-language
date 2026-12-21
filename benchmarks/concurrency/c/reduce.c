#include "common.h"

typedef struct {
    int id;
    int threads;
    size_t n;
    const int64_t *v;
    int reps;
    int64_t partial;
} Work;

static void *worker(void *arg) {
    Work *w = (Work *)arg;
    size_t lo = w->n * (size_t)w->id / (size_t)w->threads;
    size_t hi = w->n * (size_t)(w->id + 1) / (size_t)w->threads;
    int64_t sum = 0;
    for (int rep = 0; rep < w->reps; rep++) {
        for (size_t i = lo; i < hi; i++) sum += w->v[i];
    }
    w->partial = sum;
    return NULL;
}

int main(void) {
    size_t n = bench_small() ? 100000u : 8000000u;
    int reps = 16;
    int nt = bench_threads();
    int64_t *v = (int64_t *)malloc(n * sizeof(int64_t));
    check_alloc(v);
    for (size_t i = 0; i < n; i++) {
        v[i] = ((int64_t)i * 1103515245LL + 12345LL) & 1023LL;
    }
    pthread_t threads[32];
    Work works[32];
    for (int t = 0; t < nt; t++) {
        works[t].id = t;
        works[t].threads = nt;
        works[t].n = n;
        works[t].v = v;
        works[t].reps = reps;
        works[t].partial = 0;
        if (pthread_create(&threads[t], NULL, worker, &works[t]) != 0) return 1;
    }
    int64_t total = 0;
    for (int t = 0; t < nt; t++) {
        pthread_join(threads[t], NULL);
        total += works[t].partial;
    }
    printf("%lld\n", (long long)total);
    free(v);
    return 0;
}
