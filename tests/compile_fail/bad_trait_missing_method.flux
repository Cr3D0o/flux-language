struct P { x: i64 }
trait T { fn a(&self) -> i64; fn b(&self) -> i64; }
impl T for P { fn a(&self) -> i64 { self.x } }
fn main() -> i32 { 0 }
