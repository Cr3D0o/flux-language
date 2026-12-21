gpu fn bad(out: &mut [i32]) {
    gpu.directive("vulkan.local_size_x", 2048);
    let i = gpu.thread_id();
    if i < out.len() {
        out[i] = 1;
    }
}

fn main() -> i32 {
    let b = gpu.alloc::<i32>(4, 0);
    gpu.launch(bad, b);
    return 0;
}
