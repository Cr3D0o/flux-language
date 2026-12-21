#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <vector>

int main() {
    const size_t n = 1000000;
    std::vector<int64_t> v;
    v.reserve(n);
    uint64_t state = 88172645463325252ULL;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        v.push_back((int64_t)((state >> 16) & 1048575ULL));
    }
    std::stable_sort(v.begin(), v.end());
    uint64_t sum = 0;
    for (size_t i = 0; i < n; i++) sum += (uint64_t)(v[i] & 65535);
    std::printf("%lld\n", (long long)v[0]);
    std::printf("%lld\n", (long long)v[n - 1]);
    std::printf("%llu\n", (unsigned long long)sum);
    return 0;
}
