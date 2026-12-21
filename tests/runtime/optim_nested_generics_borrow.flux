struct Pair<T> {
    first: T,
    second: T,
}

fn add<T>(a: T, b: T) -> T {
    return a + b;
}

fn scale_pair(p: &mut Pair<i64>, k: i64) {
    p.first *= k;
    p.second *= k;
}

fn classify(x: i64) -> i64 {
    let mut out: i64 = 0;
    if x < 0 {
        if x < -10 {
            out = -2;
        } else {
            out = -1;
        }
    } else {
        if x == 0 {
            out = 0;
        } else if x < 10 {
            out = 1;
        } else {
            out = 2;
        }
    }
    return out;
}

fn main() -> i32 {
    let mut p = Pair::<i64> { first: 3, second: 5 };
    scale_pair(&mut p, 4);
    let total = add::<i64>(p.first, p.second);
    let mut cls: i64 = 0;
    for i in 0..7 {
        cls += classify((i as i64) * 4 - 12);
    }
    println(total);
    println(cls);
    println(classify(-11));
    println(classify(20));
    return 0;
}
