pub const ANSWER: i64 = 21;

pub fn double(x: i64) -> i64 { x * 2 }
pub fn square(x: i64) -> i64 { x * x }

fn hidden(x: i64) -> i64 { x + 1 }

pub fn visible(x: i64) -> i64 { hidden(x) }
