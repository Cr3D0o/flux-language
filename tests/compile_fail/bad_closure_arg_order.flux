fn call2(f: fn() -> i64, y: i64) -> i64 {
    return f() + y;
}

fn discard(v: Vec<i64>) -> i64 {
    return v.len() as i64;
}

fn main() -> i32 {
    let mut v = vec_new::<i64>();
    v.push(7);
    let f = || v[0];
    println(call2(f, discard(v)));
    0
}
