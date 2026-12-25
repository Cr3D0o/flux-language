struct Holder {
    r: &i64,
}

fn main() -> i32 {
    let x: i64 = 1;
    let h = Holder { r: &x };
    return 0;
}
