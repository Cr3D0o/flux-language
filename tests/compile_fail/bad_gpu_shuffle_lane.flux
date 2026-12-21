gpu fn bad(out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < out.len() {
        out[i] = gpu.shuffle_i32(out[i], out[i]);
    }
}

fn main() -> i32 {
    let b = gpu.alloc::<i32>(4, 0);
    gpu.launch(bad, b);
    return 0;
}
