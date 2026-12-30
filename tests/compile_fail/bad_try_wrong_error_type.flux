fn make_string_err() -> Result<i64, String> {
    return Result::Ok(1);
}

fn f() -> Result<i64, i64> {
    let v = make_string_err()?;
    return Result::Ok(v);
}

fn main() -> i32 {
    0
}
