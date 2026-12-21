include!("../common.rs");

fn main() {
    let n: usize = if bench_small() { 100000 } else { 8000000 };
    let reps = 16usize;
    let nt = bench_threads();
    let mut v = vec![0i64; n];
    for i in 0..n {
        v[i] = ((i as i64) * 1103515245 + 12345) & 1023;
    }
    let chunk = (n + nt - 1) / nt;
    let total = std::thread::scope(|s| {
        let handles: Vec<_> = v
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    let mut sum: i64 = 0;
                    for _ in 0..reps {
                        for &x in part {
                            sum += x;
                        }
                    }
                    sum
                })
            })
            .collect();
        let mut total: i64 = 0;
        for h in handles {
            total += h.join().unwrap();
        }
        total
    });
    println!("{}", total);
}
