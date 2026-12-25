fn main() -> i32 {
    let g = { let x = 5; || x + 1 };
    println(g());
    0
}
