fn main() -> i32 {
    let mut c = vec_with_capacity::<i64>(4);
    let a = vec_with_capacity::<i64>(4);
    let b = vec_with_capacity::<i64>(4);
    par_matmul(&mut c, &a, &b, 2);
    return 0;
}
