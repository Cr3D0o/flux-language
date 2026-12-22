struct Pair<T> { a: T, b: T }

impl<T> Pair<T> {
    fn new(a: T, b: T) -> Self { Pair { a: a, b: b } }
}

impl Pair<i64> {
    fn first(&self) -> i64 { self.a }
}

impl Pair<String> {
    fn first(&self) -> usize { self.a.len() }
}

struct P { x: i64 }

impl P {
    fn origin() -> P { P { x: 0 } }
    fn make(x: i64) -> P { Self::origin().with(x) }
    fn with(self, x: i64) -> P { P { x: x } }
}

trait Make {
    fn create(x: i64) -> Self;
    fn zero() -> Self { Self::create(0) }
}

impl Make for P {
    fn create(x: i64) -> P { P { x: x } }
}

trait Has {
    fn has(&self) -> i64;
}

impl Has for Pair<i64> {
    fn has(&self) -> i64 { self.a }
}

impl Has for Pair<String> {
    fn has(&self) -> i64 { 7 }
}

fn need<X: Has>(v: &X) -> i64 { v.has() }

trait Readable {
    fn read(&self, other: &mut P) -> i64;
    fn read_mut(&self, other: &mut P) -> i64;
}

impl Readable for P {
    fn read(&self, other: &mut P) -> i64 { other.x }
    fn read_mut(&self, other: &mut P) -> i64 { other.x + self.x }
}

fn main() -> i32 {
    let p = Pair::new(3, 4);
    println(p.first());
    let s = Pair::new("abc".to_string(), "de".to_string());
    println(s.first());
    println(P::make(9).x);
    println(P::zero().x);
    println(need(&p));
    println(need(&s));
    let q = P { x: 1 };
    let mut r = P { x: 2 };
    let rref = &q;
    println(q.read(&mut r));
    println(rref.read_mut(&mut r));
    0
}
