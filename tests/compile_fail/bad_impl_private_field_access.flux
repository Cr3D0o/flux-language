mod geo {
    pub struct Point { pub x: i64, hidden: i64 }
    pub fn make() -> Point { Point { x: 1, hidden: 2 } }
}

use geo::Point;

impl Point {
    pub fn leak(&self) -> i64 { self.hidden }
}

fn main() -> i32 {
    let p = geo::make();
    println(p.leak());
    0
}
