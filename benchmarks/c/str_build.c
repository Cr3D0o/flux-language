#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(void) {
    const char *part = "abcdefgh";
    const size_t plen = 8;
    const size_t n = 200000;
    char *buf = NULL;
    size_t len = 0, cap = 0;
    for (size_t i = 0; i < n; i++) {
        size_t need = len + plen + 1;
        if (need > cap) {
            size_t nc = cap ? cap : 8;
            while (nc < need) {
                if (nc > SIZE_MAX / 2) return 1;
                nc *= 2;
            }
            char *nb = (char *)realloc(buf, nc);
            if (!nb) return 1;
            buf = nb;
            cap = nc;
        }
        memcpy(buf + len, part, plen);
        len += plen;
        buf[len] = '\0';
    }
    printf("%zu\n", len);
    free(buf);
    return 0;
}
