// C CPU implementations for the FLUX GPU benchmark suite.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static double now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
}
static void barrier(void) { __asm__ __volatile__("" ::: "memory"); }
static volatile int g_run = 1;

static int check_ll(long long got, long long want, const char *name) {
    if (got != want) {
        fprintf(stderr, "C checksum mismatch for %s: got %lld want %lld\n", name, got, want);
        return 0;
    }
    return 1;
}

static void fill_f32(float *a, uint32_t n) {
    for (uint32_t i = 0; i < n; ++i) a[i] = (float)((i * 17u + 3u) % 100u);
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    const char *mode = argv[1];
    long long checksum = 0, setup_ns = 0, enc_ns = 0, wall_ns = 0, gpu_ns = 0;
    long long a1 = 0, a2 = 0, a3 = 0, a4 = 0;
    int ok = 1;

    if (strcmp(mode, "vec_add") == 0 || strcmp(mode, "bandwidth") == 0) {
        int is_add = strcmp(mode, "vec_add") == 0;
        uint32_t n = 16777216u;
        double s0 = now_ns();
        float *a = malloc((size_t)n * 4), *b = is_add ? malloc((size_t)n * 4) : NULL, *out = malloc((size_t)n * 4);
        fill_f32(a, n);
        if (b) fill_f32(b, n);
        if (is_add) { for (uint32_t i = 0; i < n; ++i) out[i] = a[i] + b[i]; }
        else { for (uint32_t i = 0; i < n; ++i) out[i] = a[i]; }
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double t0 = now_ns();
        for (int it = 0; it < 20; ++it) {
            if (g_run == 0) continue;
            if (is_add) { for (uint32_t i = 0; i < n; ++i) out[i] = a[i] + b[i]; }
            else { for (uint32_t i = 0; i < n; ++i) out[i] = a[i]; }
            barrier();
        }
        wall_ns = (long long)(now_ns() - t0);
        checksum = (long long)(out[0] + out[n / 2] + out[n - 1]);
        ok &= check_ll(checksum, is_add ? 200 : 100, mode);
        free(a); free(b); free(out);
    } else if (strcmp(mode, "matmul") == 0) {
        uint32_t n = 512u, nn = n * n;
        double s0 = now_ns();
        float *a = malloc((size_t)nn * 4), *b = malloc((size_t)nn * 4), *out = calloc(nn, 4);
        for (uint32_t i = 0; i < nn; ++i) {
            a[i] = (float)((i * 13u + 5u) % 10u);
            b[i] = (float)((i * 29u + 3u) % 10u);
        }
        memset(out, 0, (size_t)nn * 4);
        for (uint32_t i = 0; i < n; ++i) for (uint32_t k = 0; k < n; ++k) {
            float aik = a[i * n + k];
            for (uint32_t j = 0; j < n; ++j) out[i * n + j] += aik * b[k * n + j];
        }
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double t0 = now_ns();
        for (int it = 0; it < 5; ++it) {
            if (g_run == 0) continue;
            memset(out, 0, (size_t)nn * 4);
            for (uint32_t i = 0; i < n; ++i) {
                for (uint32_t k = 0; k < n; ++k) {
                    float aik = a[i * n + k];
                    for (uint32_t j = 0; j < n; ++j) out[i * n + j] += aik * b[k * n + j];
                }
            }
            barrier();
        }
        wall_ns = (long long)(now_ns() - t0);
        checksum = (long long)(out[0] + out[(n / 2) * n + n / 2] + out[nn - 1]);
        ok &= check_ll(checksum, 32182, mode);
        free(a); free(b); free(out);
    } else if (strcmp(mode, "reduce") == 0) {
        uint32_t n = 16777216u;
        double s0 = now_ns();
        int32_t *a = malloc((size_t)n * 4);
        for (uint32_t i = 0; i < n; ++i) a[i] = (int32_t)(i % 97u);
        int32_t sum = 0;
        for (uint32_t i = 0; i < n; ++i) sum += a[i];
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double t0 = now_ns();
        for (int it = 0; it < 10; ++it) {
            if (g_run == 0) continue;
            int32_t s = 0;
            for (uint32_t i = 0; i < n; ++i) s += a[i];
            checksum = (long long)s;
            barrier();
        }
        wall_ns = (long long)(now_ns() - t0);
        ok &= check_ll(checksum, 805306320LL, mode);
        free(a);
    } else if (strcmp(mode, "image") == 0) {
        uint32_t w = 2048u, h = 2048u, n = w * h;
        double s0 = now_ns();
        int32_t *a = malloc((size_t)n * 4), *out = calloc(n, 4);
        for (uint32_t i = 0; i < n; ++i) a[i] = (int32_t)((i * 7u + 13u) % 17u);
        for (uint32_t r = 0; r < h; ++r) for (uint32_t c = 0; c < w; ++c) {
            uint32_t idx = r * w + c;
            int32_t s = a[idx] * 4;
            if (r > 0) s += a[idx - w];
            if (r + 1 < h) s += a[idx + w];
            if (c > 0) s += a[idx - 1];
            if (c + 1 < w) s += a[idx + 1];
            out[idx] = s;
        }
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double t0 = now_ns();
        for (int it = 0; it < 10; ++it) {
            if (g_run == 0) continue;
            for (uint32_t r = 0; r < h; ++r) for (uint32_t c = 0; c < w; ++c) {
                uint32_t idx = r * w + c;
                int32_t s = a[idx] * 4;
                if (r > 0) s += a[idx - w];
                if (r + 1 < h) s += a[idx + w];
                if (c > 0) s += a[idx - 1];
                if (c + 1 < w) s += a[idx + 1];
                out[idx] = s;
            }
            barrier();
        }
        wall_ns = (long long)(now_ns() - t0);
        int32_t total = 0;
        for (uint32_t i = 0; i < n; ++i) total += out[i];
        checksum = (long long)total;
        ok &= check_ll(checksum, 268369887LL, mode);
        free(a); free(out);
    } else if (strcmp(mode, "large_scale") == 0) {
        uint32_t n = 67108864u;
        double s0 = now_ns();
        int32_t *a = malloc((size_t)n * 4), *out = malloc((size_t)n * 4);
        for (uint32_t i = 0; i < n; ++i) a[i] = (int32_t)((i * 11u + 7u) % 251u);
        for (uint32_t i = 0; i < n; ++i) {
            int32_t v = a[i];
            out[i] = v >= 128 ? (v * 3 - 127) : (v + 17);
        }
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double t0 = now_ns();
        for (int it = 0; it < 4; ++it) {
            if (g_run == 0) continue;
            for (uint32_t i = 0; i < n; ++i) {
                int32_t v = a[i];
                out[i] = v >= 128 ? (v * 3 - 127) : (v + 17);
            }
            barrier();
        }
        wall_ns = (long long)(now_ns() - t0);
        checksum = (long long)out[0] + out[n / 4] + out[n / 2] + out[n - 1];
        ok &= check_ll(checksum, 1330, mode);
        free(a); free(out);
    } else if (strcmp(mode, "multi") == 0) {
        uint32_t n = 2097152u;
        double s0 = now_ns();
        float *a[4], *b[4], *o[4];
        for (int s = 0; s < 4; ++s) {
            a[s] = malloc((size_t)n * 4); b[s] = malloc((size_t)n * 4); o[s] = malloc((size_t)n * 4);
            fill_f32(a[s], n); fill_f32(b[s], n);
            for (uint32_t i = 0; i < n; ++i) o[s][i] = a[s][i] + b[s][i];
        }
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double sw0 = now_ns();
        for (int it = 0; it < 10; ++it) {
            if (g_run == 0) continue;
            for (int s = 0; s < 4; ++s) {
                for (uint32_t i = 0; i < n; ++i) o[s][i] = a[s][i] + b[s][i];
                barrier();
            }
        }
        a2 = (long long)(now_ns() - sw0);
        double bw0 = now_ns();
        for (int it = 0; it < 10; ++it) {
            if (g_run == 0) continue;
            for (int s = 0; s < 4; ++s) {
                for (uint32_t i = 0; i < n; ++i) o[s][i] = a[s][i] + b[s][i];
            }
            barrier();
        }
        wall_ns = (long long)(now_ns() - bw0);
        checksum = (long long)(o[0][0] + o[1][n / 2] + o[2][n - 1] + o[3][123]);
        ok &= check_ll(checksum, 524, mode);
        for (int s = 0; s < 4; ++s) { free(a[s]); free(b[s]); free(o[s]); }
    } else if (strcmp(mode, "fused") == 0) {
        uint32_t n = 8388608u;
        double s0 = now_ns();
        float *a = malloc((size_t)n * 4), *tmp = malloc((size_t)n * 4), *out = malloc((size_t)n * 4), *outf = malloc((size_t)n * 4);
        fill_f32(a, n);
        for (uint32_t i = 0; i < n; ++i) tmp[i] = a[i] * 2.0f;
        for (uint32_t i = 0; i < n; ++i) out[i] = tmp[i] + 1.0f;
        for (uint32_t i = 0; i < n; ++i) outf[i] = a[i] * 2.0f + 1.0f;
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double u0 = now_ns();
        for (int it = 0; it < 20; ++it) {
            if (g_run == 0) continue;
            for (uint32_t i = 0; i < n; ++i) tmp[i] = a[i] * 2.0f;
            for (uint32_t i = 0; i < n; ++i) out[i] = tmp[i] + 1.0f;
            barrier();
        }
        a2 = (long long)(now_ns() - u0);
        double f0 = now_ns();
        for (int it = 0; it < 20; ++it) {
            if (g_run == 0) continue;
            for (uint32_t i = 0; i < n; ++i) outf[i] = a[i] * 2.0f + 1.0f;
            barrier();
        }
        wall_ns = (long long)(now_ns() - f0);
        checksum = (long long)(outf[0] + outf[n / 2] + outf[n - 1]);
        a4 = (long long)(out[0] + out[n / 2] + out[n - 1]);
        ok &= check_ll(a4, 195, "fused-unfused");
        ok &= check_ll(checksum, 195, mode);
        free(a); free(tmp); free(out); free(outf);
    } else {
        fprintf(stderr, "unknown mode %s\n", mode);
        return 2;
    }
    if (!ok) return 1;

    if (strcmp(mode, "vec_add") == 0 || strcmp(mode, "bandwidth") == 0 || strcmp(mode, "reduce") == 0 || strcmp(mode, "image") == 0 || strcmp(mode, "large_scale") == 0) {
        printf("%lld\n%lld\n%lld\n%lld\n%lld\n", checksum, setup_ns, enc_ns, wall_ns, gpu_ns);
    } else if (strcmp(mode, "matmul") == 0) {
        printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n",
               checksum, setup_ns, enc_ns, wall_ns, gpu_ns, a1, a2, a3, a4);
    } else if (strcmp(mode, "multi") == 0) {
        printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n",
               checksum, setup_ns, enc_ns, wall_ns, gpu_ns, a1, a2, a3);
    } else if (strcmp(mode, "fused") == 0) {
        printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n",
               checksum, setup_ns, enc_ns, wall_ns, gpu_ns, a1, a2, a3, a4);
    }
    return 0;
}
