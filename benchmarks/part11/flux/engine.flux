use crate::math::MASK;
use crate::mixer;
use crate::mixer::{Accumulator, SALT};

pub fn run(n: i64) -> i64 {
    let mut acc = Accumulator { value: 5, steps: SALT & 3 };
    let mut i: i64 = 0;
    while i < n {
        let _ = mixer::step(&mut acc, i);
        i += 1;
    }
    return acc.value & MASK;
}
