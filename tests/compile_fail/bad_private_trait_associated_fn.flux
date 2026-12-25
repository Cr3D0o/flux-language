mod geo {
    pub struct Point { pub x: i64 }

    impl Point {
        pub fn new(x: i64) -> Self { Self { x: x } }
    }

    trait Hidden {
        fn make(x: i64) -> Point;
    }

    impl Hidden for Point {
        fn make(x: i64) -> Point { Point::new(x) }
    }
}

use geo::Point;

fn main() -> i32 {
    let p = Point::make(4);
    0
}
