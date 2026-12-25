enum Wrap {
    Value { r: &i64 },
}

fn main() -> i32 {
    let x: i64 = 1;
    let w = Wrap::Value { r: &x };
    return 0;
}
