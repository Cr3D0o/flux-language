gpu fn init_f32(a: &mut [f32], n: usize) {
    let i = gpu.thread_id();
    if i < n {
        a[i] = ((((i * 17) + 3) % 100) as f32);
    }
}

gpu fn scale(a: &[f32], out: &mut [f32], alpha: f32) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] * alpha;
    }
}

gpu fn bias(a: &[f32], out: &mut [f32], beta: f32) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + beta;
    }
}

gpu fn affine(a: &[f32], out: &mut [f32], alpha: f32, beta: f32) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] * alpha + beta;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let n: usize = 8388608;
    let iters: usize = 20;
    let t_setup0 = time_ns();
    let mut a = gpu.alloc::<f32>(n, 0.0);
    let mut tmp = gpu.alloc::<f32>(n, 0.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    let mut outf = gpu.alloc::<f32>(n, 0.0);
    gpu.launch(init_f32, a, n);
    gpu.launch(scale, a, tmp, 2.0);
    gpu.launch(bias, tmp, out, 1.0);
    gpu.launch(affine, a, outf, 2.0, 1.0);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let u0 = time_ns();
    for _ in 0..iters {
        gpu.launch(scale, a, tmp, 2.0);
        gpu.launch(bias, tmp, out, 1.0);
    }
    let u1 = time_ns();
    gpu.sync();
    let u2 = time_ns();
    let unfused_gpu_ns = gpu.last_gpu_ns();

    let f0 = time_ns();
    for _ in 0..iters {
        gpu.launch(affine, a, outf, 2.0, 1.0);
    }
    let f1 = time_ns();
    gpu.sync();
    let f2 = time_ns();
    let gpu_ns = gpu.last_gpu_ns();

    let mid = n / 2;
    let checksum = (gpu.read(outf, 0) as i64) + (gpu.read(outf, mid) as i64) + (gpu.read(outf, n - 1) as i64);
    let unfused_checksum = (gpu.read(out, 0) as i64) + (gpu.read(out, mid) as i64) + (gpu.read(out, n - 1) as i64);
    println(checksum);
    println(setup_ns);
    println(f1 - f0);
    println(f2 - f0);
    println(gpu_ns);
    println(u1 - u0);
    println(u2 - u0);
    println(unfused_gpu_ns);
    println(unfused_checksum);
    return 0;
}
