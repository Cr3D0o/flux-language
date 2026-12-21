fn main() -> i32 {
    let n: usize = 2000000;
    let passes: usize = 4;
    let mut a = vec_with_capacity::<f64>(n);
    let mut b = vec_with_capacity::<f64>(n);
    let mut c = vec_with_capacity::<f64>(n);
    for i in 0..n {
        a.push(((i * 17 + 3) % 100) as f64 * 0.01);
        b.push(((i * 31 + 7) % 100) as f64 * 0.01);
        c.push(0.0);
    }
    for pass in 0..passes {
        let _ = pass;
        for i in 0..n {
            c[i] = a[i] * b[i];
        }
        for i in 0..n {
            c[i] = c[i] + a[i];
        }
    }
    println((c[0] * 1000000.0) as i64);
    println((c[n - 1] * 1000000.0) as i64);
    return 0;
}
