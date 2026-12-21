#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    int64_t key;
    int64_t val;
    unsigned char state; /* 0 empty, 1 used, 2 deleted */
} Entry;

typedef struct {
    Entry *entries;
    size_t cap;
    size_t len;
} Map;

static size_t slot_hash(int64_t key) {
    uint64_t z = (uint64_t)key * 11400714819323198485ULL;
    z ^= z >> 32;
    z *= 0xd6e8feb86659fd93ULL;
    z ^= z >> 32;
    return (size_t)z;
}

static void map_init(Map *m, size_t hint) {
    size_t cap = 8;
    while (cap < hint * 2) cap <<= 1;
    m->entries = (Entry *)calloc(cap, sizeof(Entry));
    if (!m->entries) exit(1);
    m->cap = cap;
    m->len = 0;
}

static void map_insert(Map *m, int64_t key, int64_t val) {
    size_t mask = m->cap - 1;
    size_t idx = slot_hash(key) & mask;
    size_t first_del = m->cap;
    for (;;) {
        Entry *e = &m->entries[idx];
        if (e->state == 0) {
            if (first_del != m->cap) e = &m->entries[first_del];
            e->key = key;
            e->val = val;
            e->state = 1;
            m->len++;
            return;
        }
        if (e->state == 2) {
            if (first_del == m->cap) first_del = idx;
        } else if (e->key == key) {
            e->val = val;
            return;
        }
        idx = (idx + 1) & mask;
    }
}

static int64_t map_get(Map *m, int64_t key, int64_t def) {
    size_t mask = m->cap - 1;
    size_t idx = slot_hash(key) & mask;
    for (;;) {
        Entry *e = &m->entries[idx];
        if (e->state == 0) return def;
        if (e->state == 1 && e->key == key) return e->val;
        idx = (idx + 1) & mask;
    }
}

static int64_t map_remove(Map *m, int64_t key, int64_t def) {
    size_t mask = m->cap - 1;
    size_t idx = slot_hash(key) & mask;
    for (;;) {
        Entry *e = &m->entries[idx];
        if (e->state == 0) return def;
        if (e->state == 1 && e->key == key) {
            int64_t v = e->val;
            e->state = 2;
            m->len--;
            return v;
        }
        idx = (idx + 1) & mask;
    }
}

int main(void) {
    const size_t n = 1000000;
    Map m;
    map_init(&m, n);
    uint64_t state = 88172645463325252ULL;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        int64_t k = (int64_t)(state % 1000003ULL);
        int64_t v = (int64_t)((state >> 20) & 65535ULL);
        map_insert(&m, k, v);
    }
    uint64_t sum = 0;
    state = 88172645463325252ULL;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        int64_t k = (int64_t)(state % 1000003ULL);
        sum += (uint64_t)map_get(&m, k, 0);
    }
    for (size_t r = 0; r < n / 4; r++) {
        int64_t k = (int64_t)(r % 1000003);
        int64_t removed = map_remove(&m, k, -1);
        if (removed >= 0) sum += (uint64_t)removed;
    }
    printf("%llu\n", (unsigned long long)m.len);
    printf("%llu\n", (unsigned long long)sum);
    free(m.entries);
    return 0;
}
