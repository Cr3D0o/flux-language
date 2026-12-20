fn square(x: i64) -> i64 {
    return x * x;
}

fn mix(a: i64, b: i64) -> i64 {
    return a * 1000 + b;
}

fn main() -> i32 {
    println(threads());
    let t = spawn square(12);
    let r = join(t);
    println(r);
    let t2 = spawn mix(7, 9);
    let t3 = spawn mix(1, 2);
    let a = join(t2);
    let b = join(t3);
    println(a);
    println(b);
    let start = time_ns();
    let mut acc: i64 = 0;
    for i in 0..1000 {
        acc += i;
    }
    let end = time_ns();
    println(acc);
    if end >= start {
        println("clock-ok");
    }
    return 0;
}
