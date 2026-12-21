use std::env;

fn bench_threads() -> usize {
    let n = env::var("BENCH_THREADS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
    n.clamp(1, 32)
}

fn bench_small() -> bool {
    env::var("BENCH_SIZE").map(|s| s == "small").unwrap_or(false)
}
