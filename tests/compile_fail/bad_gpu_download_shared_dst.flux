fn main() -> i32 {
    let buf = gpu.alloc::<f32>(1, 0.0);
    let dst = vec_new::<f32>();
    gpu.download(buf, &dst);
    return 0;
}
