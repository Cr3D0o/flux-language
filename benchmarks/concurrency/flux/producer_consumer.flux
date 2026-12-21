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
    let items: i64 = 100000;
    let ch = channel_new(256);
    let p1 = spawn produce(ch, items, 0);
    let p2 = spawn produce(ch, items, 1000000);
    let c1 = spawn consume(ch, items);
    let c2 = spawn consume(ch, items);
    let mut sent: i64 = 0;
    sent += join(p1);
    sent += join(p2);
    let mut got: i64 = 0;
    got += join(c1);
    got += join(c2);
    channel_close(ch);
    println(sent);
    println(got);
    return 0;
}
