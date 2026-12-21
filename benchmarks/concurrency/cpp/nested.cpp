#include "common.hpp"
#include <functional>

static int64_t leaf(int64_t seed, bool small) {
    int64_t iters = small ? 200 : 4000;
    int64_t x = seed;
    int64_t s = 0;
    for (int64_t i = 0; i < iters; i++) {
        x = (x * 1103515245LL + 12345LL) & 2147483647LL;
        s += x & 1023LL;
    }
    return s;
}

static int64_t tree(int64_t depth, int64_t seed, bool small) {
    if (depth == 0) return leaf(seed, small);
    int64_t lv = 0, rv = 0;
    std::thread l([&]() { lv = tree(depth - 1, seed * 2, small); });
    std::thread r([&]() { rv = tree(depth - 1, seed * 2 + 1, small); });
    l.join();
    r.join();
    return lv + rv;
}

int main() {
    std::printf("%lld\n", (long long)tree(11, 1, bench_small()));
    return 0;
}
