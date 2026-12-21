fn ref_sum(v: &Vec<i64>) -> i64 {
    let mut s: i64 = 0;
    for i in 0..v.len() {
        s += v[i];
    }
    return s;
}

fn ref_map(c: &mut Vec<f64>, a: &Vec<f64>, b: &Vec<f64>) {
    let n = c.len();
    for i in 0..n {
        c[i] = a[i] + b[i];
    }
}

fn ref_scale(v: &mut Vec<f64>, k: f64) {
    let n = v.len();
    for i in 0..n {
        v[i] *= k;
    }
}

fn main() -> i32 {
    let n: usize = 100000;
    let mut a = vec_with_capacity::<i64>(n);
    for i in 0..n {
        a.push((i % 17) as i64);
    }
    println(ref_sum(&a));

    let mut x = vec_with_capacity::<f64>(n);
    let mut y = vec_with_capacity::<f64>(n);
    let mut z = vec_with_capacity::<f64>(n);
    for i in 0..n {
        x.push((i % 5) as f64);
        y.push((i % 3) as f64);
        z.push(0.0);
    }
    ref_map(&mut z, &x, &y);
    ref_scale(&mut z, 2.0);
    println((z[n - 1] * 1000.0) as i64);
    println(z[0] as i64);
    return 0;
}
