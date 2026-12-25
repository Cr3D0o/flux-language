mod geo {
    pub struct Point { pub x: i64 }

    impl Point {
        pub fn new(x: i64) -> Self { Self { x: x } }
        fn make(x: i64) -> Self { Self { x: x } }
    }
}

use geo::Point;

fn main() -> i32 {
    let p = Point::make(1);
    0
}
