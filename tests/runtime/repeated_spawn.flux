fn work(x: i64) -> i64 {
    return x * 2 + 1;
}

fn main() -> i32 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i < 200 {
        let t = spawn work(i);
        total += join(t);
        i += 1;
    }
    println(total);
    return 0;
}
