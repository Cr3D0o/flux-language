#include "common.h"

typedef struct {
    int64_t seed;
    int small;
    int64_t value;
} ChildArg;

typedef struct {
    int64_t base;
    int64_t count;
    int small;
    int64_t value;
} BranchArg;

static int64_t child_work(int64_t seed, int small) {
    int64_t iters = small ? (50 + ((seed * 37) % 200)) : (500 + ((seed * 37) % 4000));
    int64_t x = seed;
    int64_t s = 0;
    for (int64_t i = 0; i < iters; i++) {
        x = (x * 1103515245LL + 12345LL) & 2147483647LL;
        s += x & 1023LL;
    }
    return s;
}

static void *child_thread(void *p) {
    ChildArg *a = (ChildArg *)p;
    a->value = child_work(a->seed, a->small);
    return NULL;
}

static void *branch_thread(void *p) {
    BranchArg *b = (BranchArg *)p;
    int64_t sum = 0;
    for (int64_t k = 0; k < b->count; k++) {
        ChildArg c = { b->base + k, b->small, 0 };
        pthread_t t;
        if (pthread_create(&t, NULL, child_thread, &c) != 0) return NULL;
        pthread_join(t, NULL);
        sum += c.value;
    }
    b->value = sum;
    return NULL;
}

int main(void) {
    int small = bench_small();
    int64_t count = small ? 16 : 128;
    BranchArg branches[8];
    pthread_t threads[8];
    for (int i = 0; i < 8; i++) {
        branches[i].base = 1 + i * 1000;
        branches[i].count = count;
        branches[i].small = small;
        branches[i].value = 0;
        if (pthread_create(&threads[i], NULL, branch_thread, &branches[i]) != 0) return 1;
    }
    int64_t total = 0;
    for (int i = 0; i < 8; i++) {
        pthread_join(threads[i], NULL);
        total += branches[i].value;
    }
    printf("%lld\n", (long long)total);
    return 0;
}
