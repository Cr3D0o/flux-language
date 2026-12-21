fn sign_num(v: f64) -> i64 {
    if v > 0.0 { return 1; }
    if v < 0.0 { return -1; }
    return 0;
}
fn reciprocal(n: i64) -> f64 {
    let mut x: f64 = 0.0;
    if n > 0 {
        x = -0.0;
    }
    return 1.0 / x;
}
fn main() -> i32 {
    let t = time_ns() + 1;
    println(sign_num(reciprocal(t)));
    println(sign_num(reciprocal(-t)));
    return 0;
}
