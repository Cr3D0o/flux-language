pub use crate::math::SALT;
use crate::math::mix;
use crate::math::inner::fold;

pub struct Accumulator {
    pub value: i64,
    pub steps: i64,
}

pub fn step(a: &mut Accumulator, x: i64) -> i64 {
    let m = mix(x, SALT + (a.steps & 7));
    a.value = fold(a.value, m);
    a.steps += 1;
    return a.value;
}
