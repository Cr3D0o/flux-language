const MASK: i64 = 1048575;
const ITERS: i64 = 16000000;
const ROUNDS: i64 = 4;

fn mix_job(seed: i64, iters: i64) -> i64 {
    let mut x = seed;
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < iters {
        let t = (x * 1103515245 + 12345) & 2147483647;
        let u = t >> 7;
        x = ((t ^ u) * 31 + t) & 4294967295;
        s = (s + (x & 1023)) & MASK;
        i += 1;
    }
    return s;
}

fn main() -> i32 {
    let mut total: i64 = 0;
    let mut round: i64 = 0;
    while round < ROUNDS {
        let base = round * 97 + 11;
        let t0 = spawn mix_job(base + 1, ITERS);
        let t1 = spawn mix_job(base + 2, ITERS);
        let t2 = spawn mix_job(base + 3, ITERS);
        let t3 = spawn mix_job(base + 4, ITERS);
        let t4 = spawn mix_job(base + 5, ITERS);
        let t5 = spawn mix_job(base + 6, ITERS);
        let t6 = spawn mix_job(base + 7, ITERS);
        let t7 = spawn mix_job(base + 8, ITERS);
        let r0 = join(t0);
        let r1 = join(t1);
        let r2 = join(t2);
        let r3 = join(t3);
        let r4 = join(t4);
        let r5 = join(t5);
        let r6 = join(t6);
        let r7 = join(t7);
        total = (total + r0 + r1 + r2 + r3 + r4 + r5 + r6 + r7) & MASK;
        round += 1;
    }
    println(total);
    return 0;
}
