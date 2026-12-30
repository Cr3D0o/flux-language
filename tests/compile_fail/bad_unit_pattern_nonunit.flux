fn main() -> i32 {
    let o: Option<i64> = Option::Some(5);
    let x = match o { Option::Some(()) => 1, _ => 0 };
    return x;
}
