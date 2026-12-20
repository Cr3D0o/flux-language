fn main() -> i32 {
    let mut a = vec_new::<i64>();
    let mut b = vec_new::<i64>();
    for i in 0..12usize {
        a.push((i * 10) as i64);
        b.push((i * 100) as i64);
    }
    let n: usize = 6;
    for j in 0..n {
        a[j + 3] = a[j + 3] + 5;
    }
    let m: usize = 4;
    for j in 0..m {
        b[j + 2] = a[j + 4] + b[j + 2];
    }
    println(a[3]);
    println(a[6]);
    println(a[11]);
    println(b[2]);
    println(b[5]);
    return 0;
}
