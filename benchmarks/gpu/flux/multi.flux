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
    let n: usize = 2097152;
    let iters: usize = 10;
    let t_setup0 = time_ns();
    let mut a0 = gpu.alloc::<f32>(n, 0.0);
    let mut b0 = gpu.alloc::<f32>(n, 0.0);
    let mut o0 = gpu.alloc::<f32>(n, 0.0);
    let mut a1 = gpu.alloc::<f32>(n, 0.0);
    let mut b1 = gpu.alloc::<f32>(n, 0.0);
    let mut o1 = gpu.alloc::<f32>(n, 0.0);
    let mut a2 = gpu.alloc::<f32>(n, 0.0);
    let mut b2 = gpu.alloc::<f32>(n, 0.0);
    let mut o2 = gpu.alloc::<f32>(n, 0.0);
    let mut a3 = gpu.alloc::<f32>(n, 0.0);
    let mut b3 = gpu.alloc::<f32>(n, 0.0);
    let mut o3 = gpu.alloc::<f32>(n, 0.0);
    gpu.launch(init_f32, a0, n);
    gpu.launch(init_f32, b0, n);
    gpu.launch(init_f32, a1, n);
    gpu.launch(init_f32, b1, n);
    gpu.launch(init_f32, a2, n);
    gpu.launch(init_f32, b2, n);
    gpu.launch(init_f32, a3, n);
    gpu.launch(init_f32, b3, n);
    gpu.launch(add, a0, b0, o0);
    gpu.launch(add, a1, b1, o1);
    gpu.launch(add, a2, b2, o2);
    gpu.launch(add, a3, b3, o3);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let mut serial_gpu_ns: i64 = 0;
    let mut serial_enc_ns: i64 = 0;
    let sw0 = time_ns();
    for _ in 0..iters {
        let e0 = time_ns();
        gpu.launch(add, a0, b0, o0);
        let e1 = time_ns();
        serial_enc_ns += e1 - e0;
        gpu.sync();
        serial_gpu_ns += gpu.last_gpu_ns();
        let e2 = time_ns();
        gpu.launch(add, a1, b1, o1);
        let e3 = time_ns();
        serial_enc_ns += e3 - e2;
        gpu.sync();
        serial_gpu_ns += gpu.last_gpu_ns();
        let e4 = time_ns();
        gpu.launch(add, a2, b2, o2);
        let e5 = time_ns();
        serial_enc_ns += e5 - e4;
        gpu.sync();
        serial_gpu_ns += gpu.last_gpu_ns();
        let e6 = time_ns();
        gpu.launch(add, a3, b3, o3);
        let e7 = time_ns();
        serial_enc_ns += e7 - e6;
        gpu.sync();
        serial_gpu_ns += gpu.last_gpu_ns();
    }
    let sw1 = time_ns();

    let mut batch_gpu_ns: i64 = 0;
    let mut batch_enc_ns: i64 = 0;
    let bw0 = time_ns();
    for _ in 0..iters {
        let e0 = time_ns();
        gpu.launch(add, a0, b0, o0);
        gpu.launch(add, a1, b1, o1);
        gpu.launch(add, a2, b2, o2);
        gpu.launch(add, a3, b3, o3);
        let e1 = time_ns();
        batch_enc_ns += e1 - e0;
        gpu.sync();
        batch_gpu_ns += gpu.last_gpu_ns();
    }
    let bw1 = time_ns();

    let mid = n / 2;
    let checksum = (gpu.read(o0, 0) as i64)
        + (gpu.read(o1, mid) as i64)
        + (gpu.read(o2, n - 1) as i64)
        + (gpu.read(o3, 123) as i64);
    println(checksum);
    println(setup_ns);
    println(batch_enc_ns);
    println(bw1 - bw0);
    println(batch_gpu_ns);
    println(serial_enc_ns);
    println(sw1 - sw0);
    println(serial_gpu_ns);
    return 0;
}
