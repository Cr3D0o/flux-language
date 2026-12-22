struct Point { x: i64, y: i64 }

impl Point {
    fn new(x: i64, y: i64) -> Point { Point { x: x, y: y } }
    fn sum(&self) -> i64 { self.x + self.y }
    fn translate(&mut self, dx: i64, dy: i64) {
        self.x = self.x + dx;
        self.y = self.y + dy;
    }
    fn scaled(self, k: i64) -> Point { Point { x: self.x * k, y: self.y * k } }
    fn add_scored<U: Scored>(&self, other: &U) -> i64 { self.sum() + other.score() }
}

struct Pair<T> { a: T, b: T }

impl<T> Pair<T> {
    fn new(a: T, b: T) -> Pair<T> { Pair { a: a, b: b } }
    fn first(&self) -> T { self.a }
    fn set_first(&mut self, v: T) { self.a = v; }
}

trait Scored {
    fn score(&self) -> i64;
    fn bonus(&self) -> i64 { self.score() + 1 }
}

impl Scored for Point {
    fn score(&self) -> i64 { self.sum() }
}

impl Scored for Pair<i64> {
    fn score(&self) -> i64 { self.a + self.b }
}

impl Scored for i64 {
    fn score(&self) -> i64 { 3 }
}

trait Label {
    fn label(&self) -> i64;
    fn tag(&self) -> i64 { self.label() * 2 }
}

impl Label for Point {
    fn label(&self) -> i64 { self.x }
}

fn total<T: Scored>(a: &T, b: &T) -> i64 { a.bonus() + b.bonus() }
fn combined<T: Scored, U: Label>(a: &T, b: &U) -> i64 { a.score() + b.tag() }

enum Maybe<T> { None, Some(T) }

impl<T> Maybe<T> {
    fn is_none(&self) -> bool { false }
}

impl Maybe<i64> {
    fn unwrap_or(self, d: i64) -> i64 {
        match self { Maybe::None => d, Maybe::Some(x) => x }
    }
}

struct Owned { text: String }

impl Owned {
    fn new(s: str) -> Owned { Owned { text: s.to_string() } }
    fn append(&mut self, s: str) { self.text.push_str(s); }
    fn size(&self) -> usize { self.text.len() }
    fn consume_len(self) -> usize { self.text.len() }
}

fn main() -> i32 {
    let mut p = Point::new(2, 3);
    p.translate(1, 4);
    println(p.sum());
    let p2 = p.scaled(2);
    println(p2.sum());
    let mut pair: Pair<i64> = Pair::new(4, 5);
    println(pair.first());
    pair.set_first(7);
    println(pair.first());
    let q = Pair::<i64>::new(1, 2);
    println(q.first());
    println(total(&q, &q));
    println(combined(&p, &p));
    let n: i64 = 9;
    println(total(&n, &n));
    let m: Maybe<i64> = Maybe::Some(42);
    println(m.unwrap_or(0));
    let m2: Maybe<i64> = Maybe::None;
    println(m2.unwrap_or(9));
    let mut o = Owned::new("ab");
    o.append("cd");
    println(o.size());
    println(o.consume_len());
    println(p.add_scored(&pair));
    0
}
