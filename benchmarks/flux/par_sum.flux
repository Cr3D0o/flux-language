fn work(seed: i64, iters: i64) -> i64 {
    let mut x: i64 = seed;
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < iters {
        x = (x * 1103515245 + 12345) & 2147483647;
        s += x & 1023;
        i += 1;
    }
    return s;
}

fn main() -> i32 {
    let iters: i64 = 4_000_000;
    let t0 = spawn work(1, iters);
    let t1 = spawn work(2, iters);
    let t2 = spawn work(3, iters);
    let t3 = spawn work(4, iters);
    let t4 = spawn work(5, iters);
    let t5 = spawn work(6, iters);
    let t6 = spawn work(7, iters);
    let t7 = spawn work(8, iters);
    let mut total: i64 = 0;
    total += join(t0);
    total += join(t1);
    total += join(t2);
    total += join(t3);
    total += join(t4);
    total += join(t5);
    total += join(t6);
    total += join(t7);
    println(total);
    return 0;
}
