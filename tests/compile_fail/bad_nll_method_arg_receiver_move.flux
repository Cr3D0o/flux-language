struct P {
    text: String,
}

impl P {
    fn add(&mut self, v: i64) -> i64 {
        return self.text.len() as i64 + v;
    }
}

fn touch(r: &String) -> i64 {
    return r.len() as i64;
}

fn take_arg(a: i64, p: P) -> i64 {
    return a;
}

fn main() -> i32 {
    let mut p = P { text: "AAAA".to_string() };
    let r = &p.text;
    let v = p.add(take_arg(touch(r), p));
    println(v);
    return 0;
}
