#include <cstdint>
#include <iostream>

static std::int64_t mix(std::int64_t x) {
    std::int64_t t = (x * 1103515245LL + 12345LL) & 2147483647LL;
    std::int64_t u = t >> 7;
    std::int64_t v = t ^ u;
    return (v * 31LL + t) & 4294967295LL;
}

int main() {
    const std::int64_t n = 12000000;
    std::int64_t x = 1, s = 0;
    for (std::int64_t i = 0; i < n; i++) {
        x = mix(x);
        s = (s + x) & 1073741823LL;
    }
    std::cout << s << "\n";
    return 0;
}
