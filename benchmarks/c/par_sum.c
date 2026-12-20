#include <stdio.h>
#include <stdint.h>
#include <pthread.h>

typedef struct {
    int64_t seed;
    int64_t iters;
    int64_t result;
} Work;

static int64_t work(int64_t seed, int64_t iters) {
    int64_t x = seed;
    int64_t s = 0;
    int64_t i = 0;
    while (i < iters) {
        x = (x * 1103515245 + 12345) & 2147483647;
        s += x & 1023;
        i += 1;
    }
    return s;
}

static void *runner(void *arg) {
    Work *w = (Work *)arg;
    w->result = work(w->seed, w->iters);
    return NULL;
}

int main(void) {
    const int tasks = 8;
    int64_t iters = 4000000;
    pthread_t threads[8];
    Work works[8];
    for (int t = 0; t < tasks; t++) {
        works[t].seed = t + 1;
        works[t].iters = iters;
        works[t].result = 0;
        if (pthread_create(&threads[t], NULL, runner, &works[t]) != 0) return 1;
    }
    int64_t total = 0;
    for (int t = 0; t < tasks; t++) {
        pthread_join(threads[t], NULL);
        total += works[t].result;
    }
    printf("%lld\n", (long long)total);
    return 0;
}
