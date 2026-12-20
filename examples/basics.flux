fn fib(n: i64) -> i64 {
    if n < 2 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

fn main() -> i32 {
    let mut sum: i64 = 0;
    for i in 0..10 {
        sum += i;
    }
    println(sum);
    println(fib(20));
    let mut x: i64 = 1;
    while x < 100 {
        x = x * 2;
    }
    println(x);
    let y = if x > 100 { 7 } else { 9 };
    println(y);
    return 0;
}
