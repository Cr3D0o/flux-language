fn main() {
    let n: usize = 4096;
    let passes: usize = 2000;
    let mut a = [0i64; 4096];
    for i in 0..n {
        a[i] = ((i * 17 + 3) % 97) as i64;
    }
    let mut total = 0i64;
    for pass in 0..passes {
        let mut s = 0i64;
        for i in 0..n {
            a[i] = (a[i] * 3 + pass as i64) & 1023;
            s += a[i];
        }
        total += s;
    }
    println!("{}", total);
}
