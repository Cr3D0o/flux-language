fn main() {
    let n: usize = @N@;
    let total = n * n;
    let mut a: Vec<f32> = Vec::with_capacity(total);
    let mut b: Vec<f32> = Vec::with_capacity(total);
    let mut c: Vec<f32> = Vec::with_capacity(total);
    for i in 0..total {
        a.push(((i * 17 + 3) % 100) as f32 * 0.01);
        b.push(((i * 31 + 7) % 100) as f32 * 0.01);
        c.push(0.0);
    }
    for i in 0..n {
        let row = i * n;
        for j in 0..n {
            c[row + j] = 0.0;
        }
        for k in 0..n {
            let aik = a[row + k];
            let brow = k * n;
            for j in 0..n {
                c[row + j] += aik * b[brow + j];
            }
        }
    }
    let c0 = (c[0] as f64 * 100.0 + 0.5) as i64;
    let cl = (c[total - 1] as f64 * 100.0 + 0.5) as i64;
    println!("{}", c0);
    println!("{}", cl);
}
