struct S { x: i64 }
impl S { async fn get(&self) -> i64 { return self.x; } }
fn main() -> i32 {
    let s = S { x: 1 };
    println(s.get().await);
    return 0;
}
