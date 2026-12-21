#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    const size_t n = @N@;
    const size_t steps = @STEPS@;
    const float dt = 0.015625f;
    float *xs = malloc(n * sizeof(float));
    float *ys = malloc(n * sizeof(float));
    float *vxs = malloc(n * sizeof(float));
    float *vys = malloc(n * sizeof(float));
    if (!xs || !ys || !vxs || !vys) return 2;
    uint64_t state = 88172645463325252ULL;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r1 = (float)(state >> 40) * (1.0f / 16777216.0f);
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r2 = (float)(state >> 40) * (1.0f / 16777216.0f);
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r3 = (float)(state >> 40) * (1.0f / 16777216.0f);
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        float r4 = (float)(state >> 40) * (1.0f / 16777216.0f);
        xs[i] = r1 * 128.0f - 64.0f;
        ys[i] = r2 * 128.0f - 64.0f;
        vxs[i] = (r3 - 0.5f) * 8.0f;
        vys[i] = (r4 - 0.5f) * 8.0f;
    }
    for (size_t s = 0; s < steps; s++) {
        for (size_t j = 0; j < n; j++) {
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
    int64_t sum = 0;
    for (size_t k = 0; k < n; k++) {
        sum += (int64_t)(xs[k] * 64.0f) + (int64_t)(ys[k] * 64.0f);
    }
    printf("%lld\n", (long long)sum);
    free(xs); free(ys); free(vxs); free(vys);
    return 0;
}
