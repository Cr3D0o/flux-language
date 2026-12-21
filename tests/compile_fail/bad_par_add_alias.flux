fn main() -> i32 {
    let mut v = vec_with_capacity::<i64>(4);
    let w = vec_with_capacity::<i64>(4);
    par_add(&mut v, &v, &w);
    return 0;
}
