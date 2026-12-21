fn main() -> i32 {
    let mut src = vec_new::<f32>();
    src.push(1.0);
    src.push(2.0);
    let mut buf = gpu.alloc::<f32>(3, 0.0);
    gpu.upload(buf, &src);
    return 0;
}
