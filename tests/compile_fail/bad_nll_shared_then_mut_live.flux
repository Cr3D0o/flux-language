fn main() -> i32 {
    let mut x: i64 = 1;
    let r = &x;
    let m = &mut x;
    let p: *i64 = r as *i64;
    let q: *mut i64 = m as *mut i64;
    unsafe {
        println(ptr_read(p));
    }
    return 0;
}
