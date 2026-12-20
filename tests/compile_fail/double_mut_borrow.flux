fn main() -> i32 {
    let mut x: i64 = 1;
    let a = &mut x;
    let b = &mut x;
    let p: *mut i64 = a as *mut i64;
    let q: *mut i64 = b as *mut i64;
    unsafe {
        ptr_write(p, 2);
        println(ptr_read(q));
    }
    return 0;
}
