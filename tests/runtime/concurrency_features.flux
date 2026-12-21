fn leaf(x: i64) -> i64 {
    return x * 2 + 1;
}

fn parent(x: i64) -> i64 {
    let a = spawn leaf(x);
    let b = spawn leaf(x + 10);
    return join(a) + join(b);
}

fn main() -> i32 {
    let n: usize = 100000;
    let mut a = vec_with_capacity::<i64>(n);
    let mut b = vec_with_capacity::<i64>(n);
    let mut c = vec_with_capacity::<i64>(n);
    for i in 0..n {
        a.push((i % 17) as i64);
        b.push((i % 13) as i64);
        c.push(0);
    }
    // Auto-parallel integer reduction.
    let mut total: i64 = 0;
    for i in 0..n {
        total += a[i];
    }
    println(total);
    println(par_sum(&a));
    // Auto-parallel two-array map and scalar map with a partial range.
    for i in 0..n {
        c[i] = a[i] + b[i];
    }
    println(c[99999]);
    for i in 10..n - 5 {
        c[i] += 100;
    }
    println(c[99999]);
    println(c[5]);
    println(c[9]);
    println(c[n - 6]);
    // Explicit collection operations.
    par_scale(&mut a, 3);
    println(a[99999]);
    par_fill(&mut b, 4);
    par_add(&mut c, &a, &b);
    println(c[99999]);
    // Fixed-size array, i32, f64, and alias-free in-place forms.
    let mut arr: [i32; 50000] = [0; 50000];
    for i in 0..50000 {
        arr[i] = (i % 9) as i32;
    }
    let mut asum: i32 = 0;
    for i in 0..50000 {
        asum += arr[i];
    }
    println(asum);
    println(par_sum(&arr));
    let mut xs: [f64; 40000] = [0.0; 40000];
    for i in 0..40000 {
        xs[i] = (i % 5) as f64;
    }
    for i in 0..40000 {
        xs[i] = xs[i] * 2.0;
    }
    println(xs[39999] as i64);
    // Small loops use the sequential path but must give the same result.
    let mut small = vec_with_capacity::<i64>(100);
    for i in 0..100 {
        small.push((i % 7) as i64);
    }
    let mut ss: i64 = 0;
    for i in 0..100 {
        ss += small[i];
    }
    println(ss);
    // Nested spawn, cancellation, shutdown and restart.
    let p = spawn parent(5);
    println(join(p));
    let t = spawn leaf(41);
    println(join(t));
    let tc = spawn leaf(99);
    cancel(tc);
    shutdown_threads();
    let tr = spawn parent(7);
    println(join(tr));
    shutdown_threads();
    return 0;
}
