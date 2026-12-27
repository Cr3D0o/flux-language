const MASK: i64 = 1048575;
const ITERS: i64 = 16000000;
const ROUNDS: i64 = 4;

async fn mix_job(seed: i64, iters: i64) -> i64 {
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
        let t0 = mix_job(base + 1, ITERS);
        let t1 = mix_job(base + 2, ITERS);
        let t2 = mix_job(base + 3, ITERS);
        let t3 = mix_job(base + 4, ITERS);
        let t4 = mix_job(base + 5, ITERS);
        let t5 = mix_job(base + 6, ITERS);
        let t6 = mix_job(base + 7, ITERS);
        let t7 = mix_job(base + 8, ITERS);
        let r0 = t0.await;
        let r1 = t1.await;
        let r2 = t2.await;
        let r3 = t3.await;
        let r4 = t4.await;
        let r5 = t5.await;
        let r6 = t6.await;
        let r7 = t7.await;
        total = (total + r0 + r1 + r2 + r3 + r4 + r5 + r6 + r7) & MASK;
        round += 1;
    }
    println(total);
    return 0;
}
