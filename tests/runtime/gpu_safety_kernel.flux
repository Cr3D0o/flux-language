gpu fn fill42(out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < out.len() {
        out[i] = 42;
    }
}

fn main() -> i32 {
    return 0;
}
