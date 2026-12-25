mod geo {
    pub struct Point { pub x: i64, hidden: i64 }
    pub fn make(x: i64) -> Point { Point { x: x, hidden: x * 2 } }
}

use geo::Point;

fn main() -> i32 {
    let p: Point = geo::make(2);
    println(p.hidden);
    0
}
