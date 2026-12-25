pub struct Rect {
    pub w: i64,
    pub h: i64,
}

impl Rect {
    pub fn new(w: i64, h: i64) -> Self { Self { w: w, h: h } }
    fn secret(&self) -> i64 { self.w + self.h }
}
