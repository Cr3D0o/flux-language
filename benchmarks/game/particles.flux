fn main() -> i32 {
    let n: usize = @N@;
    let steps: usize = @STEPS@;
    let dt: f32 = 0.015625f32;
    let mut xs = vec_with_capacity::<f32>(n);
    let mut ys = vec_with_capacity::<f32>(n);
    let mut vxs = vec_with_capacity::<f32>(n);
    let mut vys = vec_with_capacity::<f32>(n);
    let mut state: u64 = 88172645463325252u64;
    let mut i: usize = 0;
    while i < n {
        state = state * 6364136223846793005u64 + 1442695040888963407u64;
        let r1: f32 = ((state >> 40) as f32) * (1.0f32 / 16777216.0f32);
        state = state * 6364136223846793005u64 + 1442695040888963407u64;
        let r2: f32 = ((state >> 40) as f32) * (1.0f32 / 16777216.0f32);
        state = state * 6364136223846793005u64 + 1442695040888963407u64;
        let r3: f32 = ((state >> 40) as f32) * (1.0f32 / 16777216.0f32);
        state = state * 6364136223846793005u64 + 1442695040888963407u64;
        let r4: f32 = ((state >> 40) as f32) * (1.0f32 / 16777216.0f32);
        xs.push(r1 * 128.0f32 - 64.0f32);
        ys.push(r2 * 128.0f32 - 64.0f32);
        vxs.push((r3 - 0.5f32) * 8.0f32);
        vys.push((r4 - 0.5f32) * 8.0f32);
        i += 1;
    }
    let mut s: usize = 0;
    while s < steps {
        let mut j: usize = 0;
        while j < n {
            let mut px = xs[j];
            let mut py = ys[j];
            let mut pvx = vxs[j];
            let mut pvy = vys[j];
            pvy = pvy - 0.5f32 * dt;
            pvx = pvx * 0.5f32;
            pvy = pvy * 0.5f32;
            px = px + pvx * dt;
            py = py + pvy * dt;
            if px < -96.0f32 {
                px = -96.0f32;
                pvx = 0.0f32 - pvx * 0.5f32;
            }
            if px > 96.0f32 {
                px = 96.0f32;
                pvx = 0.0f32 - pvx * 0.5f32;
            }
            if py < -96.0f32 {
                py = -96.0f32;
                pvy = 0.0f32 - pvy * 0.5f32;
            }
            if py > 96.0f32 {
                py = 96.0f32;
                pvy = 0.0f32 - pvy * 0.5f32;
            }
            xs[j] = px;
            ys[j] = py;
            vxs[j] = pvx;
            vys[j] = pvy;
            j += 1;
        }
        s += 1;
    }
    let mut sum: i64 = 0;
    let mut k: usize = 0;
    while k < n {
        sum += ((xs[k] * 64.0f32) as i64) + ((ys[k] * 64.0f32) as i64);
        k += 1;
    }
    println(sum);
    return 0;
}
