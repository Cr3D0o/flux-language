fn main() -> i32 {
    let mut dq = deque_new::<i64>();
    dq.push_back(1);
    let dq2 = dq;
    println(dq2.len());
    println(dq.len());
    return 0;
}
