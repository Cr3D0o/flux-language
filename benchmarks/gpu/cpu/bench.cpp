// C++ CPU implementations for the FLUX GPU benchmark suite.
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <vector>

static double now_ns() {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
}
static void barrier() { __asm__ __volatile__("" ::: "memory"); }
static volatile int g_run = 1;
static int check_ll(long long got, long long want, const char *name) {
    if (got != want) {
        std::fprintf(stderr, "C++ checksum mismatch for %s: got %lld want %lld\n", name, got, want);
        return 0;
    }
    return 1;
}
static void fill_f32(std::vector<float> &a) {
    for (size_t i = 0; i < a.size(); ++i) a[i] = (float)(((uint32_t)i * 17u + 3u) % 100u);
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    const char *mode = argv[1];
    long long checksum = 0, setup_ns = 0, enc_ns = 0, wall_ns = 0, gpu_ns = 0;
    long long a1 = 0, a2 = 0, a3 = 0, a4 = 0;
    int ok = 1;
    if (std::strcmp(mode, "vec_add") == 0 || std::strcmp(mode, "bandwidth") == 0) {
        bool is_add = std::strcmp(mode, "vec_add") == 0;
        uint32_t n = 16777216u;
        double s0 = now_ns();
        std::vector<float> a(n), b(is_add ? n : 0), out(n);
        fill_f32(a);
        if (is_add) fill_f32(b);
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
    } else if (std::strcmp(mode, "matmul") == 0) {
        uint32_t n = 512u, nn = n * n;
        double s0 = now_ns();
        std::vector<float> a(nn), b(nn), out(nn, 0.0f);
        for (uint32_t i = 0; i < nn; ++i) {
            a[i] = (float)((i * 13u + 5u) % 10u);
            b[i] = (float)((i * 29u + 3u) % 10u);
        }
        for (uint32_t i = 0; i < n; ++i) for (uint32_t k = 0; k < n; ++k) {
            float aik = a[i * n + k];
            for (uint32_t j = 0; j < n; ++j) out[i * n + j] += aik * b[k * n + j];
        }
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double t0 = now_ns();
        for (int it = 0; it < 5; ++it) {
            if (g_run == 0) continue;
            std::fill(out.begin(), out.end(), 0.0f);
            for (uint32_t i = 0; i < n; ++i) for (uint32_t k = 0; k < n; ++k) {
                float aik = a[i * n + k];
                for (uint32_t j = 0; j < n; ++j) out[i * n + j] += aik * b[k * n + j];
            }
            barrier();
        }
        wall_ns = (long long)(now_ns() - t0);
        checksum = (long long)(out[0] + out[(n / 2) * n + n / 2] + out[nn - 1]);
        ok &= check_ll(checksum, 32182, mode);
    } else if (std::strcmp(mode, "reduce") == 0) {
        uint32_t n = 16777216u;
        double s0 = now_ns();
        std::vector<int32_t> a(n);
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
    } else if (std::strcmp(mode, "image") == 0) {
        uint32_t w = 2048u, h = 2048u, n = w * h;
        double s0 = now_ns();
        std::vector<int32_t> a(n), out(n, 0);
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
    } else if (std::strcmp(mode, "large_scale") == 0) {
        uint32_t n = 67108864u;
        double s0 = now_ns();
        std::vector<int32_t> a(n), out(n);
        for (uint32_t i = 0; i < n; ++i) a[i] = (int32_t)((i * 11u + 7u) % 251u);
        for (uint32_t i = 0; i < n; ++i) { int32_t v = a[i]; out[i] = v >= 128 ? (v * 3 - 127) : (v + 17); }
        barrier();
        setup_ns = (long long)(now_ns() - s0);
        double t0 = now_ns();
        for (int it = 0; it < 4; ++it) {
            if (g_run == 0) continue;
            for (uint32_t i = 0; i < n; ++i) { int32_t v = a[i]; out[i] = v >= 128 ? (v * 3 - 127) : (v + 17); }
            barrier();
        }
        wall_ns = (long long)(now_ns() - t0);
        checksum = (long long)out[0] + out[n / 4] + out[n / 2] + out[n - 1];
        ok &= check_ll(checksum, 1330, mode);
    } else if (std::strcmp(mode, "multi") == 0) {
        uint32_t n = 2097152u;
        double s0 = now_ns();
        std::vector<float> a[4], b[4], o[4];
        for (int s = 0; s < 4; ++s) {
            a[s].resize(n); b[s].resize(n); o[s].resize(n);
            fill_f32(a[s]); fill_f32(b[s]);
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
            for (int s = 0; s < 4; ++s) for (uint32_t i = 0; i < n; ++i) o[s][i] = a[s][i] + b[s][i];
            barrier();
        }
        wall_ns = (long long)(now_ns() - bw0);
        checksum = (long long)(o[0][0] + o[1][n / 2] + o[2][n - 1] + o[3][123]);
        ok &= check_ll(checksum, 524, mode);
    } else if (std::strcmp(mode, "fused") == 0) {
        uint32_t n = 8388608u;
        double s0 = now_ns();
        std::vector<float> a(n), tmp(n), out(n), outf(n);
        fill_f32(a);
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
    } else {
        std::fprintf(stderr, "unknown mode %s\n", mode);
        return 2;
    }
    if (!ok) return 1;
    if (std::strcmp(mode, "vec_add") == 0 || std::strcmp(mode, "bandwidth") == 0 || std::strcmp(mode, "reduce") == 0 || std::strcmp(mode, "image") == 0 || std::strcmp(mode, "large_scale") == 0) {
        std::printf("%lld\n%lld\n%lld\n%lld\n%lld\n", checksum, setup_ns, enc_ns, wall_ns, gpu_ns);
    } else if (std::strcmp(mode, "matmul") == 0) {
        std::printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n", checksum, setup_ns, enc_ns, wall_ns, gpu_ns, a1, a2, a3, a4);
    } else if (std::strcmp(mode, "multi") == 0) {
        std::printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n", checksum, setup_ns, enc_ns, wall_ns, gpu_ns, a1, a2, a3);
    } else if (std::strcmp(mode, "fused") == 0) {
        std::printf("%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n%lld\n", checksum, setup_ns, enc_ns, wall_ns, gpu_ns, a1, a2, a3, a4);
    }
    return 0;
}
