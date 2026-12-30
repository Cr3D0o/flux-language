fn f() -> Option<i64> {
    let r: Option<String> = Option::Some(string_from("x"));
    let s = r?;
    let again = r;
    return Option::Some(s.len() as i64);
}

fn main() -> i32 {
    0
}
