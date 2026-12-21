fn main() -> i32 {
    let n: usize = 1000000;
    let mut m = hash_map_with_capacity::<i64, i64>(n);
    let mut state: u64 = 88172645463325252;
    let mut i: usize = 0;
    while i < n {
        state = state * 6364136223846793005 + 1442695040888963407;
        let k: i64 = (state % 1000003) as i64;
        let v: i64 = ((state >> 20) & 65535) as i64;
        m.insert(k, v);
        i += 1;
    }
    let mut sum: u64 = 0;
    i = 0;
    state = 88172645463325252;
    while i < n {
        state = state * 6364136223846793005 + 1442695040888963407;
        let k: i64 = (state % 1000003) as i64;
        sum += m.get_or(k, 0) as u64;
        i += 1;
    }
    let mut r: usize = 0;
    while r < n / 4 {
        let k: i64 = (r % 1000003) as i64;
        let removed = m.remove_or(k, -1);
        if removed >= 0 {
            sum += removed as u64;
        }
        r += 1;
    }
    println(m.len());
    println(sum);
    return 0;
}
