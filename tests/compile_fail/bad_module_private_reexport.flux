mod a {
    fn hidden() -> i64 { 1 }
    pub use self::hidden;
}
fn main() -> i32 { 0 }
