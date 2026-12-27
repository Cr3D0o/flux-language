async fn f() -> i64 { return 1; }
fn main() -> i32 { let t = spawn f(); println(join(t)); return 0; }
