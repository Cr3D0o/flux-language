#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct {
    int64_t *data;
    size_t cap;
    size_t mask;
    size_t head;
    size_t len;
} Ring;

static void ring_init(Ring *r, size_t hint) {
    size_t cap = 8;
    while (cap < hint) cap <<= 1;
    r->data = (int64_t *)malloc(cap * sizeof(int64_t));
    if (!r->data) exit(1);
    r->cap = cap;
    r->mask = cap - 1;
    r->head = 0;
    r->len = 0;
}

static void ring_grow(Ring *r) {
    size_t ncap = r->cap * 2;
    int64_t *nd = (int64_t *)malloc(ncap * sizeof(int64_t));
    if (!nd) exit(1);
    for (size_t i = 0; i < r->len; i++) nd[i] = r->data[(r->head + i) & r->mask];
    free(r->data);
    r->data = nd;
    r->cap = ncap;
    r->mask = ncap - 1;
    r->head = 0;
}

static void push_back(Ring *r, int64_t v) {
    if (r->len == r->cap) ring_grow(r);
    r->data[(r->head + r->len) & r->mask] = v;
    r->len++;
}

static void push_front(Ring *r, int64_t v) {
    if (r->len == r->cap) ring_grow(r);
    r->head = (r->head + r->cap - 1) & r->mask;
    r->data[r->head] = v;
    r->len++;
}

static int64_t pop_front(Ring *r, int64_t def) {
    if (r->len == 0) return def;
    int64_t v = r->data[r->head];
    r->head = (r->head + 1) & r->mask;
    r->len--;
    return v;
}

static int64_t pop_back(Ring *r, int64_t def) {
    if (r->len == 0) return def;
    r->len--;
    return r->data[(r->head + r->len) & r->mask];
}

int main(void) {
    const size_t n = 1000000;
    Ring dq;
    ring_init(&dq, 64);
    uint64_t state = 88172645463325252ULL;
    uint64_t sum = 0;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        push_back(&dq, (int64_t)((state >> 20) & 65535ULL));
    }
    for (size_t i = 0; i < n / 2; i++) sum += (uint64_t)pop_front(&dq, 0);
    for (size_t i = 0; i < n / 2; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        push_front(&dq, (int64_t)((state >> 20) & 65535ULL));
    }
    for (size_t i = 0; i < n / 4; i++) sum += (uint64_t)pop_front(&dq, 0);
    for (size_t i = 0; i < n / 4; i++) sum += (uint64_t)pop_back(&dq, 0);
    while (dq.len > 0) sum += (uint64_t)pop_front(&dq, 0);
    printf("%llu\n", (unsigned long long)dq.len);
    printf("%llu\n", (unsigned long long)sum);
    free(dq.data);
    return 0;
}
