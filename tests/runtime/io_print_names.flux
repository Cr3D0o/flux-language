mod geo {
    pub struct Rect { pub w: i64, pub h: i64 }
    pub enum Shape {
        Dot,
        Pair(i64, i64),
    }
}

use geo::Rect;

struct Box<T> { value: T }
enum Wrap<T> { One(T), Empty }

fn main() -> i32 {
    let r = geo::Rect { w: 2, h: 3 };
    println(r);
    println(format("{}", r));
    let s = geo::Shape::Pair(1, 4);
    println(s);
    println(format("{}", s));

    let b = Box::<Rect> { value: geo::Rect { w: 2, h: 3 } };
    println(b);
    println(format("{}", b));
    println(Box::<i64> { value: 9 });
    println(Wrap::<Rect>::One(geo::Rect { w: 2, h: 3 }));
    println(Wrap::<Box<i64>>::One(Box::<i64> { value: 9 }));

    let nested = Box::<Wrap<Rect>> { value: Wrap::<Rect>::One(geo::Rect { w: 2, h: 3 }) };
    println(nested);
    println(format("{}", nested));
    0
}
