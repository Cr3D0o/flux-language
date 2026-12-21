fn main() -> i32 {
    let n: usize = 1000000;
    let mut v = vec_with_capacity::<i64>(n);
    let mut state: u64 = 88172645463325252;
    let mut i: usize = 0;
    while i < n {
        state = state * 6364136223846793005 + 1442695040888963407;
        let x: i64 = ((state >> 16) & 1048575) as i64;
        v.push(x);
        i += 1;
    }
    sort(&mut v);
    let mut sum: u64 = 0;
    i = 0;
    while i < n {
        sum += (v[i] & 65535) as u64;
        i += 1;
    }
    println(v[0]);
    println(v[n - 1]);
    println(sum);
    return 0;
}
