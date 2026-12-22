enum E { A(String) }
fn f(e: &E) -> usize { match e { E::A(s) => s.len() } }
fn main() -> i32 { 0 }
