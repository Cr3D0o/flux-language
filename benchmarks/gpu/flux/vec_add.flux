gpu fn init_f32(a: &mut [f32], n: usize) {
    let i = gpu.thread_id();
    if i < n {
        a[i] = ((((i * 17) + 3) % 100) as f32);
    }
}

gpu fn add(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + b[i];
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let n: usize = 16777216;
    let iters: usize = 20;
    let t_setup0 = time_ns();
    let mut a = gpu.alloc::<f32>(n, 0.0);
    let mut b = gpu.alloc::<f32>(n, 0.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    gpu.launch(init_f32, a, n);
    gpu.launch(init_f32, b, n);
    gpu.launch(add, a, b, out);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let t0 = time_ns();
    for _ in 0..iters {
        gpu.launch(add, a, b, out);
    }
    let t1 = time_ns();
    gpu.sync();
    let t2 = time_ns();
    let gpu_ns = gpu.last_gpu_ns();
    let mid = n / 2;
    let checksum = (gpu.read(out, 0) as i64) + (gpu.read(out, mid) as i64) + (gpu.read(out, n - 1) as i64);
    println(checksum);
    println(setup_ns);
    println(t1 - t0);
    println(t2 - t0);
    println(gpu_ns);
    return 0;
}
