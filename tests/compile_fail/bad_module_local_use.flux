mod a { pub fn f() -> i64 { 1 } }
fn main() -> i32 {
    use a::f;
    0
}
