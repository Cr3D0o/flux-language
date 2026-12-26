pub const MASK: i64 = 1048575;
pub const SALT: i64 = 37;

pub fn mix(x: i64, salt: i64) -> i64 {
    let t = (x * 1103515245i64 + salt * 12345) & 2147483647;
    let u = t >> 7;
    ((t ^ u) * 31 + t) & MASK
}

pub mod inner {
    use super::MASK;

    pub fn fold(acc: i64, x: i64) -> i64 {
        (acc + x * 3 + 11) & MASK
    }
}
