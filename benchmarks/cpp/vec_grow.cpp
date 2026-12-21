#include <cstdint>
#include <cstdio>
#include <vector>

int main() {
    const std::size_t n = 4000000;
    std::vector<std::int64_t> v;
    std::int64_t s = 0;
    for (std::size_t i = 0; i < n; ++i) {
        std::int64_t x = static_cast<std::int64_t>(i) * 3 + 1;
        v.push_back(x);
        s += x;
    }
    std::printf("%lld\n", static_cast<long long>(s));
    std::printf("%zu\n", v.size());
    return 0;
}
