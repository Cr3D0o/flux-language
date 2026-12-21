fn main() -> i32 {
    if gpu.available() { println("gpu"); } else { println("nogpu"); }
    println(sched.available());
    sched.calibrate();
    println(sched.cpu_bandwidth_mbps() > 0);
    println(sched.gpu_bandwidth_mbps() == 0);
    let n: usize = 131072;
    let mut a = gpu.alloc::<f32>(n, 2.0);
    let mut b = gpu.alloc::<f32>(n, 3.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    sched.stats_reset();

    sched.set_mode(sched.mode_auto());
    sched.add_f32(out, a, b);
    gpu.sync();
    println(gpu.read(out, 0));
    println(sched.last_target());

    sched.set_mode(sched.mode_hybrid());
    sched.add_f32(out, a, b);
    gpu.sync();
    println(gpu.read(out, 0));
    println(sched.last_target());

    sched.set_mode(sched.mode_gpu());
    sched.scale_f32(out, a, 2.0);
    gpu.sync();
    println(gpu.read(out, 0));
    println(sched.last_target());

    let w: usize = 64;
    let h: usize = 64;
    let mut img = gpu.alloc::<i32>(w * h, 1);
    let mut img_out = gpu.alloc::<i32>(w * h, 0);
    sched.set_mode(sched.mode_auto());
    sched.stencil_i32(img_out, img, w, h);
    gpu.sync();
    println(gpu.read(img_out, 0));
    println(sched.last_target());

    let m: usize = 32;
    let mut ma = gpu.alloc::<f32>(m * m, 1.0);
    let mut mb = gpu.alloc::<f32>(m * m, 1.0);
    let mut mo = gpu.alloc::<f32>(m * m, 0.0);
    sched.matmul_f32(mo, ma, mb, m);
    gpu.sync();
    println(gpu.read(mo, 0));
    println(sched.last_target());

    let mut ri = gpu.alloc::<i32>(n, 1);
    let r = sched.reduce_i32(ri);
    println(r);
    println(sched.last_target());

    let t = sched.add_f32_async(out, a, b);
    println(sched.wait(t));
    println(sched.task_target(t));
    println(gpu.read(out, 0));
    println(sched.stats_gpu_jobs());
    println(sched.stats_hybrid_jobs());
    println(sched.stats_copies_bytes());
    println(sched.stats_cpu_jobs() > 0);
    println(sched.last_transfer_bytes());
    return 0;
}
