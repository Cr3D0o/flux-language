# FLUX

**FLUX is an experimental systems programming language and compiler written from scratch.** It aims at fast native code, real GPU compute, low memory use, compile-time evaluation, and memory safety with an explicit `unsafe` boundary.

Version: **0.1.0** (December 2026). This is a working foundation, not a production-ready language. Everything below marked "implemented" was compiled and run on the test machine; items under "not yet" are not implemented.

## From scratch, honestly

The compiler (`fluxc`) has its own:

- lexer, parser, AST, and source spans
- type checker with generic monomorphization and compile-time function evaluation
- ownership, move, drop, and lexical borrow checker
- typed SSA intermediate representation (IR)
- optimizer passes (constant folding, algebraic simplification, mem2reg, DCE with dead-phi cleanup, CSE, inlining, LICM, loop-versioning bounds-check elimination, CFG cleanup, IR verifier)
- LLVM IR emitter for CPU code
- Metal Shading Language (MSL) emitter for GPU kernels
- command-line driver
- C runtime and Objective-C Metal bridge

FLUX is **not** a wrapper around Rust, a Rust transpiler, or a modified Rust compiler. For the first CPU backend, FLUX's own IR is lowered to textual LLVM IR, and the system `clang` is used for LLVM optimization, object code, and linking. On GPU programs, `clang` links Foundation/Metal and FLUX compiles MSL kernels at runtime with the Metal framework because the optional Metal command-line toolchain is not installed on this machine.

## Status

| Area | State |
|---|---|
| Functions, recursion, `let`/`let mut`, `if`/`else`, `while`, `for a..b`, `loop`, `break`, `continue`, `return` | Implemented and tested |
| Types: `bool`, `i32`, `i64`, `u64`, `usize`, `f32`, `f64`, `str`, `String`, `Vec<T>`, arrays `[T; N]`, structs, raw pointers `*T`/`*mut T`, references `&T`/`&mut T`, `Task<T>`, `GpuBuf<T>` | Implemented; see limits in [docs/LANGUAGE.md](docs/LANGUAGE.md) |
| Generic functions and structs (monomorphized), explicit turbofish or inferred type parameters | Implemented and tested |
| `comptime fn`, `const`, compile-time array lengths | Implemented and tested |
| Ownership: move semantics, destructors for `Vec`/`String`/`GpuBuf`, drop flags, use-after-move errors | Implemented and tested |
| Borrow checker: lexical loans, double-mutable-borrow and mutate-while-borrowed errors | Implemented and tested; intentionally conservative |
| Memory safety: bounds checks, division/remainder guards, shift-count guards, GPU host read/write bounds and allocation-overflow checks, raw pointers only via `unsafe` | Implemented and tested |
| `unsafe { ... }`, `ptr_read`, `ptr_write`, `extern "C"` calls | Implemented and tested |
| `spawn`/`join`, `threads()`, `time_ns()` with a work-stealing pthread pool | Implemented and tested |
| GPU kernels (`gpu fn`), `gpu.alloc::<T>`, `gpu.launch`, `gpu.read`, `gpu.write`, `gpu.sync`, `gpu.available`, `gpu.thread_id` | Implemented and tested on the real Apple M3 GPU via Metal; elements `f32` and `i32` only; host read/write/fill bounds and alloc overflow are checked |
| Benchmarks against Rust, C, C++ | Implemented; measured results below |
| Enums, `match`, traits/interfaces, closures, user-defined methods/`impl`, modules/imports, standard library I/O and process arguments, debug info | **Not implemented** |
| Non-lexical lifetimes (NLL), returning references, references in fields/arrays/`Vec` | **Not implemented** (rejected with diagnostics) |
| GPU `f64`, explicit grid/threadgroup controls, MSL compiler CLI, CUDA/other GPU APIs | **Not implemented** (`f64` is rejected because Metal does not support `double`) |
| Bounds-check elimination | Implemented for innermost loops whose index range fits a stable length: a preheader guard selects a check-free fast loop, and the original checked loop stays as the fallback; general range analysis is still limited |
| Loop vectorization | No custom SIMD pass in `fluxc`; field-based `Vec` lowering plus `nocapture`/`noalias` runtime declarations let LLVM auto-vectorize hot loops |
| Linux/x86-64 support | Code paths exist, but only arm64 macOS was built and tested |

## Quick start

Requirements on macOS: Rust/Cargo, `clang`, and the Xcode SDK frameworks for GPU programs. The build also needs `ar` and `pthreads`. GPU programs use Metal at runtime.

```sh
cargo build --release
./target/release/fluxc version
./target/release/fluxc run examples/hello.flux
./target/release/fluxc run examples/gpu_add.flux
```

CLI:

```text
fluxc check <file.flux> [--opt 0|1|2]
fluxc build <file.flux> [-o <output>] [--opt 0|1|2] [--emit-llvm] [--emit-msl] [--stats]
fluxc run <file.flux> [--opt 0|1|2] [--stats] [-- <program args...>]
fluxc version
```

Run the tests and benchmarks:

```sh
python3 tests/run.py        # examples, opt0-vs-opt2, runtime and compile-fail safety tests
python3 benchmarks/run.py   # builds and times FLUX, Rust, C, C++ versions
./target/release/fluxc run benchmarks/gpu_bandwidth.flux
```

## A small FLUX program

```flux
struct Point {
    x: i64,
    y: i64,
}

fn sum(p: &Point) -> i64 {
    return p.x + p.y;
}

gpu fn add(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + b[i];
    }
}

fn main() -> i32 {
    let mut p = Point { x: 3, y: 4 };
    let mut v = vec_new::<i64>();
    v.push(10);
    v.push(20);
    println(sum(&p));      // 7
    println(v[0] + v[1]);  // 30
    return 0;
}
```

See [examples/](examples/) for working programs, including [`gpu_add.flux`](examples/gpu_add.flux), [`threads.flux`](examples/threads.flux), [`borrow_refs.flux`](examples/borrow_refs.flux), [`comptime.flux`](examples/comptime.flux), [`vec_push_alias.flux`](examples/vec_push_alias.flux), and [`owned_array.flux`](examples/owned_array.flux).

## Benchmarks (measured on this machine)

Machine: Apple M3, 8 GB unified memory, 8 CPU cores (4P + 4E), 10-core GPU, macOS 27.2.0 (Darwin 27.2.0), `rustc 1.100.1`, Apple `clang 21.0.0`. FLUX and Rust were built with `-O2`-class optimization; C/C++ with `clang -O2`. Each number is the median of repeated process runs after one warm-up; all variants print the same verified output. CPU time is child-process user+system time from `getrusage`, shown with utilisation (CPU time / wall time); values above 100% come from worker threads. Full data and methodology: [docs/BENCHMARKS.md](docs/BENCHMARKS.md), raw data: [benchmarks/results/latest.json](benchmarks/results/latest.json).

Median wall time (lower is better):

| Workload | FLUX | Rust | C | C++ |
|---|---:|---:|---:|---:|
| `fib(38)` recursive (`i64`) | 100.9 ms | 102.1 ms | 104.1 ms | 103.9 ms |
| Sieve of Eratosthenes to 5,000,000 (`Vec<i32>`) | 18.1 ms | 18.4 ms | 16.3 ms | 16.8 ms |
| 256×256 `f64` matrix multiply (`Vec<f64>`) | 7.0 ms | 7.0 ms | 7.1 ms | 6.8 ms |
| 4096-element array update/sum, 2000 passes | 7.0 ms | 6.9 ms | 6.7 ms | 6.8 ms |
| 3×4,000,000 `f64` stream add, 10 passes | 31.8 ms | 35.8 ms | 30.0 ms | 45.8 ms |
| 8 tasks × 4,000,000 LCG steps (`spawn`/threads) | 8.5 ms | 9.5 ms | 8.0 ms | 8.3 ms |

Median CPU time (utilisation):

| Workload | FLUX | Rust | C | C++ |
|---|---:|---:|---:|---:|
| `fib` | 99.2 ms (98%) | 100.3 ms (98%) | 102.4 ms (98%) | 101.9 ms (98%) |
| `sieve` | 16.4 ms (91%) | 17.0 ms (92%) | 14.8 ms (90%) | 15.2 ms (90%) |
| `matmul` | 5.6 ms (80%) | 5.8 ms (79%) | 5.5 ms (78%) | 5.7 ms (80%) |
| `array_sum` | 5.7 ms (80%) | 5.6 ms (81%) | 5.3 ms (79%) | 5.4 ms (80%) |
| `mem_stream` | 29.6 ms (93%) | 34.2 ms (94%) | 27.8 ms (93%) | 43.0 ms (94%) |
| `par_sum` | 33.7 ms (380%) | 32.7 ms (368%) | 33.7 ms (419%) | 32.6 ms (408%) |

| Workload | FLUX compile | Rust compile | FLUX peak RSS | Rust peak RSS | FLUX binary | Rust binary |
|---|---:|---:|---:|---:|---:|---:|
| `fib` | 0.047 s | 0.170 s | 1.69 MB | 1.87 MB | 54.8 KB | 436.6 KB |
| `sieve` | 0.046 s | 0.134 s | 21.7 MB | 21.9 MB | 54.8 KB | 437.0 KB |
| `matmul` | 0.057 s | 0.106 s | 3.3 MB | 3.5 MB | 54.7 KB | 437.0 KB |
| `array_sum` | 0.051 s | 0.089 s | 1.69 MB | 1.88 MB | 54.7 KB | 436.6 KB |
| `mem_stream` | 0.056 s | 0.141 s | 97.8 MB | 98.0 MB | 54.8 KB | 453.5 KB |
| `par_sum` | 0.058 s | 0.196 s | 1.95 MB | 2.02 MB | 55.2 KB | 482.4 KB |

**What this means:** Before the CPU optimisation pass, FLUX measured 26.1 ms vs Rust 18.8 ms on `sieve` (1.38× slower) and 14.2 ms vs 6.6 ms on `matmul` (2.16× slower). The new pass cut those to 18.1 ms and 7.0 ms in this run (the machine was slower overall in this run; an earlier run measured 14.4 ms and 5.6 ms). Within this run FLUX ties or beats Rust on `fib` (0.99× time), `sieve` (0.98×), `matmul` (1.00×), `mem_stream` (0.89×, 1.13× faster), and `par_sum` (0.90×, 1.11× faster), and is 2% slower on `array_sum` (7.04 vs 6.91 ms). C is faster than FLUX on `sieve` (16.3 ms), `array_sum` (6.7 ms), and `mem_stream` (30.0 ms); C++ is faster on `array_sum` (6.8 ms) and slightly ahead on `par_sum` (8.3 vs 8.5 ms). These are small microbenchmarks with large run-to-run noise (absolute times moved 10–30% between runs); **we do not claim FLUX beats Rust overall.**

The main changes are (1) a field-based `Vec` runtime ABI and lowering that keeps `{ptr,len,cap}` in SSA and avoids spilling Vec metadata around push/growth, (2) LLVM runtime declarations with `nocapture`/`noalias`, which lets LLVM promote metadata and auto-vectorize inner loops, and (3) safe innermost-loop bounds-check elimination by loop versioning: a preheader guard proves the index range fits the length, a cloned fast loop drops proven checks, and the original checked loop remains as the fallback. Checks are never removed without that guard; `tests/runtime/bce_guard_false.flux`, `bce_offset_guard_false.flux`, and `bce_overflow_guard_false.flux` verify the fallback still aborts, and the ownership/drop alias tests pass with `MallocScribble=1` in the test suite. FLUX still compiles these programs faster than `rustc` and emits much smaller binaries. The GPU path is unchanged.

Real GPU result on the same machine: `examples/gpu_add.flux` computes float vector add, SAXPY with an `f32` scalar argument, and `i32` scaling on the M3 GPU and prints `3, 3, 10.5, 7, 42`. A 16,777,216-element `f32` vector-add loop (20 launches, 64 MB per buffer) took 57.2–60.1 ms across three runs, about 67–70 GB/s effective bandwidth including launch/sync overhead (`benchmarks/gpu_bandwidth.flux`).

## Repository layout

```text
src/            fluxc compiler (lexer, parser, sema, borrow, IR, opt, LLVM and MSL emitters, driver)
runtime/        C runtime (flux_rt.c) and Objective-C Metal bridge (flux_metal.m)
examples/       working FLUX programs
tests/          example runner, opt0-vs-opt2 checks, runtime-fail/GPU tests, compile-fail safety tests
benchmarks/     FLUX/Rust/C/C++ benchmark sources, runner, and recorded results
docs/           language, architecture, GPU, benchmarks, and roadmap documentation
```

## Documentation

- [docs/LANGUAGE.md](docs/LANGUAGE.md) — syntax, types, ownership, builtins, GPU restrictions
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — compiler pipeline, IR, optimizer, runtime ABI
- [docs/GPU.md](docs/GPU.md) — real Metal execution model and supported kernel subset
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md) — methodology, full results, analysis
- [docs/ROADMAP.md](docs/ROADMAP.md) — what is needed to beat Rust safely

## License

Apache-2.0. See [LICENSE](LICENSE).
