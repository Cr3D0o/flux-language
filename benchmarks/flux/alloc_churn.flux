fn main() -> i32 {
    let iters: usize = 500000;
    let mut total: i64 = 0;
    for k in 0..iters {
        let mut v = vec_with_capacity::<i64>(8);
        let mut j = 0;
        while j < 8 {
            v.push((k as i64) + (j as i64));
            j += 1;
        }
        total += v[0] + v[7];
    }
    println(total);
    return 0;
}
