fn main() {
    let iters: usize = 500_000;
    let mut total: i64 = 0;
    for k in 0..iters {
        let mut v: Vec<i64> = Vec::with_capacity(8);
        let mut j: i64 = 0;
        while j < 8 {
            v.push((k as i64) + j);
            j += 1;
        }
        std::hint::black_box(&v);
        total += v[0] + v[7];
    }
    println!("{}", total);
}
