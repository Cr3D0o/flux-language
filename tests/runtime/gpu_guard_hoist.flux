gpu fn for_oob(a: &[i32], out: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        let mut sum: i32 = 0;
        for k in 0..n {
            sum += a[k];
        }
        out[i] = sum;
    }
}

gpu fn while_oob(a: &[i32], out: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        let mut sum: i32 = 0;
        let mut j: usize = 0;
        while j < n {
            sum += a[j];
            j += 1;
        }
        out[i] = sum;
    }
}

gpu fn for_skip(a: &[i32], out: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        let mut sum: i32 = 0;
        let mut j: usize = 0;
        while j < n {
            if j >= a.len() {
                j += 1;
                continue;
            }
            sum += a[j];
            j += 1;
        }
        out[i] = sum;
    }
}

gpu fn for_offset(a: &[i32], out: &mut [i32], off: usize, n: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        let mut sum: i32 = 0;
        for k in 0..n {
            sum += a[off + k];
        }
        out[i] = sum;
    }
}

gpu fn for_div_index(a: &[i32], out: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        let mut sum: i32 = 0;
        for k in 0..n {
            sum += a[((k * 3 + n / 5) % (n + 1))];
        }
        out[i] = sum + a[n / 5];
    }
}

gpu fn else_if_guard(a: &[i32], b: &[i32], out: &mut [i32], pick: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        let j = i + 10;
        if pick == 0 {
            out[i] = a[0];
        } else if b[j] == 1 {
            out[i] = 1;
        }
        out[i] = out[i] + b[j];
    }
}

gpu fn cast_div(out: &mut [i32], x: i32) {
    let i = gpu.thread_id();
    if i < out.len() {
        let mut v = x;
        v /= (4294967296 as i32);
        out[i] = x / (4294967296 as i32) + v;
    }
}

gpu fn prefix_sum(a: &[i32], out: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        let mut sum: i32 = 0;
        for k in 0..n {
            sum += a[k];
        }
        out[i] = sum;
    }
}

gpu fn sub_underflow(a: &[i32], out: &mut [i32], off: usize) {
    let i = gpu.thread_id();
    if i < out.len() {
        out[i] = a[i - off];
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let a = gpu.alloc::<i32>(4, 7);
    let mut out = gpu.alloc::<i32>(4, 0);
    gpu.launch(for_oob, a, out, 10);
    gpu.sync();
    println(gpu.read(out, 0));
    gpu.launch(while_oob, a, out, 10);
    gpu.sync();
    println(gpu.read(out, 0));
    gpu.launch(for_oob, a, out, 4);
    gpu.sync();
    println(gpu.read(out, 0));
    gpu.launch(while_oob, a, out, 4);
    gpu.sync();
    println(gpu.read(out, 0));
    let mut skip = gpu.alloc::<i32>(4, 0);
    gpu.launch(for_skip, a, skip, 6);
    gpu.sync();
    println(gpu.read(skip, 0));
    let mut off_out = gpu.alloc::<i32>(4, 0);
    gpu.launch(for_offset, a, off_out, 1, 3);
    gpu.sync();
    println(gpu.read(off_out, 0));
    let mut off_bad = gpu.alloc::<i32>(4, 0);
    gpu.launch(for_offset, a, off_bad, 2, 3);
    gpu.sync();
    println(gpu.read(off_bad, 0));
    let mut div2 = gpu.alloc::<i32>(4, 0);
    gpu.launch(for_div_index, a, div2, 2);
    gpu.sync();
    println(gpu.read(div2, 0));
    let mut div4 = gpu.alloc::<i32>(4, 0);
    gpu.launch(for_div_index, a, div4, 4);
    gpu.sync();
    println(gpu.read(div4, 0));
    let b = gpu.alloc::<i32>(4, 1);
    let mut ei0 = gpu.alloc::<i32>(4, 0);
    gpu.launch(else_if_guard, a, b, ei0, 0);
    gpu.sync();
    println(gpu.read(ei0, 0));
    let mut ei1 = gpu.alloc::<i32>(4, 0);
    gpu.launch(else_if_guard, a, b, ei1, 1);
    gpu.sync();
    println(gpu.read(ei1, 0));
    let mut cd = gpu.alloc::<i32>(4, 0);
    gpu.launch(cast_div, cd, 5);
    gpu.sync();
    println(gpu.read(cd, 0));
    let big = gpu.alloc::<i32>(40000, 1);
    let mut fast_out = gpu.alloc::<i32>(1, 0);
    gpu.launch(prefix_sum, big, fast_out, 32767);
    gpu.sync();
    println(gpu.read(fast_out, 0));
    let mut slow_out = gpu.alloc::<i32>(1, 0);
    gpu.launch(prefix_sum, big, slow_out, 40000);
    gpu.sync();
    println(gpu.read(slow_out, 0));
    let mut under = gpu.alloc::<i32>(4, 0);
    gpu.launch(sub_underflow, a, under, 1);
    gpu.sync();
    println(gpu.read(under, 0));
    println(gpu.read(under, 1));
    return 0;
}
