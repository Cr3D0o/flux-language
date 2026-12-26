const MASK: i64 = 1048575;

trait Mixer {
    fn update(&mut self, x: i64);
    fn score(&self, x: i64) -> i64;
    fn bonus(&self, x: i64) -> i64 {
        (self.score(x) + 3) & MASK
    }
}

struct Linear {
    a: i64,
    b: i64,
    bias: i64,
}

struct Quadratic {
    a: i64,
    c: i64,
    bias: i64,
}

impl Linear {
    fn new(a: i64, b: i64, bias: i64) -> Linear {
        Linear { a: a, b: b, bias: bias }
    }

    fn shift(&mut self, d: i64) {
        self.bias = (self.bias + d) & 31;
    }
}

impl Mixer for Linear {
    fn update(&mut self, x: i64) {
        self.bias = (self.bias + (x & 31)) & 31;
    }

    fn score(&self, x: i64) -> i64 {
        (self.a * x + self.b * self.bias + x) & MASK
    }
}

impl Quadratic {
    fn new(a: i64, c: i64, bias: i64) -> Quadratic {
        Quadratic { a: a, c: c, bias: bias }
    }
}

impl Mixer for Quadratic {
    fn update(&mut self, x: i64) {
        self.bias = (self.bias + ((x * 3) & 31)) & 31;
    }

    fn score(&self, x: i64) -> i64 {
        let t = x & 1023;
        (self.a * t * t + self.c * self.bias + x) & MASK
    }
}

fn drive<T: Mixer>(m: &mut T, n: i64) -> i64 {
    let mut acc: i64 = 9;
    let mut i: i64 = 0;
    while i < n {
        m.update(i + acc);
        let s = m.score(i);
        acc = (acc + s + m.bonus(i & 15)) & MASK;
        i += 1;
    }
    return acc;
}

fn main() -> i32 {
    let n: i64 = 12000000;
    let mut l = Linear::new(7, 13, 3);
    l.shift(5);
    let mut q = Quadratic::new(5, 11, 2);
    let a = drive(&mut l, n);
    let b = drive(&mut q, n);
    println((a + b) & MASK);
    return 0;
}
