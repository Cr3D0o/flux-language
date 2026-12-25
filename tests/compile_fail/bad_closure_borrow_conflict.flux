fn main() -> i32 {
    let mut x = 0;
    let mut f = || {
        x += 1;
        x
    };
    let mut g = || {
        x += 2;
        x
    };
    println(f() + g());
    0
}
