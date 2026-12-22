struct S { s: String }
impl S {
    fn both_mut(&mut self, other: &mut S) { self.s = other.s.to_string(); }
}
fn main() -> i32 {
    let mut s = S { s: "hello".to_string() };
    s.both_mut(&mut s);
    0
}
