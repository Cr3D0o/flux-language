include!("../common.rs");
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};

struct Queue {
    mu: Mutex<VecDeque<i64>>,
    not_empty: Condvar,
    not_full: Condvar,
    cap: usize,
}

impl Queue {
    fn new(cap: usize) -> Self {
        Queue {
            mu: Mutex::new(VecDeque::with_capacity(cap)),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            cap,
        }
    }

    fn send(&self, value: i64) {
        let mut q = self.mu.lock().unwrap();
        while q.len() == self.cap {
            q = self.not_full.wait(q).unwrap();
        }
        q.push_back(value);
        drop(q);
        self.not_empty.notify_one();
    }

    fn recv(&self) -> i64 {
        let mut q = self.mu.lock().unwrap();
        while q.is_empty() {
            q = self.not_empty.wait(q).unwrap();
        }
        let value = q.pop_front().unwrap();
        drop(q);
        self.not_full.notify_one();
        value
    }
}

fn produce(q: &Queue, count: i64, base: i64) -> i64 {
    let mut sum: i64 = 0;
    for i in 0..count {
        let value = base + i;
        q.send(value);
        sum += value;
    }
    sum
}

fn consume(q: &Queue, count: i64) -> i64 {
    let mut sum: i64 = 0;
    for _ in 0..count {
        sum += q.recv();
    }
    sum
}

fn main() {
    let items: i64 = if bench_small() { 2000 } else { 100000 };
    let q = Queue::new(256);
    std::thread::scope(|s| {
        let p1 = s.spawn(|| produce(&q, items, 0));
        let p2 = s.spawn(|| produce(&q, items, 1000000));
        let c1 = s.spawn(|| consume(&q, items));
        let c2 = s.spawn(|| consume(&q, items));
        let sent = p1.join().unwrap() + p2.join().unwrap();
        let got = c1.join().unwrap() + c2.join().unwrap();
        println!("{}", sent);
        println!("{}", got);
    });
}
