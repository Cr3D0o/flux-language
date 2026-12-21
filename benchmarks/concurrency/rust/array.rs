include!("../common.rs");

fn main() {
    let n: usize = if bench_small() { 20000 } else { 2000000 };
    let nt = bench_threads();
    let mut a = vec![0.0f64; n];
    let mut b = vec![0.0f64; n];
    let mut c = vec![0.0f64; n];
    for i in 0..n {
        a[i] = ((i * 17 + 3) % 100) as f64 * 0.01;
        b[i] = ((i * 31 + 7) % 100) as f64 * 0.01;
    }
    std::thread::scope(|s| {
        let chunk = (n + nt - 1) / nt;
        let c_iter = c.chunks_mut(chunk);
        let a_iter = a.chunks(chunk);
        let b_iter = b.chunks(chunk);
        for ((cc, aa), bb) in c_iter.zip(a_iter).zip(b_iter) {
            s.spawn(move || {
                for _pass in 0..4 {
                    for i in 0..cc.len() {
                        cc[i] = aa[i] * bb[i];
                    }
                    for i in 0..cc.len() {
                        cc[i] = cc[i] + aa[i];
                    }
                }
            });
        }
    });
    println!("{}", (c[0] * 1000000.0) as i64);
    println!("{}", (c[n - 1] * 1000000.0) as i64);
}
