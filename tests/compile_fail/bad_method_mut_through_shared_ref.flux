struct P { x: i64 }
impl P { fn bump(&mut self) { self.x = self.x + 1; } }
fn main() -> i32 {
    let p = P { x: 1 };
    let r = &p;
    r.bump();
    0
}
