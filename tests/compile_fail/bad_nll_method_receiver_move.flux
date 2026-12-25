struct P {
    text: String,
}

impl P {
    fn len_plus(self, extra: i64) -> i64 {
        return self.text.len() as i64 + extra;
    }
}

fn touch(r: &String) -> i64 {
    return r.len() as i64;
}

fn take(p: P) -> P {
    return p;
}

fn main() -> i32 {
    let p = P { text: "AAAA".to_string() };
    let r = &p.text;
    println(take(p).len_plus(touch(r)));
    return 0;
}
