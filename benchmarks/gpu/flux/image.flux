gpu fn init_img(a: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < n {
        a[i] = ((((i * 7) + 13) % 17) as i32);
    }
}

gpu fn stencil(a: &[i32], out: &mut [i32], w: usize, h: usize) {
    let idx = gpu.thread_id();
    let n = w * h;
    if idx < n {
        let r = idx / w;
        let c = idx % w;
        let mut sum = a[idx] * 4;
        if r > 0 {
            sum += a[idx - w];
        }
        if r + 1 < h {
            sum += a[idx + w];
        }
        if c > 0 {
            sum += a[idx - 1];
        }
        if c + 1 < w {
            sum += a[idx + 1];
        }
        out[idx] = sum;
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
    let w: usize = 2048;
    let h: usize = 2048;
    let n: usize = w * h;
    let p: usize = 16384;
    let iters: usize = 10;
    let t_setup0 = time_ns();
    let mut a = gpu.alloc::<i32>(n, 0);
    let mut out = gpu.alloc::<i32>(n, 0);
    let mut partials = gpu.alloc::<i32>(p, 0);
    let mut sum = gpu.alloc::<i32>(1, 0);
    gpu.launch(init_img, a, n);
    gpu.launch(stencil, a, out, w, h);
    gpu.launch_threads(reduce_partial, p, 256, out, partials, n, p);
    gpu.launch_threads(reduce_final, 256, 256, partials, sum, p);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let t0 = time_ns();
    for _ in 0..iters {
        gpu.launch(stencil, a, out, w, h);
    }
    let t1 = time_ns();
    gpu.sync();
    let t2 = time_ns();
    let gpu_ns = gpu.last_gpu_ns();
    gpu.launch_threads(reduce_partial, p, 256, out, partials, n, p);
    gpu.launch_threads(reduce_final, 256, 256, partials, sum, p);
    gpu.sync();
    let checksum = gpu.read(sum, 0) as i64;
    println(checksum);
    println(setup_ns);
    println(t1 - t0);
    println(t2 - t0);
    println(gpu_ns);
    return 0;
}
