fn child(seed: i64) -> i64 {
    let iters: i64 = 500 + ((seed * 37) % 4000);
    let mut x: i64 = seed;
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < iters {
        x = (x * 1103515245 + 12345) & 2147483647;
        s += x & 1023;
        i += 1;
    }
    return s;
}

fn branch(base: i64, count: i64) -> i64 {
    let mut sum: i64 = 0;
    let mut k: i64 = 0;
    while k < count {
        let t = spawn child(base + k);
        sum += join(t);
        k += 1;
    }
    return sum;
}

fn main() -> i32 {
    let t0 = spawn branch(1, 128);
    let t1 = spawn branch(1001, 128);
    let t2 = spawn branch(2001, 128);
    let t3 = spawn branch(3001, 128);
    let t4 = spawn branch(4001, 128);
    let t5 = spawn branch(5001, 128);
    let t6 = spawn branch(6001, 128);
    let t7 = spawn branch(7001, 128);
    let mut total: i64 = 0;
    total += join(t0);
    total += join(t1);
    total += join(t2);
    total += join(t3);
    total += join(t4);
    total += join(t5);
    total += join(t6);
    total += join(t7);
    println(total);
    return 0;
}
