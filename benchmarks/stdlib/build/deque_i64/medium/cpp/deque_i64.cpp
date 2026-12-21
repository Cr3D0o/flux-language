#include <cstdint>
#include <cstdio>
#include <deque>

int main() {
    const size_t n = 1000000;
    std::deque<int64_t> dq;
    uint64_t state = 88172645463325252ULL;
    uint64_t sum = 0;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        dq.push_back((int64_t)((state >> 20) & 65535ULL));
    }
    for (size_t i = 0; i < n / 2; i++) {
        sum += (uint64_t)dq.front();
        dq.pop_front();
    }
    for (size_t i = 0; i < n / 2; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        dq.push_front((int64_t)((state >> 20) & 65535ULL));
    }
    for (size_t i = 0; i < n / 4; i++) {
        sum += (uint64_t)dq.front();
        dq.pop_front();
    }
    for (size_t i = 0; i < n / 4; i++) {
        sum += (uint64_t)dq.back();
        dq.pop_back();
    }
    while (!dq.empty()) {
        sum += (uint64_t)dq.front();
        dq.pop_front();
    }
    std::printf("%zu\n", dq.size());
    std::printf("%llu\n", (unsigned long long)sum);
    return 0;
}
