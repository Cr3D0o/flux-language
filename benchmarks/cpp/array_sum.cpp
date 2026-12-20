#include <cstdio>
#include <cstdint>
#include <array>

int main() {
    const size_t n = 4096;
    const size_t passes = 2000;
    std::array<int64_t, 4096> a{};
    for (size_t i = 0; i < n; i++) {
        a[i] = (int64_t)((i * 17 + 3) % 97);
    }
    int64_t total = 0;
    for (size_t pass = 0; pass < passes; pass++) {
        int64_t s = 0;
        for (size_t i = 0; i < n; i++) {
            a[i] = (a[i] * 3 + (int64_t)pass) & 1023;
            s += a[i];
        }
        total += s;
    }
    std::printf("%lld\n", (long long)total);
    return 0;
}
