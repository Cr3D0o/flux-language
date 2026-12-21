gpu fn bad(out: &mut [f32]) {
    let s0 = gpu.threadgroup::<f32>(5000);
    let s1 = gpu.threadgroup::<f32>(5000);
    let i = gpu.thread_id();
    if i < out.len() {
        out[i] = s0[i] + s1[i];
    }
}

fn main() -> i32 {
    let b = gpu.alloc::<f32>(4, 0.0);
    gpu.launch(bad, b);
    return 0;
}
