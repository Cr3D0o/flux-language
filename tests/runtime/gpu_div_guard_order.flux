gpu fn div_let(a: &[i32], b: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        let q = a[i] / b[i];
        out[i] = q;
    }
}

gpu fn div_assign(a: &[i32], b: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        let mut q: i32 = 0;
        q = a[i] / b[i];
        out[i] = q;
    }
}

gpu fn div_if(a: &[i32], b: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        let mut v: i32 = 0;
        if (a[i] / b[i]) > 0 {
            v = a[i] / b[i];
        }
        out[i] = v;
    }
}

gpu fn div_while(a: &[i32], b: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        let mut n: i32 = 0;
        while n < (a[i] / b[i]) {
            n += 1;
        }
        out[i] = n;
    }
}

gpu fn div_for(a: &[i32], b: &[i32], out: &mut [i32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        let mut n: i32 = 0;
        for _k in 0..((a[i] / b[i]) as usize) {
            n += 1;
        }
        out[i] = n;
    }
}

gpu fn div_compound(a: &[i32], out: &mut [i32], d: i32) {
    let i = gpu.thread_id();
    if i < a.len() {
        let mut q = a[i];
        q /= d;
        out[i] = q;
    }
}

gpu fn rem_compound(a: &[i32], out: &mut [i32], d: i32) {
    let i = gpu.thread_id();
    if i < a.len() {
        let mut q = a[i];
        q %= d;
        out[i] = q;
    }
}

fn main() -> i32 {
    if !gpu.available() {
        return 1;
    }
    let a = gpu.alloc::<i32>(4, 10);
    let b = gpu.alloc::<i32>(2, 2);
    let mut o1 = gpu.alloc::<i32>(4, 7);
    let mut o2 = gpu.alloc::<i32>(4, 7);
    let mut o3 = gpu.alloc::<i32>(4, 7);
    let mut o4 = gpu.alloc::<i32>(4, 7);
    let mut o5 = gpu.alloc::<i32>(4, 7);
    gpu.launch(div_let, a, b, o1);
    gpu.launch(div_assign, a, b, o2);
    gpu.launch(div_if, a, b, o3);
    gpu.launch(div_while, a, b, o4);
    gpu.launch(div_for, a, b, o5);
    gpu.sync();
    println(gpu.read(o1, 0));
    println(gpu.read(o1, 3));
    println(gpu.read(o2, 0));
    println(gpu.read(o2, 3));
    println(gpu.read(o3, 0));
    println(gpu.read(o3, 3));
    println(gpu.read(o4, 0));
    println(gpu.read(o4, 3));
    println(gpu.read(o5, 0));
    println(gpu.read(o5, 3));

    let mut o6 = gpu.alloc::<i32>(4, 7);
    gpu.launch(div_compound, a, o6, 2);
    gpu.sync();
    println(gpu.read(o6, 0));
    println(gpu.read(o6, 3));
    let mut o7 = gpu.alloc::<i32>(4, 7);
    gpu.launch(div_compound, a, o7, 0);
    gpu.sync();
    println(gpu.read(o7, 0));
    println(gpu.read(o7, 3));
    let mut o8 = gpu.alloc::<i32>(4, 7);
    gpu.launch(rem_compound, a, o8, 0);
    gpu.sync();
    println(gpu.read(o8, 0));
    return 0;
}
