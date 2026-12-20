gpu fn bad(a: &[f64]) {
    let i = gpu.thread_id();
    if i < a.len() {
        let x = a[i];
    }
}

fn main() -> i32 {
    return 0;
}
