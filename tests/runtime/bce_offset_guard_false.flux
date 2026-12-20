fn main() -> i32 {
    let mut v = vec_new::<i64>();
    for i in 0..5usize {
        v.push(i as i64);
    }
    let n: usize = 5;
    for j in 0..n {
        v[j + 2] = j as i64;
    }
    println(v[0]);
    return 0;
}
