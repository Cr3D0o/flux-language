pub trait Area {
    fn area(&self) -> i64;
    fn twice(&self) -> i64 { self.area() * 2 }
}

pub struct Rect { pub w: i64, pub h: i64 }

impl Rect {
    pub fn new(w: i64, h: i64) -> Self { Self { w: w, h: h } }
}

impl Area for Rect {
    fn area(&self) -> i64 { self.w * self.h }
}

const BONUS: i64 = crate::util::ANSWER - 20;

pub fn bonus() -> i64 { BONUS }

pub enum Shape {
    Dot,
    Pair(i64, i64),
}

pub fn classify(s: &Shape) -> i64 {
    match s {
        Shape::Dot => 0,
        Shape::Pair(a, b) => a + b,
    }
}
