fn main() -> i32 {
    let mut vv = vec_new::<Vec<i64>>();
    let mut k: usize = 0;
    while k < 20 {
        let mut inner = vec_new::<i64>();
        let mut j: usize = 0;
        while j < 5 {
            inner.push((k * 10 + j) as i64);
            j += 1;
        }
        vv.push(inner);
        k += 1;
    }
    let mut sum: i64 = 0;
    let mut i: usize = 0;
    while i < vv.len() {
        sum += vv[i][4];
        i += 1;
    }
    println(vv.len());
    println(sum);
    return 0;
}
