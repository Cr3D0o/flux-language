fn dangling() -> &i64 {
    let x: i64 = 5;
    return &x;
}

fn main() -> i32 {
    let y = dangling();
    return 0;
}
