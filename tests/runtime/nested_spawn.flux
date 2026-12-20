fn leaf(x: i64) -> i64 {
    return x + 1;
}

fn inner(x: i64) -> i64 {
    let t = spawn leaf(x);
    return join(t) * 2;
}

fn main() -> i32 {
    let t = spawn inner(20);
    println(join(t));
    return 0;
}
