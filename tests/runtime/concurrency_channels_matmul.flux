fn produce(ch: usize, count: i64, base: i64) -> i64 {
    let mut i: i64 = 0;
    let mut sum: i64 = 0;
    while i < count {
        let value = base + i;
        channel_send(ch, value);
        sum += value;
        i += 1;
    }
    return sum;
}

fn consume(ch: usize, count: i64) -> i64 {
    let mut i: i64 = 0;
    let mut sum: i64 = 0;
    while i < count {
        sum += channel_recv(ch);
        i += 1;
    }
    return sum;
}

fn main() -> i32 {
    let n: usize = 64;
    let total = n * n;
    let mut a = vec_with_capacity::<f64>(total);
    let mut b = vec_with_capacity::<f64>(total);
    let mut c = vec_with_capacity::<f64>(total);
    for i in 0..total {
        a.push(((i * 17 + 3) % 100) as f64 * 0.01);
        b.push(((i * 31 + 7) % 100) as f64 * 0.01);
        c.push(0.0);
    }
    par_matmul(&mut c, &a, &b, n);
    println((c[0] * 1000000.0) as i64);
    println((c[total - 1] * 1000000.0) as i64);

    let cap: usize = 16;
    let ch = channel_new(cap);
    let p1 = spawn produce(ch, 2000, 0);
    let p2 = spawn produce(ch, 2000, 100000);
    let c1 = spawn consume(ch, 2000);
    let c2 = spawn consume(ch, 2000);
    let mut sent: i64 = 0;
    sent += join(p1);
    sent += join(p2);
    let mut got: i64 = 0;
    got += join(c1);
    got += join(c2);
    channel_close(ch);
    println(sent);
    println(got);

    // Create and close more channels than the table holds to exercise reuse.
    let mut round: i64 = 0;
    while round < 100 {
        let tmp = channel_new(4);
        channel_close(tmp);
        round += 1;
    }
    println(round);

    // Two simultaneously live channels must be independent.
    let ca = channel_new(4);
    let cb = channel_new(4);
    channel_send(ca, 11);
    channel_send(cb, 22);
    println(channel_recv(ca) + channel_recv(cb));
    channel_close(ca);
    channel_close(cb);
    return 0;
}
