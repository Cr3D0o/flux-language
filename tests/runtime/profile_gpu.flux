gpu fn bump(a: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        a[i] = a[i] + 1.0;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 0;
    }
    let n: usize = 16384;
    let mut src = vec_with_capacity::<f32>(n);
    let mut dst = vec_with_capacity::<f32>(n);
    let mut i: usize = 0;
    while i < n {
        src.push((i % 17) as f32);
        dst.push(0.0);
        i += 1;
    }
    let mut buf = gpu.alloc::<f32>(n, 0.0);
    gpu.upload(buf, &src);
    gpu.launch(bump, buf);
    gpu.sync();
    gpu.launch(bump, buf);
    gpu.sync();
    gpu.download(buf, &mut dst);
    // Second round trip: exercises transfer and submission overhead.
    gpu.upload(buf, &src);
    gpu.launch(bump, buf);
    gpu.sync();
    gpu.download(buf, &mut dst);
    println(dst[0]);
    println(dst[1]);
    return 0;
}
