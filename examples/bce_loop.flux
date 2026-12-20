fn main() -> i32 {
    let mut v = vec_with_capacity::<i64>(8);
    for i in 0..8 {
        v.push((i * 3) as i64);
    }
    // Guard is true (5 <= len), so the fast loop drops the index checks.
    let mut i: usize = 0;
    while i < 5 {
        v[i] = v[i] + 10;
        i += 1;
    }
    for j in 0..5 {
        println(v[j]);
    }
    // Constant-length array loop: guard 4 <= 4 is true.
    let mut a: [i64; 4] = [10, 20, 30, 40];
    let mut k: usize = 0;
    while k < 4 {
        println(a[k]);
        k += 1;
    }
    return 0;
}
