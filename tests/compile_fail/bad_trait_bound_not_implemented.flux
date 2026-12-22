struct P { x: i64 }
trait T { fn a(&self) -> i64; }
fn f<X: T>(x: &X) -> i64 { x.a() }
fn main() -> i32 {
    let p = P { x: 1 };
    println(f(&p));
    0
}
