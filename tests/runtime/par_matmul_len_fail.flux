fn main() -> i32 {
    let mut c = vec_with_capacity::<f64>(4);
    let mut a = vec_with_capacity::<f64>(9);
    let mut b = vec_with_capacity::<f64>(9);
    c.push(0.0); c.push(0.0); c.push(0.0); c.push(0.0);
    for i in 0..9 {
        a.push(i as f64);
        b.push(i as f64);
    }
    par_matmul(&mut c, &a, &b, 3);
    return 0;
}
