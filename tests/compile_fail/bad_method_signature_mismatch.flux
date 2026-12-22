struct P { x: i64 }
trait T { fn a(&self, v: i64) -> i64; }
impl T for P {
    fn a(&self, v: i64, w: i64) -> i64 { self.x + v + w }
}
fn main() -> i32 { 0 }
