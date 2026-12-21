fn main() {
    let n: usize = 1000000;
    let mut xs: Vec<f64> = Vec::with_capacity(n);
    for i in 0..n {
        xs.push(((i % 8) + 1) as f64);
    }
    let threads = 4usize;
    let (sum, dot) = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for t in 0..threads {
            let start = n * t / threads;
            let end = n * (t + 1) / threads;
            let slice = &xs[start..end];
            handles.push(scope.spawn(move || {
                let mut s = 0.0f64;
                let mut d = 0.0f64;
                for &v in slice {
                    s += v;
                    d += v * v;
                }
                (s, d)
            }));
        }
        let mut sum = 0.0f64;
        let mut dot = 0.0f64;
        for h in handles {
            let (s, d) = h.join().unwrap();
            sum += s;
            dot += d;
        }
        (sum, dot)
    });
    println!("{}", sum as i64);
    println!("{}", dot as i64);
}
