use std::thread;

fn work(seed: i64, iters: i64) -> i64 {
    let mut x = seed;
    let mut s = 0i64;
    let mut i = 0i64;
    while i < iters {
        x = (x * 1103515245 + 12345) & 2147483647;
        s += x & 1023;
        i += 1;
    }
    s
}

fn main() {
    let iters: i64 = 4_000_000;
    let mut handles = Vec::new();
    for seed in 1..=8i64 {
        handles.push(thread::spawn(move || work(seed, iters)));
    }
    let mut total = 0i64;
    for h in handles {
        total += h.join().unwrap();
    }
    println!("{}", total);
}
