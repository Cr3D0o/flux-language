fn main() -> i32 {
    let n: usize = 40960;
    let mut v = vec_with_capacity::<i64>(n);
    for i in 0..n {
        v.push(i as i64);
    }
    let mut total: i64 = 0;
    for i in 0..n + 1 {
        total += v[i];
    }
    println(total);
    return 0;
}
