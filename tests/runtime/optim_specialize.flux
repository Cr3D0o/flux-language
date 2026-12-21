fn mix(x: i64, scale: i64, bias: i64) -> i64 {
    let a = x * scale + bias;
    if a > 1000 {
        return a - 1000;
    }
    return a + 3;
}
fn unused_helper(x: i64) -> i64 {
    return x * 2 + 1;
}
fn main() -> i32 {
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < 10 {
        s += mix(i, 7, 5);
        i += 1;
    }
    println(s);
    return 0;
}
