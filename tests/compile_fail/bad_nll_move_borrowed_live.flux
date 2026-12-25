fn main() -> i32 {
    let s = "abc".to_string();
    let r = &s;
    let t = s;
    println(r.len());
    return 0;
}
