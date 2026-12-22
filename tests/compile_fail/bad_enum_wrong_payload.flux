enum Shape { Circle(i64), Empty }

fn main() -> i32 {
    let s = Shape::Circle(true);
    return match s { Shape::Circle(_) => 0, Shape::Empty => 1 };
}
