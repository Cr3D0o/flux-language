fn make_borrowed(n: i64) -> fn(i64) -> i64 {
    let g = |x: i64| x + n;
    return g;
}
fn main() -> i32 {
    0
}
