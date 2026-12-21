gpu fn add(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + b[i];
    }
}

fn main() -> i32 {
    if !gpu.available() {
        println("no gpu");
        return 1;
    }
    let n: usize = 1048576;
    let iters: usize = 48;
    let t0 = time_ns();
    let mut total: f32 = 0.0;
    for _ in 0..iters {
        let b = gpu.alloc::<f32>(n, 1.0);
        total += gpu.read(b, n - 1);
    }
    let t1 = time_ns();
    println(total);
    println(((t1 - t0) as f64) / 1000000.0);
    return 0;
}
