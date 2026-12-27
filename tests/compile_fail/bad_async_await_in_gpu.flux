async fn f() -> i64 { return 1; }
gpu fn k(x: i64) { let t = f(); let y = t.await; }
fn main() -> i32 { return 0; }
