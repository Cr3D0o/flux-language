use std::collections::VecDeque;

fn main() {
    let n: usize = 1000000;
    let mut dq: VecDeque<i64> = VecDeque::with_capacity(64);
    let mut state: u64 = 88172645463325252;
    let mut sum: u64 = 0;
    for _ in 0..n {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        dq.push_back(((state >> 20) & 65535) as i64);
    }
    for _ in 0..n / 2 {
        sum += dq.pop_front().unwrap_or(0) as u64;
    }
    for _ in 0..n / 2 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        dq.push_front(((state >> 20) & 65535) as i64);
    }
    for _ in 0..n / 4 {
        sum += dq.pop_front().unwrap_or(0) as u64;
    }
    for _ in 0..n / 4 {
        sum += dq.pop_back().unwrap_or(0) as u64;
    }
    while let Some(v) = dq.pop_front() {
        sum += v as u64;
    }
    println!("{}", dq.len());
    println!("{}", sum);
}
