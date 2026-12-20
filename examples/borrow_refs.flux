struct Point {
    x: i64,
    y: i64,
}

fn sum(p: &Point) -> i64 {
    return p.x + p.y;
}

fn bump(p: &mut Point) {
    p.x += 1;
}

fn main() -> i32 {
    let mut p = Point { x: 1, y: 2 };
    println(sum(&p));
    bump(&mut p);
    println(p.x);
    let q = Point { x: 10, y: 20 };
    let r = &q;
    println(sum(r));
    return 0;
}
