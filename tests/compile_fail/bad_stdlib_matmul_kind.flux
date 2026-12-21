fn main() -> i32 {
    let mut c = vec_new::<i64>();
    let a = vec_new::<i64>();
    let b = vec_new::<i64>();
    matmul_f64(&mut c, &a, &b, 0);
    return 0;
}
