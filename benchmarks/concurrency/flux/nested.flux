fn leaf(seed: i64) -> i64 {
    let mut x: i64 = seed;
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < 4000 {
        x = (x * 1103515245 + 12345) & 2147483647;
        s += x & 1023;
        i += 1;
    }
    return s;
}

fn tree(depth: i64, seed: i64) -> i64 {
    if depth == 0 {
        return leaf(seed);
    }
    let l = spawn tree(depth - 1, seed * 2);
    let r = spawn tree(depth - 1, seed * 2 + 1);
    return join(l) + join(r);
}

fn main() -> i32 {
    println(tree(11, 1));
    return 0;
}
