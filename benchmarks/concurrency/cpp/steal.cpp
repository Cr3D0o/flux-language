#include "common.hpp"

static int64_t child_work(int64_t seed, bool small) {
    int64_t iters = small ? (50 + ((seed * 37) % 200)) : (500 + ((seed * 37) % 4000));
    int64_t x = seed;
    int64_t s = 0;
    for (int64_t i = 0; i < iters; i++) {
        x = (x * 1103515245LL + 12345LL) & 2147483647LL;
        s += x & 1023LL;
    }
    return s;
}

static int64_t branch(int64_t base, int64_t count, bool small) {
    int64_t sum = 0;
    for (int64_t k = 0; k < count; k++) {
        int64_t value = 0;
        std::thread t([&]() { value = child_work(base + k, small); });
        t.join();
        sum += value;
    }
    return sum;
}

int main() {
    bool small = bench_small();
    int64_t count = small ? 16 : 128;
    int64_t partial[8] = {};
    std::thread threads[8];
    for (int i = 0; i < 8; i++) {
        threads[i] = std::thread([&, i]() { partial[i] = branch(1 + i * 1000, count, small); });
    }
    int64_t total = 0;
    for (int i = 0; i < 8; i++) {
        threads[i].join();
        total += partial[i];
    }
    std::printf("%lld\n", (long long)total);
    return 0;
}
