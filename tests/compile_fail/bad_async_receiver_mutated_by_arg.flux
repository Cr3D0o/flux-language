struct Holder { s: String, n: i64 }

impl Holder {
    async fn total(self, by: i64) -> i64 {
        return self.n + self.s.len() as i64 + by;
    }
}

fn main() -> i32 {
    let mut h = Holder { s: string_from("abc"), n: 10 };
    let t = h.total({
        h.s.push_str("-MUTATED");
        5
    });
    println(t.await);
    return 0;
}
