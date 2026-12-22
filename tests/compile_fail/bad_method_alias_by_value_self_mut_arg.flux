struct S { s: String }
impl S {
    fn mix(self, other: &mut S) { other.s = "x".to_string(); }
}
fn main() -> i32 {
    let mut b = S { s: "a".to_string() };
    b.mix(&mut b);
    0
}
