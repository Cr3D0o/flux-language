fn main() {
    let part = "abcdefgh";
    let n: usize = 200_000;
    let mut s = String::new();
    for _ in 0..n {
        s.push_str(part);
    }
    println!("{}", s.len());
}
