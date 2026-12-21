use std::path::PathBuf;
use std::process::ExitCode;

use fluxc::driver::{
    build_file, check_file_with_backend, resolve_backend_with_emit, run_file_with_backend, BuildFlags,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> ! {
    eprintln!(
        "fluxc {VERSION} - FLUX systems programming language compiler\n\n\
USAGE:\n  fluxc check <file.flux> [--opt 0|1|2|3] [--gpu-backend auto|metal|cuda|vulkan|rocm]\n  fluxc build <file.flux> [-o <output>] [--opt 0|1|2|3] [--gpu-backend <name>] [--emit-llvm] [--emit-msl] [--emit-cuda] [--emit-hip] [--emit-spirv <path>] [--stats]\n  fluxc run <file.flux> [--opt 0|1|2|3] [--gpu-backend <name>] [--stats] [-- <program args...>]\n  fluxc version\n\n\
OPTIONS:\n  --opt N        FLUX optimization pipeline level (default 2; 0 disables, 3 enables aggressive LLVM loops)\n  --gpu-backend  GPU backend: auto (default), metal, cuda, vulkan, or rocm; env FLUX_GPU_BACKEND is the fallback\n  --emit-llvm    Print generated LLVM IR to stdout before linking\n  --emit-msl     Print generated Metal Shading Language to stdout\n  --emit-cuda    Print generated CUDA C++ kernel source to stdout\n  --emit-hip     Print generated HIP C++ kernel source to stdout\n  --emit-spirv   Write the generated SPIR-V module to the given path\n  --stats        Print optimizer statistics to stderr\n  -o <path>      Output binary path for build (default: a.out)\n"
    );
    std::process::exit(2);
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
        "-h" | "--help" | "help" => usage(),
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
                Err(_) => ExitCode::from(1),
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
            match run_file_with_backend(&file, &prog_args, opt, stats, backend.as_deref()) {
                Ok(code) => ExitCode::from((code & 0xff) as u8),
                Err(e) => {
                    if e != "compilation failed" {
                        eprintln!("error: {e}");
                    }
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
