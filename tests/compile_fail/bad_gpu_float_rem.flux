gpu fn float_rem(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] % b[i];
    }
}

fn main() -> i32 {
    let a = gpu.alloc::<f32>(4, 1.0);
    let b = gpu.alloc::<f32>(4, 2.0);
    let mut out = gpu.alloc::<f32>(4, 0.0);
    gpu.launch(float_rem, a, b, out);
    return 0;
}
