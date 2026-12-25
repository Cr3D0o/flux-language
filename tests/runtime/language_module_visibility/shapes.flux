pub trait Doubled {
    fn doubled(&self) -> i64;
    fn quadrupled(&self) -> i64 { self.doubled() * 2 }
}

pub struct Counter {
    pub value: i64,
    hidden: i64,
}

impl Counter {
    pub fn new(value: i64) -> Self { Self { value: value, hidden: value * 2 } }
    pub fn total(&self) -> i64 { self.value + self.hidden }
    pub fn reveal(&self) -> i64 { self.secret() + 1 }
    fn secret(&self) -> i64 { self.hidden }
    fn helper(x: i64) -> i64 { x + 100 }
    pub fn via_helper(x: i64) -> i64 { Self::helper(x) }
}

impl Doubled for Counter {
    fn doubled(&self) -> i64 { self.total() * 2 }
}

trait Hidden {
    fn hidden_value(&self) -> i64;
    fn doubled_hidden(&self) -> i64 { self.hidden_value() * 2 }
    fn hidden_make(x: i64) -> i64;
}

impl Hidden for Counter {
    fn hidden_value(&self) -> i64 { self.hidden }
    fn hidden_make(x: i64) -> i64 { x + 1000 }
}

mod inner {
    use super::Counter;

    pub fn peek(c: &Counter) -> i64 { c.hidden }
    pub fn call_secret(c: &Counter) -> i64 { c.secret() }
}

pub fn descendant_total(c: &Counter) -> i64 {
    inner::peek(c) + inner::call_secret(c)
}

pub fn private_trait_total(c: &Counter) -> i64 {
    c.hidden_value() + c.doubled_hidden() + Counter::hidden_make(1)
}
