fn main() -> i32 {
    let x = 10;
    let f = || x + 1;
    let g = if true { f } else { f };
    println(g());
    0
}
