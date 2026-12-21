#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static size_t rle_encode(const unsigned char *src, size_t len, unsigned char *out) {
    size_t i = 0, w = 0;
    while (i < len) {
        unsigned char v = src[i];
        size_t run = 1;
        i++;
        while (i < len && src[i] == v && run < 255) { i++; run++; }
        out[w++] = (unsigned char)run;
        out[w++] = v;
    }
    return w;
}

static size_t rle_decode(const unsigned char *src, size_t len, unsigned char *out) {
    size_t w = 0;
    for (size_t i = 0; i < len; i += 2) {
        unsigned char count = src[i], v = src[i + 1];
        for (unsigned j = 0; j < count; j++) out[w++] = v;
    }
    return w;
}

static uint32_t crc32_bytes(const unsigned char *p, size_t len) {
    uint32_t crc = 0xffffffffu;
    for (size_t i = 0; i < len; i++) {
        crc ^= p[i];
        for (int k = 0; k < 8; k++) crc = (crc >> 1) ^ (0xedb88320u & (0u - (crc & 1u)));
    }
    return ~crc;
}

int main(void) {
    const size_t n = 2000000;
    unsigned char *b = (unsigned char *)malloc(n);
    if (!b) return 1;
    uint64_t state = 88172645463325252ULL;
    size_t i = 0;
    while (i < n) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        size_t run = 1 + (size_t)(state % 300ULL);
        unsigned char val = (unsigned char)((state >> 32) & 255ULL);
        for (size_t k = 0; k < run && i < n; k++, i++) b[i] = val;
    }
    unsigned char *enc = (unsigned char *)malloc(n * 2 + 2);
    if (!enc) return 1;
    size_t enc_len = rle_encode(b, n, enc);
    unsigned char *dec = (unsigned char *)malloc(n);
    if (!dec) return 1;
    size_t dec_len = rle_decode(enc, enc_len, dec);
    printf("%zu\n", n);
    printf("%zu\n", enc_len);
    printf("%zu\n", dec_len);
    printf("%llu\n", (unsigned long long)crc32_bytes(dec, dec_len));
    free(b);
    free(enc);
    free(dec);
    return 0;
}
