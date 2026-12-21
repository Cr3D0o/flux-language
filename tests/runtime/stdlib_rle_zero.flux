fn main() -> i32 {
    let mut b = bytes_new();
    b.push_byte(0);
    b.push_byte(65);
    let out = rle_decode(&b);
    println(out.len());
    return 0;
}
