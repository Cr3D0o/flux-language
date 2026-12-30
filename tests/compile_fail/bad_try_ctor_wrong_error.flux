fn f() -> Result<i64, String> {
    let v = Result::Err(7i64)?;
    return Result::Ok(v);
}

fn main() -> i32 {
    0
}
