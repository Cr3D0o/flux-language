async fn f() -> i64 { return 1; }
fn main() -> i32 { let t = f(); let a = t.await; let b = t.await; return (a + b) as i32; }
