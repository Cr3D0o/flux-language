gpu fn fdiv(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] / b[i];
    }
}

fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 1;
    }
    let mut a = gpu.alloc::<f32>(4, 1.0);
    let mut b = gpu.alloc::<f32>(4, 2.0);
    gpu.write(b, 0, 0.0);
    let mut out = gpu.alloc::<f32>(4, 0.0);
    gpu.launch(fdiv, a, b, out);
    gpu.sync();
    let q0 = gpu.read(out, 0);
    let q1 = gpu.read(out, 1);
    let q2 = gpu.read(out, 2);
    println(q0 > 1000.0);
    println(q1 == 0.5);
    println(q2 == 0.5);
    return 0;
}
