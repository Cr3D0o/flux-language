use std::collections::HashMap;

fn main() {
    let n: usize = 1000000;
    let mut m: HashMap<i64, i64> = HashMap::with_capacity(n);
    let mut state: u64 = 88172645463325252;
    for _ in 0..n {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let k = (state % 1000003) as i64;
        let v = ((state >> 20) & 65535) as i64;
        m.insert(k, v);
    }
    let mut sum: u64 = 0;
    state = 88172645463325252;
    for _ in 0..n {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let k = (state % 1000003) as i64;
        sum += *m.get(&k).unwrap_or(&0) as u64;
    }
    for r in 0..n / 4 {
        let k = (r % 1000003) as i64;
        if let Some(v) = m.remove(&k) {
            sum += v as u64;
        }
    }
    println!("{}", m.len());
    println!("{}", sum);
}
