#include <stdint.h>
#include <stdio.h>

int main(void) {
    const size_t n = @N@;
    const size_t frames = @FRAMES@;
    int64_t visible = 0, total = 0;
    for (size_t f = 0; f < frames; f++) {
        float scroll = (float)f * 1.5f;
        for (size_t j = 0; j < n; j++) {
            float x = (float)(j % 1024) * 0.75f + scroll;
            float y = (float)(j % 768) * 0.625f;
            float sx = (x * 1.25f + 160.0f) * 0.5f;
            float sy = (y * 1.25f + 120.0f) * 0.5f;
            if (sx >= 0.0f && sx < 640.0f && sy >= 0.0f && sy < 480.0f) {
                visible += 1;
                total += (int64_t)((sx + sy) * 16.0f);
            }
        }
    }
    printf("%lld\n%lld\n", (long long)visible, (long long)total);
    return 0;
}
