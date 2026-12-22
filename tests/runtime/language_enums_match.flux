enum Color { Red, Green, Blue }
enum Shape { Circle(i64), Rect { w: i64, h: i64 }, Empty }
enum Option<T> { None, Some(T) }
enum Pair { Both(Option<i64>, Option<i64>), Empty }

fn area(s: Shape) -> i64 {
    match s {
        Shape::Circle(r) => 3 * r * r,
        Shape::Rect { w, h } => w * h,
        Shape::Empty => 0
    }
}

fn sum_pair(p: Pair) -> i64 {
    match p {
        Pair::Both(Option::Some(a), Option::Some(b)) => a + b,
        Pair::Both(Option::Some(a), Option::None) => a,
        Pair::Both(Option::None, Option::Some(b)) => b,
        Pair::Both(Option::None, Option::None) => 0,
        Pair::Empty => -1
    }
}

fn main() -> i32 {
    let c = Color::Green;
    let count = match c { Color::Red => 1, Color::Green => 2, Color::Blue => 3 };
    println(count);
    let s = Shape::Rect { w: 3, h: 4 };
    println(area(s));
    println(area(Shape::Circle(2)));
    println(area(Shape::Empty));

    let some: Option<i64> = Option::Some(7);
    let v = match some { Option::None => 0, Option::Some(x) => x * 2 };
    println(v);
    let inferred = Option::Some(Color::Blue);
    println(match inferred {
        Option::None => 0,
        Option::Some(Color::Red) => 1,
        Option::Some(Color::Green) => 2,
        Option::Some(Color::Blue) => 3
    });

    println(match true { true => 10, false => 20 });
    let n = 5;
    println(match n { 0 => 10, 1 => 20, x if x > 3 => 30, _ => 40 });
    println(match -2 { -2 => 12, 0 => 0, _ => 1 });

    println(sum_pair(Pair::Both(Option::Some(4), Option::Some(8))));
    println(sum_pair(Pair::Both(Option::Some(4), Option::None)));
    println(sum_pair(Pair::Both(Option::None, Option::Some(8))));
    println(sum_pair(Pair::Both(Option::None, Option::None)));
    println(sum_pair(Pair::Empty));

    let owned = Option::Some(string_from("flux"));
    let len = match owned { Option::Some(text) => text.len(), Option::None => 0usize };
    println(len);
    let dropped = Option::Some(string_from("discard-me"));
    match dropped { Option::None => {}, Option::Some(_) => {} };

    let selected = match 2 {
        0 => 0,
        1 => 1,
        _ => 2
    };
    println(selected);
    let guard_true = match 1 {
        1 if string_from("guard-temp").len() > 0 => 10,
        _ => 20
    };
    println(guard_true);
    let guard_false = match 1 {
        1 if string_from("guard-temp-false").len() < 0 => 10,
        _ => 20
    };
    println(guard_false);
    0
}
