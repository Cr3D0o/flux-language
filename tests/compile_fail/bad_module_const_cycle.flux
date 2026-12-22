mod a { pub const X: i64 = crate::b::Y + 1; }
mod b { pub const Y: i64 = crate::a::X + 1; }
fn main() -> i32 { 0 }
