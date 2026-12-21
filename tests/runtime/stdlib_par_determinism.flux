fn main() -> i32 {
    let n: usize = 50000;
    let mut a = vec_with_capacity::<f64>(n);
    let mut b = vec_with_capacity::<f64>(n);
    let mut i: usize = 0;
    while i < n {
        let v = ((i % 17) as f64) * 0.25 - 1.5;
        a.push(v);
        b.push(v * 0.5 + 1.0);
        i += 1;
    }
    println(par_sum_f64(&a));
    println(par_dot_f64(&a, &b));
    println(par_min_f64(&a));
    println(par_max_f64(&a));
    let mut fa = vec_with_capacity::<f32>(n);
    let mut fb = vec_with_capacity::<f32>(n);
    i = 0;
    while i < n {
        let fv = ((i % 13) as f32) * 0.125 - 0.5;
        fa.push(fv);
        fb.push(fv * 0.25 + 1.0);
        i += 1;
    }
    println(par_sum_f32(&fa));
    println(par_dot_f32(&fa, &fb));
    return 0;
}
