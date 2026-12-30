fn main() -> i32 {
    let r: Result<(), i64> = Result::Ok(());
    let x = match r { Result::Ok(v) => 1, Result::Err(_) => 0 };
    return x;
}
