gpu fn init_mat(a: &mut [f32], b: &mut [f32], n: usize) {
    let i = gpu.thread_id();
    let total = n * n;
    if i < total {
        a[i] = ((((i * 13) + 5) % 10) as f32);
        b[i] = ((((i * 29) + 3) % 10) as f32);
    }
}

gpu fn matmul4x4(a: &[f32], b: &[f32], out: &mut [f32], n: usize) {
    let four: usize = 4;
    let gid = gpu.thread_id();
    let blocks_per_row = n / four;
    let br = gid / blocks_per_row;
    let bc = gid % blocks_per_row;
    let r0 = br * four;
    let c0 = bc * four;
    let mut s00: f32 = 0.0;
    let mut s01: f32 = 0.0;
    let mut s02: f32 = 0.0;
    let mut s03: f32 = 0.0;
    let mut s10: f32 = 0.0;
    let mut s11: f32 = 0.0;
    let mut s12: f32 = 0.0;
    let mut s13: f32 = 0.0;
    let mut s20: f32 = 0.0;
    let mut s21: f32 = 0.0;
    let mut s22: f32 = 0.0;
    let mut s23: f32 = 0.0;
    let mut s30: f32 = 0.0;
    let mut s31: f32 = 0.0;
    let mut s32: f32 = 0.0;
    let mut s33: f32 = 0.0;
    for k in 0..n {
        let av0 = a[(r0 + 0) * n + k];
        let av1 = a[(r0 + 1) * n + k];
        let av2 = a[(r0 + 2) * n + k];
        let av3 = a[(r0 + 3) * n + k];
        let bv0 = b[k * n + c0 + 0];
        let bv1 = b[k * n + c0 + 1];
        let bv2 = b[k * n + c0 + 2];
        let bv3 = b[k * n + c0 + 3];
        s00 += av0 * bv0;
        s01 += av0 * bv1;
        s02 += av0 * bv2;
        s03 += av0 * bv3;
        s10 += av1 * bv0;
        s11 += av1 * bv1;
        s12 += av1 * bv2;
        s13 += av1 * bv3;
        s20 += av2 * bv0;
        s21 += av2 * bv1;
        s22 += av2 * bv2;
        s23 += av2 * bv3;
        s30 += av3 * bv0;
        s31 += av3 * bv1;
        s32 += av3 * bv2;
        s33 += av3 * bv3;
    }
    out[(r0 + 0) * n + c0 + 0] = s00;
    out[(r0 + 0) * n + c0 + 1] = s01;
    out[(r0 + 0) * n + c0 + 2] = s02;
    out[(r0 + 0) * n + c0 + 3] = s03;
    out[(r0 + 1) * n + c0 + 0] = s10;
    out[(r0 + 1) * n + c0 + 1] = s11;
    out[(r0 + 1) * n + c0 + 2] = s12;
    out[(r0 + 1) * n + c0 + 3] = s13;
    out[(r0 + 2) * n + c0 + 0] = s20;
    out[(r0 + 2) * n + c0 + 1] = s21;
    out[(r0 + 2) * n + c0 + 2] = s22;
    out[(r0 + 2) * n + c0 + 3] = s23;
    out[(r0 + 3) * n + c0 + 0] = s30;
    out[(r0 + 3) * n + c0 + 1] = s31;
    out[(r0 + 3) * n + c0 + 2] = s32;
    out[(r0 + 3) * n + c0 + 3] = s33;
}

gpu fn matmul_tiled(a: &[f32], b: &[f32], out: &mut [f32], n: usize) {
    let sa = gpu.threadgroup::<f32>(256);
    let sb = gpu.threadgroup::<f32>(256);
    let ts: usize = 16;
    let gid = gpu.thread_id();
    let lid = gpu.local_id();
    let tgid = gpu.group_id();
    let groups_per_row = (n + 15) / ts;
    let tile_row = tgid / groups_per_row;
    let tile_col = tgid % groups_per_row;
    let lr = lid / ts;
    let lc = lid % ts;
    let mut sum: f32 = 0.0;
    let tiles = n / ts;
    for kt in 0..tiles {
        let ar = tile_row * ts + lr;
        let ac = kt * ts + lc;
        let br = kt * ts + lr;
        let bc = tile_col * ts + lc;
        sa[lid] = a[ar * n + ac];
        sb[lid] = b[br * n + bc];
        gpu.barrier();
        for k in 0..ts {
            sum += sa[lr * ts + k] * sb[k * ts + lc];
        }
        gpu.barrier();
    }
    if gid < out.len() {
        let cr = tile_row * ts + lr;
        let cc = tile_col * ts + lc;
        out[cr * n + cc] = sum;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let n: usize = 512;
    let iters: usize = 5;
    let t_setup0 = time_ns();
    let mut a = gpu.alloc::<f32>(n * n, 0.0);
    let mut b = gpu.alloc::<f32>(n * n, 0.0);
    let mut out = gpu.alloc::<f32>(n * n, 0.0);
    let mut outt = gpu.alloc::<f32>(n * n, 0.0);
    gpu.launch(init_mat, a, b, n);
    let grid: usize = (n / 4) * (n / 4);
    gpu.launch_threads(matmul4x4, grid, 256, a, b, out, n);
    gpu.launch_threads(matmul_tiled, n * n, 256, a, b, outt, n);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let t0 = time_ns();
    for _ in 0..iters {
        gpu.launch_threads(matmul4x4, grid, 256, a, b, out, n);
    }
    let t1 = time_ns();
    gpu.sync();
    let t2 = time_ns();
    let gpu_ns = gpu.last_gpu_ns();
    let mid = (n / 2) * n + (n / 2);
    let checksum = ((gpu.read(out, 0) as i64) + (gpu.read(out, mid) as i64) + (gpu.read(out, n * n - 1) as i64));

    let s0 = time_ns();
    for _ in 0..iters {
        gpu.launch_threads(matmul_tiled, n * n, 256, a, b, outt, n);
    }
    let s1 = time_ns();
    gpu.sync();
    let s2 = time_ns();
    let shared_gpu_ns = gpu.last_gpu_ns();
    let shared_checksum = ((gpu.read(outt, 0) as i64) + (gpu.read(outt, mid) as i64) + (gpu.read(outt, n * n - 1) as i64));

    println(checksum);
    println(setup_ns);
    println(t1 - t0);
    println(t2 - t0);
    println(gpu_ns);
    println(shared_checksum);
    println(s1 - s0);
    println(s2 - s0);
    println(shared_gpu_ns);
    return 0;
}
