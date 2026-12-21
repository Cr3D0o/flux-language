#include "common.hpp"

int main() {
    size_t n = bench_small() ? 100000u : 4000000u;
    int nt = bench_threads();
    std::vector<double> v(n);
    for (size_t i = 0; i < n; i++) v[i] = (double)(i % 1000u) * 0.001;
    std::vector<std::thread> threads;
    for (int t = 0; t < nt; t++) {
        threads.emplace_back([&, t]() {
            size_t lo = n * (size_t)t / (size_t)nt;
            size_t hi = n * (size_t)(t + 1) / (size_t)nt;
            for (int pass = 0; pass < 8; pass++) {
                for (size_t i = lo; i < hi; i++) v[i] *= 1.0001;
            }
        });
    }
    for (auto &th : threads) th.join();
    std::printf("%lld\n", (long long)(v[0] * 1000000.0));
    std::printf("%lld\n", (long long)(v[n - 1] * 1000000.0));
    return 0;
}
