fn main() -> i32 {
    let src = vec_new::<f32>();
    gpu.upload(5, &src);
    return 0;
}
