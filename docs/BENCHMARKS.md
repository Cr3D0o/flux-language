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

The machine was not isolated: other desktop processes, power management, and thermal state add noise. Each benchmark runs one warm-up execution, then records the full process wall-clock time for 5 runs (`fib`, `matmul`, `array_sum`, `mem_stream`) or 7 runs (`sieve`, `par_sum`); the table reports the median. Every variant must print the same verified output; a mismatch fails the run after timing. Peak RSS is measured for one execution with `/usr/bin/time -l` (reported below in MB = 10^6 bytes). Compile time is one measured build of source to native binary, including driver process startup and linking; it excludes the one-time `cargo build --release` of the compiler itself.

CPU utilisation is measured around each timed run with `resource.getrusage(resource.RUSAGE_CHILDREN)`: the delta of child user+system CPU time is divided by the wall time. This includes process startup and, for `par_sum`, worker-thread creation. Values above 100% mean multiple threads were running; it is not a percentage of the machine's 8 cores.

## Benchmark definitions

- **fib**: `fib(n) = n if n < 2 else fib(n-1) + fib(n-2)` with `i64`, printing `fib(38) = 39088169`. Tests recursive integer calls. Each language uses the same algorithm; FLUX and Rust receive the same LLVM optimization level class.
- **sieve**: Sieve of Eratosthenes up to 5,000,000 using a growable integer vector (`Vec<i32>`/`std::vector<int32_t>`/`int32_t*`) initialized to 1, marking composites, and summing flags. Prints `348513`. Tests allocation, indexing, branches, and bounds checking.
- **matmul**: 256×256 `f64` matrix multiply on flat vectors (`i-k-j` loop order, deterministic values `a[i]=((i*17+3)%100)*0.01`, `b[i]=((i*31+7)%100)*0.01`), printing `(c[0]*1e6) as i64 = 63691599`. Tests nested loops, `f64` arithmetic, and indexed reads/writes.
- **array_sum**: a fixed `[i64; 4096]` array initialized with `((i * 17 + 3) % 97)`; 2000 passes each update `a[i] = (a[i] * 3 + pass) & 1023` and sum all 4096 elements. Prints `4192777152`. Tests stack-array indexing, a read-modify-write loop, and integer reduction.
- **mem_stream**: three `Vec<f64>`/`std::vector<double>`/`malloc` buffers of 4,000,000 elements each (about 96 MB total), initialized to `a[i] = (i % 1024) * 0.5`, `b[i] = 1.0`, `c[i] = 0.0`; 10 passes of `c[i] += a[i] + b[i]`. Prints `10` and `1285` (first and last element truncated to integers). Tests streaming memory traffic over 1.28 GB of logical element traffic (4,000,000 elements × 8 bytes × 4 accesses × 10 passes) and bounds-checked `Vec` loops.
- **par_sum**: 8 independent tasks, each running 4,000,000 steps of `x = (x * 1103515245 + 12345) & 2147483647; s += x & 1023` and combining the sums. FLUX uses `spawn`/`join` on its 8-worker work-stealing pthread pool; Rust uses 8 `std::thread`s; C uses 8 pthreads; C++ uses 8 `std::async(std::launch::async)` tasks. Prints `16367997952`. Tests parallel execution and task startup/join overhead. The M3 has 4 performance + 4 efficiency cores and each task is short (~4 ms of CPU), so observed average utilisation is about 370–420% for every language, not 800%: the four performance cores finish first and process startup/scheduling keeps the average below 8 cores.

FLUX/Rust/C++ variants use their language's safe/indexed vector API (`Vec<T>` / `std::vector::operator[]`, which does not check in C++); C uses raw `malloc` arrays. FLUX `Vec` indexing and Rust slice/Vec indexing include bounds checks; C and C++ do not.

## CPU results (latest run)

Median wall time in milliseconds (lower is better):

| Benchmark | FLUX | Rust | C | C++ | FLUX vs Rust |
|---|---:|---:|---:|---:|---:|
| `fib(38)` | 100.86 | 102.10 | 104.12 | 103.89 | 0.99× time (FLUX 1% faster) |
| Sieve (5,000,000) | 18.06 | 18.44 | 16.32 | 16.81 | 0.98× time (FLUX 2% faster) |
| Matmul (256×256 `f64`) | 7.02 | 7.03 | 7.09 | 6.77 | 1.00× (tie) |
| `array_sum` (4096 × 2000) | 7.04 | 6.91 | 6.71 | 6.77 | 1.02× (FLUX 2% slower) |
| `mem_stream` (3 × 4M × 10) | 31.79 | 35.81 | 29.99 | 45.80 | 0.89× time (FLUX 11% faster) |
| `par_sum` (8 tasks × 4M) | 8.53 | 9.49 | 8.03 | 8.28 | 0.90× time (FLUX 10% faster) |

Minimum / maximum run times (ms):

| Benchmark | FLUX | Rust | C | C++ |
|---|---|---|---|---|
| `fib` | 100.40 / 101.94 | 101.46 / 108.61 | 102.29 / 106.10 | 102.09 / 104.64 |
| `sieve` | 17.30 / 20.64 | 17.38 / 20.89 | 15.69 / 18.12 | 16.03 / 20.20 |
| `matmul` | 6.53 / 9.22 | 5.65 / 9.07 | 5.89 / 8.93 | 5.99 / 8.89 |
| `array_sum` | 5.84 / 8.96 | 6.35 / 9.04 | 5.69 / 8.42 | 5.38 / 9.22 |
| `mem_stream` | 30.17 / 33.45 | 35.10 / 37.26 | 29.32 / 35.88 | 42.38 / 50.17 |
| `par_sum` | 7.22 / 12.48 | 8.15 / 9.97 | 7.38 / 9.82 | 7.03 / 9.38 |

Median CPU time and utilisation (CPU time / wall time):

| Benchmark | FLUX | Rust | C | C++ |
|---|---:|---:|---:|---:|
| `fib` | 99.24 ms (98.3%) | 100.28 ms (98.3%) | 102.44 ms (98.4%) | 101.86 ms (98.4%) |
| `sieve` | 16.35 ms (90.8%) | 16.98 ms (91.6%) | 14.78 ms (89.7%) | 15.16 ms (89.8%) |
| `matmul` | 5.63 ms (79.9%) | 5.83 ms (79.4%) | 5.54 ms (78.2%) | 5.67 ms (80.1%) |
| `array_sum` | 5.74 ms (80.1%) | 5.59 ms (80.9%) | 5.31 ms (79.3%) | 5.37 ms (79.6%) |
| `mem_stream` | 29.57 ms (92.9%) | 34.17 ms (94.1%) | 27.76 ms (92.5%) | 43.02 ms (93.9%) |
| `par_sum` | 33.67 ms (380.4%) | 32.71 ms (367.5%) | 33.70 ms (418.6%) | 32.55 ms (408.4%) |

Single-threaded workloads use about 78–98% of one core in CPU time versus wall time; the gap is wall time when the process was not running on a CPU (scheduling delays, process launch/exit waits, and OS bookkeeping), which is relatively large on sub-10 ms process runs. `par_sum` uses about 33–34 ms of total CPU in every language and averages roughly 4 cores of utilisation; all four implementations are within about 15% in wall time.

Compile time (seconds, one build), peak RSS (MB, one run), and binary size:

| Benchmark | Compiler | Compile | Peak RSS | Binary size |
|---|---|---:|---:|---:|
| `fib` | FLUX | 0.047 | 1.69 | 54,768 B |
| | Rust | 0.170 | 1.87 | 436,640 B |
| | C | 0.052 | 1.65 | 33,440 B |
| | C++ | 0.052 | 1.67 | 33,440 B |
| `sieve` | FLUX | 0.046 | 21.73 | 54,792 B |
| | Rust | 0.134 | 21.89 | 436,984 B |
| | C | 0.060 | 21.69 | 33,576 B |
| | C++ | 0.334 | 21.69 | 33,576 B |
| `matmul` | FLUX | 0.057 | 3.31 | 54,728 B |
| | Rust | 0.106 | 3.46 | 436,984 B |
| | C | 0.059 | 3.28 | 33,560 B |
| | C++ | 0.251 | 3.24 | 33,720 B |
| `array_sum` | FLUX | 0.051 | 1.69 | 54,728 B |
| | Rust | 0.089 | 1.88 | 436,632 B |
| | C | 0.054 | 1.67 | 33,656 B |
| | C++ | 0.174 | 1.69 | 33,528 B |
| `mem_stream` | FLUX | 0.056 | 97.80 | 54,760 B |
| | Rust | 0.141 | 97.98 | 453,544 B |
| | C | 0.059 | 97.75 | 33,624 B |
| | C++ | 0.260 | 97.76 | 34,888 B |
| `par_sum` | FLUX | 0.058 | 1.95 | 55,224 B |
| | Rust | 0.196 | 2.02 | 482,376 B |
| | C | 0.055 | 1.79 | 33,688 B |
| | C++ | 0.329 | 1.85 | 39,384 B |

## What changed and what the numbers show

Before the CPU performance pass (recorded in the previous version of this document), FLUX measured:

| Benchmark | FLUX before | Rust | Gap before | FLUX now | Gap now |
|---|---:|---:|---:|---:|---:|
| `fib` | 100.90 ms | 100.88 ms | 1.00× (tie) | 100.86 ms | 0.99× time (tie) |
| `sieve` | 26.06 ms | 18.83 ms | 1.38× slower | 18.06 ms | 0.98× time (tie) |
| `matmul` | 14.24 ms | 6.59 ms | 2.16× slower | 7.02 ms | 1.00× (tie) |

The final benchmark run ran while the machine was slower overall: for example, Rust `sieve` took 18.44 ms here versus 15.76 ms in the previous run, and C `mem_stream` took 29.99 ms versus 25.94 ms. Absolute timings moved by 10–30% with system state, so compare languages within one run. The earlier run of the same compiler on a less loaded machine measured FLUX 14.44 ms vs Rust 15.76 ms on `sieve`, 5.59 ms vs 4.83 ms on `matmul`, 4.79 ms vs 4.95 ms on `array_sum`, 28.18 ms vs 34.26 ms on `mem_stream`, and 7.61 ms vs 8.05 ms on `par_sum`. Both runs tell the same main story: the large baseline gaps on `sieve` and `matmul` are gone, and FLUX is at parity or ahead of Rust on five workloads and within 2% on `array_sum` in the latest run.

The CPU pass made these changes, all without changing FLUX language semantics or removing safety checks without proof:

1. **Field-based `Vec` lowering.** `Vec::new` and `Vec::with_capacity` write `{ptr,len,cap}` fields directly; the scalar `Vec::push` fast path updates the fields with no runtime call and no stack temp, and the growth slow path calls `__flux_vec_push_grow(out, ...)` instead of passing the `Vec` struct pointer to the runtime. Drop loads the data pointer, calls `__flux_free`, and clears the fields. The old runtime entry points remain available. Phase timing on a local sieve build before BCE showed the initialization loop drop from roughly 10–19 ms to 2.8–5.9 ms.
2. **LLVM runtime declarations with attributes.** Runtime declarations now state `nocapture` for pointer arguments that do not outlive the call, `noalias` for allocator returns, `nounwind`, and `noreturn cold nounwind` for `__flux_bounds_fail`. Attributes are applied only when the declared extern signature matches the runtime ABI, so a user extern with the same name keeps its plain signature. This lets LLVM promote `Vec` metadata to SSA and prove heap buffers from distinct allocations do not alias. The `matmul` kernel contains generated vector code using `fmul.2d`/`fadd.2d` (four unrolled 128-bit operations, eight `f64` lanes per iteration), and the benchmark dropped from 14.24 ms before the pass to 7.02 ms in this run (5.59 ms in the earlier run).
3. **Safe loop-versioning bounds-check elimination.** For innermost canonical loops (`iv < limit`, unique preheader) with bounds checks on `iv` or `iv + invariant`, the optimizer emits a preheader guard proving the whole range fits the current length, clones the loop with proven checks removed, and keeps the original checked loop as the fallback. The guard is an unsigned range check with overflow protection and only uses a length from a non-escaping stack `Vec` that the loop does not write (or an invariant SSA value / constant). Checks are never dropped without the guard. `--stats` reports `bounds checks removed in loop fast paths` of 1 for `sieve`, 2 for `matmul`, 1 for `array_sum`, and 3 for `mem_stream`; `examples/bce_loop.flux` and `examples/bce_offsets.flux` cover guard-true and nonzero-offset/two-vector loops; `tests/runtime/bce_guard_false.flux`, `bce_offset_guard_false.flux`, and `bce_overflow_guard_false.flux` verify fallback aborts; `bce_length_mutated.flux` and `bce_live_out.flux` verify loops that must stay checked.
4. **SSA cleanup.** DCE now removes dead phi cycles left by `mem2reg` (for example, unreachable self-referencing loop-carried phis), which lets the existing simplify/DCE passes finish cleaning up dead bookkeeping.

The measured facts:

- On recursive call-heavy integer code (`fib`), FLUX and Rust are within noise (~100.9 vs ~102.1 ms in this run; ~100.8 vs ~100.5 ms in the earlier run). Both FLUX and Rust emit LLVM IR and get similar LLVM optimization.
- On `sieve`, FLUX is 2% faster than Rust in this run (18.06 vs 18.44 ms) and 2% faster in the earlier run (14.44 vs 15.76 ms); C/C++ remain faster (16.3–16.8 ms here, 14.0 ms earlier), by about 5–10%.
- On `matmul`, FLUX ties Rust in this run (7.02 vs 7.03 ms) and ties C/C++ (7.09/6.77 ms); the earlier run had FLUX 16% slower than Rust (5.59 vs 4.83 ms), while pre-BCE alternating runs were about even (4.89 vs 4.84 ms). Treat `matmul` as noisy/run-dependent, not a stable lead or a stable gap. The vector kernel shape matches Rust/C; FLUX still pays a small per-k-loop preheader guard and initialization overhead.
- On `array_sum`, FLUX is 2% slower than Rust in this run (7.04 vs 6.91 ms) and 3% faster in the earlier run (4.79 vs 4.95 ms); C/C++ are about 3% faster here (6.71–6.77 ms). This is parity within noise. The inner update/sum loop has one bounds check removed in the fast clone.
- On `mem_stream`, FLUX is 11% faster than Rust in this run (31.79 vs 35.81 ms) and 22% faster in the earlier run (28.18 vs 34.26 ms); C is 6% faster than FLUX here (29.99 ms), and C++ is slowest (45.80 ms). All variants move the same 1.28 GB of logical element traffic; memory bandwidth dominates.
- On `par_sum`, FLUX is 10% faster than Rust in this run (8.53 vs 9.49 ms), C is 6% faster (8.03 ms), and C++ is 3% faster (8.28 ms); all languages use about 33–34 ms of total CPU time, roughly 4 cores of average utilisation on this 4P+4E machine. FLUX's `spawn`/`join` pool is at parity with pthreads/`std::thread`/`std::async` within noise.
- FLUX compiles these small programs about 2–3× faster than `rustc` (FLUX 0.046–0.058 s, Rust 0.089–0.196 s) and its binaries are about 8× smaller than Rust binaries (55 KB vs 437–482 KB) because the runtime is a small C archive with no large standard library. Compiled CPU-only FLUX binaries depend only on `libSystem` on macOS.
- Peak RSS is close across languages and dominated by the data structure size; FLUX is slightly lower than Rust on every benchmark.
- **Not claimed:** FLUX does not beat Rust overall. In the latest run it is at parity or ahead on `fib`, `sieve`, `matmul`, `mem_stream`, and `par_sum`, and 2% behind on `array_sum`; C is still fastest on `sieve`, `array_sum`, and `mem_stream`. Remaining work is tracked in [ROADMAP.md](ROADMAP.md).

## GPU measurement (real M3 hardware)

`benchmarks/gpu_bandwidth.flux` allocates three 64 MB `f32` shared Metal buffers (16,777,216 elements each), runs `out[i] = a[i] + b[i]` 20 times with `gpu.sync()` after each launch, and computes effective bandwidth. The loop includes command-buffer commit, dispatch, and wait overhead, so this is an end-to-end application-level number, not peak GPU bandwidth.

| Run | Total for 20 launches | Effective bandwidth | Output at index 0 / last |
|---|---:|---:|---|
| 1 | 57.581 ms | 69.93 GB/s | 3 / 3 |
| 2 | 57.181 ms | 70.42 GB/s | 3 / 3 |
| 3 | 60.093 ms | 67.01 GB/s | 3 / 3 |

Traffic per launch: 2 reads + 1 write × 4 bytes × 16,777,216 = 201,326,592 bytes; 20 launches = 4,026,531,840 bytes. Outputs were verified after synchronization by reading both the first and last element from the GPU buffer and printing them (both `3.0`). `examples/gpu_add.flux` additionally verifies SAXPY with an `f32` scalar slot, in-place GPU buffer writes after `gpu.write`, and `i32` kernel arithmetic on real buffers. The CPU performance pass did not change the GPU bridge or MSL generation; `tests/run.py` still passes the GPU runtime and compile-fail tests.

There is no Rust/C/C++ GPU comparison in this repository yet; adding a Metal (or other API) comparison would need equivalent host/device code and is left as future work. FLUX's GPU advantage today is integration and safety (typed buffers, automatic slot ABI, bounds guards), not a measured speed lead over another language's Metal bindings.

## Reproducibility notes

- The runner raises an error if any language prints a different result for a benchmark.
- `--opt 0` disables FLUX's own passes and compiles with `clang -O0`; corpora here use the default `--opt 2` (FLUX passes + `clang -O2`).
- The M3 has heterogeneous cores; macOS schedules the single-threaded benchmark processes on performance cores when possible, but this is not pinned. Run-to-run variance is large on millisecond-scale process runs (10–30% on absolute times between the last two runs); compare languages within one run. The large improvements on `sieve`/`matmul` over the old baseline are far above that variance. FLUX-vs-Rust differences of a few percent should be read as parity, not a stable lead or gap; `matmul` varied from ~1% to 16% between runs.
- These benchmarks are small microbenchmarks chosen to compare language implementations on identical algorithms. They do not cover all workloads (huge heaps, I/O, startup-heavy applications, long-running multithreaded scaling).
