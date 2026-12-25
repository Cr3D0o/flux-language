mod shapes;

use shapes::Rect;

fn main() -> i32 {
    let r = Rect::new(2, 3);
    println(r.secret());
    0
}
