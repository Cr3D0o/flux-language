#ifndef FLUX_BENCH_COMMON_H
#define FLUX_BENCH_COMMON_H
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int bench_threads(void) {
    const char *env = getenv("BENCH_THREADS");
    int n = env ? atoi(env) : (int)sysconf(_SC_NPROCESSORS_ONLN);
    if (n < 1) n = 1;
    if (n > 32) n = 32;
    return n;
}

static int bench_small(void) {
    const char *env = getenv("BENCH_SIZE");
    return env && strcmp(env, "small") == 0;
}

static void check_alloc(const void *p) {
    if (!p) {
        fprintf(stderr, "out of memory\n");
        exit(1);
    }
}

#endif
