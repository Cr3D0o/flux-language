fn rle_encode(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0usize;
    while i < src.len() {
        let v = src[i];
        let mut run = 1usize;
        i += 1;
        while i < src.len() && src[i] == v && run < 255 {
            i += 1;
            run += 1;
        }
        out.push(run as u8);
        out.push(v);
    }
    out
}

fn rle_decode(src: &[u8]) -> Vec<u8> {
    let mut total = 0usize;
    let mut i = 0usize;
    while i + 1 < src.len() {
        total += src[i] as usize;
        i += 2;
    }
    let mut out = Vec::with_capacity(total);
    i = 0;
    while i + 1 < src.len() {
        let count = src[i];
        let v = src[i + 1];
        for _ in 0..count {
            out.push(v);
        }
        i += 2;
    }
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffffffff;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320u32 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn main() {
    let n: usize = 2000000;
    let mut b: Vec<u8> = Vec::with_capacity(n);
    let mut state: u64 = 88172645463325252;
    let mut i = 0usize;
    while i < n {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let run = 1 + (state % 300) as usize;
        let val = ((state >> 32) & 255) as u8;
        let mut k = 0usize;
        while k < run && i < n {
            b.push(val);
            i += 1;
            k += 1;
        }
    }
    let enc = rle_encode(&b);
    let dec = rle_decode(&enc);
    println!("{}", b.len());
    println!("{}", enc.len());
    println!("{}", dec.len());
    println!("{}", crc32(&dec) as u64);
}
