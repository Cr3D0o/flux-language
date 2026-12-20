fn main() -> i32 {
    if gpu.available() {
        println("gpu");
    } else {
        println("nogpu");
    }
    return 0;
}
