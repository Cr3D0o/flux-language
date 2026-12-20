fn main() -> i32 {
    let mut x: i64 = 41;
    let p: *mut i64 = &mut x as *mut i64;
    unsafe {
        ptr_write(p, 42);
        println(ptr_read(p));
    }
    let y: i64 = 7;
    let q: *i64 = &y as *i64;
    unsafe {
        println(ptr_read(q));
    }
    return 0;
}
