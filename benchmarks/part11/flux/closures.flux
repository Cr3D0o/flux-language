const MASK: i64 = 1048575;

fn make_affine(a: i64, b: i64) -> fn(i64) -> i64 {
    let f = move |x: i64| (x * a + b) & MASK;
    return f;
}

fn fold<F>(f: F, n: i64) -> i64 {
    let mut acc: i64 = 3;
    let mut i: i64 = 0;
    while i < n {
        acc = f(acc + (i & 63));
        i += 1;
    }
    return acc;
}

fn main() -> i32 {
    let n: i64 = 12000000;
    let a = 7;
    let b = 19;
    let affine_closure = move |x: i64| (x * a + b) & MASK;
    let r1 = fold(affine_closure, n);

    let affine = make_affine(13, 29);
    let mut acc2: i64 = 5;
    let mut i: i64 = 0;
    while i < n {
        acc2 = (affine(acc2 + (i & 255)) + 1) & MASK;
        i += 1;
    }

    let mut total: i64 = 0;
    let mut bump = |x: i64| {
        total = (total + x) & MASK;
        total
    };
    let mut j: i64 = 0;
    while j < n {
        bump((j * 3 + acc2) & 1023);
        j += 1;
    }

    println((r1 + acc2 + total) & MASK);
    return 0;
}
