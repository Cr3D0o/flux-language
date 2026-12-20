#include <cstdio>
#include <cstdint>
#include <future>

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

int main() {
    const int tasks = 8;
    const int64_t iters = 4000000;
    std::future<int64_t> futures[8];
    for (int t = 0; t < tasks; t++) {
        int64_t seed = t + 1;
        futures[t] = std::async(std::launch::async, work, seed, iters);
    }
    int64_t total = 0;
    for (int t = 0; t < tasks; t++) {
        total += futures[t].get();
    }
    std::printf("%lld\n", (long long)total);
    return 0;
}
