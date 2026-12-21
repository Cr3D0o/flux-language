fn calc(a: i64, b: i64) -> i64 {
    let x = a * b + 7;
    if a > 0 {
        let y = a * b + 7;
        return x + y + (a + b) * 3;
    }
    let z = b * a + 7;
    return x + z + (b + a) * 3;
}
fn main() -> i32 {
    println(calc(4, 5));
    println(calc(0, 5));
    return 0;
}
