fn main() -> i32 {
    let mut buf = gpu.alloc::<f32>(0, 0.0);
    let s = string_from("abc");
    gpu.upload(buf, &s);
    return 0;
}
