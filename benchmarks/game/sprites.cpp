#include <cstdint>
#include <cstdio>

int main() {
    const std::size_t n = @N@;
    const std::size_t frames = @FRAMES@;
    std::int64_t visible = 0, total = 0;
    for (std::size_t f = 0; f < frames; f++) {
        float scroll = static_cast<float>(f) * 1.5f;
        for (std::size_t j = 0; j < n; j++) {
            float x = static_cast<float>(j % 1024) * 0.75f + scroll;
            float y = static_cast<float>(j % 768) * 0.625f;
            float sx = (x * 1.25f + 160.0f) * 0.5f;
            float sy = (y * 1.25f + 120.0f) * 0.5f;
            if (sx >= 0.0f && sx < 640.0f && sy >= 0.0f && sy < 480.0f) {
                visible += 1;
                total += static_cast<std::int64_t>((sx + sy) * 16.0f);
            }
        }
    }
    std::printf("%lld\n%lld\n", static_cast<long long>(visible), static_cast<long long>(total));
    return 0;
}
