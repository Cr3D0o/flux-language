pub struct Rect {
    pub w: i64,
    hidden: i64,
}

impl Rect {
    pub fn new(w: i64, hidden: i64) -> Self { Self { w: w, hidden: hidden } }
}
