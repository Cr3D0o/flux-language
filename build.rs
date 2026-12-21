use std::env;
use std::path::PathBuf;
use std::process::Command;

fn run(cmd: &mut Command) {
    let status = cmd.status().expect("failed to start build tool");
    if !status.success() {
        panic!("build command failed: {cmd:?}");
    }
}

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let rt = manifest.join("runtime");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    let c_obj = out.join("flux_rt.o");
    let mut rt_cmd = Command::new("clang");
    rt_cmd.args(["-O3", "-std=c11", "-Wall", "-Wextra", "-Wno-unused-parameter", "-c"]);
    if target_os != "macos" {
        rt_cmd.args(["-ffunction-sections", "-fdata-sections"]);
    }
    rt_cmd.arg(rt.join("flux_rt.c"));
    run(rt_cmd
        .arg("-o")
        .arg(&c_obj)
        .arg("-pthread"));

    let mut objs = vec![c_obj];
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
    println!("cargo:rerun-if-changed=runtime/flux_metal.m");
    println!("cargo:rerun-if-changed=build.rs");
}
