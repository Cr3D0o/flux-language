fn main() -> i32 {
    let mut v = vec_new::<fn() -> i64>();
    {
        let x = 5;
        let f = || x + 1;
        v.push(f);
    }
    println((v[0])());
    0
}
