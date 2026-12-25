mod geo {
    pub struct Point { pub x: i64 }

    impl Point {
        pub fn new(x: i64) -> Self { Self { x: x } }
    }

    trait Hidden {
        fn base(&self) -> i64;
        fn leak(&self) -> i64 { self.base() * 10 }
    }

    impl Hidden for Point {
        fn base(&self) -> i64 { self.x }
    }

    pub fn make(x: i64) -> Point { Point::new(x) }
}

use geo::Point;

fn main() -> i32 {
    let p = geo::make(2);
    println(p.leak());
    0
}
