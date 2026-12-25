fn pair_read(a: &i64, b: &mut i64) -> i64 {
    return 0;
}

fn main() -> i32 {
    let mut x: i64 = 1;
    let r = &x;
    let v = pair_read(r, &mut x);
    return 0;
}
