#include "common.hpp"

int main() {
    size_t n = bench_small() ? 20000u : 2000000u;
    int nt = bench_threads();
    std::vector<double> a(n), b(n), c(n, 0.0);
    for (size_t i = 0; i < n; i++) {
        a[i] = (double)((int)((i * 17u + 3u) % 100u)) * 0.01;
        b[i] = (double)((int)((i * 31u + 7u) % 100u)) * 0.01;
    }
    std::vector<std::thread> threads;
    for (int t = 0; t < nt; t++) {
        threads.emplace_back([&, t]() {
            size_t lo = n * (size_t)t / (size_t)nt;
            size_t hi = n * (size_t)(t + 1) / (size_t)nt;
            for (int pass = 0; pass < 4; pass++) {
                for (size_t i = lo; i < hi; i++) c[i] = a[i] * b[i];
                for (size_t i = lo; i < hi; i++) c[i] = c[i] + a[i];
            }
        });
    }
    for (auto &th : threads) th.join();
    std::printf("%lld\n", (long long)(c[0] * 1000000.0));
    std::printf("%lld\n", (long long)(c[n - 1] * 1000000.0));
    return 0;
}
