fn main() -> i32 {
    let s = read_file("/nonexistent-flux-file-for-tests/missing.txt");
    println(s.len());
    return 0;
}
