struct P { x: i64 }
impl P { fn get(&self) -> i64 { self.x } }
fn main() -> i32 {
    println(P::get());
    0
}
