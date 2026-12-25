fn main() -> i32 {
    let mut x = 5;
    let f = || {
        x += 1;
        x
    };
    println(f());
    0
}
