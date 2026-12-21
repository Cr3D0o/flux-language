use std::path::PathBuf;
use std::process::ExitCode;

use fluxc::driver::{
    build_file, check_file_with_backend, profile_file, report_file, resolve_backend_with_emit,
    run_file_with_options, BuildFlags, ProfileCliOptions,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage_text() -> String {
    format!(
        "fluxc {VERSION} - FLUX systems programming language compiler\n\n\
USAGE:\n  fluxc check <file.flux> [--opt 0|1|2|3] [--gpu-backend auto|metal|cuda|vulkan|rocm]\n  fluxc build <file.flux> [-o <output>] [--opt 0|1|2|3] [--gpu-backend <name>] [--emit-llvm] [--emit-msl] [--emit-cuda] [--emit-hip] [--emit-spirv <path>] [--stats] [--profile] [--profile-use <profile.json>]\n  fluxc run <file.flux> [--opt 0|1|2|3] [--gpu-backend <name>] [--stats] [--profile] [--profile-out <raw.json>] [--profile-use <profile.json>] [-- <program args...>]\n  fluxc profile <file.flux> [--out <raw.json>] [--format text|json] [--report-out <report.json>] [--compare <baseline.json>] [--profile-use <profile.json>] [--opt N] [--gpu-backend <name>] [-- <program args...>]\n  fluxc report <profile.json> [--format text|json] [--compare <baseline.json>] [--out <report>]\n  fluxc doctor\n  fluxc version\n  fluxc help\n\n\
OPTIONS:\n  --opt N        FLUX optimization pipeline level (default 2; 0 disables, 3 enables aggressive LLVM loops)\n  --gpu-backend  GPU backend: auto (default), metal, cuda, vulkan, or rocm; env FLUX_GPU_BACKEND is the fallback\n  --emit-llvm    Print generated LLVM IR to stdout before linking\n  --emit-msl     Print generated Metal Shading Language to stdout\n  --emit-cuda    Print generated CUDA C++ kernel source to stdout\n  --emit-hip     Print generated HIP C++ kernel source to stdout\n  --emit-spirv   Write the generated SPIR-V module to the given path\n  --stats        Print optimizer statistics to stderr\n  --profile      Build/run with opt-in profiling instrumentation (never enabled by default)\n  --profile-out  Raw JSON profile path for run --profile (default: temporary file, report to stderr)\n  --profile-use  JSON profile for profile-guided optimisation (PGO); validated before use\n  --out          (profile) write raw profile JSON to this path; (report) write the rendered report\n  --format       Report format: text (default) or json\n  --compare      Baseline raw profile for before/after comparison\n  --report-out   Write the analysed report to a file instead of stdout\n  -o <path>      Output binary path for build (default: a.out)\n"
    )
}

fn usage() -> ! {
    eprint!("{}", usage_text());
    std::process::exit(2);
}

fn help() -> ! {
    print!("{}", usage_text());
    std::process::exit(0);
}

fn is_executable_file(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_on_path(tool: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let cand = dir.join(tool);
        if is_executable_file(&cand) {
            return Some(cand);
        }
    }
    None
}

fn doctor() -> ExitCode {
    println!("fluxc {VERSION} doctor");
    println!("  host target: {}", fluxc::driver::host_triple());
    let mut ok = true;
    match find_on_path("clang") {
        Some(path) => {
            let output = std::process::Command::new(&path).arg("--version").output();
            let version = output
                .as_ref()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|s| s.to_string()))
                .unwrap_or_default();
            if version.is_empty() {
                eprintln!("  clang: {} (failed to run --version)", path.display());
                ok = false;
            } else {
                println!("  clang: {} ({version})", path.display());
            }
        }
        None => {
            eprintln!("  clang: MISSING (install clang/Xcode command line tools)");
            ok = false;
        }
    }
    match find_on_path("ar") {
        Some(path) => match std::process::Command::new(&path).output() {
            Ok(_) => println!("  ar: {}", path.display()),
            Err(e) => {
                eprintln!("  ar: {} (failed to run: {e})", path.display());
                ok = false;
            }
        },
        None => {
            eprintln!("  ar: MISSING (required to build the FLUX runtime archive)");
            ok = false;
        }
    }
    let backend = fluxc::driver::resolve_backend(None)
        .map(|b| b.name().to_string())
        .unwrap_or_else(|e| format!("unavailable ({e})"));
    println!("  default GPU backend: {backend} (hardware availability is probed at run time)");
    if std::env::var_os("FLUXC_CACHE_DIR").map(|v| v.is_empty()).unwrap_or(false) {
        println!("  build cache: disabled (FLUXC_CACHE_DIR is empty)");
    }
    if ok {
        println!("status: ready");
        ExitCode::SUCCESS
    } else {
        eprintln!("status: missing required build tools");
        ExitCode::from(1)
    }
}

fn parse_opt(v: &str) -> u32 {
    match v {
        "0" => 0,
        "1" => 1,
        "2" => 2,
        "3" => 3,
        _ => {
            eprintln!("error: --opt expects 0, 1, 2, or 3 (got '{v}')");
            std::process::exit(2);
        }
    }
}

fn print_backend_error(e: String) -> ExitCode {
    eprintln!("error: {e}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    match args[0].as_str() {
        "-h" | "--help" | "help" => help(),
        "doctor" => doctor(),
        "-V" | "--version" | "version" => {
            println!("fluxc {VERSION}");
            ExitCode::SUCCESS
        }
        "check" => {
            let mut file: Option<PathBuf> = None;
            let mut opt = 2u32;
            let mut backend: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--opt" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        opt = parse_opt(&args[i]);
                    }
                    "--gpu-backend" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        backend = Some(args[i].clone());
                    }
                    a if a.starts_with('-') => {
                        eprintln!("error: unknown option '{a}'");
                        return ExitCode::from(2);
                    }
                    a => {
                        if file.is_some() {
                            eprintln!("error: check expects one source file");
                            return ExitCode::from(2);
                        }
                        file = Some(PathBuf::from(a));
                    }
                }
                i += 1;
            }
            let Some(file) = file else { usage() };
            if let Err(e) = resolve_backend_with_emit(backend.as_deref(), false, false, false, false) {
                return print_backend_error(e);
            }
            match check_file_with_backend(&file, opt, backend.as_deref()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    if e != "check failed" {
                        eprintln!("error: {e}");
                    }
                    ExitCode::from(1)
                }
            }
        }
        "build" => {
            let mut file: Option<PathBuf> = None;
            let mut out = PathBuf::from("a.out");
            let mut opt = 2u32;
            let mut emit_llvm = false;
            let mut emit_msl = false;
            let mut emit_cuda = false;
            let mut emit_hip = false;
            let mut emit_spirv: Option<PathBuf> = None;
            let mut backend: Option<String> = None;
            let mut stats = false;
            let mut profile = false;
            let mut profile_use: Option<PathBuf> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--opt" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        opt = parse_opt(&args[i]);
                    }
                    "--gpu-backend" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        backend = Some(args[i].clone());
                    }
                    "--emit-llvm" => emit_llvm = true,
                    "--emit-msl" => emit_msl = true,
                    "--emit-cuda" => emit_cuda = true,
                    "--emit-hip" => emit_hip = true,
                    "--emit-spirv" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        emit_spirv = Some(PathBuf::from(&args[i]));
                    }
                    "--stats" => stats = true,
                    "--profile" => profile = true,
                    "--profile-use" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        profile_use = Some(PathBuf::from(&args[i]));
                    }
                    "-o" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        out = PathBuf::from(&args[i]);
                    }
                    a if a.starts_with('-') => {
                        eprintln!("error: unknown option '{a}'");
                        return ExitCode::from(2);
                    }
                    a => {
                        if file.is_some() {
                            eprintln!("error: build expects one source file");
                            return ExitCode::from(2);
                        }
                        file = Some(PathBuf::from(a));
                    }
                }
                i += 1;
            }
            let Some(file) = file else { usage() };
            let backend_arg = match resolve_backend_with_emit(backend.as_deref(), emit_msl, emit_cuda, emit_hip, emit_spirv.is_some()) {
                Ok(v) => v,
                Err(e) => return print_backend_error(e),
            };
            let flags = BuildFlags {
                opt_level: opt,
                emit_llvm,
                emit_msl,
                emit_cuda,
                emit_hip,
                emit_spirv,
                gpu_backend: backend_arg,
                stats,
                quiet: false,
                profile,
                profile_use,
            };
            match build_file(&file, &out, &flags) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    if e != "compilation failed" {
                        eprintln!("error: {e}");
                    }
                    ExitCode::from(1)
                }
            }
        }
        "run" => {
            let mut file: Option<PathBuf> = None;
            let mut prog_args: Vec<String> = Vec::new();
            let mut opt = 2u32;
            let mut backend: Option<String> = None;
            let mut stats = false;
            let mut profile = false;
            let mut profile_out: Option<PathBuf> = None;
            let mut profile_use: Option<PathBuf> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--opt" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        opt = parse_opt(&args[i]);
                    }
                    "--gpu-backend" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        backend = Some(args[i].clone());
                    }
                    "--stats" => stats = true,
                    "--profile" => profile = true,
                    "--profile-out" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        profile_out = Some(PathBuf::from(&args[i]));
                    }
                    "--profile-use" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        profile_use = Some(PathBuf::from(&args[i]));
                    }
                    "--" => {
                        i += 1;
                        while i < args.len() {
                            prog_args.push(args[i].clone());
                            i += 1;
                        }
                        break;
                    }
                    a if a.starts_with('-') => {
                        eprintln!("error: unknown option '{a}'");
                        return ExitCode::from(2);
                    }
                    a => {
                        if file.is_none() {
                            file = Some(PathBuf::from(a));
                        } else {
                            prog_args.push(a.to_string());
                        }
                    }
                }
                i += 1;
            }
            let Some(file) = file else { usage() };
            if let Err(e) = resolve_backend_with_emit(backend.as_deref(), false, false, false, false) {
                return print_backend_error(e);
            }
            match run_file_with_options(
                &file,
                &prog_args,
                opt,
                stats,
                backend.as_deref(),
                profile,
                profile_use.as_deref(),
                profile_out.as_deref(),
            ) {
                Ok(code) => ExitCode::from((code & 0xff) as u8),
                Err(e) => {
                    if e != "compilation failed" {
                        eprintln!("error: {e}");
                    }
                    ExitCode::from(1)
                }
            }
        }
        "profile" => {
            let mut file: Option<PathBuf> = None;
            let mut opt = 2u32;
            let mut backend: Option<String> = None;
            let mut raw_out: Option<PathBuf> = None;
            let mut format = "text".to_string();
            let mut compare: Option<PathBuf> = None;
            let mut report_out: Option<PathBuf> = None;
            let mut profile_use: Option<PathBuf> = None;
            let mut prog_args: Vec<String> = Vec::new();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--opt" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        opt = parse_opt(&args[i]);
                    }
                    "--gpu-backend" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        backend = Some(args[i].clone());
                    }
                    "--out" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        raw_out = Some(PathBuf::from(&args[i]));
                    }
                    "--format" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        format = args[i].clone();
                    }
                    "--compare" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        compare = Some(PathBuf::from(&args[i]));
                    }
                    "--report-out" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        report_out = Some(PathBuf::from(&args[i]));
                    }
                    "--profile-use" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        profile_use = Some(PathBuf::from(&args[i]));
                    }
                    "--" => {
                        i += 1;
                        while i < args.len() {
                            prog_args.push(args[i].clone());
                            i += 1;
                        }
                        break;
                    }
                    a if a.starts_with('-') => {
                        eprintln!("error: unknown option '{a}'");
                        return ExitCode::from(2);
                    }
                    a => {
                        if file.is_none() {
                            file = Some(PathBuf::from(a));
                        } else {
                            prog_args.push(a.to_string());
                        }
                    }
                }
                i += 1;
            }
            let Some(file) = file else { usage() };
            if let Err(e) = resolve_backend_with_emit(backend.as_deref(), false, false, false, false) {
                return print_backend_error(e);
            }
            let opts = ProfileCliOptions {
                path: &file,
                program_args: &prog_args,
                opt_level: opt,
                backend_arg: backend.as_deref(),
                raw_out: raw_out.as_deref(),
                format: &format,
                compare: compare.as_deref(),
                report_out: report_out.as_deref(),
                profile_use: profile_use.as_deref(),
            };
            match profile_file(&opts) {
                Ok(code) => ExitCode::from((code & 0xff) as u8),
                Err(e) => {
                    if e != "compilation failed" {
                        eprintln!("error: {e}");
                    }
                    ExitCode::from(1)
                }
            }
        }
        "report" => {
            let mut file: Option<PathBuf> = None;
            let mut format = "text".to_string();
            let mut compare: Option<PathBuf> = None;
            let mut out: Option<PathBuf> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--format" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        format = args[i].clone();
                    }
                    "--compare" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        compare = Some(PathBuf::from(&args[i]));
                    }
                    "--out" => {
                        i += 1;
                        if i >= args.len() {
                            usage();
                        }
                        out = Some(PathBuf::from(&args[i]));
                    }
                    a if a.starts_with('-') => {
                        eprintln!("error: unknown option '{a}'");
                        return ExitCode::from(2);
                    }
                    a => {
                        if file.is_some() {
                            eprintln!("error: report expects one profile file");
                            return ExitCode::from(2);
                        }
                        file = Some(PathBuf::from(a));
                    }
                }
                i += 1;
            }
            let Some(file) = file else { usage() };
            match report_file(&file, &format, compare.as_deref(), out.as_deref()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::from(1)
                }
            }
        }
        other => {
            eprintln!("error: unknown command '{other}'");
            usage();
        }
    }
}
