enum Color { Red, Green, Blue }

fn main() -> i32 {
    let c = Color::Red;
    let x = match c {
        Color::Red => 1,
        Color::Green => 2
    };
    return x;
}
