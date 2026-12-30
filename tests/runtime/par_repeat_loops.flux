fn main() -> i32 {
    // Repeated scalar map, parallel-size input.
    let n: usize = 100000;
    let mut v = vec_with_capacity::<i64>(n);
    let mut i: usize = 0;
    while i < n {
        v.push((i % 7) as i64);
        i += 1;
    }
    for pass in 0..5 {
        let _ = pass;
        for i in 0..n {
            v[i] += 3;
        }
    }
    let mut ok = true;
    i = 0;
    while i < n {
        if v[i] != (i % 7) as i64 + 15 {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // Two-map sequence repeated by the outer loop.
    let mut a = vec_with_capacity::<i64>(n);
    let mut b = vec_with_capacity::<i64>(n);
    let mut c = vec_with_capacity::<i64>(n);
    i = 0;
    while i < n {
        a.push((i % 11) as i64);
        b.push((i % 5) as i64);
        c.push(0);
        i += 1;
    }
    for pass in 0..4 {
        let _ = pass;
        for i in 0..n {
            c[i] = a[i] + b[i];
        }
        for i in 0..n {
            c[i] = c[i] * 2;
        }
    }
    ok = true;
    i = 0;
    while i < n {
        if c[i] != ((i % 11) as i64 + (i % 5) as i64) * 2 {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // Loop-invariant scalar variable across repeated passes.
    let factor: i64 = 3;
    for pass in 0..3 {
        let _ = pass;
        for i in 0..n {
            a[i] = a[i] * factor;
        }
    }
    ok = true;
    i = 0;
    while i < n {
        if a[i] != (i % 11) as i64 * 27 {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // Floating-point repeated maps preserve per-element operation order.
    let mut f = vec_with_capacity::<f64>(n);
    i = 0;
    while i < n {
        f.push((i % 9) as f64);
        i += 1;
    }
    for pass in 0..3 {
        let _ = pass;
        for i in 0..n {
            f[i] = f[i] * 0.5;
        }
    }
    ok = true;
    i = 0;
    while i < n {
        if f[i] != (i % 9) as f64 * 0.125 {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // Repeated integer sum equals the sum repeated by the outer loop.
    let mut total: i64 = 0;
    for rep in 0..5 {
        let _ = rep;
        let mut s: i64 = 0;
        for i in 0..n {
            s += v[i] - 15;
        }
        total += s;
    }
    let mut expected: i64 = 0;
    i = 0;
    while i < n {
        expected += (i % 7) as i64;
        i += 1;
    }
    expected = expected * 5;
    println(total == expected);
    println(total);

    // Zero repetitions keep the accumulator unchanged.
    let mut zero_total: i64 = 7;
    for rep in 0..0 {
        let _ = rep;
        let mut s: i64 = 0;
        for i in 0..n {
            s += v[i];
        }
        zero_total += s;
    }
    println(zero_total);

    // Wrapping unsigned repeated sum matches an unfused while loop.
    let mut u = vec_with_capacity::<u64>(n);
    i = 0;
    while i < n {
        u.push(18446744073709551615);
        i += 1;
    }
    let mut usum: u64 = 0;
    for rep in 0..3 {
        let _ = rep;
        let mut s: u64 = 0;
        for i in 0..n {
            s += u[i];
        }
        usum += s;
    }
    let mut uexp: u64 = 0;
    let mut r: usize = 0;
    while r < 3 {
        let mut t: u64 = 0;
        i = 0;
        while i < n {
            t += u[i];
            i += 1;
        }
        uexp += t;
        r += 1;
    }
    println(usum == uexp);

    // Small sequential-size loops use the same fusion path.
    let m: usize = 110;
    let mut sv = vec_with_capacity::<i64>(m);
    i = 0;
    while i < m {
        sv.push(i as i64);
        i += 1;
    }
    let mut stotal: i64 = 0;
    for rep in 0..4 {
        let _ = rep;
        let mut s: i64 = 0;
        for i in 0..m {
            s += sv[i];
        }
        stotal += s;
    }
    let mut sexp: i64 = 0;
    i = 0;
    while i < m {
        sexp += i as i64;
        i += 1;
    }
    println(stotal == sexp * 4);
    for pass in 0..3 {
        let _ = pass;
        for i in 0..m {
            sv[i] += 2;
        }
    }
    ok = true;
    i = 0;
    while i < m {
        if sv[i] != i as i64 + 6 {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // Non-fusable outer loops must keep their original semantics.
    let mut side: i64 = 0;
    for pass in 0..3 {
        let _ = pass;
        side += 1;
        for i in 0..n {
            v[i] += 1;
        }
    }
    ok = side == 3;
    i = 0;
    while i < n {
        if v[i] != (i % 7) as i64 + 18 {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // An outer loop variable used as a map scalar must not be fused.
    for pass in 0..3 {
        let _ = pass;
        for i in 0..n {
            v[i] = v[i] + pass;
        }
    }
    ok = true;
    i = 0;
    while i < n {
        if v[i] != (i % 7) as i64 + 21 {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // Different inner bounds prevent fusion and keep both loop ranges.
    let mut d = vec_with_capacity::<i64>(m);
    i = 0;
    while i < m {
        d.push(0);
        i += 1;
    }
    for pass in 0..2 {
        let _ = pass;
        for i in 0..m {
            d[i] += 1;
        }
        for i in 0..m / 2 {
            d[i] += 10;
        }
    }
    ok = true;
    i = 0;
    while i < m {
        let want: i64 = if i < m / 2 { 22 } else { 2 };
        if d[i] != want {
            ok = false;
        }
        i += 1;
    }
    println(ok);

    // Zero outer passes must not validate or touch the inner range.
    let mut zv = vec_with_capacity::<i64>(3);
    zv.push(1);
    zv.push(2);
    zv.push(3);
    for pass in 0..0 {
        let _ = pass;
        for i in 0..10 {
            zv[i] += 1;
        }
    }
    let mut zs: i64 = 0;
    for rep in 0..0 {
        let _ = rep;
        let mut s: i64 = 0;
        for i in 0..10 {
            s += zv[i];
        }
        zs += s;
    }
    println(zv[0] == 1);
    println(zs == 0);

    // A total mutated between passes must not be fused as a fixed bound.
    let mut w = vec_with_capacity::<usize>(m);
    i = 0;
    while i < m {
        w.push(1);
        i += 1;
    }
    let mut dyn_total: usize = 5;
    for rep in 0..3 {
        let _ = rep;
        let mut s: usize = 0;
        for i in 0..dyn_total {
            s += w[i];
        }
        dyn_total += s;
    }
    println(dyn_total == 40);
    return 0;
}
