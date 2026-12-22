struct P { x: i64 }
impl P { fn take(self) -> i64 { self.x } }
fn main() -> i32 {
    let p = P { x: 1 };
    let r = &p;
    println(r.take());
    0
}
