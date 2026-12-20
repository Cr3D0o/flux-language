# FLUX Benchmarks

All numbers here are measured on the development machine with the compiler in this repository. Nothing is estimated or copied from other projects. Raw data for the latest run is committed at [benchmarks/results/latest.json](../benchmarks/results/latest.json). Re-run with:

```sh
cargo build --release
python3 benchmarks/run.py
./target/release/fluxc run benchmarks/gpu_bandwidth.flux
```

## Environment

| Item | Value |
|---|---|
| Machine | Apple M3 MacBook Pro, 8 GB unified memory, 8 CPU cores (4 performance + 4 efficiency), 10-core GPU |
| OS | macOS 27.2.0, Darwin 27.2.0 arm64 (T8122), Metal 4 framework |
| Compilers | `fluxc 0.1.0` (release, this repo), `rustc 1.100.1`, Apple `clang 21.0.0`, Apple `clang++ 21.0.0` |
| Optimization | FLUX: own `--opt 2` pipeline + `clang -O2`; Rust: `rustc -O`; C: `clang -O2 -lm`; C++: `clang++ -O2 -std=c++17 -lm` |
| Date | December 20, 2026 |

The machine was not isolated: other desktop processes, power management, and thermal state add noise. Each benchmark runs one warm-up execution, then records wall-clock time of the full process for 5 runs (`fib`, `matmul`) or 7 runs (`sieve`); the table reports the median. Every variant is checked to print the same output before recording timings. Peak RSS is measured for one execution with `/usr/bin/time -l` (bytes). Compile time is one measured build of source to native binary, including driver process startup and linking; it excludes the one-time `cargo build --release` of the compiler itself.

## Benchmark definitions

- **fib**: `fib(n) = n if n < 2 else fib(n-1) + fib(n-2)` with `i64`, printing `fib(38) = 39088169`. Tests recursive integer calls. Each language uses the same algorithm; FLUX and Rust receive the same LLVM optimization level class.
- **sieve**: Sieve of Eratosthenes up to 5,000,000 using a growable integer vector (`Vec<i32>`/`std::vector<int32_t>`/`int32_t*`) initialized to 1, marking composites, and summing flags. Prints `348513`. Tests allocation, indexing, branches, and bounds checking.
- **matmul**: 256×256 `f64` matrix multiply on flat vectors (`i-k-j` loop order, deterministic values `a[i]=((i*17+3)%100)*0.01`, `b[i]=((i*31+7)%100)*0.01`), printing `(c[0]*1e6) as i64 = 63691599`. Tests nested loops, `f64` arithmetic, and indexed reads/writes.

FLUX/Rust/C++ variants use their language's safe/indexed vector API (`Vec<T>` / `std::vector::operator[]`, which does not check in C++); C uses raw `malloc` arrays. FLUX `Vec` indexing and Rust slice/Vec indexing include bounds checks; C and C++ do not.

## CPU results (latest run)

Median runtime in milliseconds (lower is better):

| Benchmark | FLUX | Rust | C | C++ | FLUX vs Rust |
|---|---:|---:|---:|---:|---:|
| `fib(38)` | 100.90 | 100.88 | 104.02 | 104.29 | 1.00× (tie) |
| Sieve (5,000,000) | 26.06 | 18.83 | 16.54 | 17.57 | 1.38× slower |
| Matmul (256×256 `f64`) | 14.24 | 6.59 | 6.97 | 6.74 | 2.16× slower |

Minimum / maximum run times (ms):

| Benchmark | FLUX | Rust | C | C++ |
|---|---|---|---|---|
| `fib` | 100.62 / 101.77 | 100.06 / 101.61 | 102.61 / 105.83 | 102.78 / 106.23 |
| `sieve` | 24.09 / 29.26 | 17.37 / 21.11 | 15.95 / 18.52 | 16.76 / 20.20 |
| `matmul` | 13.17 / 17.58 | 5.70 / 7.86 | 5.82 / 9.50 | 5.53 / 9.83 |

Compile time (seconds, one build) and peak RSS (MB, one run):

| Benchmark | Compiler | Compile | Peak RSS | Binary size |
|---|---|---:|---:|---:|
| `fib` | FLUX | 0.049 | 1.67 | 54,304 B |
| | Rust | 0.105 | 1.85 | 436,640 B |
| | C | 0.054 | 1.67 | 33,440 B |
| | C++ | 0.053 | 1.67 | 33,440 B |
| `sieve` | FLUX | 0.046 | 21.73 | 54,296 B |
| | Rust | 0.097 | 21.89 | 436,984 B |
| | C | 0.061 | 21.69 | 33,576 B |
| | C++ | 0.337 | 21.69 | 33,576 B |
| `matmul` | FLUX | 0.049 | 3.31 | 54,296 B |
| | Rust | 0.118 | 3.46 | 436,984 B |
| | C | 0.059 | 3.26 | 33,560 B |
| | C++ | 0.250 | 3.26 | 33,720 B |

## Analysis: does FLUX beat Rust?

**Not overall, yet.** The measured facts:

- On recursive call-heavy integer code (`fib`), FLUX and Rust are within noise of each other (~100.9 ms each); C and C++ are ~3% slower in this run. Both FLUX and Rust emit LLVM IR and get similar LLVM optimization.
- On `sieve`, FLUX is ~1.38× slower than Rust and ~1.58× slower than C. A substantial part of the initial gap was runtime-call overhead from `Vec::push` during the 5,000,000-element initialization. Inlining the `len < cap` fast path in FLUX lowered the median from ~41 ms to ~26 ms. The remaining gap is bounds-check and loop overhead.
- On `matmul`, FLUX is ~2.16× slower than Rust and ~2.04× slower than C. The inner loop performs two bounds-checked `Vec` index reads and one bounds-checked read-modify-write per iteration. FLUX's current optimizer cannot eliminate those checks or version loops for vectorization, so LLVM cannot recover the gap.
- FLUX compiles these small programs roughly 2× faster than `rustc` (FLUX ~0.046–0.049 s, Rust ~0.097–0.118 s), and its binaries are about 8× smaller than Rust binaries (54 KB vs 437 KB) because the runtime is a small C archive with no large standard library. Compiled CPU-only FLUX binaries depend only on `libSystem` on macOS.
- Peak RSS is close across languages and dominated by the data structure size; FLUX is slightly lower than Rust on all three (e.g., 1.67 MB vs 1.85 MB on `fib`).

The largest correctness-preserving speedup available is bounds-check elimination for loops whose index range can be proven inside a vector's length, followed by loop optimizations that let LLVM vectorize safely. Work on that is tracked in [ROADMAP.md](ROADMAP.md). We will update these numbers when it lands; no speedup is claimed before measurement.

## GPU measurement (real M3 hardware)

`benchmarks/gpu_bandwidth.flux` allocates three 64 MB `f32` shared Metal buffers (16,777,216 elements each), runs `out[i] = a[i] + b[i]` 20 times with `gpu.sync()` after each launch, and computes effective bandwidth. The loop includes command-buffer commit, dispatch, and wait overhead, so this is an end-to-end application-level number, not peak GPU bandwidth.

| Run | Total for 20 launches | Effective bandwidth | Output at index 0 / last |
|---|---:|---:|---|
| 1 | 57.581 ms | 69.93 GB/s | 3 / 3 |
| 2 | 57.181 ms | 70.42 GB/s | 3 / 3 |
| 3 | 60.093 ms | 67.01 GB/s | 3 / 3 |

Traffic per launch: 2 reads + 1 write × 4 bytes × 16,777,216 = 201,326,592 bytes; 20 launches = 4,026,531,840 bytes. Outputs were verified after synchronization by reading both the first and last element from the GPU buffer and printing them (both `3.0`). `examples/gpu_add.flux` additionally verifies SAXPY with an `f32` scalar slot, in-place GPU buffer writes after `gpu.write`, and `i32` kernel arithmetic on real buffers.

There is no Rust/C/C++ GPU comparison in this repository yet; adding a Metal (or other API) comparison would need equivalent host/device code and is left as future work. FLUX's GPU advantage today is integration and safety (typed buffers, automatic slot ABI, bounds guards), not a measured speed lead over another language's Metal bindings.

## Reproducibility notes

- The runner raises an error if any language prints a different result for a benchmark.
- `--opt 0` disables FLUX's own passes and compiles with `clang -O0`; corpora here use the default `--opt 2` (FLUX passes + `clang -O2`).
- The M3 has heterogeneous cores; macOS schedules the single-threaded benchmark processes on performance cores when possible, but this is not pinned. Run-to-run variance of a few percent is normal; the differences reported above are much larger than observed variance.
- These benchmarks are small microbenchmarks chosen to compare language implementations on identical algorithms. They do not cover all workloads (memory bandwidth, huge heaps, multithreaded scaling, I/O, startup-heavy applications).
