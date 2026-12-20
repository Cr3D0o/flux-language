fn inc(x: i64) -> i64 {
    return x + 1;
}

fn main() -> i32 {
    let mut i: i64 = 0;
    let mut s: i64 = 0;
    while i < 5 {
        s += inc(i);
        i += 1;
    }
    println(s);
    let mut t: i64 = 0;
    for j in 0..4 {
        t += inc(j);
    }
    println(t);
    let c = true;
    let v = if c { inc(10) } else { inc(20) };
    println(v);
    return 0;
}
