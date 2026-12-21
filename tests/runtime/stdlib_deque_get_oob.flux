fn main() -> i32 {
    let mut dq = deque_new::<i64>();
    dq.push_back(1);
    println(dq.get(1));
    return 0;
}
