fn main() -> i32 {
    let mut x: i64 = 1;
    let r = &x;
    let y: i64 = 2;
    r = &y;
    return 0;
}
