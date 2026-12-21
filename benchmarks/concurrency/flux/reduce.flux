fn main() -> i32 {
    let n: usize = 8000000;
    let reps: usize = 16;
    let mut v = vec_with_capacity::<i64>(n);
    for i in 0..n {
        v.push(((i as i64) * 1103515245 + 12345) & 1023);
    }
    let mut total: i64 = 0;
    for rep in 0..reps {
        let _ = rep;
        let mut s: i64 = 0;
        for i in 0..n {
            s += v[i];
        }
        total += s;
    }
    println(total);
    return 0;
}
