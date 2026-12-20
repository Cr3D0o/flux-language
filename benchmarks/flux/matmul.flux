fn main() -> i32 {
    let n: usize = 256;
    let total = n * n;
    let mut a = vec_with_capacity::<f64>(total);
    let mut b = vec_with_capacity::<f64>(total);
    let mut c = vec_with_capacity::<f64>(total);
    for i in 0..total {
        a.push(((i * 17 + 3) % 100) as f64 * 0.01);
        b.push(((i * 31 + 7) % 100) as f64 * 0.01);
        c.push(0.0);
    }
    for i in 0..n {
        let row = i * n;
        for k in 0..n {
            let aik = a[row + k];
            let brow = k * n;
            for j in 0..n {
                c[row + j] += aik * b[brow + j];
            }
        }
    }
    let chk = (c[0] * 1000000.0) as i64;
    println(chk);
    return 0;
}
