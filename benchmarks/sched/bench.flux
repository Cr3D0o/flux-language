// Part 6 scheduler benchmark workload. The runner replaces the bench_mode
// initializer with 0 (auto), 1 (cpu), 2 (gpu), or 3 (hybrid).
// Each workload prints a "W <name>" tag followed by fixed-order metrics.

fn emit_stats() {
    println(sched.stats_cpu_jobs());
    println(sched.stats_gpu_jobs());
    println(sched.stats_hybrid_jobs());
    println(sched.stats_skipped_gpu());
    println(sched.stats_syncs());
    println(sched.stats_sync_ns());
    println(sched.stats_copies_bytes());
    println(sched.last_transfer_bytes());
}

fn run_add(mode: i32) {
    let n: usize = 16777216;
    let s0 = time_ns();
    let mut a = gpu.alloc::<f32>(n, 1.0);
    let mut b = gpu.alloc::<f32>(n, 2.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    sched.add_f32(out, a, b);
    gpu.sync();
    let warm = gpu.read(out, 0);
    let setup_ns = time_ns() - s0;
    sched.stats_reset();
    let mut gpu_ns: i64 = 0;
    let mut queued: i32 = 0;
    let t0 = time_ns();
    let mut k: i32 = 0;
    while k < 10 {
        sched.add_f32(out, a, b);
        if sched.last_target() == 1 {
            queued = 1;
        } else {
            gpu_ns += sched.last_gpu_ns();
        }
        k += 1;
    }
    gpu.sync();
    if queued == 1 && mode == 2 { gpu_ns = gpu.last_gpu_ns(); }
    let wall_ns = time_ns() - t0;
    let mid = n / 2;
    let checksum = (gpu.read(out, 0) as i64) + (gpu.read(out, mid) as i64) + (gpu.read(out, n - 1) as i64);
    println("W add");
    println(checksum);
    println(setup_ns);
    println(wall_ns);
    if mode == 0 { println(-1); } else { println(gpu_ns); }
    emit_stats();
    let _ = warm;
}

fn run_matmul(mode: i32) {
    let n: usize = 512;
    let s0 = time_ns();
    let mut a = gpu.alloc::<f32>(n * n, 1.0);
    let mut b = gpu.alloc::<f32>(n * n, 1.0);
    let mut out = gpu.alloc::<f32>(n * n, 0.0);
    sched.matmul_f32(out, a, b, n);
    gpu.sync();
    let warm = gpu.read(out, 0);
    let setup_ns = time_ns() - s0;
    sched.stats_reset();
    let mut gpu_ns: i64 = 0;
    let mut queued: i32 = 0;
    let t0 = time_ns();
    let mut k: i32 = 0;
    while k < 5 {
        sched.matmul_f32(out, a, b, n);
        if sched.last_target() == 1 {
            queued = 1;
        } else {
            gpu_ns += sched.last_gpu_ns();
        }
        k += 1;
    }
    gpu.sync();
    if queued == 1 && mode == 2 { gpu_ns = gpu.last_gpu_ns(); }
    let wall_ns = time_ns() - t0;
    let mid = (n / 2) * n + (n / 2);
    let checksum = (gpu.read(out, 0) as i64) + (gpu.read(out, mid) as i64) + (gpu.read(out, n * n - 1) as i64);
    println("W matmul");
    println(checksum);
    println(setup_ns);
    println(wall_ns);
    if mode == 0 { println(-1); } else { println(gpu_ns); }
    emit_stats();
    let _ = warm;
}

fn run_image(mode: i32) {
    let w: usize = 2048;
    let h: usize = 2048;
    let n: usize = w * h;
    let s0 = time_ns();
    let mut img = gpu.alloc::<i32>(n, 1);
    let mut out = gpu.alloc::<i32>(n, 0);
    sched.stencil_i32(out, img, w, h);
    gpu.sync();
    let warm = gpu.read(out, 0);
    let setup_ns = time_ns() - s0;
    sched.stats_reset();
    let mut gpu_ns: i64 = 0;
    let mut queued: i32 = 0;
    let t0 = time_ns();
    let mut k: i32 = 0;
    while k < 10 {
        sched.stencil_i32(out, img, w, h);
        if sched.last_target() == 1 {
            queued = 1;
        } else {
            gpu_ns += sched.last_gpu_ns();
        }
        k += 1;
    }
    gpu.sync();
    if queued == 1 && mode == 2 { gpu_ns = gpu.last_gpu_ns(); }
    let wall_ns = time_ns() - t0;
    let mid = n / 2;
    let checksum = (gpu.read(out, 0) as i64) + (gpu.read(out, mid) as i64) + (gpu.read(out, n - 1) as i64);
    println("W image");
    println(checksum);
    println(setup_ns);
    println(wall_ns);
    if mode == 0 { println(-1); } else { println(gpu_ns); }
    emit_stats();
    let _ = warm;
}

fn run_reduce(mode: i32) {
    let n: usize = 16777216;
    let s0 = time_ns();
    let mut a = gpu.alloc::<i32>(n, 1);
    let warm = sched.reduce_i32(a);
    let setup_ns = time_ns() - s0;
    sched.stats_reset();
    let mut gpu_ns: i64 = 0;
    let t0 = time_ns();
    let mut last: i64 = 0;
    let mut k: i32 = 0;
    while k < 10 {
        last = sched.reduce_i32(a);
        gpu_ns += sched.last_gpu_ns();
        k += 1;
    }
    let wall_ns = time_ns() - t0;
    println("W reduce");
    println(last);
    println(setup_ns);
    println(wall_ns);
    if mode == 0 { println(-1); } else { println(gpu_ns); }
    emit_stats();
    let _ = warm;
}

fn run_multi(mode: i32) {
    let n: usize = 4194304;
    let s0 = time_ns();
    let mut a0 = gpu.alloc::<f32>(n, 1.0);
    let mut b0 = gpu.alloc::<f32>(n, 2.0);
    let mut o0 = gpu.alloc::<f32>(n, 0.0);
    let mut a1 = gpu.alloc::<f32>(n, 1.0);
    let mut b1 = gpu.alloc::<f32>(n, 2.0);
    let mut o1 = gpu.alloc::<f32>(n, 0.0);
    let mut a2 = gpu.alloc::<f32>(n, 1.0);
    let mut b2 = gpu.alloc::<f32>(n, 2.0);
    let mut o2 = gpu.alloc::<f32>(n, 0.0);
    let mut a3 = gpu.alloc::<f32>(n, 1.0);
    let mut b3 = gpu.alloc::<f32>(n, 2.0);
    let mut o3 = gpu.alloc::<f32>(n, 0.0);
    let tw = sched.add_f32_async(o0, a0, b0);
    let _ = sched.wait(tw);
    let _ = gpu.read(o0, 0);
    let setup_ns = time_ns() - s0;
    sched.stats_reset();
    let mut gpu_ns: i64 = 0;
    let t0 = time_ns();
    let mut k: i32 = 0;
    while k < 5 {
        let t0a = sched.add_f32_async(o0, a0, b0);
        let t1a = sched.add_f32_async(o1, a1, b1);
        let t2a = sched.add_f32_async(o2, a2, b2);
        let t3a = sched.add_f32_async(o3, a3, b3);
        let _ = sched.wait(t0a);
        let _ = sched.wait(t1a);
        let _ = sched.wait(t2a);
        let _ = sched.wait(t3a);
        gpu_ns += sched.task_gpu_ns(t0a) + sched.task_gpu_ns(t1a) + sched.task_gpu_ns(t2a) + sched.task_gpu_ns(t3a);
        k += 1;
    }
    let wall_ns = time_ns() - t0;
    let checksum = (gpu.read(o0, 0) as i64) + (gpu.read(o1, 0) as i64) + (gpu.read(o2, 0) as i64) + (gpu.read(o3, 0) as i64);
    println("W multi");
    println(checksum);
    println(setup_ns);
    println(wall_ns);
    if mode == 0 { println(gpu_ns); } else { println(gpu_ns); }
    emit_stats();
}

fn run_mixed(mode: i32) {
    let w: usize = 2048;
    let h: usize = 2048;
    let n: usize = w * h;
    let m: usize = 512;
    let s0 = time_ns();
    let mut img = gpu.alloc::<i32>(n, 1);
    let mut img_out = gpu.alloc::<i32>(n, 0);
    let mut ma = gpu.alloc::<f32>(m * m, 1.0);
    let mut mb = gpu.alloc::<f32>(m * m, 1.0);
    let mut mo = gpu.alloc::<f32>(m * m, 0.0);
    let twa = sched.stencil_i32_async(img_out, img, w, h);
    let twb = sched.matmul_f32_async(mo, ma, mb, m);
    let _ = sched.wait(twa);
    let _ = sched.wait(twb);
    let _ = gpu.read(img_out, 0);
    let _ = gpu.read(mo, 0);
    let setup_ns = time_ns() - s0;
    sched.stats_reset();
    let mut gpu_ns: i64 = 0;
    let t0 = time_ns();
    let mut k: i32 = 0;
    while k < 5 {
        let ta = sched.stencil_i32_async(img_out, img, w, h);
        let tb = sched.matmul_f32_async(mo, ma, mb, m);
        let _ = sched.wait(ta);
        let _ = sched.wait(tb);
        gpu_ns += sched.task_gpu_ns(ta) + sched.task_gpu_ns(tb);
        k += 1;
    }
    let wall_ns = time_ns() - t0;
    let checksum = (gpu.read(img_out, 0) as i64) + (gpu.read(mo, 0) as i64);
    println("W mixed");
    println(checksum);
    println(setup_ns);
    println(wall_ns);
    println(gpu_ns);
    emit_stats();
}

fn main() -> i32 {
    let bench_mode: i32 = 0;
    if !sched.available() {
        println("NOGPU");
        return 0;
    }
    sched.set_mode(bench_mode);
    // Forced CPU/GPU modes do not use the cost model, so skip calibration
    // (and its temporary memory) for a clean CPU-only / GPU-only baseline.
    if bench_mode == sched.mode_auto() || bench_mode == sched.mode_hybrid() {
        sched.calibrate();
    }
    run_add(bench_mode);
    run_matmul(bench_mode);
    run_image(bench_mode);
    run_reduce(bench_mode);
    run_multi(bench_mode);
    run_mixed(bench_mode);
    return 0;
}
