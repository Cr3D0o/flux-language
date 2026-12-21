fn main() -> i32 {
    // Sequential reductions and statistics.
    let a: [f64; 8] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    println(sum_f64(&a));
    println(mean_f64(&a));
    println(variance_f64(&a));
    println(stddev_f64(&a));
    println(min_f64(&a));
    println(max_f64(&a));
    let b: [f64; 8] = [8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0];
    println(dot_f64(&a, &b));
    let af: [f32; 5] = [0.5, 1.5, 2.0, -0.5, 4.0];
    let bf: [f32; 5] = [2.0, 4.0, 1.0, 8.0, 0.25];
    println(sum_f32(&af));
    println(dot_f32(&af, &bf));
    // Single-element statistics have zero variance.
    let one: [f64; 1] = [42.5];
    println(sum_f64(&one));
    println(mean_f64(&one));
    println(variance_f64(&one));
    println(stddev_f64(&one));
    println(min_f64(&one));
    println(max_f64(&one));
    // Negative values and fractions.
    let mix: [f64; 4] = [-2.5, 0.0, 1.25, 4.0];
    println(sum_f64(&mix));
    println(mean_f64(&mix));
    println(min_f64(&mix));
    println(max_f64(&mix));
    // NaN propagation in reductions.
    let z: f64 = 0.0;
    let nan: f64 = z / z;
    let mut nanv = vec_new::<f64>();
    nanv.push(1.0);
    nanv.push(nan);
    nanv.push(3.0);
    println(sum_f64(&nanv) != sum_f64(&nanv));
    println(mean_f64(&nanv) != mean_f64(&nanv));
    println(min_f64(&nanv) != min_f64(&nanv));
    println(max_f64(&nanv) != max_f64(&nanv));
    println(par_sum_f64(&nanv) != par_sum_f64(&nanv));

    // Parallel reductions over multiple deterministic chunks.
    let n: usize = 50000;
    let mut big = vec_with_capacity::<f64>(n);
    let mut big2 = vec_with_capacity::<f64>(n);
    let mut i: usize = 0;
    while i < n {
        let v = ((i % 17) as f64) * 0.25 - 1.5;
        big.push(v);
        big2.push(v * 0.5 + 1.0);
        i += 1;
    }
    let ps = par_sum_f64(&big);
    let ps2 = par_sum_f64(&big);
    println(ps == ps2);
    println(ps);
    println(par_sum_f64(&big2));
    let pd = par_dot_f64(&big, &big2);
    let pd2 = par_dot_f64(&big, &big2);
    println(pd == pd2);
    println(pd);
    println(par_min_f64(&big));
    println(par_max_f64(&big));
    // Parallel sum must agree exactly with a sequential chunk-order sum
    // when every chunk partial is exact in binary (integer-valued inputs).
    let mut ints = vec_with_capacity::<f64>(n);
    i = 0;
    while i < n {
        ints.push((i % 8) as f64);
        i += 1;
    }
    println(par_sum_f64(&ints));
    println(sum_f64(&ints));
    let mut intsf = vec_with_capacity::<f32>(n);
    i = 0;
    while i < n {
        intsf.push((i % 8) as f32);
        i += 1;
    }
    let pfs = par_sum_f32(&intsf);
    let pfs2 = par_sum_f32(&intsf);
    println(pfs == pfs2);
    println(pfs);
    println(sum_f32(&intsf));
    let pdf = par_dot_f32(&intsf, &intsf);
    println(pdf == par_dot_f32(&intsf, &intsf));
    println(pdf);

    // Small parallel calls fall back to sequential order.
    println(par_sum_f64(&a));
    println(par_dot_f64(&a, &b));
    println(par_min_f64(&a));
    println(par_max_f64(&a));

    // Matrix multiplication: compare against a sequential reference.
    let n2: usize = 4;
    let mut ma = vec_with_capacity::<f64>(n2 * n2);
    let mut mb = vec_with_capacity::<f64>(n2 * n2);
    let mut mc = vec_with_capacity::<f64>(n2 * n2);
    let mut mr = vec_with_capacity::<f64>(n2 * n2);
    i = 0;
    while i < n2 * n2 {
        ma.push(((i * 3 + 1) % 7) as f64 * 0.5);
        mb.push(((i * 5 + 2) % 9) as f64 * 0.25);
        mc.push(0.0);
        mr.push(0.0);
        i += 1;
    }
    i = 0;
    while i < n2 {
        let mut k: usize = 0;
        while k < n2 {
            let aik = ma[i * n2 + k];
            let mut j: usize = 0;
            while j < n2 {
                mr[i * n2 + j] += aik * mb[k * n2 + j];
                j += 1;
            }
            k += 1;
        }
        i += 1;
    }
    matmul_f64(&mut mc, &ma, &mb, n2);
    let mut mm_ok = true;
    i = 0;
    while i < n2 * n2 {
        if mc[i] != mr[i] {
            mm_ok = false;
        }
        i += 1;
    }
    println(mm_ok);
    println(mc[0]);
    println(mc[5]);
    println(mc[15]);
    // 1x1 and identity cases.
    let mut one_c = vec_new::<f64>();
    one_c.push(0.0);
    let one_a = [2.5];
    let one_b = [-4.0];
    matmul_f64(&mut one_c, &one_a, &one_b, 1);
    println(one_c[0]);
    // Larger f64 matrix exercises the parallel runtime path.
    let m: usize = 32;
    let mut la = vec_with_capacity::<f64>(m * m);
    let mut lb = vec_with_capacity::<f64>(m * m);
    let mut lc = vec_with_capacity::<f64>(m * m);
    let mut lr = vec_with_capacity::<f64>(m * m);
    i = 0;
    while i < m * m {
        la.push((i % 9) as f64 * 0.125 - 0.5);
        lb.push((i % 11) as f64 * 0.25 - 1.25);
        lc.push(-1.0);
        lr.push(0.0);
        i += 1;
    }
    i = 0;
    while i < m {
        let mut k: usize = 0;
        while k < m {
            let aik = la[i * m + k];
            let mut j: usize = 0;
            while j < m {
                lr[i * m + j] += aik * lb[k * m + j];
                j += 1;
            }
            k += 1;
        }
        i += 1;
    }
    matmul_f64(&mut lc, &la, &lb, m);
    let mut lc_ok = true;
    i = 0;
    while i < m * m {
        if lc[i] != lr[i] {
            lc_ok = false;
        }
        i += 1;
    }
    println(lc_ok);
    println(lc[0]);
    println(lc[m * m - 1]);

    // f32 matrix multiplication with tolerance vs sequential reference.
    let mut fa2 = vec_with_capacity::<f32>(n2 * n2);
    let mut fb2 = vec_with_capacity::<f32>(n2 * n2);
    let mut fc2 = vec_with_capacity::<f32>(n2 * n2);
    let mut fr2 = vec_with_capacity::<f32>(n2 * n2);
    i = 0;
    while i < n2 * n2 {
        fa2.push(((i * 3 + 1) % 7) as f32 * 0.5);
        fb2.push(((i * 5 + 2) % 9) as f32 * 0.25);
        fc2.push(0.0);
        fr2.push(0.0);
        i += 1;
    }
    i = 0;
    while i < n2 {
        let mut k: usize = 0;
        while k < n2 {
            let aik = fa2[i * n2 + k];
            let mut j: usize = 0;
            while j < n2 {
                fr2[i * n2 + j] += aik * fb2[k * n2 + j];
                j += 1;
            }
            k += 1;
        }
        i += 1;
    }
    matmul_f32(&mut fc2, &fa2, &fb2, n2);
    let mut fc_ok = true;
    i = 0;
    while i < n2 * n2 {
        let mut diff = fc2[i] - fr2[i];
        if diff < 0.0 {
            diff = -diff;
        }
        if (diff as f64) > 0.0001 {
            fc_ok = false;
        }
        i += 1;
    }
    println(fc_ok);
    println(fc2[0]);
    println(fc2[5]);
    return 0;
}
