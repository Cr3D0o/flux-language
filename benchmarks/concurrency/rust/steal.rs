include!("../common.rs");

fn child_work(seed: i64, small: bool) -> i64 {
    let iters: i64 = if small { 50 + ((seed * 37) % 200) } else { 500 + ((seed * 37) % 4000) };
    let mut x = seed;
    let mut s: i64 = 0;
    for _ in 0..iters {
        x = (x * 1103515245 + 12345) & 2147483647;
        s += x & 1023;
    }
    s
}

fn branch(base: i64, count: i64, small: bool) -> i64 {
    let mut sum: i64 = 0;
    for k in 0..count {
        let t = std::thread::spawn(move || child_work(base + k, small));
        sum += t.join().unwrap();
    }
    sum
}

fn main() {
    let small = bench_small();
    let count: i64 = if small { 16 } else { 128 };
    let handles: Vec<_> = (0..8)
        .map(|i| std::thread::spawn(move || branch(1 + i * 1000, count, small)))
        .collect();
    let mut total: i64 = 0;
    for h in handles {
        total += h.join().unwrap();
    }
    println!("{}", total);
}
