#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct {
    const double *xs;
    size_t start;
    size_t end;
    double sum;
    double dot;
} Arg;

static void *worker(void *vp) {
    Arg *a = (Arg *)vp;
    double sum = 0.0, dot = 0.0;
    for (size_t i = a->start; i < a->end; i++) {
        double v = a->xs[i];
        sum += v;
        dot += v * v;
    }
    a->sum = sum;
    a->dot = dot;
    return NULL;
}

int main(void) {
    const size_t n = 1000000;
    double *xs = (double *)malloc(n * sizeof(double));
    if (!xs) return 1;
    for (size_t i = 0; i < n; i++) xs[i] = (double)((i % 8) + 1);
    enum { T = 4 };
    pthread_t th[T];
    Arg args[T];
    for (int t = 0; t < T; t++) {
        args[t].xs = xs;
        args[t].start = n * (size_t)t / T;
        args[t].end = n * (size_t)(t + 1) / T;
        args[t].sum = 0.0;
        args[t].dot = 0.0;
        if (pthread_create(&th[t], NULL, worker, &args[t]) != 0) return 1;
    }
    double sum = 0.0, dot = 0.0;
    for (int t = 0; t < T; t++) {
        pthread_join(th[t], NULL);
        sum += args[t].sum;
        dot += args[t].dot;
    }
    printf("%lld\n", (long long)sum);
    printf("%lld\n", (long long)dot);
    free(xs);
    return 0;
}
