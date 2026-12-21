gpu fn fill_i32(out: &mut [i32], n: usize, v: i32) {
    let i = gpu.thread_id();
    if i < n { out[i] = v; }
}

gpu fn add_i32(a: &[i32], b: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() { out[i] = a[i] + b[i]; }
}

gpu fn scale_i32(a: &[i32], out: &mut [i32], k: i32) {
    let i = gpu.thread_id();
    if i < a.len() { out[i] = a[i] * k; }
}

fn scope_launch() -> i64 {
    let n: usize = 65536;
    let mut x = gpu.alloc::<i32>(n, 0);
    return gpu.launch_async(fill_i32, x, n, 7);
}

fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 0;
    }
    let n: usize = 262144;
    let mut x = gpu.alloc::<i32>(n, 0);
    let mut y = gpu.alloc::<i32>(n, 0);
    let mut z = gpu.alloc::<i32>(n, 0);
    let mut w = gpu.alloc::<i32>(n, 0);

    let t1 = gpu.launch_async(fill_i32, x, n, 5);
    println(t1 > 0);
    println(gpu.wait(t1));
    println(gpu.done(t1));
    println(gpu.future_gpu_ns(t1) > 0);
    println(gpu.read(x, 0));
    println(gpu.read(x, n - 1));

    gpu.launch(add_i32, x, x, y);
    let t2 = gpu.submit();
    println(t2 > 0);
    println(gpu.wait(t2));
    println(gpu.read(y, 0));

    gpu.launch(scale_i32, y, z, 3);
    let t3 = gpu.submit();
    gpu.launch(add_i32, z, x, w);
    let t4 = gpu.submit();
    println(gpu.wait(t4));
    println(gpu.wait(t3));
    println(gpu.read(w, 0));

    let t5 = gpu.launch_async_threads(fill_i32, 1024, 128, x, n, 9);
    println(gpu.wait(t5));
    println(gpu.read(x, 0));

    println(gpu.wait(999999));
    println(gpu.done(999999));
    println(gpu.future_gpu_ns(999999));
    println(gpu.wait(0));
    println(gpu.done(0));

    let s1 = gpu.launch_async(fill_i32, x, n, 1);
    println(gpu.wait(s1));
    let s2 = gpu.launch_async(fill_i32, x, n, 2);
    println(gpu.wait(s2));
    println(gpu.wait(s1));

    let mut k: i32 = 0;
    let mut all_ok: i32 = 1;
    while k < 300 {
        let t = gpu.launch_async(fill_i32, x, n, k);
        if !gpu.wait(t) { all_ok = 0; }
        k += 1;
    }
    println(all_ok);
    println(gpu.read(x, 0));

    let tfree = scope_launch();
    println(gpu.wait(tfree));
    return 0;
}
