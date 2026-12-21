#include <cstdint>
#include <cstdio>
#include <vector>

int main() {
    const std::size_t n = @N@;
    const std::size_t steps = @STEPS@;
    const float dt = 0.015625f;
    std::vector<float> xs(n), ys(n), vxs(n), vys(n);
    std::uint64_t state = 88172645463325252ULL;
    for (std::size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r1 = static_cast<float>(state >> 40) * (1.0f / 16777216.0f);
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r2 = static_cast<float>(state >> 40) * (1.0f / 16777216.0f);
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r3 = static_cast<float>(state >> 40) * (1.0f / 16777216.0f);
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r4 = static_cast<float>(state >> 40) * (1.0f / 16777216.0f);
        xs[i] = r1 * 128.0f - 64.0f;
        ys[i] = r2 * 128.0f - 64.0f;
        vxs[i] = (r3 - 0.5f) * 8.0f;
        vys[i] = (r4 - 0.5f) * 8.0f;
    }
    for (std::size_t s = 0; s < steps; s++) {
        for (std::size_t j = 0; j < n; j++) {
            float px = xs[j], py = ys[j], pvx = vxs[j], pvy = vys[j];
            pvy = pvy - 0.5f * dt;
            pvx = pvx * 0.5f;
            pvy = pvy * 0.5f;
            px = px + pvx * dt;
            py = py + pvy * dt;
            if (px < -96.0f) { px = -96.0f; pvx = 0.0f - pvx * 0.5f; }
            if (px > 96.0f) { px = 96.0f; pvx = 0.0f - pvx * 0.5f; }
            if (py < -96.0f) { py = -96.0f; pvy = 0.0f - pvy * 0.5f; }
            if (py > 96.0f) { py = 96.0f; pvy = 0.0f - pvy * 0.5f; }
            xs[j] = px; ys[j] = py; vxs[j] = pvx; vys[j] = pvy;
        }
    }
    std::int64_t sum = 0;
    for (std::size_t k = 0; k < n; k++) {
        sum += static_cast<std::int64_t>(xs[k] * 64.0f) + static_cast<std::int64_t>(ys[k] * 64.0f);
    }
    std::printf("%lld\n", static_cast<long long>(sum));
    return 0;
}
