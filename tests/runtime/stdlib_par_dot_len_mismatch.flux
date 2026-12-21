fn main() -> i32 {
    let a: [f32; 2] = [1.0, 2.0];
    let b: [f32; 3] = [1.0, 2.0, 3.0];
    println(par_dot_f32(&a, &b));
    return 0;
}
