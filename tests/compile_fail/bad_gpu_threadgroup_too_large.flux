gpu fn bad(out: &mut [f32]) {
    let sh = gpu.threadgroup::<f32>(8193);
    let i = gpu.thread_id();
    if i < out.len() {
        out[i] = sh[i];
    }
}

fn main() -> i32 {
    let b = gpu.alloc::<f32>(4, 0.0);
    gpu.launch(bad, b);
    return 0;
}
