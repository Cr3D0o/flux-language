use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

const MASK: i64 = 1048575;
const ITERS: i64 = 16_000_000;
const ROUNDS: i64 = 4;

async fn mix_job(seed: i64, iters: i64) -> i64 {
    let mut x = seed;
    let mut s: i64 = 0;
    let mut i: i64 = 0;
    while i < iters {
        let t = (x.wrapping_mul(1103515245).wrapping_add(12345)) & 2147483647;
        let u = t >> 7;
        x = ((t ^ u).wrapping_mul(31).wrapping_add(t)) & 4294967295;
        s = (s + (x & 1023)) & MASK;
        i += 1;
    }
    s
}

// Minimal standard-library-only driver for the async jobs. Each job future
// completes in one poll because it has no suspension points.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn main() {
    let mut total: i64 = 0;
    let mut round: i64 = 0;
    while round < ROUNDS {
        let base = round * 97 + 11;
        let results = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(8);
            let mut k: i64 = 1;
            while k <= 8 {
                let seed = base + k;
                let iters = ITERS;
                handles.push(scope.spawn(move || block_on(async move { mix_job(seed, iters).await })));
                k += 1;
            }
            let mut out = [0i64; 8];
            let mut idx = 0usize;
            for handle in handles {
                out[idx] = handle.join().unwrap();
                idx += 1;
            }
            out
        });
        let mut j = 0usize;
        while j < 8 {
            total = (total + results[j]) & MASK;
            j += 1;
        }
        round += 1;
    }
    println!("{}", total);
}
