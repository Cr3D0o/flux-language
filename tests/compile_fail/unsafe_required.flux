fn main() -> i32 {
    let x: i64 = 1;
    let p: *i64 = &x as *i64;
    println(ptr_read(p));
    return 0;
}
