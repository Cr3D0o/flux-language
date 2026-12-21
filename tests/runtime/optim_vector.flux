fn main() -> i32 {
    let mut a: [i64; 256] = [0; 256];
    let mut i: usize = 0;
    while i < 256 {
        a[i] = (i as i64) * 3 + 1;
        i += 1;
    }
    let mut s: i64 = 0;
    i = 0;
    while i < 256 {
        s += a[i];
        i += 1;
    }
    println(s);
    return 0;
}
