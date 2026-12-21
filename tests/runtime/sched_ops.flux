fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 0;
    }
    println(sched.mode_auto());
    println(sched.mode_cpu());
    println(sched.mode_gpu());
    println(sched.mode_hybrid());
    sched.set_mode(sched.mode_hybrid());
    println(sched.get_mode());
    sched.set_mode(sched.mode_auto());
    println(sched.available());
    sched.calibrate();
    println(sched.cpu_bandwidth_mbps() > 0);
    println(sched.gpu_bandwidth_mbps() > 0);
    println(sched.gpu_launch_ns() > 0);

    let n: usize = 262144;
    let mut a = gpu.alloc::<f32>(n, 2.0);
    let mut b = gpu.alloc::<f32>(n, 3.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);

    // Forced modes: add_f32.
    sched.set_mode(sched.mode_cpu());
    sched.add_f32(out, a, b);
    gpu.sync();
    println(gpu.read(out, 0)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_gpu());
    sched.add_f32(out, a, b);
    gpu.sync();
    println(gpu.read(out, 0)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_hybrid());
    sched.add_f32(out, a, b);
    gpu.sync();
    println(gpu.read(out, 0)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());

    // Forced modes: scale_f32.
    sched.set_mode(sched.mode_cpu());
    sched.scale_f32(out, a, 2.0);
    gpu.sync();
    println(gpu.read(out, 0)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_gpu());
    sched.scale_f32(out, a, 2.0);
    gpu.sync();
    println(gpu.read(out, 0)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_hybrid());
    sched.scale_f32(out, a, 2.0);
    gpu.sync();
    println(gpu.read(out, 0)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());

    // Forced modes: stencil_i32.
    let w: usize = 256;
    let h: usize = 256;
    let mut img = gpu.alloc::<i32>(w * h, 1);
    let mut img_out = gpu.alloc::<i32>(w * h, 0);
    sched.set_mode(sched.mode_cpu());
    sched.stencil_i32(img_out, img, w, h);
    gpu.sync();
    println(gpu.read(img_out, 0)); println(gpu.read(img_out, (w * h) / 2)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_gpu());
    sched.stencil_i32(img_out, img, w, h);
    gpu.sync();
    println(gpu.read(img_out, 0)); println(gpu.read(img_out, (w * h) / 2)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_hybrid());
    sched.stencil_i32(img_out, img, w, h);
    gpu.sync();
    println(gpu.read(img_out, 0)); println(gpu.read(img_out, (w * h) / 2)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());

    // Forced modes: matmul_f32.
    let m: usize = 64;
    let mut ma = gpu.alloc::<f32>(m * m, 1.0);
    let mut mb = gpu.alloc::<f32>(m * m, 1.0);
    let mut mo = gpu.alloc::<f32>(m * m, 0.0);
    sched.set_mode(sched.mode_cpu());
    sched.matmul_f32(mo, ma, mb, m);
    gpu.sync();
    println(gpu.read(mo, 0)); println(gpu.read(mo, m * m - 1)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_gpu());
    sched.matmul_f32(mo, ma, mb, m);
    gpu.sync();
    println(gpu.read(mo, 0)); println(gpu.read(mo, m * m - 1)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_hybrid());
    sched.matmul_f32(mo, ma, mb, m);
    gpu.sync();
    println(gpu.read(mo, 0)); println(gpu.read(mo, m * m - 1)); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());

    // Forced modes: reduce_i32.
    let mut ri = gpu.alloc::<i32>(n, 1);
    sched.set_mode(sched.mode_cpu());
    let r0 = sched.reduce_i32(ri);
    println(r0); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_gpu());
    let r1 = sched.reduce_i32(ri);
    println(r1); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());
    sched.set_mode(sched.mode_hybrid());
    let r2 = sched.reduce_i32(ri);
    println(r2); println(sched.last_target()); println(sched.last_cpu_elems() + sched.last_gpu_elems());

    // Auto selection: tiny work stays on CPU and records skipped GPU work.
    sched.set_mode(sched.mode_auto());
    sched.stats_reset();
    let mut sa = gpu.alloc::<f32>(1024, 2.0);
    let mut sb = gpu.alloc::<f32>(1024, 3.0);
    let mut so = gpu.alloc::<f32>(1024, 0.0);
    sched.add_f32(so, sa, sb);
    gpu.sync();
    println(gpu.read(so, 0));
    println(sched.last_target());
    println(sched.stats_skipped_gpu() > 0);
    println(sched.stats_cpu_jobs() > 0);
    println(sched.stats_copies_bytes());
    println(sched.last_transfer_bytes());

    // Auto selection: compute-heavy matmul uses the GPU.
    let m2: usize = 512;
    let mut ma2 = gpu.alloc::<f32>(m2 * m2, 1.0);
    let mut mb2 = gpu.alloc::<f32>(m2 * m2, 1.0);
    let mut mo2 = gpu.alloc::<f32>(m2 * m2, 0.0);
    sched.matmul_f32(mo2, ma2, mb2, m2);
    gpu.sync();
    println(gpu.read(mo2, 0));
    // Depending on measured CPU/GPU rates, auto picks GPU or hybrid for this
    // compute-heavy matmul, but never slow CPU-only work.
    println(sched.last_target() == 0);
    println(sched.stats_gpu_jobs() + sched.stats_hybrid_jobs() > 0);

    // Latency mode toggle and measured memory pressure override.
    sched.set_latency_mode(true);
    println(sched.latency_mode());
    sched.set_latency_mode(false);
    println(sched.latency_mode());
    println(sched.memory_pressure());
    sched.set_memory_budget(1);
    println(sched.memory_pressure());
    let before_skip = sched.stats_skipped_gpu();
    sched.set_mode(sched.mode_auto());
    sched.add_f32(so, sa, sb);
    gpu.sync();
    println(gpu.read(so, 0));
    println(sched.last_target());
    println(sched.stats_skipped_gpu() > before_skip);
    sched.set_memory_budget(0);
    println(sched.memory_pressure());
    println(sched.stats_copies_bytes());
    return 0;
}
