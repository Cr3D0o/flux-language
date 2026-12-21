fn pick(flag: bool, a: i64, b: i64) -> i64 {
    if flag {
        if flag {
            return a + 1;
        } else {
            return a + 2;
        }
    } else {
        if flag {
            return b + 3;
        } else {
            return b + 4;
        }
    }
}
fn main() -> i32 {
    let t = time_ns() + 1;
    println(pick(t > 0, 7, 9));
    println(pick(t < 0, 7, 9));
    return 0;
}
