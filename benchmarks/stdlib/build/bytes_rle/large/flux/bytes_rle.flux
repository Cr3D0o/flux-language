fn main() -> i32 {
    let n: usize = 2000000;
    let mut b = bytes_with_capacity(n);
    let mut state: u64 = 88172645463325252;
    let mut i: usize = 0;
    while i < n {
        state = state * 6364136223846793005 + 1442695040888963407;
        let run: usize = ((state % 300) as usize) + 1;
        let val: i64 = ((state >> 32) & 255) as i64;
        let mut k: usize = 0;
        while k < run && i < n {
            b.push_byte(val);
            i += 1;
            k += 1;
        }
    }
    let enc = rle_encode(&b);
    let dec = rle_decode(&enc);
    println(b.len());
    println(enc.len());
    println(dec.len());
    println(crc32(&dec));
    return 0;
}
