struct Pair<T> { a: T, b: T }
impl Pair<i64> { fn first(&self) -> i64 { self.a } }
fn main() -> i32 {
    let s: Pair<String> = Pair { a: "x".to_string(), b: "y".to_string() };
    println(s.first());
    0
}
