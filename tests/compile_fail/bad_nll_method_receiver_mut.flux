struct P {
    x: i64,
}

impl P {
    fn add(&mut self, v: i64) -> i64 {
        self.x += v;
        return self.x;
    }
}

fn touch(r: &i64) -> i64 {
    return 1;
}

fn make(p: &mut P) -> P {
    p.x = 100;
    return P { x: p.x };
}

fn main() -> i32 {
    let mut p = P { x: 1 };
    let r = &p.x;
    let q = make(&mut p).add(touch(r));
    println(q);
    return 0;
}
