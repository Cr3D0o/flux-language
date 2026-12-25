fn touch(r: &i64) -> i64 {
    return 0;
}

fn main() -> i32 {
    let mut x: i64 = 1;
    let r = &x;
    let mut i: i64 = 0;
    while i < 2 {
        let t = touch(r);
        x = 2;
        i += 1;
        continue;
    }
    return 0;
}
