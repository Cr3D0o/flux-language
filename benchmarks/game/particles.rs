fn main() {
    let n: usize = @N@;
    let steps: usize = @STEPS@;
    let dt: f32 = 0.015625;
    let mut xs: Vec<f32> = Vec::with_capacity(n);
    let mut ys: Vec<f32> = Vec::with_capacity(n);
    let mut vxs: Vec<f32> = Vec::with_capacity(n);
    let mut vys: Vec<f32> = Vec::with_capacity(n);
    let mut state: u64 = 88172645463325252;
    for _ in 0..n {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let r1 = ((state >> 40) as u32 as f32) * (1.0 / 16777216.0);
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let r2 = ((state >> 40) as u32 as f32) * (1.0 / 16777216.0);
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let r3 = ((state >> 40) as u32 as f32) * (1.0 / 16777216.0);
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let r4 = ((state >> 40) as u32 as f32) * (1.0 / 16777216.0);
        xs.push(r1 * 128.0 - 64.0);
        ys.push(r2 * 128.0 - 64.0);
        vxs.push((r3 - 0.5) * 8.0);
        vys.push((r4 - 0.5) * 8.0);
    }
    for _ in 0..steps {
        for j in 0..n {
            let mut px = xs[j];
            let mut py = ys[j];
            let mut pvx = vxs[j];
            let mut pvy = vys[j];
            pvy = pvy - 0.5 * dt;
            pvx = pvx * 0.5;
            pvy = pvy * 0.5;
            px = px + pvx * dt;
            py = py + pvy * dt;
            if px < -96.0 { px = -96.0; pvx = 0.0 - pvx * 0.5; }
            if px > 96.0 { px = 96.0; pvx = 0.0 - pvx * 0.5; }
            if py < -96.0 { py = -96.0; pvy = 0.0 - pvy * 0.5; }
            if py > 96.0 { py = 96.0; pvy = 0.0 - pvy * 0.5; }
            xs[j] = px;
            ys[j] = py;
            vxs[j] = pvx;
            vys[j] = pvy;
        }
    }
    let mut sum: i64 = 0;
    for k in 0..n {
        sum += (xs[k] * 64.0) as i64 + (ys[k] * 64.0) as i64;
    }
    println!("{}", sum);
}
