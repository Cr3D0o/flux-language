gpu fn init_i32(a: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < n {
        a[i] = ((((i * 11) + 7) % 251) as i32);
    }
}

gpu fn transform(a: &[i32], out: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < n {
        let v = a[i];
        if v >= 128 {
            out[i] = (v * 3) - 127;
        } else {
            out[i] = v + 17;
        }
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let n: usize = 67108864;
    let iters: usize = 4;
    let t_setup0 = time_ns();
    let mut a = gpu.alloc::<i32>(n, 0);
    let mut out = gpu.alloc::<i32>(n, 0);
    gpu.launch(init_i32, a, n);
    gpu.launch(transform, a, out, n);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let t0 = time_ns();
    for _ in 0..iters {
        gpu.launch(transform, a, out, n);
    }
    let t1 = time_ns();
    gpu.sync();
    let t2 = time_ns();
    let gpu_ns = gpu.last_gpu_ns();
    let checksum = (gpu.read(out, 0) as i64)
        + (gpu.read(out, n / 4) as i64)
        + (gpu.read(out, n / 2) as i64)
        + (gpu.read(out, n - 1) as i64);
    println(checksum);
    println(setup_ns);
    println(t1 - t0);
    println(t2 - t0);
    println(gpu_ns);
    return 0;
}
