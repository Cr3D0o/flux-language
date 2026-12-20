fn main() -> i32 {
    let mut vi = vec_new::<i32>();
    for i in 0..10 {
        vi.push((i * 3) as i32);
    }
    let mut s: i64 = 0;
    for i in 0..10 {
        s += vi[i] as i64;
    }
    let mut vb = vec_new::<bool>();
    for i in 0..10 {
        vb.push(i % 2 == 0);
    }
    let mut t: i64 = 0;
    for i in 0..10 {
        if vb[i] {
            t += i as i64;
        }
    }
    let mut vs = vec_new::<i64>();
    let mut j = 0;
    while j < 20 {
        vs.push(j * j);
        j += 1;
    }
    let mut u: i64 = 0;
    for i in 0..20 {
        u += vs[i];
    }
    println(s);
    println(t);
    println(u);
    return 0;
}
