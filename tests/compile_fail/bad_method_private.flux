mod geo {
    pub struct Point { pub x: i64 }

    impl Point {
        pub fn new(x: i64) -> Self { Self { x: x } }
        fn secret(&self) -> i64 { self.x }
    }
}

use geo::Point;

fn main() -> i32 {
    let p = Point::new(3);
    println(p.secret());
    0
}
