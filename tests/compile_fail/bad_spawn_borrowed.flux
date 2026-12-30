fn f(x: &i64) -> i64 { return 1; }
fn main() -> i32 {
    let x: i64 = 1;
    let t = spawn f(&x);
    println(join(t));
    return 0;
}
