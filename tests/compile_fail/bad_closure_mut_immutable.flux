fn main() -> i32 {
    let x = 5;
    let mut f = || {
        x += 1;
        x
    };
    println(f());
    0
}
