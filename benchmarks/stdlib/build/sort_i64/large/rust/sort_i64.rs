fn main() {
    let n: usize = 1000000;
    let mut v: Vec<i64> = Vec::with_capacity(n);
    let mut state: u64 = 88172645463325252;
    for _ in 0..n {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        v.push(((state >> 16) & 1048575) as i64);
    }
    v.sort();
    let mut sum: u64 = 0;
    for x in &v {
        sum += (*x & 65535) as u64;
    }
    println!("{}", v[0]);
    println!("{}", v[n - 1]);
    println!("{}", sum);
}
