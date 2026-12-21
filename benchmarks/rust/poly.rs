fn mix(x: i64) -> i64 {
    let t = (x * 1103515245 + 12345) & 2147483647;
    let u = t >> 7;
    let v = t ^ u;
    (v * 31 + t) & 4294967295
}

fn main() {
    let n: i64 = 12_000_000;
    let mut x: i64 = 1;
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < n {
        x = mix(x);
        s = (s + x) & 1073741823;
        i += 1;
    }
    println!("{}", s);
}
