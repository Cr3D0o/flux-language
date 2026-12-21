#ifndef FLUX_BENCH_COMMON_HPP
#define FLUX_BENCH_COMMON_HPP
#include <algorithm>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <thread>
#include <unistd.h>
#include <vector>

static inline int bench_threads() {
    const char *env = std::getenv("BENCH_THREADS");
    int n = env ? std::atoi(env) : (int)sysconf(_SC_NPROCESSORS_ONLN);
    if (n < 1) n = 1;
    if (n > 32) n = 32;
    return n;
}

static inline bool bench_small() {
    const char *env = std::getenv("BENCH_SIZE");
    return env && std::strcmp(env, "small") == 0;
}

#endif
