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
    let n: usize = 16777216;
    let a = gpu.alloc::<f32>(n, 1.0);
    let b = gpu.alloc::<f32>(n, 2.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    gpu.launch(add, a, b, out);
    gpu.sync();
    let iters: usize = 20;
    let t0 = time_ns();
    for _ in 0..iters {
        gpu.launch(add, a, b, out);
        gpu.sync();
    }
    let t1 = time_ns();
    let ns = t1 - t0;
    let bytes_per_iter: i64 = (n as i64) * 12;
    let total_bytes = (bytes_per_iter * (iters as i64)) as f64;
    let ms = (ns as f64) / 1000000.0;
    let gbps = total_bytes / (ns as f64);
    println(gpu.read(out, 0));
    println(gpu.read(out, n - 1));
    println(ms);
    println(gbps);
    return 0;
}
