gpu fn init_seq(a: &mut [i32], n: usize) {
    let i = gpu.thread_id();
    if i < n {
        a[i] = ((((i * 3) + 1) % 97) as i32);
    }
}

gpu fn group_probe(out: &mut [i32]) {
    let tgid = gpu.group_id();
    let lid = gpu.local_id();
    let sz = gpu.group_size();
    if tgid < out.len() {
        if lid == 0 {
            out[tgid] = ((tgid * 100) as i32) + (sz as i32);
        }
    }
}

gpu fn classify(a: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        let v = a[i];
        if v >= 10 {
            out[i] = v * 2;
        } else {
            out[i] = v + 100;
        }
    }
}

gpu fn add_i32(a: &[i32], b: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < out.len() {
        out[i] = a[i] + b[i];
    }
}

gpu fn shared_reduce(a: &[i32], out: &mut [i32]) {
    let sh = gpu.threadgroup::<i32>(64);
    let lid = gpu.local_id();
    sh[lid] = a[lid];
    gpu.barrier();
    let mut stride: usize = 32;
    while stride > 0 {
        if lid < stride {
            sh[lid] += sh[lid + stride];
        }
        gpu.barrier();
        stride = stride / 2;
    }
    if lid == 0 {
        out[0] = sh[0];
    }
}

gpu fn oob_read(a: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i + a.len()];
    }
}

gpu fn oob_write(a: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i + out.len()] = a[i];
    }
}

gpu fn shared_oob(out: &mut [i32]) {
    let sh = gpu.threadgroup::<i32>(8);
    let lid = gpu.local_id();
    if lid < 8 {
        sh[lid] = 1;
    }
    gpu.barrier();
    if lid == 0 {
        out[0] = sh[100];
    }
}

gpu fn div_k(a: &[i32], out: &mut [i32], d: i32) {
    let i = gpu.thread_id();
    if i < a.len() {
        let q = a[i] / d;
        out[i] = q;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 1;
    }
    let mut probe = gpu.alloc::<i32>(4, 0);
    gpu.launch_threads(group_probe, 256, 64, probe);
    gpu.sync();
    println(gpu.read(probe, 0));
    println(gpu.read(probe, 1));
    println(gpu.read(probe, 2));
    println(gpu.read(probe, 3));

    let mut seq = gpu.alloc::<i32>(8, 0);
    let mut cls = gpu.alloc::<i32>(8, 0);
    gpu.launch(init_seq, seq, 8);
    gpu.launch(classify, seq, cls);
    gpu.sync();
    println(gpu.read(cls, 0));
    println(gpu.read(cls, 3));
    println(gpu.read(cls, 7));

    let a = gpu.alloc::<i32>(1024, 1);
    let b = gpu.alloc::<i32>(1024, 2);
    let mut o = gpu.alloc::<i32>(1024, 0);
    gpu.launch_threads(add_i32, 1024, 128, a, b, o);
    gpu.sync();
    println(gpu.read(o, 0));
    gpu.launch_threads(add_i32, 2048, 128, a, b, o);
    gpu.sync();
    println(gpu.read(o, 1023));
    for _ in 0..20 {
        gpu.launch_threads(add_i32, 1024, 128, a, b, o);
    }
    gpu.sync();
    println(gpu.read(o, 512));

    let mut guard_out = gpu.alloc::<i32>(8, 0);
    gpu.launch(oob_read, a, guard_out);
    gpu.launch(oob_write, a, guard_out);
    gpu.sync();
    println(gpu.read(guard_out, 0));
    gpu.launch_threads(shared_oob, 8, 8, guard_out);
    gpu.sync();
    println(gpu.read(guard_out, 0));

    let ones = gpu.alloc::<i32>(64, 1);
    let mut shared_out = gpu.alloc::<i32>(1, 0);
    gpu.launch_threads(shared_reduce, 64, 64, ones, shared_out);
    gpu.sync();
    println(gpu.read(shared_out, 0));

    let six = gpu.alloc::<i32>(4, 6);
    let mut div_out = gpu.alloc::<i32>(4, 5);
    gpu.launch(div_k, six, div_out, 0);
    gpu.sync();
    println(gpu.read(div_out, 0));
    gpu.launch(div_k, six, div_out, 2);
    gpu.sync();
    println(gpu.read(div_out, 0));

    let gpu_ns = gpu.last_gpu_ns();
    if gpu_ns > 0 {
        println(1);
    } else {
        println(0);
    }
    return 0;
}
