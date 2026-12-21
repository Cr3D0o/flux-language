fn main() -> i32 {
    let n: usize = 4000000;
    let passes: usize = 8;
    let mut v = vec_with_capacity::<f64>(n);
    for i in 0..n {
        v.push((i % 1000) as f64 * 0.001);
    }
    for pass in 0..passes {
        let _ = pass;
        for i in 0..n {
            v[i] *= 1.0001;
        }
    }
    println((v[0] * 1000000.0) as i64);
    println((v[n - 1] * 1000000.0) as i64);
    return 0;
}
