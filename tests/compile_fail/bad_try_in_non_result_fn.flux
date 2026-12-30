fn make_result() -> Result<i64, i64> {
    return Result::Ok(1);
}

fn f() -> i64 {
    let v = make_result()?;
    return v;
}

fn main() -> i32 {
    0
}
