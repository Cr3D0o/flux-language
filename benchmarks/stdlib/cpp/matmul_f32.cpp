#include <cstdint>
#include <cstdio>
#include <vector>

int main() {
    const size_t n = @N@;
    const size_t total = n * n;
    std::vector<float> a(total), b(total), c(total, 0.0f);
    for (size_t i = 0; i < total; i++) {
        a[i] = (float)((i * 17 + 3) % 100) * 0.01f;
        b[i] = (float)((i * 31 + 7) % 100) * 0.01f;
    }
    for (size_t i = 0; i < n; i++) {
        size_t row = i * n;
        for (size_t j = 0; j < n; j++) c[row + j] = 0.0f;
        for (size_t k = 0; k < n; k++) {
            float aik = a[row + k];
            size_t brow = k * n;
            for (size_t j = 0; j < n; j++) c[row + j] += aik * b[brow + j];
        }
    }
    std::printf("%lld\n", (long long)((double)c[0] * 100.0 + 0.5));
    std::printf("%lld\n", (long long)((double)c[total - 1] * 100.0 + 0.5));
    return 0;
}
