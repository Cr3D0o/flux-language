fn main() -> i32 {
    let c = 2 + 3 == 5;
    let mut x: i64 = 0;
    if c {
        x = 11;
    } else {
        x = 22;
    }
    let y = x + 1;
    println(y);
    return 0;
}
