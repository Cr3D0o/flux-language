fn main() -> i32 {
    let r = {
        let x: i64 = 5;
        &x
    };
    let p: *i64 = r as *i64;
    unsafe {
        println(ptr_read(p));
    }
    return 0;
}
