mod geo {
    pub struct Point { pub x: i64 }
    pub fn make() -> Point { Point { x: 1 } }
}

mod ext {
    use super::geo::Point;

    impl Point {
        fn secret(&self) -> i64 { self.x }
    }
}

use geo::Point;

fn main() -> i32 {
    let p = geo::make();
    println(p.secret());
    0
}
