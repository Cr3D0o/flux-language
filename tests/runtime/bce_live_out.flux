fn main() -> i32 {
    let mut v = vec_new::<i64>();
    for i in 0..8usize {
        v.push(i as i64);
    }
    let mut last: i64 = 0;
    let n: usize = 8;
    for i in 0..n {
        last = v[i];
    }
    println(last);
    return 0;
}
