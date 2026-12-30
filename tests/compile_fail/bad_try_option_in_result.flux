fn make_option() -> Option<i64> {
    return Option::Some(1);
}

fn f() -> Result<i64, i64> {
    let v = make_option()?;
    return Result::Ok(v);
}

fn main() -> i32 {
    0
}
