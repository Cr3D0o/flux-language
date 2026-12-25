mod shapes;

use shapes::{Counter, Doubled};

fn main() -> i32 {
    let c = Counter::new(3);
    println(c.value);
    println(c.total());
    println(c.reveal());
    println(Counter::via_helper(7));
    println(shapes::descendant_total(&c));
    println(shapes::private_trait_total(&c));
    println(c.doubled());
    println(c.quadrupled());
    println(shapes::Counter::new(2).value);
    0
}
