mod outer {
    mod inner {
        pub fn f() -> i64 { 1 }
    }
}
use outer::inner::f;
fn main() -> i32 { 0 }
