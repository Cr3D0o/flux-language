fn f() -> i64 {
    let x: i64 = 5;
    return &x;
}

fn main() -> i32 {
    println(f());
    return 0;
}
