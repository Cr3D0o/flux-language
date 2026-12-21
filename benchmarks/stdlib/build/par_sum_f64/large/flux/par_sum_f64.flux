fn main() -> i32 {
    let n: usize = 4000000;
    let mut xs = vec_with_capacity::<f64>(n);
    let mut i: usize = 0;
    while i < n {
        xs.push(((i % 8) + 1) as f64);
        i += 1;
    }
    let sum = par_sum_f64(&xs);
    let dot = par_dot_f64(&xs, &xs);
    println(sum as i64);
    println(dot as i64);
    return 0;
}
