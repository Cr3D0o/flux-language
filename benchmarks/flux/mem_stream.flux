fn main() -> i32 {
    let n: usize = 4_000_000;
    let passes: usize = 10;
    let mut a = vec_with_capacity::<f64>(n);
    let mut b = vec_with_capacity::<f64>(n);
    let mut c = vec_with_capacity::<f64>(n);
    for i in 0..n {
        a.push(((i % 1024) as f64) * 0.5);
        b.push(1.0);
        c.push(0.0);
    }
    for pass in 0..passes {
        let _ = pass;
        for i in 0..n {
            c[i] += a[i] + b[i];
        }
    }
    println(c[0] as i64);
    println(c[n - 1] as i64);
    return 0;
}
