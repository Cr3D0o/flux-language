struct S { a: i64, b: i64, c: i64 }
fn main() -> i32 {
    let mut s = S { a: 1, b: 2, c: 3 };
    s.a = 10;
    s.a = 20;
    s.b = 30;
    s.b = 40;
    println(s.a + s.b + s.c);
    return 0;
}
