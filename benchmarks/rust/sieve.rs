fn main() {
    let n: usize = 5_000_000;
    let mut flags: Vec<i32> = Vec::with_capacity(n);
    for _ in 0..n {
        flags.push(1);
    }
    flags[0] = 0;
    flags[1] = 0;
    let mut p: usize = 2;
    while p * p < n {
        if flags[p] != 0 {
            let mut j = p * p;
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
    println!("{}", count);
}
