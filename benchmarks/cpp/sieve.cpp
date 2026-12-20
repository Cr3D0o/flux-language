#include <cstdio>
#include <cstdint>
#include <vector>

int main() {
    const size_t n = 5000000;
    std::vector<int32_t> flags(n, 1);
    flags[0] = 0;
    flags[1] = 0;
    size_t p = 2;
    while (p * p < n) {
        if (flags[p] != 0) {
            for (size_t j = p * p; j < n; j += p) flags[j] = 0;
        }
        p++;
    }
    int64_t count = 0;
    for (size_t i = 0; i < n; i++) count += flags[i];
    std::printf("%lld\n", (long long)count);
    return 0;
}
