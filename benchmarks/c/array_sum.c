#include <stdio.h>
#include <stdint.h>

int main(void) {
    size_t n = 4096;
    size_t passes = 2000;
    int64_t a[4096] = {0};
    for (size_t i = 0; i < n; i++) {
        a[i] = (int64_t)((i * 17 + 3) % 97);
    }
    int64_t total = 0;
    for (size_t pass = 0; pass < passes; pass++) {
        int64_t s = 0;
        for (size_t i = 0; i < n; i++) {
            a[i] = (a[i] * 3 + (int64_t)pass) & 1023;
            s += a[i];
        }
        total += s;
    }
    printf("%lld\n", (long long)total);
    return 0;
}
