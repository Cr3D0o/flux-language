fn main() -> i32 {
    let src = vec_new::<i64>();
    let buf = gpu.alloc::<f32>(0, 0.0);
    gpu.upload(buf, &src);
    return 0;
}
