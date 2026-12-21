// Rust CPU implementations for the FLUX GPU benchmark suite.
use std::env;
use std::hint::black_box;
use std::time::Instant;

fn fill_f32(a: &mut [f32]) {
    for (i, x) in a.iter_mut().enumerate() {
        *x = ((i as u32 * 17u32 + 3u32) % 100u32) as f32;
    }
}
fn check_ll(got: i64, want: i64, name: &str) -> bool {
    if got != want {
        eprintln!("Rust checksum mismatch for {}: got {} want {}", name, got, want);
        return false;
    }
    true
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        std::process::exit(2);
    }
    let mode = args[1].as_str();
    let mut checksum: i64 = 0;
    let mut setup_ns: i64 = 0;
    let mut enc_ns: i64 = 0;
    let mut wall_ns: i64 = 0;
    let mut gpu_ns: i64 = 0;
    let mut a1: i64 = 0;
    let mut a2: i64 = 0;
    let mut a3: i64 = 0;
    let mut a4: i64 = 0;
    let mut ok = true;

    match mode {
        "vec_add" | "bandwidth" => {
            let is_add = mode == "vec_add";
            let n = 16_777_216usize;
            let s0 = Instant::now();
            let mut a = vec![0.0f32; n];
            let mut b = vec![0.0f32; if is_add { n } else { 0 }];
            let mut out = vec![0.0f32; n];
            fill_f32(&mut a);
            if is_add { fill_f32(&mut b); }
            if is_add {
                for i in 0..n { out[i] = a[i] + b[i]; }
            } else {
                out.copy_from_slice(&a);
            }
            black_box(&out);
            setup_ns = s0.elapsed().as_nanos() as i64;
            let t0 = Instant::now();
            for _ in 0..20 {
                if black_box(1u32) != 0 {
                    if is_add {
                        for (o, (&x, &y)) in out.iter_mut().zip(a.iter().zip(b.iter())) { *o = x + y; }
                    } else {
                        out.copy_from_slice(&a);
                    }
                }
                black_box(out.as_ptr());
            }
            wall_ns = t0.elapsed().as_nanos() as i64;
            checksum = (out[0] + out[n / 2] + out[n - 1]) as i64;
            ok &= check_ll(checksum, if is_add { 200 } else { 100 }, mode);
        }
        "matmul" => {
            let n = 512usize;
            let nn = n * n;
            let s0 = Instant::now();
            let mut a = vec![0.0f32; nn];
            let mut b = vec![0.0f32; nn];
            let mut out = vec![0.0f32; nn];
            for i in 0..nn {
                a[i] = ((i as u32 * 13u32 + 5u32) % 10u32) as f32;
                b[i] = ((i as u32 * 29u32 + 3u32) % 10u32) as f32;
            }
            for i in 0..n {
                for k in 0..n {
                    let aik = a[i * n + k];
                    for j in 0..n { out[i * n + j] += aik * b[k * n + j]; }
                }
            }
            black_box(&out);
            setup_ns = s0.elapsed().as_nanos() as i64;
            let t0 = Instant::now();
            for _ in 0..5 {
                if black_box(1u32) != 0 {
                    out.fill(0.0);
                    for i in 0..n {
                        let out_row = &mut out[i * n..(i + 1) * n];
                        let a_row = &a[i * n..(i + 1) * n];
                        for k in 0..n {
                            let aik = a_row[k];
                            let b_row = &b[k * n..(k + 1) * n];
                            for (o, &bv) in out_row.iter_mut().zip(b_row.iter()) { *o += aik * bv; }
                        }
                    }
                }
                black_box(out.as_ptr());
            }
            wall_ns = t0.elapsed().as_nanos() as i64;
            checksum = (out[0] + out[(n / 2) * n + n / 2] + out[nn - 1]) as i64;
            ok &= check_ll(checksum, 32182, mode);
        }
        "reduce" => {
            let n = 16_777_216usize;
            let s0 = Instant::now();
            let mut a = vec![0i32; n];
            for i in 0..n { a[i] = (i % 97) as i32; }
            let mut sum = 0i32;
            for &v in &a { sum += v; }
            black_box(sum);
            setup_ns = s0.elapsed().as_nanos() as i64;
            let t0 = Instant::now();
            for _ in 0..10 {
                if black_box(1u32) != 0 {
                    let mut s = 0i32;
                    for c in a.chunks_exact(4) { s += c[0] + c[1] + c[2] + c[3]; }
                    for &v in a.chunks_exact(4).remainder() { s += v; }
                    checksum = s as i64;
                }
                black_box(checksum);
                black_box(a.as_ptr());
            }
            wall_ns = t0.elapsed().as_nanos() as i64;
            ok &= check_ll(checksum, 805_306_320, mode);
        }
        "image" => {
            let w = 2048usize;
            let h = 2048usize;
            let n = w * h;
            let s0 = Instant::now();
            let mut a = vec![0i32; n];
            let mut out = vec![0i32; n];
            for i in 0..n { a[i] = ((i as u32 * 7u32 + 13u32) % 17u32) as i32; }
            for r in 0..h {
                for c in 0..w {
                    let idx = r * w + c;
                    let mut s = a[idx] * 4;
                    if r > 0 { s += a[idx - w]; }
                    if r + 1 < h { s += a[idx + w]; }
                    if c > 0 { s += a[idx - 1]; }
                    if c + 1 < w { s += a[idx + 1]; }
                    out[idx] = s;
                }
            }
            black_box(&out);
            setup_ns = s0.elapsed().as_nanos() as i64;
            let t0 = Instant::now();
            for _ in 0..10 {
                if black_box(1u32) != 0 {
                    for r in 0..h {
                        for c in 0..w {
                            let idx = r * w + c;
                            let mut s = a[idx] * 4;
                            if r > 0 { s += a[idx - w]; }
                            if r + 1 < h { s += a[idx + w]; }
                            if c > 0 { s += a[idx - 1]; }
                            if c + 1 < w { s += a[idx + 1]; }
                            out[idx] = s;
                        }
                    }
                }
                black_box(out.as_ptr());
            }
            wall_ns = t0.elapsed().as_nanos() as i64;
            let mut total = 0i32;
            for &v in &out { total += v; }
            checksum = total as i64;
            ok &= check_ll(checksum, 268_369_887, mode);
        }
        "large_scale" => {
            let n = 67_108_864usize;
            let s0 = Instant::now();
            let mut a = vec![0i32; n];
            let mut out = vec![0i32; n];
            for i in 0..n { a[i] = ((i as u32 * 11u32 + 7u32) % 251u32) as i32; }
            for i in 0..n { let v = a[i]; out[i] = if v >= 128 { v * 3 - 127 } else { v + 17 }; }
            black_box(&out);
            setup_ns = s0.elapsed().as_nanos() as i64;
            let t0 = Instant::now();
            for _ in 0..4 {
                if black_box(1u32) != 0 {
                    for (o, &v) in out.iter_mut().zip(a.iter()) { *o = if v >= 128 { v * 3 - 127 } else { v + 17 }; }
                }
                black_box(out.as_ptr());
            }
            wall_ns = t0.elapsed().as_nanos() as i64;
            checksum = (out[0] as i64) + (out[n / 4] as i64) + (out[n / 2] as i64) + (out[n - 1] as i64);
            ok &= check_ll(checksum, 1330, mode);
        }
        "multi" => {
            let n = 2_097_152usize;
            let s0 = Instant::now();
            let mut a: Vec<Vec<f32>> = Vec::new();
            let mut b: Vec<Vec<f32>> = Vec::new();
            let mut o: Vec<Vec<f32>> = Vec::new();
            for _ in 0..4 {
                let mut av = vec![0.0f32; n];
                let mut bv = vec![0.0f32; n];
                let mut ov = vec![0.0f32; n];
                fill_f32(&mut av); fill_f32(&mut bv);
                for i in 0..n { ov[i] = av[i] + bv[i]; }
                a.push(av); b.push(bv); o.push(ov);
            }
            black_box(&o);
            setup_ns = s0.elapsed().as_nanos() as i64;
            let sw0 = Instant::now();
            for _ in 0..10 {
                if black_box(1u32) != 0 {
                    for s in 0..4 {
                        for (ov, (&av, &bv)) in o[s].iter_mut().zip(a[s].iter().zip(b[s].iter())) { *ov = av + bv; }
                        black_box(o[s].as_ptr());
                    }
                }
            }
            a2 = sw0.elapsed().as_nanos() as i64;
            let bw0 = Instant::now();
            for _ in 0..10 {
                if black_box(1u32) != 0 {
                    for s in 0..4 {
                        for (ov, (&av, &bv)) in o[s].iter_mut().zip(a[s].iter().zip(b[s].iter())) { *ov = av + bv; }
                    }
                }
                black_box(o[0].as_ptr());
            }
            wall_ns = bw0.elapsed().as_nanos() as i64;
            checksum = (o[0][0] + o[1][n / 2] + o[2][n - 1] + o[3][123]) as i64;
            ok &= check_ll(checksum, 524, mode);
        }
        "fused" => {
            let n = 8_388_608usize;
            let s0 = Instant::now();
            let mut a = vec![0.0f32; n];
            let mut tmp = vec![0.0f32; n];
            let mut out = vec![0.0f32; n];
            let mut outf = vec![0.0f32; n];
            fill_f32(&mut a);
            for i in 0..n { tmp[i] = a[i] * 2.0; }
            for i in 0..n { out[i] = tmp[i] + 1.0; }
            for i in 0..n { outf[i] = a[i] * 2.0 + 1.0; }
            black_box(&outf);
            setup_ns = s0.elapsed().as_nanos() as i64;
            let u0 = Instant::now();
            for _ in 0..20 {
                if black_box(1u32) != 0 {
                    for (t, &x) in tmp.iter_mut().zip(a.iter()) { *t = x * 2.0; }
                    for (o, &t) in out.iter_mut().zip(tmp.iter()) { *o = t + 1.0; }
                }
                black_box(out.as_ptr());
            }
            a2 = u0.elapsed().as_nanos() as i64;
            let f0 = Instant::now();
            for _ in 0..20 {
                if black_box(1u32) != 0 {
                    for (o, &x) in outf.iter_mut().zip(a.iter()) { *o = x * 2.0 + 1.0; }
                }
                black_box(outf.as_ptr());
            }
            wall_ns = f0.elapsed().as_nanos() as i64;
            checksum = (outf[0] + outf[n / 2] + outf[n - 1]) as i64;
            a4 = (out[0] + out[n / 2] + out[n - 1]) as i64;
            ok &= check_ll(a4, 195, "fused-unfused");
            ok &= check_ll(checksum, 195, mode);
        }
        _ => {
            eprintln!("unknown mode {}", mode);
            std::process::exit(2);
        }
    }
    if !ok { std::process::exit(1); }
    match mode {
        "matmul" => {
            println!("{}", checksum);
            println!("{}", setup_ns);
            println!("{}", enc_ns);
            println!("{}", wall_ns);
            println!("{}", gpu_ns);
            println!("{}", a1);
            println!("{}", a2);
            println!("{}", a3);
            println!("{}", a4);
        }
        "multi" => {
            println!("{}", checksum);
            println!("{}", setup_ns);
            println!("{}", enc_ns);
            println!("{}", wall_ns);
            println!("{}", gpu_ns);
            println!("{}", a1);
            println!("{}", a2);
            println!("{}", a3);
        }
        "fused" => {
            println!("{}", checksum);
            println!("{}", setup_ns);
            println!("{}", enc_ns);
            println!("{}", wall_ns);
            println!("{}", gpu_ns);
            println!("{}", a1);
            println!("{}", a2);
            println!("{}", a3);
            println!("{}", a4);
        }
        _ => {
            println!("{}", checksum);
            println!("{}", setup_ns);
            println!("{}", enc_ns);
            println!("{}", wall_ns);
            println!("{}", gpu_ns);
        }
    }
}
