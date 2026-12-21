use std::path::PathBuf;
use std::process::ExitCode;

use fluxc::driver::{build_file, check_file, run_file, BuildFlags};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> ! {
    eprintln!(
        "fluxc {VERSION} - FLUX systems programming language compiler\n\n\
USAGE:\n  fluxc check <file.flux> [--opt 0|1|2|3]\n  fluxc build <file.flux> [-o <output>] [--opt 0|1|2|3] [--emit-llvm] [--emit-msl] [--stats]\n  fluxc run <file.flux> [--opt 0|1|2|3] [--stats] [-- <program args...>]\n  fluxc version\n\n\
OPTIONS:\n  --opt N        FLUX optimization pipeline level (default 2; 0 disables, 3 enables aggressive LLVM loops)\n  --emit-llvm    Print generated LLVM IR to stdout before linking\n  --emit-msl     Print generated Metal Shading Language to stdout\n  --stats        Print optimizer statistics to stderr\n  -o <path>      Output binary path for build (default: a.out)\n"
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
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--opt" => {
                        i += 1;
                        if i >= args.len() { usage(); }
                        opt = parse_opt(&args[i]);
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
            match check_file(&file, opt) {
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
            let mut stats = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--opt" => {
                        i += 1;
                        if i >= args.len() { usage(); }
                        opt = parse_opt(&args[i]);
                    }
                    "--emit-llvm" => emit_llvm = true,
                    "--emit-msl" => emit_msl = true,
                    "--stats" => stats = true,
                    "-o" => {
                        i += 1;
                        if i >= args.len() { usage(); }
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
            let flags = BuildFlags { opt_level: opt, emit_llvm, emit_msl, stats, quiet: false };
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
            let mut stats = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--opt" => {
                        i += 1;
                        if i >= args.len() { usage(); }
                        opt = parse_opt(&args[i]);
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
            match run_file(&file, &prog_args, opt, stats) {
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
