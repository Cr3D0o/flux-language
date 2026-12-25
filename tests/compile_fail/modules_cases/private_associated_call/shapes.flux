pub struct Rect {
    pub w: i64,
    pub h: i64,
}

impl Rect {
    fn origin() -> Self { Self { w: 0, h: 0 } }
    pub fn new(w: i64, h: i64) -> Self { Self { w: w, h: h } }
}
