include!("../common.rs");

fn main() {
    let n: usize = if bench_small() { 128 } else { 512 };
    let nt = bench_threads();
    let total = n * n;
    let mut a = vec![0.0f64; total];
    let mut b = vec![0.0f64; total];
    let mut c = vec![0.0f64; total];
    for i in 0..total {
        a[i] = ((i * 17 + 3) % 100) as f64 * 0.01;
        b[i] = ((i * 31 + 7) % 100) as f64 * 0.01;
    }
    std::thread::scope(|s| {
        let chunk_rows = (n + nt - 1) / nt;
        let mut c_rest = c.as_mut_slice();
        let mut a_rest = a.as_slice();
        let b_ref = b.as_slice();
        let mut start = 0;
        while start < n {
            let rows = chunk_rows.min(n - start);
            let elems = rows * n;
            let (c_part, c_next) = c_rest.split_at_mut(elems);
            let (a_part, a_next) = a_rest.split_at(elems);
            c_rest = c_next;
            a_rest = a_next;
            let row_start = start;
            s.spawn(move || {
                for r in 0..rows {
                    let row = row_start + r;
                    let c_off = r * n;
                    let crow = &mut c_part[c_off..c_off + n];
                    let arow = &a_part[r * n..r * n + n];
                    for j in 0..n {
                        crow[j] = 0.0;
                    }
                    for k in 0..n {
                        let aik = arow[k];
                        let brow = &b_ref[k * n..k * n + n];
                        for j in 0..n {
                            crow[j] += aik * brow[j];
                        }
                    }
                }
            });
            start += rows;
        }
    });
    println!("{}", (c[0] * 1000000.0) as i64);
    println!("{}", (c[total - 1] * 1000000.0) as i64);
}
