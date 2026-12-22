struct Pair<T> { a: T, b: T }
trait Has { fn has(&self) -> i64; }
impl Has for Pair<i64> { fn has(&self) -> i64 { self.a } }
fn need<X: Has>(v: &X) -> i64 { v.has() }
fn main() -> i32 {
    let p: Pair<String> = Pair { a: "x".to_string(), b: "y".to_string() };
    println(need(&p));
    0
}
