fn main() -> i32 {
    let n: usize = 5000000;
    let mut flags = vec_with_capacity::<i32>(n);
    for i in 0..n {
        flags.push(1);
    }
    flags[0] = 0;
    flags[1] = 0;
    let mut p: usize = 2;
    while p * p < n {
        if flags[p] != 0 {
            let mut j: usize = p * p;
            while j < n {
                flags[j] = 0;
                j += p;
            }
        }
        p += 1;
    }
    let mut count: i64 = 0;
    for i in 0..n {
        count += flags[i] as i64;
    }
    println(count);
    return 0;
}
