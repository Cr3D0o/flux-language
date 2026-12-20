#include <cstdio>
#include <cstdint>
#include <vector>

int main() {
    const size_t n = 4000000;
    const size_t passes = 10;
    std::vector<double> a, b, c;
    a.reserve(n);
    b.reserve(n);
    c.reserve(n);
    for (size_t i = 0; i < n; i++) {
        a.push_back((double)(i % 1024) * 0.5);
        b.push_back(1.0);
        c.push_back(0.0);
    }
    for (size_t pass = 0; pass < passes; pass++) {
        for (size_t i = 0; i < n; i++) {
            c[i] += a[i] + b[i];
        }
    }
    std::printf("%lld\n", (long long)(int64_t)c[0]);
    std::printf("%lld\n", (long long)(int64_t)c[n - 1]);
    return 0;
}
