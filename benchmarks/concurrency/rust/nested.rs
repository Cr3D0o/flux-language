include!("../common.rs");

fn leaf(seed: i64, small: bool) -> i64 {
    let iters: i64 = if small { 200 } else { 4000 };
    let mut x = seed;
    let mut s: i64 = 0;
    for _ in 0..iters {
        x = (x * 1103515245 + 12345) & 2147483647;
        s += x & 1023;
    }
    s
}

fn tree(depth: i64, seed: i64, small: bool) -> i64 {
    if depth == 0 {
        return leaf(seed, small);
    }
    let l = std::thread::spawn(move || tree(depth - 1, seed * 2, small));
    let r = std::thread::spawn(move || tree(depth - 1, seed * 2 + 1, small));
    l.join().unwrap() + r.join().unwrap()
}

fn main() {
    println!("{}", tree(11, 1, bench_small()));
}
