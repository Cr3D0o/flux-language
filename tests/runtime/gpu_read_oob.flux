fn main() -> i32 {
    if !gpu.available() {
        println("no gpu");
        return 1;
    }
    let b = gpu.alloc::<f32>(4, 1.0);
    println(gpu.read(b, 1000));
    println("after");
    return 0;
}
