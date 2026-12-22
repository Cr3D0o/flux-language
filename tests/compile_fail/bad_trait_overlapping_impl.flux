struct Pair<T> { a: T, b: T }
trait Has { fn has(&self) -> i64; }
impl<T> Has for Pair<T> { fn has(&self) -> i64 { 1 } }
impl Has for Pair<i64> { fn has(&self) -> i64 { self.a } }
fn main() -> i32 { 0 }
