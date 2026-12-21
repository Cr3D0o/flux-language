fn work(x: i64) -> i64 { return x + 1; }

fn main() -> i32 {
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < 20000 {
        let x = spawn work(i);
        s += join(x);
        i += 1;
    }
    println(s);
    return 0;
}
