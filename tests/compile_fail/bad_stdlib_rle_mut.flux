fn main() -> i32 {
    let mut b = bytes_new();
    b.push_byte(1);
    let e = rle_encode(&mut b);
    println(e.len());
    return 0;
}
