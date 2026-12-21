comptime fn fib(n: i64) -> i64 {
    if n < 2 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

const FIB35: i64 = fib(35);

fn main() -> i32 {
    println(FIB35);
    return 0;
}
