fn identity(f: fn() -> i64) -> fn() -> i64 {
    return f;
}
fn make() -> fn() -> i64 {
    let x = 5;
    let f = || x;
    return identity(f);
}
fn main() -> i32 {
    0
}
