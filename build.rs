use std::env;
use std::path::PathBuf;
use std::process::Command;

fn run(cmd: &mut Command) {
    let status = cmd.status().expect("failed to start build tool");
    if !status.success() {
        panic!("build command failed: {cmd:?}");
    }
}

fn compile_c(out: &PathBuf, rt: &PathBuf, name: &str, extra: &[&str]) -> PathBuf {
    let obj = out.join(format!("{}.o", name.trim_end_matches(".c").trim_end_matches(".m")));
    let mut cmd = Command::new("clang");
    cmd.args(["-O3", "-std=c11", "-Wall", "-Wextra", "-Wno-unused-parameter", "-c"]);
    if cfg!(not(target_os = "macos")) {
        cmd.args(["-ffunction-sections", "-fdata-sections"]);
    }
    cmd.args(extra);
    cmd.arg(rt.join(name));
    cmd.arg("-o").arg(&obj);
    cmd.arg("-pthread");
    run(&mut cmd);
    obj
}

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let rt = manifest.join("runtime");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    let mut objs = vec![compile_c(&out, &rt, "flux_rt.c", &[])];
    objs.push(compile_c(&out, &rt, "flux_std.c", &[]));
    objs.push(compile_c(&out, &rt, "flux_prof.c", &[]));
    objs.push(compile_c(&out, &rt, "gpu_dispatch.c", &[]));
    objs.push(compile_c(&out, &rt, "flux_cuda.c", &[]));
    objs.push(compile_c(&out, &rt, "flux_vulkan.c", &[]));
    objs.push(compile_c(&out, &rt, "flux_rocm.c", &[]));
    if target_os == "macos" {
        let m_obj = out.join("flux_metal.o");
        run(Command::new("clang")
            .args(["-O2", "-fobjc-arc", "-Wall", "-Wno-unused-parameter", "-c"])
            .arg(rt.join("flux_metal.m"))
            .arg("-o")
            .arg(&m_obj));
        objs.push(m_obj);
    }

    let archive = out.join("libfluxrt.a");
    let _ = std::fs::remove_file(&archive);
    let mut ar = Command::new("ar");
    ar.arg("rcs").arg(&archive);
    for o in &objs {
        ar.arg(o);
    }
    run(&mut ar);

    println!("cargo:rerun-if-changed=runtime/flux_rt.c");
    println!("cargo:rerun-if-changed=runtime/flux_std.c");
    println!("cargo:rerun-if-changed=runtime/flux_prof.c");
    println!("cargo:rerun-if-changed=runtime/flux_prof.h");
    println!("cargo:rerun-if-changed=runtime/flux_metal.m");
    println!("cargo:rerun-if-changed=runtime/gpu_dispatch.c");
    println!("cargo:rerun-if-changed=runtime/gpu_backend.h");
    println!("cargo:rerun-if-changed=runtime/flux_cuda.c");
    println!("cargo:rerun-if-changed=runtime/flux_vulkan.c");
    println!("cargo:rerun-if-changed=runtime/flux_rocm.c");
    println!("cargo:rerun-if-changed=build.rs");
}
