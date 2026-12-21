#include "common.h"

typedef struct {
    int64_t depth;
    int64_t seed;
    int small;
} Node;

typedef struct {
    Node node;
    int64_t value;
} ThreadArg;

static int64_t leaf(int64_t seed, int small) {
    int64_t iters = small ? 200 : 4000;
    int64_t x = seed;
    int64_t s = 0;
    for (int64_t i = 0; i < iters; i++) {
        x = (x * 1103515245LL + 12345LL) & 2147483647LL;
        s += x & 1023LL;
    }
    return s;
}

static void *tree_thread(void *p) {
    ThreadArg *a = (ThreadArg *)p;
    Node n = a->node;
    if (n.depth == 0) {
        a->value = leaf(n.seed, n.small);
    } else {
        ThreadArg left = { { n.depth - 1, n.seed * 2, n.small }, 0 };
        ThreadArg right = { { n.depth - 1, n.seed * 2 + 1, n.small }, 0 };
        pthread_t tl, tr;
        if (pthread_create(&tl, NULL, tree_thread, &left) != 0) return NULL;
        if (pthread_create(&tr, NULL, tree_thread, &right) != 0) return NULL;
        pthread_join(tl, NULL);
        pthread_join(tr, NULL);
        a->value = left.value + right.value;
    }
    return NULL;
}

int main(void) {
    int small = bench_small();
    ThreadArg root = { { 11, 1, small }, 0 };
    pthread_t t;
    if (pthread_create(&t, NULL, tree_thread, &root) != 0) return 1;
    pthread_join(t, NULL);
    printf("%lld\n", (long long)root.value);
    return 0;
}
