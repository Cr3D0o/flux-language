#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void merge_sort(int64_t *a, int64_t *tmp, size_t n) {
    for (size_t width = 1; width < n; width *= 2) {
        for (size_t left = 0; left < n; left += width * 2) {
            size_t mid = left + width < n ? left + width : n;
            size_t right = left + width * 2 < n ? left + width * 2 : n;
            size_t i = left, j = mid, w = left;
            while (i < mid && j < right) {
                if (a[j] < a[i]) tmp[w++] = a[j++];
                else tmp[w++] = a[i++];
            }
            while (i < mid) tmp[w++] = a[i++];
            while (j < right) tmp[w++] = a[j++];
        }
        memcpy(a, tmp, n * sizeof(int64_t));
    }
}

int main(void) {
    const size_t n = 1000000;
    int64_t *v = (int64_t *)malloc(n * sizeof(int64_t));
    int64_t *tmp = (int64_t *)malloc(n * sizeof(int64_t));
    if (!v || !tmp) return 1;
    uint64_t state = 88172645463325252ULL;
    for (size_t i = 0; i < n; i++) {
        state = state * 6364136223846793005ULL + 1442695040888963407ULL;
        v[i] = (int64_t)((state >> 16) & 1048575ULL);
    }
    merge_sort(v, tmp, n);
    uint64_t sum = 0;
    for (size_t i = 0; i < n; i++) {
        sum += (uint64_t)(v[i] & 65535);
    }
    printf("%lld\n", (long long)v[0]);
    printf("%lld\n", (long long)v[n - 1]);
    printf("%llu\n", (unsigned long long)sum);
    free(v);
    free(tmp);
    return 0;
}
