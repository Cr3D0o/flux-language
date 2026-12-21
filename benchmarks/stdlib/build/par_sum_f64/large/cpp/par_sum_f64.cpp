#include <cstdint>
#include <cstdio>
#include <thread>
#include <vector>

int main() {
    const size_t n = 4000000;
    std::vector<double> xs;
    xs.reserve(n);
    for (size_t i = 0; i < n; i++) xs.push_back((double)((i % 8) + 1));
    const int T = 4;
    std::vector<double> sums(T, 0.0), dots(T, 0.0);
    std::vector<std::thread> threads;
    for (int t = 0; t < T; t++) {
        size_t start = n * (size_t)t / (size_t)T;
        size_t end = n * (size_t)(t + 1) / (size_t)T;
        threads.emplace_back([&, t, start, end]() {
            double s = 0.0, d = 0.0;
            for (size_t i = start; i < end; i++) {
                double v = xs[i];
                s += v;
                d += v * v;
            }
            sums[t] = s;
            dots[t] = d;
        });
    }
    double sum = 0.0, dot = 0.0;
    for (int t = 0; t < T; t++) {
        threads[t].join();
        sum += sums[t];
        dot += dots[t];
    }
    std::printf("%lld\n", (long long)sum);
    std::printf("%lld\n", (long long)dot);
    return 0;
}
