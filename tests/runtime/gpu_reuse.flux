fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 0;
    }
    let mut total: f32 = 0.0;
    let mut k: i64 = 0;
    while k < 40 {
        let n: usize = (16 * ((k % 5) + 1)) as usize;
        let val = k as f32;
        let b = gpu.alloc::<f32>(n, val);
        total += gpu.read(b, 0);
        total += gpu.read(b, n - 1);
        k += 1;
    }
    println(total);
    return 0;
}
