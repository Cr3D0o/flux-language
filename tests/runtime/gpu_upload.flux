gpu fn add_one(a: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        a[i] = a[i] + 1.0;
    }
}

gpu fn add_two(a: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        a[i] = a[i] + 2;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        println("unavailable");
        return 0;
    }
    // Upload a Vec<f32>, launch a kernel, and download without an explicit sync:
    // the host transfer must wait for pending GPU work that touches the buffer.
    let mut src = vec_new::<f32>();
    src.push(1.5);
    src.push(2.5);
    src.push(3.5);
    let mut buf = gpu.alloc::<f32>(3, 0.0);
    gpu.upload(buf, &src);
    let token = gpu.launch_async(add_one, buf);
    println(token > 0);
    let mut dst = vec_new::<f32>();
    dst.push(0.0);
    dst.push(0.0);
    dst.push(0.0);
    gpu.download(buf, &mut dst);
    println(dst[0]);
    println(dst[1]);
    println(dst[2]);
    println(gpu.wait(token));
    // Upload a fixed array directly and download into another array.
    let a: [f32; 2] = [4.0, 5.0];
    let mut b2 = gpu.alloc::<f32>(2, 0.0);
    gpu.upload(b2, &a);
    let mut out: [f32; 2] = [0.0, 0.0];
    gpu.download(b2, &mut out);
    println(out[0]);
    println(out[1]);
    // Integer buffer interop.
    let mut iv = vec_new::<i32>();
    iv.push(7);
    iv.push(-8);
    let mut ib = gpu.alloc::<i32>(2, 0);
    gpu.upload(ib, &iv);
    gpu.launch(add_two, ib);
    let mut io = vec_new::<i32>();
    io.push(0);
    io.push(0);
    gpu.download(ib, &mut io);
    println(io[0]);
    println(io[1]);
    // Reusing a buffer: overwrite via upload after GPU work completed.
    let a3: [i32; 2] = [100, 200];
    let mut i2 = gpu.alloc::<i32>(2, 0);
    gpu.upload(i2, &a3);
    let mut io2: [i32; 2] = [0, 0];
    gpu.download(i2, &mut io2);
    println(io2[0]);
    println(io2[1]);
    return 0;
}
