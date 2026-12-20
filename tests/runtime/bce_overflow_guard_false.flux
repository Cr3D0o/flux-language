fn main() -> i32 {
    let mut v = vec_new::<i64>();
    for i in 0..5usize {
        v.push(i as i64);
    }
    // offset 2 + limit wraps unsigned; the guard must reject this range and
    // fall back to the checked loop, which aborts at index 5.
    let limit: usize = 18446744073709551615;
    for j in 0..limit {
        let idx = j + 2;
        v[idx] = idx as i64;
    }
    println(v[0]);
    return 0;
}
