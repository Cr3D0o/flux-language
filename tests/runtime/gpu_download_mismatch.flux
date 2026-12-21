fn main() -> i32 {
    let mut buf = gpu.alloc::<i32>(4, 0);
    let mut dst = vec_new::<i32>();
    dst.push(0);
    dst.push(0);
    gpu.download(buf, &mut dst);
    return 0;
}
