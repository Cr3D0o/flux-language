#include <cstdint>
#include <cstdio>
#include <vector>

int main() {
    const std::size_t iters = 500000;
    std::int64_t total = 0;
    for (std::size_t k = 0; k < iters; ++k) {
        std::vector<std::int64_t> v;
        v.reserve(8);
        for (std::int64_t j = 0; j < 8; ++j) {
            v.push_back(static_cast<std::int64_t>(k) + j);
        }
        __asm__ __volatile__("" : : "r"(v.data()) : "memory");
        total += v[0] + v[7];
    }
    std::printf("%lld\n", static_cast<long long>(total));
    return 0;
}
