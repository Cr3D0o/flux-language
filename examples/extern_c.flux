extern "C" fn abs(x: i32) -> i32;
extern "C" fn llabs(x: i64) -> i64;

fn main() -> i32 {
    unsafe {
        println(abs(-42));
        println(llabs(-1234567890123));
    }
    return 0;
}
