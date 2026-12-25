fn main() -> i32 {
    let mut x: i64 = 1;
    let r = &x;
    if true {
        x = 2;
    }
    let p: *i64 = r as *i64;
    unsafe {
        println(ptr_read(p));
    }
    return 0;
}
