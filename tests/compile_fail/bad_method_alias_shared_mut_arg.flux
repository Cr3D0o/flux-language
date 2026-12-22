struct S { s: String }
impl S {
    fn read_mut(&self, other: &mut S) -> usize { other.s.len() }
}
fn main() -> i32 {
    let mut s = S { s: "hello".to_string() };
    println(s.read_mut(&mut s));
    0
}
