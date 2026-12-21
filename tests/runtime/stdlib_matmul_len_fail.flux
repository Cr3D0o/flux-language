fn main() -> i32 {
    let mut c = vec_new::<f32>();
    let mut a = vec_new::<f32>();
    let mut b = vec_new::<f32>();
    for x in 0..4 {
        c.push(0.0);
        a.push(1.0);
        b.push(1.0);
    }
    matmul_f32(&mut c, &a, &b, 3);
    return 0;
}
