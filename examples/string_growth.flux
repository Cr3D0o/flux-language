fn main() -> i32 {
    let mut s = string_new();
    let mut i = 0;
    while i < 10 {
        s.push_str("ab");
        i += 1;
    }
    s.push_str("XYZ");
    println(s.len());
    println(s);
    return 0;
}
