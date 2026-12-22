enum Shape { Circle(i64), Rect { w: i64, h: i64 }, Empty, Owned(String) }

impl Shape {
    fn circle(r: i64) -> Shape { Shape::Circle(r) }
    fn area(&self) -> i64 {
        match self {
            Shape::Circle(r) => 3 * r * r,
            Shape::Rect { w, h } => w * h,
            Shape::Empty => 0,
            Shape::Owned(_) => -1
        }
    }
    fn is_empty(&self) -> bool { match self { Shape::Empty => true, _ => false } }
}

fn classify(n: &i64) -> i64 {
    match n {
        0 => 10,
        x if x > 0 => x + 100,
        _ => -1
    }
}

fn main() -> i32 {
    let s = Shape::circle(2);
    println(s.area());
    println(Shape::Rect { w: 3, h: 4 }.area());
    println(Shape::Empty.area());
    let owned = Shape::Owned("abc".to_string());
    println(owned.area());
    println(s.is_empty());
    let n = 5;
    println(classify(&n));
    let z = 0;
    println(classify(&z));
    0
}
