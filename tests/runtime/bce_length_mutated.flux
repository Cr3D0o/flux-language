fn main() -> i32 {
    let mut v = vec_new::<i64>();
    let mut i = 0;
    let mut sum: i64 = 0;
    while i < 10 {
        v.push(i as i64);
        sum += v[i];
        i += 1;
    }
    println(sum);
    return 0;
}
