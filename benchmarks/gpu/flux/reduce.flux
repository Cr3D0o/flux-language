gpu fn init_i32(a: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < n {
        a[i] = ((i % 97) as i32);
    }
}

gpu fn reduce_partial(a: &[i32], partials: &mut [i32], n: usize, p: usize) {
    let tid = gpu.thread_id();
    if tid < p {
        let mut sum: i32 = 0;
        let mut j = tid;
        while j < n {
            sum += a[j];
            j += p;
        }
        partials[tid] = sum;
    }
}

gpu fn reduce_final(partials: &[i32], out: &mut [i32], p: usize) {
    let sh = gpu.threadgroup::<i32>(256);
    let lid = gpu.local_id();
    let mut sum: i32 = 0;
    let mut j = lid;
    while j < p {
        sum += partials[j];
        j += 256;
    }
    sh[lid] = sum;
    gpu.barrier();
    let mut stride: usize = 128;
    while stride > 0 {
        if lid < stride {
            sh[lid] += sh[lid + stride];
        }
        gpu.barrier();
        stride = stride / 2;
    }
    if lid == 0 {
        out[0] = sh[0];
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let n: usize = 16777216;
    let p: usize = 16384;
    let iters: usize = 10;
    let t_setup0 = time_ns();
    let mut a = gpu.alloc::<i32>(n, 0);
    let mut partials = gpu.alloc::<i32>(p, 0);
    let mut out = gpu.alloc::<i32>(1, 0);
    gpu.launch(init_i32, a, n);
    gpu.launch_threads(reduce_partial, p, 256, a, partials, n, p);
    gpu.launch_threads(reduce_final, 256, 256, partials, out, p);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let t0 = time_ns();
    for _ in 0..iters {
        gpu.launch_threads(reduce_partial, p, 256, a, partials, n, p);
        gpu.launch_threads(reduce_final, 256, 256, partials, out, p);
    }
    let t1 = time_ns();
    gpu.sync();
    let t2 = time_ns();
    let gpu_ns = gpu.last_gpu_ns();
    let checksum = gpu.read(out, 0) as i64;
    println(checksum);
    println(setup_ns);
    println(t1 - t0);
    println(t2 - t0);
    println(gpu_ns);
    return 0;
}
