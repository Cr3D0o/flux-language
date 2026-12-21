use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::diag::CompileError;
use crate::{llvm, lower, metal, opt, parser, sema};

static RUNTIME_ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libfluxrt.a"));
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct CompileOutput {
    pub llvm: String,
    pub msl: Option<String>,
    pub stats: Vec<(String, u64)>,
    pub function_count: usize,
}

pub fn host_triple() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "arm64-apple-macosx14.0.0"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-macosx14.0.0"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "aarch64-unknown-linux-gnu"
    }
}

pub fn compile_source(src: &str, opt_level: u32) -> Result<CompileOutput, CompileError> {
    let program = parser::parse_program(src)?;
    let checked = sema::check_program(&program)?;
    let msl = metal::generate_msl(&checked)?;
    let mut module = lower::lower_program(&checked, msl.clone())?;
    opt::optimize_module(&mut module, opt_level);
    opt::check_module(&module).map_err(|m| CompileError::new(format!("internal verifier error: {m}"), crate::diag::Span::default()))?;
    let llvm = llvm::emit_llvm(&module, host_triple());
    let mut stats = module.opt_stats.clone();
    if !checked.par_loops.is_empty() {
        stats.push(("auto-parallel loops".into(), checked.par_loops.len() as u64));
    }
    Ok(CompileOutput {
        llvm,
        msl,
        stats,
        function_count: module.functions.len(),
    })
}

fn temp_dir() -> Result<PathBuf, String> {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("fluxc-{}-{}-{}", std::process::id(), n, t));
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create temporary directory: {e}"))?;
    Ok(dir)
}

fn link_llvm_to_binary(llvm_ir: &str, out: &Path, opt_level: u32, uses_gpu: bool) -> Result<(), String> {
    let dir = temp_dir()?;
    let ir_path = dir.join("program.ll");
    let rt_path = dir.join("libfluxrt.a");
    fs::write(&ir_path, llvm_ir).map_err(|e| format!("cannot write LLVM IR: {e}"))?;
    fs::write(&rt_path, RUNTIME_ARCHIVE).map_err(|e| format!("cannot write FLUX runtime archive: {e}"))?;

    let mut cmd = Command::new("clang");
    cmd.arg(format!("-O{}", if opt_level == 0 { 0 } else { 2 }));
    cmd.arg("-Wno-override-module");
    cmd.arg(&ir_path);
    cmd.arg(&rt_path);
    cmd.arg("-o");
    cmd.arg(out);
    #[cfg(target_os = "macos")]
    {
        // Only link the Objective-C/Metal frameworks when the program actually
        // declares GPU kernels. CPU-only FLUX binaries then depend only on
        // libSystem, which keeps startup and resident memory small.
        if uses_gpu {
            cmd.args(["-framework", "Foundation", "-framework", "Metal", "-lobjc"]);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        cmd.args(["-lm", "-lpthread"]);
    }
    let output = cmd.output().map_err(|e| format!("failed to start clang: {e}"))?;
    let _ = fs::remove_dir_all(&dir);
    if !output.status.success() {
        return Err(format!(
            "native link failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

fn report_compile_error(path: &Path, e: &CompileError) {
    eprintln!("{}:{}:{}: error: {}", path.display(), e.span.line, e.span.col, e.message);
}

pub struct BuildFlags {
    pub opt_level: u32,
    pub emit_llvm: bool,
    pub emit_msl: bool,
    pub stats: bool,
    pub quiet: bool,
}

pub fn build_file(path: &Path, out: &Path, flags: &BuildFlags) -> Result<(), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let output = match compile_source(&src, flags.opt_level) {
        Ok(o) => o,
        Err(e) => {
            report_compile_error(path, &e);
            return Err("compilation failed".into());
        }
    };
    if flags.emit_llvm {
        print!("{}", output.llvm);
    }
    if flags.emit_msl {
        if let Some(m) = &output.msl {
            print!("{m}");
        }
    }
    if flags.stats {
        eprintln!("FLUX optimizer statistics (opt level {}):", flags.opt_level);
        for (k, v) in &output.stats {
            eprintln!("  {k}: {v}");
        }
        eprintln!("  functions emitted: {}", output.function_count);
    }
    let uses_gpu = output.msl.is_some() || output.llvm.contains("__flux_gpu_");
    link_llvm_to_binary(&output.llvm, out, flags.opt_level, uses_gpu)?;
    if !flags.quiet {
        eprintln!("built {} (FLUX opt {}, {} functions)", out.display(), flags.opt_level, output.function_count);
    }
    Ok(())
}

pub fn check_file(path: &Path, opt_level: u32) -> Result<(), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    match compile_source(&src, opt_level) {
        Ok(o) => {
            eprintln!("ok: {} ({} functions, {} GPU kernels)", path.display(), o.function_count, o.msl.as_ref().map(|m| m.matches("kernel void").count()).unwrap_or(0));
            Ok(())
        }
        Err(e) => {
            report_compile_error(path, &e);
            Err("check failed".into())
        }
    }
}

pub fn run_file(path: &Path, program_args: &[String], opt_level: u32, stats: bool) -> Result<i32, String> {
    let src = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let output = match compile_source(&src, opt_level) {
        Ok(o) => o,
        Err(e) => {
            report_compile_error(path, &e);
            return Err("compilation failed".into());
        }
    };
    if stats {
        eprintln!("FLUX optimizer statistics (opt level {opt_level}):");
        for (k, v) in &output.stats {
            eprintln!("  {k}: {v}");
        }
        eprintln!("  functions emitted: {}", output.function_count);
    }
    let dir = temp_dir()?;
    let exe = dir.join("program");
    let uses_gpu = output.msl.is_some() || output.llvm.contains("__flux_gpu_");
    link_llvm_to_binary(&output.llvm, &exe, opt_level, uses_gpu)?;
    let status = Command::new(&exe).args(program_args).status().map_err(|e| {
        let _ = fs::remove_dir_all(&dir);
        format!("failed to run program: {e}")
    })?;
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_dir_all(&dir);
    Ok(status.code().unwrap_or(1))
}
