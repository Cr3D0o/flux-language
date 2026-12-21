include!("../common.rs");

fn main() {
    let n: usize = if bench_small() { 100000 } else { 4000000 };
    let nt = bench_threads();
    let mut v = vec![0.0f64; n];
    for i in 0..n {
        v[i] = (i % 1000) as f64 * 0.001;
    }
    std::thread::scope(|s| {
        let chunk = (n + nt - 1) / nt;
        for part in v.chunks_mut(chunk) {
            s.spawn(move || {
                for _pass in 0..8 {
                    for x in part.iter_mut() {
                        *x *= 1.0001;
                    }
                }
            });
        }
    });
    println!("{}", (v[0] * 1000000.0) as i64);
    println!("{}", (v[n - 1] * 1000000.0) as i64);
}
