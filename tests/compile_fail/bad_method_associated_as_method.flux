struct P { x: i64 }
impl P {
    fn new(x: i64) -> P { P { x: x } }
    fn get(&self) -> i64 { self.x }
}
fn main() -> i32 {
    let p = P { x: 1 };
    println(p.new(2));
    0
}
