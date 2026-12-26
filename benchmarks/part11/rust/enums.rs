#[derive(Clone, Copy)]
enum Op {
    Add(i64, i64),
    Sub(i64, i64),
    Mul(i64, i64),
    Neg(i64),
    Scale { value: i64, factor: i64 },
    Mix { value: i64, salt: i64 },
}

fn apply(op: Op, acc: i64) -> i64 {
    match op {
        Op::Add(a, b) => (acc + a + b) & 1048575,
        Op::Sub(a, b) => (acc - a + b) & 1048575,
        Op::Mul(a, b) => (acc * (a & 31) + b) & 1048575,
        Op::Neg(v) => (v - acc) & 1048575,
        Op::Scale { value, factor } => (acc + value * factor) & 1048575,
        Op::Mix { value, salt } => ((acc ^ value) + salt) & 1048575,
    }
}

fn main() {
    let n: i64 = 30_000_000;
    let mut acc: i64 = 7;
    let mut i: i64 = 0;
    while i < n {
        let k = (i + acc) & 7;
        let op: Op = if k == 0 {
            Op::Add(i & 255, acc & 31)
        } else if k == 1 {
            Op::Sub(i & 127, 3)
        } else if k == 2 {
            Op::Mul(i & 63, 5)
        } else if k == 3 {
            Op::Neg(acc & 255)
        } else if k == 4 {
            Op::Scale { value: i & 63, factor: 7 }
        } else if k == 5 {
            Op::Mix { value: acc & 1023, salt: i & 31 }
        } else {
            Op::Add(acc & 15, 11)
        };
        acc = apply(op, acc);
        i += 1;
    }
    println!("{}", acc);
}
