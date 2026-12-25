fn main() -> i32 {
    let g = match 1 {
        _ => { let x = 5; || x + 1 }
    };
    println(g());
    0
}
