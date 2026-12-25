fn main() -> i32 {
    let f = || {
        let g = || 1;
        g()
    };
    println(f());
    0
}
