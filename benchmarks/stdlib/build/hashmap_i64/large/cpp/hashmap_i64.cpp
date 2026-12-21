#include <cstdint>
#include <cstdio>
#include <unordered_map>

int main() {
    const size_t n = 1000000;
    std::unordered_map<int64_t, int64_t> m;
    m.reserve(n * 2);
    uint64_t state = 88172645463325252ULL;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        int64_t k = (int64_t)(state % 1000003ULL);
        int64_t v = (int64_t)((state >> 20) & 65535ULL);
        m[k] = v;
    }
    uint64_t sum = 0;
    state = 88172645463325252ULL;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        int64_t k = (int64_t)(state % 1000003ULL);
        auto it = m.find(k);
        sum += (uint64_t)(it == m.end() ? 0 : it->second);
    }
    for (size_t r = 0; r < n / 4; r++) {
        int64_t k = (int64_t)(r % 1000003);
        auto it = m.find(k);
        if (it != m.end()) {
            int64_t v = it->second;
            m.erase(it);
            if (v >= 0) sum += (uint64_t)v;
        }
    }
    std::printf("%llu\n", (unsigned long long)m.size());
    std::printf("%llu\n", (unsigned long long)sum);
    return 0;
}
