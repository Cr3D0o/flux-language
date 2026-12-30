fn f() -> Result<i64, i64> {
    let g = |x: i64| {
        let v = Result::Ok(x)?;
        return v;
    };
    let r = g(1);
    return Result::Ok(r);
}

fn main() -> i32 {
    0
}
