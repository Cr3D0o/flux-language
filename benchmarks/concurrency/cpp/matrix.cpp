#include "common.hpp"

int main() {
    int n = bench_small() ? 128 : 512;
    int nt = bench_threads();
    size_t total = (size_t)n * (size_t)n;
    std::vector<double> a(total), b(total), c(total, 0.0);
    for (size_t i = 0; i < total; i++) {
        a[i] = (double)((int)((i * 17u + 3u) % 100u)) * 0.01;
        b[i] = (double)((int)((i * 31u + 7u) % 100u)) * 0.01;
    }
    std::vector<std::thread> threads;
    for (int t = 0; t < nt; t++) {
        threads.emplace_back([&, t]() {
            for (int i = t; i < n; i += nt) {
                double *crow = &c[(size_t)i * (size_t)n];
                const double *arow = &a[(size_t)i * (size_t)n];
                for (int j = 0; j < n; j++) crow[j] = 0.0;
                for (int k = 0; k < n; k++) {
                    double aik = arow[k];
                    const double *brow = &b[(size_t)k * (size_t)n];
                    for (int j = 0; j < n; j++) crow[j] += aik * brow[j];
                }
            }
        });
    }
    for (auto &th : threads) th.join();
    std::printf("%lld\n", (long long)(c[0] * 1000000.0));
    std::printf("%lld\n", (long long)(c[total - 1] * 1000000.0));
    return 0;
}
