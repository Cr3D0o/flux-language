#include <cstdint>
#include <cstdio>
#include <vector>

static std::vector<unsigned char> rle_encode(const std::vector<unsigned char> &src) {
    std::vector<unsigned char> out;
    out.reserve(src.size());
    size_t i = 0;
    while (i < src.size()) {
        unsigned char v = src[i];
        size_t run = 1;
        i++;
        while (i < src.size() && src[i] == v && run < 255) { i++; run++; }
        out.push_back((unsigned char)run);
        out.push_back(v);
    }
    return out;
}

static std::vector<unsigned char> rle_decode(const std::vector<unsigned char> &src) {
    size_t total = 0;
    for (size_t i = 0; i + 1 < src.size(); i += 2) total += src[i];
    std::vector<unsigned char> out;
    out.reserve(total);
    for (size_t i = 0; i + 1 < src.size(); i += 2) {
        unsigned char count = src[i], v = src[i + 1];
        for (unsigned j = 0; j < count; j++) out.push_back(v);
    }
    return out;
}

static uint32_t crc32_bytes(const std::vector<unsigned char> &data) {
    uint32_t crc = 0xffffffffu;
    for (unsigned char b : data) {
        crc ^= b;
        for (int k = 0; k < 8; k++) crc = (crc >> 1) ^ (0xedb88320u & (0u - (crc & 1u)));
    }
    return ~crc;
}

int main() {
    const size_t n = 2000000;
    std::vector<unsigned char> b;
    b.reserve(n);
    uint64_t state = 88172645463325252ULL;
    size_t i = 0;
    while (i < n) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        size_t run = 1 + (size_t)(state % 300ULL);
        unsigned char val = (unsigned char)((state >> 32) & 255ULL);
        for (size_t k = 0; k < run && i < n; k++, i++) b.push_back(val);
    }
    auto enc = rle_encode(b);
    auto dec = rle_decode(enc);
    std::printf("%zu\n", b.size());
    std::printf("%zu\n", enc.size());
    std::printf("%zu\n", dec.size());
    std::printf("%llu\n", (unsigned long long)crc32_bytes(dec));
    return 0;
}
