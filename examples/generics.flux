fn add<T>(a: T, b: T) -> T {
    return a + b;
}

struct Pair<T> {
    first: T,
    second: T,
}

fn main() -> i32 {
    let a = add::<i64>(20, 22);
    println(a);
    let b = add::<f64>(1.5, 2.25);
    println(b);
    let p = Pair::<i64> { first: 3, second: 4 };
    println(p.first + p.second);
    return 0;
}
