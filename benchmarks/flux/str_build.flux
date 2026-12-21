fn main() -> i32 {
    let part = "abcdefgh";
    let n: usize = 200000;
    let mut s = string_new();
    for _ in 0..n {
        s.push_str(part);
    }
    println(s.len());
    return 0;
}
