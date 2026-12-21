fn spin(seed: i64, n: i64) -> i64 {
    let mut s: i64 = seed;
    let mut i: i64 = 0;
    while i < n {
        let bias = seed * 3 + 5;
        let t = s * 8 + 3;
        s = (t & 1023) + bias;
        i += 1;
    }
    return s;
}
fn main() -> i32 {
    println(spin(12345, 100));
    return 0;
}
