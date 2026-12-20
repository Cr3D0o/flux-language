gpu fn add(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + b[i];
    }
}

gpu fn saxpy(a: &[f32], x: &[f32], y: &mut [f32], alpha: f32) {
    let i = gpu.thread_id();
    if i < x.len() {
        y[i] = alpha * x[i] + y[i];
    }
}

gpu fn scale_i32(a: &[i32], out: &mut [i32], factor: i32) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] * factor;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        println("no gpu");
        return 1;
    }
    let n: usize = 1024;
    let mut a = gpu.alloc::<f32>(n, 1.0);
    let mut b = gpu.alloc::<f32>(n, 2.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    gpu.launch(add, a, b, out);
    gpu.sync();
    println(gpu.read(out, 0));
    println(gpu.read(out, n - 1));

    gpu.write(a, 3, 10.0);
    gpu.write(b, 3, 0.5);
    gpu.launch(add, a, b, out);
    gpu.sync();
    println(gpu.read(out, 3));

    let x = gpu.alloc::<f32>(n, 3.0);
    let mut y = gpu.alloc::<f32>(n, 1.0);
    gpu.launch(saxpy, a, x, y, 2.0);
    gpu.sync();
    println(gpu.read(y, 0));

    let ia = gpu.alloc::<i32>(n, 7);
    let mut io = gpu.alloc::<i32>(n, 0);
    gpu.launch(scale_i32, ia, io, 6);
    gpu.sync();
    println(gpu.read(io, 100));
    return 0;
}
