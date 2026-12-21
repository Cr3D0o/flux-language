fn main() -> i32 {
    let v = vec_with_capacity::<f64>(4);
    v.push(1.5);
    println(par_sum(&v));
    return 0;
}
