#include "common.hpp"

int main() {
    size_t n = bench_small() ? 100000u : 8000000u;
    int reps = 16;
    int nt = bench_threads();
    std::vector<int64_t> v(n);
    for (size_t i = 0; i < n; i++) {
        v[i] = ((int64_t)i * 1103515245LL + 12345LL) & 1023LL;
    }
    std::vector<int64_t> partial(nt, 0);
    std::vector<std::thread> threads;
    for (int t = 0; t < nt; t++) {
        threads.emplace_back([&, t]() {
            size_t lo = n * (size_t)t / (size_t)nt;
            size_t hi = n * (size_t)(t + 1) / (size_t)nt;
            int64_t sum = 0;
            for (int rep = 0; rep < reps; rep++) {
                for (size_t i = lo; i < hi; i++) sum += v[i];
            }
            partial[t] = sum;
        });
    }
    int64_t total = 0;
    for (int t = 0; t < nt; t++) {
        threads[t].join();
        total += partial[t];
    }
    std::printf("%lld\n", (long long)total);
    return 0;
}
