fn main() -> i32 {
    let s = read_file("bad\0path");
    println(s.len());
    return 0;
}
