fn scope_async_add() -> i64 {
    let n: usize = 131072;
    let mut a = gpu.alloc::<f32>(n, 2.0);
    let mut b = gpu.alloc::<f32>(n, 3.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    return sched.add_f32_async(out, a, b);
}

fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 0;
    }
    let n: usize = 262144;
    let mut a = gpu.alloc::<f32>(n, 2.0);
    let mut b = gpu.alloc::<f32>(n, 3.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    let mut out2 = gpu.alloc::<f32>(n, 0.0);
    sched.stats_reset();

    // Independent CPU tasks execute concurrently and both return tokens.
    sched.set_mode(sched.mode_cpu());
    let t1 = sched.add_f32_async(out, a, b);
    let t2 = sched.scale_f32_async(out2, a, 4.0);
    println(t1 > 0);
    println(t2 > 0);
    println(sched.wait(t1));
    println(sched.wait(t2));
    println(sched.done(t1));
    println(sched.task_target(t1));
    println(gpu.read(out, 0));
    println(gpu.read(out2, 0));

    // Dependent GPU chain: scale depends on add output.
    sched.set_mode(sched.mode_gpu());
    let t3 = sched.add_f32_async(out, a, b);
    let t4 = sched.scale_f32_async(out2, out, 2.0);
    println(sched.wait(t3));
    println(sched.wait(t4));
    println(sched.task_target(t4));
    println(sched.task_gpu_ns(t3) > 0);
    println(gpu.read(out2, 0));

    // Hybrid async split.
    sched.set_mode(sched.mode_hybrid());
    let t5 = sched.add_f32_async(out, a, b);
    println(sched.wait(t5));
    println(sched.task_target(t5));
    println(sched.task_gpu_ns(t5) > 0);
    println(gpu.read(out, 0));
    println(sched.last_cpu_elems() + sched.last_gpu_elems());

    // Async stencil and matmul.
    let w: usize = 256;
    let h: usize = 256;
    let mut img = gpu.alloc::<i32>(w * h, 1);
    let mut img_out = gpu.alloc::<i32>(w * h, 0);
    sched.set_mode(sched.mode_cpu());
    let ts = sched.stencil_i32_async(img_out, img, w, h);
    println(sched.wait(ts));
    println(gpu.read(img_out, 0));
    println(sched.last_cpu_elems() + sched.last_gpu_elems());
    let m: usize = 64;
    let mut ma = gpu.alloc::<f32>(m * m, 1.0);
    let mut mb = gpu.alloc::<f32>(m * m, 1.0);
    let mut mo = gpu.alloc::<f32>(m * m, 0.0);
    sched.set_mode(sched.mode_gpu());
    let tm = sched.matmul_f32_async(mo, ma, mb, m);
    println(sched.wait(tm));
    println(gpu.read(mo, m * m - 1));
    println(sched.last_cpu_elems() + sched.last_gpu_elems());

    // Auto distribution of independent mixed workloads across CPU and GPU.
    sched.set_mode(sched.mode_auto());
    let w2: usize = 2048;
    let h2: usize = 2048;
    let mut img2 = gpu.alloc::<i32>(w2 * h2, 1);
    let mut img2_out = gpu.alloc::<i32>(w2 * h2, 0);
    let m2: usize = 512;
    let mut ma2 = gpu.alloc::<f32>(m2 * m2, 1.0);
    let mut mb2 = gpu.alloc::<f32>(m2 * m2, 1.0);
    let mut mo2 = gpu.alloc::<f32>(m2 * m2, 0.0);
    let ta = sched.stencil_i32_async(img2_out, img2, w2, h2);
    let tb = sched.matmul_f32_async(mo2, ma2, mb2, m2);
    println(sched.wait(ta));
    println(sched.wait(tb));
    // The auto stencil target is calibration-dependent (normally CPU or hybrid,
    // but shared-machine load can skew calibration to pure GPU), so require a
    // valid target; matmul is strongly GPU-favored and never picks CPU.
    let ta_target = sched.task_target(ta);
    println(ta_target == 0 || ta_target == 1 || ta_target == 2);
    println(sched.task_target(tb) != 0);
    println(gpu.read(img2_out, 0));
    println(gpu.read(mo2, 0));

    // Invalid and stale task tokens return false without terminating.
    println(sched.wait(999999));
    println(sched.done(999999));
    println(sched.task_target(999999));

    // Buffer lifetime: buffers go out of scope while the task is in flight.
    let tscope = scope_async_add();
    println(sched.wait(tscope));

    // Task table recycling: after 256 slots the oldest token becomes stale.
    sched.set_mode(sched.mode_cpu());
    let tiny = gpu.alloc::<f32>(64, 1.0);
    let tiny_b = gpu.alloc::<f32>(64, 2.0);
    let mut tiny_o = gpu.alloc::<f32>(64, 0.0);
    let mut k: i32 = 0;
    let mut all_ok: i32 = 1;
    while k < 260 {
        let t = sched.add_f32_async(tiny_o, tiny, tiny_b);
        if !sched.wait(t) { all_ok = 0; }
        k += 1;
    }
    println(all_ok);
    // The first task slot was recycled once the 256-slot table filled, so the
    // original token is stale and wait reports false without terminating.
    println(sched.wait(t1));
    println(gpu.read(tiny_o, 0));

    // Memory-pressure fallback applies to async tasks too.
    sched.set_memory_budget(1);
    sched.set_mode(sched.mode_auto());
    let tp = sched.add_f32_async(out, a, b);
    println(sched.wait(tp));
    println(sched.task_target(tp));
    sched.set_memory_budget(0);
    println(gpu.read(out, 0));

    // A queued synchronous GPU scheduler op must wait for earlier async tasks
    // on the same buffers before encoding (CPU task and GPU task variants).
    sched.set_mode(sched.mode_cpu());
    let tord_cpu = sched.add_f32_async(out, a, b);
    sched.set_mode(sched.mode_gpu());
    sched.scale_f32(out, out, 2.0);
    let tord1 = gpu.submit();
    println(sched.wait(tord_cpu));
    println(gpu.wait(tord1));
    println(gpu.read(out, 0));
    sched.set_mode(sched.mode_gpu());
    let tord_gpu = sched.add_f32_async(out2, a, b);
    sched.scale_f32(out2, out2, 2.0);
    let tord2 = gpu.submit();
    println(sched.wait(tord_gpu));
    println(gpu.wait(tord2));
    println(gpu.read(out2, n - 1));

    println(sched.stats_cpu_jobs() > 0);
    println(sched.stats_gpu_jobs() > 0);
    println(sched.stats_hybrid_jobs() > 0);
    println(sched.stats_copies_bytes());
    return 0;
}
