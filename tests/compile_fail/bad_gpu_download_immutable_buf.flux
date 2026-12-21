fn main() -> i32 {
    let mut src = vec_new::<f32>();
    src.push(1.0);
    let buf = gpu.alloc::<f32>(1, 0.0);
    gpu.upload(buf, &src);
    return 0;
}
