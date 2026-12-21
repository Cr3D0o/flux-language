gpu fn init_positions(pos: &mut [f32], n_sprites: usize) {
    let i = gpu.thread_id();
    if i < n_sprites {
        pos[i * 2] = 40.0f32 + ((i * 97) % 1840) as f32;
        pos[i * 2 + 1] = 30.0f32 + ((i * 53) % 1020) as f32;
    }
}

gpu fn render_sprites(pos: &[f32], out: &mut [f32], n_pix: usize, n_sprites: usize, width: usize, height: usize) {
    let idx = gpu.thread_id();
    if idx < n_pix {
        let px = (idx % width) as f32;
        let py = (idx / width) as f32;
        let mut acc: f32 = 0.0f32;
        let mut j: usize = 0;
        while j < n_sprites {
            let dx = px - pos[j * 2];
            let dy = py - pos[j * 2 + 1];
            let d2 = dx * dx + dy * dy;
            if d2 < 4096.0f32 {
                acc = acc + 1.0f32 / (1.0f32 + d2);
            }
            j += 1;
        }
        out[idx] = acc;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let width: usize = 1920;
    let height: usize = 1080;
    let n_pix: usize = width * height;
    let n_sprites: usize = 64;
    let iters: usize = 10;
    let t_setup0 = time_ns();
    let mut pos = gpu.alloc::<f32>(n_sprites * 2, 0.0);
    let mut out = gpu.alloc::<f32>(n_pix, 0.0);
    gpu.launch(init_positions, pos, n_sprites);
    gpu.launch(render_sprites, pos, out, n_pix, n_sprites, width, height);
    gpu.sync();
    let setup_ns = time_ns() - t_setup0;

    let t0 = time_ns();
    for _ in 0..iters {
        gpu.launch(render_sprites, pos, out, n_pix, n_sprites, width, height);
    }
    let t1 = time_ns();
    gpu.sync();
    let t2 = time_ns();
    let gpu_ns = gpu.last_gpu_ns();
    let p0 = (gpu.read(out, width * 30 + 40) * 1000.0f32) as i64;
    let p1 = (gpu.read(out, width * 83 + 137) * 1000.0f32) as i64;
    let p2 = (gpu.read(out, width * 400 + 500) * 1000.0f32) as i64;
    let checksum = p0 + p1 + p2;
    println(checksum);
    println(setup_ns);
    println(t1 - t0);
    println(t2 - t0);
    println(gpu_ns);
    return 0;
}
