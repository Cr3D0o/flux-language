fn main() -> i32 {
    if gpu.available() {
        println("gpu");
        return 0;
    }
    println("nogpu");
    println(gpu.device_count());
    println(gpu.device_index());
    println(gpu.select_device(0));
    println(gpu.cap_max_threads());
    gpu.cleanup();
    let b = gpu.alloc::<f32>(4, 1.0);
    gpu.sync();
    return 0;
}
