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
    println(work(1, 1000));
    println(work(2, 1234));
    println(work(7, 0));
    return 0;
}
