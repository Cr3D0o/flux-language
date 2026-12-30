async fn first<T>(x: T) -> i64 { return 1; }
fn main() -> i32 {
    let s = string_from("x");
    let t = first(&s);
    println(t.await);
    return 0;
}
