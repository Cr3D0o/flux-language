fn main() -> i32 {
    let n: usize = @N@;
    let total = n * n;
    let scale: f32 = 0.01;
    let mut a = vec_with_capacity::<f32>(total);
    let mut b = vec_with_capacity::<f32>(total);
    let mut c = vec_with_capacity::<f32>(total);
    let mut i: usize = 0;
    while i < total {
        a.push(((i * 17 + 3) % 100) as f32 * scale);
        b.push(((i * 31 + 7) % 100) as f32 * scale);
        c.push(0.0);
        i += 1;
    }
    matmul_f32(&mut c, &a, &b, n);
    let c0 = (((c[0] as f64) * 100.0) + 0.5) as i64;
    let cl = (((c[total - 1] as f64) * 100.0) + 0.5) as i64;
    println(c0);
    println(cl);
    return 0;
}
