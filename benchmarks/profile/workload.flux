// Part 9 profiling benchmark workload. The runner substitutes @...@ markers
// for small, medium and large datasets.
fn hot_work(seed: i64, n: i64) -> i64 {
    let mut acc = seed;
    let mut i: i64 = 0;
    while i < n {
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        acc = ((acc * 1103515245 + 12345) ^ (acc >> 7)) & 2147483647;
        if (acc & 7) == 0 {
            acc += acc & 15;
        } else {
            acc -= i & 3;
        }
        i += 1;
    }
    return acc;
}

fn churn(n: i64, len: i64) -> i64 {
    let mut total: i64 = 0;
    let mut k: i64 = 0;
    while k < n {
        let mut v = vec_new::<i64>();
        let mut j: i64 = 0;
        while j < len {
            v.push(j + k);
            j += 1;
        }
        total += v[len / 2];
        k += 1;
    }
    return total;
}

fn copy_arrays(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut k: i64 = 0;
    while k < n {
        let src: [i64; 32] = [k; 32];
        let dst: [i64; 32] = src;
        total += dst[0] + dst[31];
        k += 1;
    }
    return total;
}

fn main() -> i32 {
    let a = hot_work(1, @N@);
    let b = hot_work(9, @N2@);
    let c = churn(@CHURN@, @LEN@);
    let d = copy_arrays(@COPY@);
    println(a + b + c + d);
    return 0;
}
