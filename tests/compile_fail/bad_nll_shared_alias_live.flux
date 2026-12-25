fn touch(r: &i64) -> i64 {
    return 0;
}

fn main() -> i32 {
    let mut x: i64 = 1;
    let r = &x;
    let q = r;
    x = 2;
    let t = touch(q);
    return 0;
}
