#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

static int64_t mix(int64_t x) {
    int64_t t = (x * 1103515245LL + 12345LL) & 2147483647LL;
    int64_t u = t >> 7;
    int64_t v = t ^ u;
    return (v * 31LL + t) & 4294967295LL;
}

int main(void) {
    const int64_t n = 12000000;
    int64_t x = 1, s = 0;
    for (int64_t i = 0; i < n; i++) {
        x = mix(x);
        s = (s + x) & 1073741823LL;
    }
    printf("%" PRId64 "\n", s);
    return 0;
}
