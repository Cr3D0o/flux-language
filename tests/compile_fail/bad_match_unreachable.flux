enum Color { Red, Green }

fn main() -> i32 {
    let c = Color::Red;
    let x = match c {
        Color::Red => 1,
        Color::Red => 2,
        _ => 3
    };
    return x;
}
