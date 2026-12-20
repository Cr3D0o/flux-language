fn main() -> i32 {
    let v = vec_new::<i64>();
    let w = v;
    println(v.len());
    println(w.len());
    return 0;
}
