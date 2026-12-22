mod util {
    fn hidden() -> i64 { 1 }
    pub fn ok() -> i64 { 2 }
}
use util::hidden;
fn main() -> i32 { 0 }
