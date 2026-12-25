struct Holder {
    f: fn() -> i64,
}

fn main() -> i32 {
    let mut n = 0;
    let c = Holder { f: move || { n += 1; n } };
    println((c.f)());
    0
}
