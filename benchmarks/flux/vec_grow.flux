fn main() -> i32 {
    let n: usize = 4000000;
    let mut v = vec_new::<i64>();
    let mut s: i64 = 0;
    for i in 0..n {
        let x = (i as i64) * 3 + 1;
        v.push(x);
        s += x;
    }
    println(s);
    println(v.len());
    return 0;
}
