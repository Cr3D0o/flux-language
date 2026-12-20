struct Point {
    x: i64,
    y: i64,
}

struct Line {
    start: Point,
    end: Point,
}

fn sum_point(p: Point) -> i64 {
    return p.x + p.y;
}

fn main() -> i32 {
    let mut p = Point { x: 3, y: 4 };
    p.x = 10;
    println(p.x + p.y);
    println(sum_point(p));
    let l = Line { start: p, end: Point { x: 100, y: 200 } };
    println(l.start.x + l.end.y);
    return 0;
}
