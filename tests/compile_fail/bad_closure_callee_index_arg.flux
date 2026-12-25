fn discard_calls(calls: Vec<fn(i64) -> i64>) -> i64 {
    return calls.len() as i64;
}

fn main() -> i32 {
    let mut calls = vec_new::<fn(i64) -> i64>();
    calls.push(move |x| x + 1);
    println((calls[0])(discard_calls(calls)));
    0
}
