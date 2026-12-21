gpu fn tuned_add(a: &[i32], out: &mut [i32]) {
    gpu.directive("cuda.max_threads_per_block", 256);
    gpu.directive("cuda.min_blocks_per_sm", 2);
    gpu.directive("rocm.max_threads_per_block", 128);
    gpu.directive("rocm.min_warps_per_eu", 4);
    gpu.directive("vulkan.local_size_x", 64);
    gpu.directive("vulkan.local_size_y", 1);
    gpu.directive("vulkan.local_size_z", 1);
    gpu.directive("metal.max_total_threads_per_threadgroup", 128);
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + 10;
    }
}

gpu fn lane_probe(out_i: &mut [i32], out_f: &mut [f32]) {
    let i = gpu.thread_id();
    if i < out_i.len() {
        let lid = gpu.lane_id();
        let sg = gpu.subgroup_size();
        let src0: usize = 0;
        let src1: usize = 1;
        let v = (lid as i32) + 1;
        out_i[i] = gpu.shuffle_i32(v, src0);
        let fv = (lid as f32) + 0.5;
        out_f[i] = gpu.shuffle_f32(fv, src1);
        if sg == 0 {
            out_i[i] = -1;
        }
    }
}

fn main() -> i32 {
    if !gpu.available() {
        println("nogpu");
        return 1;
    }
    let backend = gpu.backend();
    println(backend == 1 || backend == 2 || backend == 3 || backend == 4);
    let devices = gpu.device_count();
    println(devices >= 1);
    println(gpu.device_index());
    println(gpu.select_device(0));
    println(gpu.select_device(-1));
    println(gpu.select_device(devices));
    println(gpu.device_index());
    let unified = gpu.cap_unified_memory();
    println(unified || !unified);
    println(gpu.cap_max_threads() > 0);
    println(gpu.cap_shared_bytes() > 0);
    println(gpu.cap_subgroup_size() > 0);
    println(gpu.cap_global_bytes() > 0);

    let mut a = gpu.alloc::<i32>(64, 0);
    let mut out = gpu.alloc::<i32>(64, 0);
    let mut out_f = gpu.alloc::<f32>(64, 0.0);
    let mut i: usize = 0;
    while i < 64 {
        gpu.write(a, i, (i as i32) * 3);
        i += 1;
    }
    gpu.launch_threads(tuned_add, 64, 64, a, out);
    gpu.sync();
    println(gpu.read(out, 0));
    println(gpu.read(out, 63));
    gpu.launch_threads(lane_probe, 64, 64, out, out_f);
    gpu.sync();
    println(gpu.read(out, 0));
    println(gpu.read(out, 31));
    println(gpu.read(out, 63));
    println(gpu.read(out_f, 0));
    println(gpu.read(out_f, 63));

    let t1 = gpu.launch_async_threads(tuned_add, 64, 64, a, out);
    let ok1 = gpu.wait(t1);
    let t2 = gpu.launch_async_threads(tuned_add, 64, 64, a, out);
    let ok2 = gpu.wait(t2);
    println(ok1);
    println(ok2);
    println(gpu.wait(t1));
    println(gpu.read(out, 63));
    println(gpu.future_gpu_ns(t2) > 0);

    gpu.cleanup();
    gpu.cleanup();
    let mut post = gpu.alloc::<i32>(64, 0);
    gpu.launch_threads(tuned_add, 64, 64, a, post);
    gpu.sync();
    println(gpu.read(post, 63));
    gpu.cleanup();
    return 0;
}
