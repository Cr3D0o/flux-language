struct Pair<T> { a: T, b: T }
trait Has { fn has(&self) -> i64; }
impl<T> Has for Pair<T> { fn has(&self) -> i64 { 1 } }
impl<U> Has for Pair<Vec<U>> { fn has(&self) -> i64 { 2 } }
fn main() -> i32 { 0 }
