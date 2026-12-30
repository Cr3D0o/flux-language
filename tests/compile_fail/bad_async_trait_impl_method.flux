trait T { fn get(self) -> i64; }
struct S { x: i64 }
impl T for S { async fn get(self) -> i64 { return self.x; } }
fn main() -> i32 { return 0; }
