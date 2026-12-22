pub mod shapes;
mod util;
mod api;
mod facade;
mod extra;

use shapes::{Area, Rect, Shape, classify};
use api::{double, ANSWER};
use extra::*;
use util::{square, visible};
use util::*;
use facade::shapes::Rect as FacadeRect;

const TOP: i64 = ANSWER + 1;

mod outer {
    pub fn base() -> i64 { 10 }
    mod inner {
        use super::base;
        pub fn run() -> i64 { base() + 5 }
    }
    pub fn go() -> i64 { inner::run() }
}

fn show<T: Area>(r: &T) -> i64 { r.area() + r.twice() }

fn main() -> i32 {
    let r = Rect::new(3, 4);
    println(r.area());
    println(show(&r));
    let s = Shape::Pair(2, 5);
    println(classify(&s));
    println(double(ANSWER));
    println(util::square(6));
    println(visible(1));
    println(outer::go());
    println(shapes::Rect::new(1, 2).area());
    println(TOP);
    println(shapes::bonus());
    let q = shapes::Shape::Pair(1, 4);
    println(match q { shapes::Shape::Dot => 0, shapes::Shape::Pair(a, b) => a + b });
    println(facade::shapes::Rect::new(2, 2).area());
    let fr = FacadeRect::new(2, 3);
    println(fr.area());
    0
}
