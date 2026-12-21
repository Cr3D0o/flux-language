fn main() -> i32 {
    if !gpu.available() {
        return 0;
    }
    let mut a = gpu.alloc::<f32>(16, 0.0);
    let mut b = gpu.alloc::<f32>(32, 0.0);
    let mut o = gpu.alloc::<f32>(16, 0.0);
    sched.set_mode(sched.mode_cpu());
    sched.add_f32(o, a, b);
    return 0;
}
