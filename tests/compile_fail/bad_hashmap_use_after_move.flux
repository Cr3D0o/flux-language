fn main() -> i32 {
    let mut m = hash_map_new::<i64, i64>();
    m.insert(1, 2);
    let m2 = m;
    println(m2.len());
    println(m.len());
    return 0;
}
