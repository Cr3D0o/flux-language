fn main() -> i32 {
    let mut v = vec_with_capacity::<i64>(4);
    v.push(1);
    v.push(2);
    // Loop limit 5 is larger than len 2. The guard fails, so this must take
    // the checked fallback loop and abort at index 2 with a bounds diagnostic.
    let mut i: usize = 0;
    while i < 5 {
        v[i] = 0;
        i += 1;
    }
    return 0;
}
