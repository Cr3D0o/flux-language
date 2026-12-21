fn main() -> i32 {
    let v = vec_with_capacity::<i64>(4);
    v.push(1);
    par_scale(&v, 2);
    return 0;
}
