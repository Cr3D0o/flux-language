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

fn host_codegen_flags(opt_level: u32) -> Option<&'static str> {
    // Use the local CPU only for release optimization. Debug and -O1 builds
    // stay on the baseline target for fast, portable code generation.
    if opt_level < 2 {
        return None;
    }
    #[cfg(target_arch = "aarch64")]
    {
        Some("-mcpu=native")
    }
    #[cfg(target_arch = "x86_64")]
    {
        Some("-march=native")
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        None
    }
}

fn link_with_flags(
    ir_path: &Path,
    rt_path: &Path,
    out: &Path,
    opt_level: u32,
    uses_gpu: bool,
    native_target: bool,
) -> Result<std::process::Output, String> {
    let mut cmd = Command::new("clang");
    // LLVM optimization tiers are respected instead of mapping every release
    // level to -O2. Level 3 also enables the backend's aggressive loop
    // unrolling/vectorisation cost model.
    cmd.arg(format!("-O{}", opt_level.min(3)));
    cmd.arg("-Wno-override-module");
    if native_target {
        if let Some(flag) = host_codegen_flags(opt_level) {
            cmd.arg(flag);
        }
    }
    cmd.arg(ir_path);
    cmd.arg(rt_path);
    cmd.arg("-o");
    cmd.arg(out);
    #[cfg(target_os = "macos")]
    {
        // Drop runtime archive functions that the program never references.
        cmd.arg("-Wl,-dead_strip");
        // Only link the Objective-C/Metal frameworks when the program actually
        // declares GPU kernels. CPU-only FLUX binaries then depend only on
        // libSystem, which keeps startup and resident memory small.
        if uses_gpu {
            cmd.args(["-framework", "Foundation", "-framework", "Metal", "-lobjc"]);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        cmd.arg("-Wl,--gc-sections");
        cmd.args(["-lm", "-lpthread"]);
    }
    cmd.output().map_err(|e| format!("failed to start clang: {e}"))
}

fn link_llvm_to_binary(llvm_ir: &str, out: &Path, opt_level: u32, uses_gpu: bool) -> Result<(), String> {
    let dir = temp_dir()?;
    let ir_path = dir.join("program.ll");
    let rt_path = dir.join("libfluxrt.a");
    fs::write(&ir_path, llvm_ir).map_err(|e| format!("cannot write LLVM IR: {e}"))?;
    fs::write(&rt_path, RUNTIME_ARCHIVE).map_err(|e| format!("cannot write FLUX runtime archive: {e}"))?;

    let mut output = link_with_flags(&ir_path, &rt_path, out, opt_level, uses_gpu, true)?;
    if !output.status.success() && host_codegen_flags(opt_level).is_some() {
        // Cross-compilation or an unusual host clang may reject native CPU
        // detection. Fall back to the baseline target, never failing a valid
        // program because of an optional tuning flag.
        output = link_with_flags(&ir_path, &rt_path, out, opt_level, uses_gpu, false)?;
    }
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

// Incremental native-build cache. The key covers the exact optimised LLVM IR,
// runtime archive, host triple, host CPU model, clang executable identity,
// optimization level and GPU-link choice, so a cached executable is not reused
// for different codegen input or machine tuning. The front-end and optimizer
// still run, but repeated builds skip clang codegen and linking.
fn fnv_update(state: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *state ^= b as u64;
        *state = state.wrapping_mul(0x100000001b3);
    }
}

fn fnv_field(state: &mut u64, tag: &str, bytes: &[u8]) {
    fnv_update(state, tag.as_bytes());
    fnv_update(state, &(bytes.len() as u64).to_le_bytes());
    fnv_update(state, bytes);
}

fn host_cpu_identity() -> Vec<u8> {
    let mut id = Vec::new();
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{c_void, CString};
        extern "C" {
            fn sysctlbyname(
                name: *const i8,
                oldp: *mut c_void,
                oldlenp: *mut usize,
                newp: *mut c_void,
                newlen: usize,
            ) -> i32;
        }
        for name in ["hw.model", "machdep.cpu.brand_string"] {
            let Ok(cname) = CString::new(name) else { continue };
            let mut len = 0usize;
            let ok = unsafe {
                sysctlbyname(cname.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) == 0
                    && len > 0
            };
            if !ok {
                continue;
            }
            let mut buf = vec![0u8; len];
            let got = unsafe {
                sysctlbyname(cname.as_ptr(), buf.as_mut_ptr() as *mut c_void, &mut len, std::ptr::null_mut(), 0) == 0
            };
            if got {
                buf.truncate(len);
                id.extend_from_slice(name.as_bytes());
                id.push(b'=');
                id.extend_from_slice(&buf);
                id.push(0);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = fs::read_to_string("/proc/cpuinfo") {
            for line in text.lines() {
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("model name") || lower.starts_with("hardware") || lower.starts_with("processor") {
                    if lower.starts_with("processor") && !id.is_empty() {
                        continue;
                    }
                    id.extend_from_slice(line.as_bytes());
                    id.push(b'\n');
                }
            }
        }
    }
    if id.is_empty() {
        id.extend_from_slice(std::env::consts::ARCH.as_bytes());
    }
    id
}

fn clang_identity() -> Vec<u8> {
    let mut id = Vec::new();
    for key in ["SDKROOT", "DEVELOPER_DIR", "TOOLCHAIN_DIR", "MACOSX_DEPLOYMENT_TARGET"] {
        if let Some(v) = std::env::var_os(key) {
            id.extend_from_slice(key.as_bytes());
            id.push(b'=');
            id.extend_from_slice(v.to_string_lossy().as_bytes());
            id.push(0);
        }
    }
    let mut clang_path: Option<PathBuf> = None;
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join("clang");
            if cand.is_file() {
                clang_path = Some(cand);
                break;
            }
        }
    }
    let cand = clang_path.unwrap_or_else(|| PathBuf::from("clang"));
    let resolved = fs::canonicalize(&cand).unwrap_or(cand);
    id.extend_from_slice(resolved.to_string_lossy().as_bytes());
    id.push(0);
    if let Ok(meta) = fs::metadata(&resolved) {
        id.extend_from_slice(&meta.len().to_le_bytes());
        if let Ok(modified) = meta.modified() {
            if let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH) {
                id.extend_from_slice(&since.as_secs().to_le_bytes());
                id.extend_from_slice(&since.subsec_nanos().to_le_bytes());
            }
        }
    }
    id
}

fn build_cache_key(llvm: &str, opt_level: u32, uses_gpu: bool) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    fnv_field(&mut h, "flux-link-v2", b"");
    fnv_field(&mut h, "llvm", llvm.as_bytes());
    fnv_field(&mut h, "runtime", RUNTIME_ARCHIVE);
    fnv_field(&mut h, "triple", host_triple().as_bytes());
    fnv_field(&mut h, "cpu", &host_cpu_identity());
    fnv_field(&mut h, "clang", &clang_identity());
    fnv_field(&mut h, "opt", &opt_level.to_le_bytes());
    fnv_field(&mut h, "gpu", &[uses_gpu as u8]);
    h
}

fn cache_dir() -> Option<PathBuf> {
    match std::env::var_os("FLUXC_CACHE_DIR") {
        Some(v) if v.is_empty() => None,
        Some(v) => Some(PathBuf::from(v)),
        None => Some(std::env::temp_dir().join("fluxc-cache")),
    }
}

fn try_cache_copy(key: u64, out: &Path) -> bool {
    let Some(dir) = cache_dir() else { return false };
    let cached = dir.join(format!("{key:016x}.bin"));
    if !cached.is_file() {
        return false;
    }
    match fs::metadata(&cached) {
        Ok(m) if m.len() > 0 => {}
        _ => return false,
    }
    fs::copy(&cached, out).is_ok()
}

fn store_cache(key: u64, out: &Path) {
    let Some(dir) = cache_dir() else { return };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let cached = dir.join(format!("{key:016x}.bin"));
    let tmp = dir.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    if fs::copy(out, &tmp).is_ok() {
        // rename is atomic on the same filesystem. If another process wrote
        // the same entry first, keep that complete file and drop our temp.
        if fs::rename(&tmp, &cached).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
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
    let uses_gpu = output.msl.is_some()
        || output.llvm.contains("__flux_gpu_")
        || output.llvm.contains("__flux_sched_");
    let cache_key = build_cache_key(&output.llvm, flags.opt_level, uses_gpu);
    if !try_cache_copy(cache_key, out) {
        link_llvm_to_binary(&output.llvm, out, flags.opt_level, uses_gpu)?;
        store_cache(cache_key, out);
    }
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
    let uses_gpu = output.msl.is_some()
        || output.llvm.contains("__flux_gpu_")
        || output.llvm.contains("__flux_sched_");
    link_llvm_to_binary(&output.llvm, &exe, opt_level, uses_gpu)?;
    let status = Command::new(&exe).args(program_args).status().map_err(|e| {
        let _ = fs::remove_dir_all(&dir);
        format!("failed to run program: {e}")
    })?;
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_dir_all(&dir);
    Ok(status.code().unwrap_or(1))
}
