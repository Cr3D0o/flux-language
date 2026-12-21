fn main() {
    let n: usize = 4_000_000;
    let mut v: Vec<i64> = Vec::new();
    let mut s: i64 = 0;
    for i in 0..n {
        let x = (i as i64) * 3 + 1;
        v.push(x);
        s += x;
    }
    println!("{}", s);
    println!("{}", v.len());
}
