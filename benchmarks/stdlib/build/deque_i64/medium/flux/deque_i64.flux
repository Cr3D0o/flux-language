fn main() -> i32 {
    let n: usize = 1000000;
    let mut dq = deque_with_capacity::<i64>(64);
    let mut state: u64 = 88172645463325252;
    let mut sum: u64 = 0;
    let mut i: usize = 0;
    while i < n {
        state = state * 6364136223846793005 + 1442695040888963407;
        let v: i64 = ((state >> 20) & 65535) as i64;
        dq.push_back(v);
        i += 1;
    }
    i = 0;
    while i < n / 2 {
        sum += dq.pop_front_or(0) as u64;
        i += 1;
    }
    i = 0;
    while i < n / 2 {
        state = state * 6364136223846793005 + 1442695040888963407;
        let v: i64 = ((state >> 20) & 65535) as i64;
        dq.push_front(v);
        i += 1;
    }
    i = 0;
    while i < n / 4 {
        sum += dq.pop_front_or(0) as u64;
        i += 1;
    }
    i = 0;
    while i < n / 4 {
        sum += dq.pop_back_or(0) as u64;
        i += 1;
    }
    while !dq.is_empty() {
        sum += dq.pop_front_or(0) as u64;
    }
    println(dq.len());
    println(sum);
    return 0;
}
