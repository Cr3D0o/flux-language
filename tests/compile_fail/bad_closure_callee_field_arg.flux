struct Holder {
    f: fn(i64) -> usize,
    pad: i64,
}

fn discard_h(h: Holder) -> i64 {
    return 1;
}

fn main() -> i32 {
    let s = string_from("abcd");
    let h = Holder { f: move |x: i64| s.len() + x as usize, pad: 0 };
    println((h.f)(discard_h(h)));
    0
}
