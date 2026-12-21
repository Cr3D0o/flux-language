fn main() -> i32 {
    let a: [f64; 2] = [1.0, 2.0];
    let b: [f64; 3] = [1.0, 2.0, 3.0];
    println(dot_f64(&a, &b));
    return 0;
}
