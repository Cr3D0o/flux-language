fn touch(r: &i64) -> i64 {
    return 0;
}

fn main() -> i32 {
    let mut x: i64 = 1;
    let r = &x;
    for i in 0..3 {
        let t = touch(r);
        x = 2;
    }
    return 0;
}
