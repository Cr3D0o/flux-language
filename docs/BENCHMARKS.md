# FLUX Benchmarks

All numbers here are measured on the development machine with the compiler in this repository. Nothing is estimated or copied from other projects. Raw data for the latest CPU/memory run (Part 2) is committed at [benchmarks/results/latest.json](../benchmarks/results/latest.json), with snapshots at [part1.json](../benchmarks/results/part1.json) and the pre-optimisation baseline [part2_baseline.json](../benchmarks/results/part2_baseline.json). GPU measurements are in [gpu_memory.json](../benchmarks/results/gpu_memory.json), the Part 3 cross-language GPU suite in [gpu_part3.json](../benchmarks/results/gpu_part3.json), and the Part 2 vs Part 3 probe comparison in [gpu_part3_baseline_probes.json](../benchmarks/results/gpu_part3_baseline_probes.json). Re-run with:

```sh
cargo build --release
python3 benchmarks/run.py
python3 benchmarks/gpu/run.py --trials 3
./target/release/fluxc run benchmarks/gpu_bandwidth.flux
./target/release/fluxc run benchmarks/gpu_alloc.flux
```

## Environment

| Item | Value |
|---|---|
| Machine | Apple M3 MacBook Pro, 8 GB unified memory, 8 CPU cores (4 performance + 4 efficiency), 10-core GPU |
| OS | macOS 27.2.0, Darwin 27.2.0 arm64 (T8122), Metal 4 framework |
| Compilers | `fluxc 0.1.0` (release, this repo), `rustc 1.100.1`, Apple `clang 21.0.0`, Apple `clang++ 21.0.0` |
| Optimization | FLUX: own `--opt 2` pipeline + `clang -O2`; Rust: `rustc -O`; C: `clang -O2 -lm`; C++: `clang++ -O2 -std=c++17 -lm` |
| Date | December 20, 2026 |

The machine was not isolated: other desktop processes, power management, and thermal state add noise. Each benchmark runs one warm-up execution, then records the full process wall-clock time for 5 runs (`fib`, `matmul`, `array_sum`, `mem_stream`, `vec_grow`, `str_build`) or 7 runs (`sieve`, `par_sum`, `alloc_churn`); the table reports the median. Every variant must print the same verified output; a mismatch fails the run after timing. Peak RSS is measured for one execution with `/usr/bin/time -l` (reported below in MB = 10^6 bytes). Compile time is one measured build of source to native binary, including driver process startup and linking; it excludes the one-time `cargo build --release` of the compiler itself. On macOS, a separate one-shot run under the interposer `benchmarks/mem_track.c` records process-wide allocation and copy counts; the interposer is not present in timing runs.

CPU utilisation is measured around each timed run with `resource.getrusage(resource.RUSAGE_CHILDREN)`: the delta of child user+system CPU time is divided by the wall time. This includes process startup and, for `par_sum`, worker-thread creation. Values above 100% mean multiple threads were running; it is not a percentage of the machine's 8 cores.

## Benchmark definitions

- **fib**: `fib(n) = n if n < 2 else fib(n-1) + fib(n-2)` with `i64`, printing `fib(38) = 39088169`. Tests recursive integer calls. Each language uses the same algorithm; FLUX and Rust receive the same LLVM optimization level class.
- **sieve**: Sieve of Eratosthenes up to 5,000,000 using a growable integer vector (`Vec<i32>`/`std::vector<int32_t>`/`int32_t*`) initialized to 1, marking composites, and summing flags. Prints `348513`. Tests allocation, indexing, branches, and bounds checking.
- **matmul**: 256×256 `f64` matrix multiply on flat vectors (`i-k-j` loop order, deterministic values `a[i]=((i*17+3)%100)*0.01`, `b[i]=((i*31+7)%100)*0.01`), printing `(c[0]*1e6) as i64 = 63691599`. Tests nested loops, `f64` arithmetic, and indexed reads/writes.
- **array_sum**: a fixed `[i64; 4096]` array initialized with `((i * 17 + 3) % 97)`; 2000 passes each update `a[i] = (a[i] * 3 + pass) & 1023` and sum all 4096 elements. Prints `4192777152`. Tests stack-array indexing, a read-modify-write loop, and integer reduction.
- **mem_stream**: three `Vec<f64>`/`std::vector<double>`/`malloc` buffers of 4,000,000 elements each (about 96 MB total), initialized to `a[i] = (i % 1024) * 0.5`, `b[i] = 1.0`, `c[i] = 0.0`; 10 passes of `c[i] += a[i] + b[i]`. Prints `10` and `1285` (first and last element truncated to integers). Tests streaming memory traffic over 1.28 GB of logical element traffic (4,000,000 elements × 8 bytes × 4 accesses × 10 passes) and bounds-checked `Vec` loops.
- **par_sum**: 8 independent tasks, each running 4,000,000 steps of `x = (x * 1103515245 + 12345) & 2147483647; s += x & 1023` and combining the sums. FLUX uses `spawn`/`join` on its 8-worker work-stealing pthread pool; Rust uses 8 `std::thread`s; C uses 8 pthreads; C++ uses 8 `std::async(std::launch::async)` tasks. Prints `16367997952`. Tests parallel execution and task startup/join overhead. The M3 has 4 performance + 4 efficiency cores and each task is short (~4 ms of CPU), so observed average utilisation is about 370–420% for every language, not 800%: the four performance cores finish first and process startup/scheduling keeps the average below 8 cores.
- **vec_grow**: push 4,000,000 `i64` values into a growable vector (FLUX `Vec<T>`, Rust `Vec<T>`, C `realloc`-grown array, C++ `std::vector<i64>`) starting with no reserved capacity; each value is `3*i + 1`. Prints the sum `23999998000000` and length `4000000`. Tests capacity doubling, growth copies, peak memory, and reuse of the old buffer.
- **str_build**: start with an empty `String`/`std::string` and append the 8-byte text `abcdefgh` 200,000 times (1,600,000 bytes total). Prints the length `1600000`. Tests string growth and the extra copy on each append.
- **alloc_churn**: 500,000 iterations, each creating an 8-element `i64` vector with capacity 8, filling `v[j] = k + j`, reading `v[0] + v[7]`, and dropping the vector. Prints `250003000000`. Tests repeated heap allocation/free without growth.

FLUX/Rust/C++ variants use their language's safe/indexed vector API (`Vec<T>` / `std::vector::operator[]`, which does not check in C++); C uses raw `malloc` arrays. FLUX `Vec` indexing and Rust slice/Vec indexing include bounds checks; C and C++ do not.

## Part 1 CPU results (commit `1b57cab`)

The tables in this section are preserved from the Part 1 CPU pass (`part1.json`). The Part 2 memory pass did not change the optimizer or CPU code generation; final Part 2 wall times are in the next section and moved only within normal run-to-run noise.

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

## Part 2 memory optimisation (final run)

### Measurement method

`benchmarks/mem_track.c` is a macOS dyld-interposed dylib built by `benchmarks/run.py` and injected into one separate run of each compiled binary (never into timing runs). The runner checks that the interposed run prints the same verified output as the timing runs. The interposer counts process-wide calls to `malloc`, `calloc`, `realloc`, `free`, `posix_memalign`, `memcpy` and `memmove`, plus requested bytes; it writes JSON when `MEMTRACK_OUT` is set. Definitions used below:

- `allocation_events = alloc_calls + realloc_calls` (includes `posix_memalign` calls, reported separately as `memalign_calls`).
- `allocation_bytes_total = alloc_bytes + realloc_bytes` (total requested bytes, not peak live bytes; peak live bytes are shown by peak RSS).
- `copy_bytes_total = copied_bytes`, the bytes passed to libc `memcpy`/`memmove`. `realloc_moved_bytes` is a separate diagnostic that compares pointers and usable sizes across `realloc`; it is **not** added because libc `realloc` can call the interposed `memmove` when it moves a block.
- Counts include process startup: 55 allocation events (52 `malloc`/`calloc` calls plus 3 `posix_memalign` calls) totaling about 0.02 MB and about 2 KB of startup copies for a minimal CPU-only binary. FLUX user allocations are on top of that.
- Compiler-inlined copies (for example Rust/C copying an 8-byte string append as a load/store) are not visible to the interposer. FLUX's `String::push_str` calls the C runtime, whose variable-length `memcpy` is visible; this is why FLUX `str_build` reports 1.67 MB of copies while Rust/C report 0.07 MB of `realloc` movement only. The actual 1.60 MB of append writes happen in all languages; the meaningful change is the growth-copy volume.

### Final wall time and memory comparison

Median wall time in milliseconds (final Part 2 run, `latest.json`):

| Benchmark | FLUX | Rust | C | C++ |
|---|---:|---:|---:|---:|
| `fib(38)` | 101.57 | 101.14 | 104.20 | 104.70 |
| Sieve (5,000,000) | 17.47 | 19.58 | 16.69 | 16.61 |
| Matmul (256×256 `f64`) | 6.67 | 6.89 | 6.44 | 6.74 |
| `array_sum` (4096 × 2000) | 7.00 | 6.77 | 6.53 | 6.29 |
| `mem_stream` (3 × 4M × 10) | 32.69 | 35.35 | 29.53 | 40.60 |
| `par_sum` (8 tasks × 4M) | 8.39 | 10.19 | 8.12 | 8.11 |
| `vec_grow` (4M pushes) | 7.30 | 14.19 | 7.55 | 13.36 |
| `str_build` (200k × 8 bytes) | 5.67 | 4.13 | 3.50 | 5.25 |
| `alloc_churn` (500k cycles) | 13.42 | 12.60 | 11.59 | 12.98 |

Peak RSS (MB, 10^6 bytes) and process-wide allocation events (final run):

| Benchmark | FLUX RSS | Rust RSS | C RSS | C++ RSS | FLUX allocs | Rust allocs | C allocs | C++ allocs |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `fib` | 1.69 | 1.87 | 1.65 | 1.65 | 55 | 60 | 55 | 55 |
| `sieve` | 21.71 | 21.89 | 21.69 | 21.69 | 56 | 61 | 56 | 56 |
| `matmul` | 3.29 | 3.46 | 3.28 | 3.26 | 58 | 63 | 58 | 58 |
| `array_sum` | 1.70 | 1.88 | 1.67 | 1.69 | 55 | 60 | 55 | 55 |
| `mem_stream` | 97.78 | 97.99 | 97.75 | 97.76 | 58 | 63 | 58 | 58 |
| `par_sum` | 1.95 | 2.03 | 1.77 | 1.84 | 72 | 130 | 55 | 87 |
| `vec_grow` | 35.90 | 36.09 | 35.90 | 67.34 | 76 | 81 | 76 | 78 |
| `str_build` | 3.39 | 3.57 | 3.38 | 6.52 | 73 | 79 | 73 | 72 |
| `alloc_churn` | 1.69 | 1.85 | 1.69 | 1.69 | 500,055 | 500,060 | 500,055 | 500,055 |

Detailed memory-heavy results (final run; `alloc bytes` and `copy bytes` in MB; copy bytes are libc-observed `memcpy`/`memmove` bytes):

| Benchmark | Lang | Median ms | Peak RSS MB | Alloc events | Alloc bytes MB | Copy bytes MB (libc-observed) | Realloc calls | Memalign calls |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `vec_grow` | FLUX | 7.30 | 35.90 | 76 | 67.13 | 2.17 | 21 | 3 |
| `vec_grow` | Rust | 14.19 | 36.09 | 81 | 67.12 | 2.17 | 20 | 3 |
| `vec_grow` | C | 7.55 | 35.90 | 76 | 67.13 | 2.17 | 21 | 3 |
| `vec_grow` | C++ | 13.36 | 67.34 | 78 | 67.13 | 33.56 | 0 | 3 |
| `str_build` | FLUX | 5.67 | 3.39 | 73 | 4.22 | 1.67 | 18 | 3 |
| `str_build` | Rust | 4.13 | 3.57 | 79 | 4.20 | 0.07 | 18 | 3 |
| `str_build` | C | 3.50 | 3.38 | 73 | 4.22 | 0.07 | 18 | 3 |
| `str_build` | C++ | 5.25 | 6.52 | 72 | 6.31 | 4.75 | 0 | 3 |
| `alloc_churn` | FLUX | 13.42 | 1.69 | 500,055 | 32.02 | 0.00 | 0 | 3 |
| `alloc_churn` | Rust | 12.60 | 1.85 | 500,060 | 32.01 | 0.00 | 0 | 3 |
| `alloc_churn` | C | 11.59 | 1.69 | 500,055 | 32.02 | 0.00 | 0 | 3 |
| `alloc_churn` | C++ | 12.98 | 1.69 | 500,055 | 32.02 | 0.00 | 0 | 3 |
| `par_sum` | FLUX | 8.39 | 1.95 | 72 | 0.02 | 0.00 | 0 | 3 |
| `par_sum` | Rust | 10.19 | 2.03 | 130 | 0.01 | 0.01 | 1 | 5 |
| `par_sum` | C | 8.12 | 1.77 | 55 | 0.02 | 0.00 | 0 | 3 |
| `par_sum` | C++ | 8.11 | 1.84 | 87 | 0.02 | 0.00 | 0 | 3 |

### FLUX before and after the memory pass

Baseline is `part2_baseline.json` on the unchanged Part 1 runtime; final is `latest.json`. The two are separate full-suite runs, so absolute timings carry the same 10–30% variance; memory and allocation counts are deterministic.

| Benchmark | Time ms (before → after) | Peak RSS MB (before → after) | Alloc events (before → after) | Copy bytes MB (before → after) | Realloc calls | Memalign calls |
|---|---|---|---|---|---|---|
| `vec_grow` | 9.86 → 7.30 | 67.49 → 35.90 | 76 → 76 | 33.56 → 2.17 | 0 → 21 | 24 → 3 |
| `str_build` | 5.55 → 5.67 | 5.57 → 3.39 | 73 → 73 | 3.70 → 1.67 | 0 → 18 | 21 → 3 |
| `alloc_churn` | 15.72 → 13.42 | 1.72 → 1.69 | 500,055 → 500,055 | 0.00 → 0.00 | 0 → 0 | 500,003 → 3 |
| `par_sum` | 8.61 → 8.39 | 1.95 → 1.95 | 88 → 72 | 0.00 → 0.00 | 0 → 0 | 3 → 3 |

The original six workloads kept the same allocations and peak RSS except `par_sum` (8 tasks × two fewer allocations each). `fib`, `sieve`, `matmul`, `array_sum` and `mem_stream` show only startup allocations plus their data buffers; FLUX scalar/array loops make no heap allocations.

Allocation frequency and copy bandwidth for FLUX (from `allocation_events_per_s` and `copy_bytes_per_s`; baseline → final):

| Benchmark | Allocation events/s | Copy bandwidth MB/s |
|---|---:|---:|
| `vec_grow` | 7,709 → 10,408 | 3,404 → 297 |
| `str_build` | 13,148 → 12,880 | 666 → 294 |
| `alloc_churn` | 31,817,537 → 37,266,782 | 0.15 → 0.17 (startup only) |
| `par_sum` | 10,222 → 8,577 | 0.28 → 0.29 (startup only) |

The lower copy bandwidth on `vec_grow` is the expected result of copying far fewer bytes (33.56 → 2.17 MB); it is not a slower copy loop. `alloc_churn` reaches 37.3 million allocation events/s in the final run, close to C's 43.1 million/s (the raw JSON has per-language `allocation_events_per_s` and `copy_bytes_per_s` for all nine workloads). For the streaming workload, logical traffic is 1.28 GB per run (3 buffers × 4,000,000 × 8 bytes × 4 accesses × 10 passes); final median effective bandwidth is 39.16 GB/s for FLUX, 36.21 GB/s for Rust, 43.35 GB/s for C, and 31.52 GB/s for C++ (32.69/35.35/29.53/40.60 ms medians).

### What was implemented and the evidence

1. **Normal libc allocation fast path.** `__flux_alloc` now calls `malloc` when the requested alignment is at most `_Alignof(max_align_t)` (all FLUX scalar/aggregate alignments in layout are ≤ 8) and keeps `posix_memalign` for larger alignments. `__flux_realloc` calls libc `realloc` on the same condition, which grows or shrinks in place and copies only when it must; larger alignments keep the allocate-copy-free fallback. Evidence: `vec_grow` peak RSS 67.49 → 35.90 MB (matching Rust/C 35.90–36.09 MB vs baseline FLUX and C++ 67.3 MB), copy volume 33.56 → 2.17 MB, realloc calls 0 → 21, time 9.86 → 7.30 ms (C 7.55 ms, Rust 14.19 ms in the final run). `alloc_churn` went from 500,003 `posix_memalign` calls to 3 (startup only), with all 500,055 required allocations still present and time 15.72 → 13.42 ms (close to Rust 12.60 ms; C 11.59 ms). `vec_grow` peak RSS now matches C and Rust; the old `posix_memalign`-always path was the measured cause of the 2× RSS and 15× copy gap.
2. **In-place string growth with overflow check.** `flux_string_reserve` now checks `len + extra + 1` for overflow and grows through `__flux_realloc` (copying only live bytes including the NUL in the large-alignment fallback) instead of allocating a new buffer, copying and freeing on every growth. Evidence: `str_build` peak RSS 5.57 → 3.39 MB (matches C 3.38 MB, below Rust 3.57 MB; baseline C++ 6.52 MB), growth copies about 2.1 MB → 65 KB (total libc-observed copies 3.70 → 1.67 MB; remaining 1.60 MB is the mandatory append copy visible because FLUX calls runtime `memcpy`), realloc calls 0 → 18, memalign 21 → 3. Wall time 5.55 → 5.67 ms is within noise; Rust/C append inlining still makes them faster (4.13/3.50 ms), and FLUX ties C++ (5.25 ms). No speed regression is claimed or measured.
3. **One allocation per spawned task.** `__flux_task_spawn` now allocates one zeroed block containing `FluxJob`, 8-byte-aligned argument slots and the result slot; `__flux_task_join` frees that block once. Sizes are overflow-checked and arguments are copied once; ownership and task ABI are unchanged. Evidence: `par_sum` allocation events 88 → 72 (−16 = 8 jobs × 2 saved allocations), RSS and wall time within noise (8.39 vs 8.61 ms). `tests/runtime/repeated_spawn.flux` (200 spawn/join cycles, output `40000`) runs under MallocScribble.
4. **Metal handle reuse and bounded buffer cache.** Handles are now `(generation << 32) | (slot + 1)`; freeing clears the slot, increments the generation on reuse and rejects stale handles; freed slots are reused so the handle table is bounded by maximum concurrent buffers. Freed `MTLBuffer`s are cached by exact byte length (total cap 64 MB, at most 4 per size and 64 distinct sizes) and reused before calling `newBufferWithLength:`; when a cap is full the buffer is released immediately. Bounds, multiplication-overflow checks and fatal invalid-handle checks are preserved (stale/invalid handles fail instead of touching another buffer). Evidence: `benchmarks/gpu_alloc.flux` (48 cycles of allocate/fill/read/drop on a 4 MB buffer) went from 13.98 ms median and 214.78 MB peak RSS to 2.08 ms median and 17.56 MB peak RSS, with output `48` in every run (`benchmarks/results/gpu_memory.json`). This is a larger win than any CPU choice and retains only bounded memory (17.56 MB is roughly Metal startup plus one 4 MB buffer).
5. **Ownership and safety.** No garbage collection, no change to drop semantics, no weakened bounds checks. New tests: `examples/string_growth.flux` (multiple growth steps, content and length checked), `examples/vec_nested_grow.flux` (20 owned inner vectors grown and dropped), `tests/runtime/repeated_spawn.flux`, `tests/runtime/gpu_reuse.flux` (40 allocate/fill/read/drop cycles across five buffer sizes, output `1560`), and `tests/runtime/gpu_runtime_safety.m` (compiled directly against `runtime/flux_metal.m` by `tests/run.py` on macOS). The harness covers multi-size cache hits/overwrites, the 64-key and 4-per-size caps, zero-length buffers, double-free rejection, and stale-handle rejection after slot reuse. `tests/run.py` runs both new examples in the opt0/opt1/opt2 differential set and adds string growth, nested vector growth and repeated spawn/join to the macOS `MallocScribble=1`/`MallocPreScribble=1` runs. Full suite result: **0 failures**, including all 19 examples, BCE guard tests, LLVM declaration checks, task tests, GPU tests and compile-fail tests.

### Workloads and GPU verification in the final run

- CPU wall times on the original six workloads remain at parity with Rust within run-to-run noise: FLUX 101.6 vs Rust 101.1 ms (`fib`), 17.5 vs 19.6 ms (`sieve`), 6.7 vs 6.9 ms (`matmul`), 7.0 vs 6.8 ms (`array_sum`), 32.7 vs 35.3 ms (`mem_stream`), 8.4 vs 10.2 ms (`par_sum`). No GPU compiler changes were part of the Part 2 pass; Part 3 results follow in the next section.
- FLUX peak RSS on `vec_grow` and `str_build` is now at the C/Rust level rather than 2× higher; `alloc_churn` RSS is unchanged at 1.69 MB (identical to C/C++). C++ `vec_grow`/`str_build` still use allocate-copy-free (`std::vector`/`std::string` growth without `realloc`), which is why their RSS and copies match the old FLUX numbers.

## GPU measurement (real M3 hardware)

`benchmarks/gpu_alloc.flux` measures repeated allocate/fill/read/drop cycles on a 1,048,576-element `f32` buffer (4 MB). Baseline and final each ran 7 times with `/usr/bin/time -l`; output was `48` every run. Raw data: `benchmarks/results/gpu_memory.json`.

| Bridge | Runs (ms) | Median ms | Peak RSS | Output |
|---|---|---:|---:|---|
| Before (always new buffer, never-reused slots) | 26.587, 15.587, 15.158, 13.981, 13.146, 13.208, 13.442 | 13.981 | 214.78 MB | 48 |
| After (generation handles, slot reuse, bounded cache) | 2.212, 2.076, 2.074, 2.069, 2.152, 2.055, 2.593 | 2.076 | 17.56 MB | 48 |

`benchmarks/gpu_bandwidth.flux` allocates three 64 MB `f32` shared Metal buffers (16,777,216 elements each), runs `out[i] = a[i] + b[i]` 20 times with `gpu.sync()` after each launch, and computes effective bandwidth. The loop includes command-buffer commit, dispatch, and wait overhead, so this is an end-to-end application-level number, not peak GPU bandwidth. Part 1 measured 57.181–60.093 ms (67.01–70.42 GB/s); the final Part 2 run measured:

| Run | Total for 20 launches | Effective bandwidth | Output at index 0 / last |
|---|---:|---:|---|
| 1 | 59.104 ms | 68.13 GB/s | 3 / 3 |
| 2 | 56.799 ms | 70.89 GB/s | 3 / 3 |
| 3 | 56.381 ms | 71.42 GB/s | 3 / 3 |

Traffic per launch: 2 reads + 1 write × 4 bytes × 16,777,216 = 201,326,592 bytes; 20 launches = 4,026,531,840 bytes. Outputs were verified after synchronization by reading both the first and last element from the GPU buffer and printing them (both `3.0`). `examples/gpu_add.flux` additionally verifies SAXPY with an `f32` scalar slot, in-place GPU buffer writes after `gpu.write`, and `i32` kernel arithmetic on real buffers. `tests/run.py` also runs `tests/runtime/gpu_reuse.flux` (40 reuse cycles across five buffer sizes, output `1560`), the GPU runtime safety harness (`tests/runtime/gpu_runtime_safety.m`: cache caps, zero-length buffer, double-free and stale-handle-after-reuse failures), and keeps the out-of-bounds/zero-length GPU failure tests. `MTLResourceStorageModeShared` unified memory was already zero-copy between CPU and GPU (no explicit blit copies); Part 2 did not change that path, and bandwidth stayed within noise (56.4–59.1 ms vs 57.2–60.1 ms). The host/device buffer cache is bounded (64 MB total, 4 per size, 64 distinct sizes) and all buffers are released at process exit; stale handles are rejected.

Part 2 had no native Metal or CPU GPU-harness comparison; Part 3 adds one for every workload in the suite below.

## Part 3 GPU optimisation (final run, December 21, 2026)

### Method

`benchmarks/gpu/run.py` builds each workload with `fluxc build` (release compiler, default `--opt 2`), native Objective-C/Metal with `clang -O2 -fobjc-arc -framework Foundation -framework Metal`, C with `clang -O3 -std=c11`, C++ with `clang++ -O3 -std=c++17`, and Rust with `rustc -O`. Each implementation runs 3 trials after its own warm-up (inside the program); the table reports medians and the runner fails if any expected checksum differs (including the matmul shared variant and the fused benchmark's unfused output). Run date December 21, 2026 on the same Apple M3 (8 GB unified memory, 8 CPU cores, 10-core GPU, macOS 27.2.0, Metal 4). The machine was not isolated; kernel timings vary with clock state and load (comparisons within one run are meaningful; absolute values shifted 5–20% between Part 3 runs).

Definitions (also stored in `gpu_part3.json` under `meta.metric_definitions`):

- `gpu_ms`: `MTLCommandBuffer.GPUEndTime - GPUStartTime` for the timed batch, returned by `gpu.last_gpu_ns()` in FLUX and the same API in the native harness. It covers all launches in the timed loop, not host encode/setup.
- `wall_ms`: monotonic host wall time around the timed launch loop plus `gpu.sync()` for GPU implementations; for C/C++/Rust it is the timed CPU loop.
- `encode_ms`: host time to issue/encode launches before sync; for serialized `multi` each launch's encode time excludes its commit/wait; 0 for CPU implementations. The FLUX and native serial encode figures both exclude commit/wait and include command-buffer/encoder setup.
- `setup_ms`: allocation, input fill, initial kernel/warm-up work and data preparation before the timed loop. Apple Silicon shared buffers are unified memory, so there is no explicit host/device blit copy; `setup_ms` is the measured data-transfer/initialization component (for FLUX it includes `gpu.alloc` filling every buffer on the CPU).
- `gpu_utilization`: `gpu_ms / wall_ms`, the fraction of the timed window the command buffer was active; it is not a hardware occupancy counter.
- `GB/s`: decimal GB/s = modeled bytes / time × 1e9. GPU throughput columns use GPU time; CPU uses wall time. `image` counts 6 element passes (5 reads + 1 write) per output; some neighbor reads hit cache, so its modeled DRAM bandwidth is an upper-bound traffic model, not a DRAM-counter measurement.
- `GFLOPS`: 2 × 512³ × 5 = 1,342,177,280 FLOPs divided by time.
- `peak_rss_bytes`: `/usr/bin/time -l` maximum resident set size per process. On Apple silicon unified memory, host-touched buffer pages count; GPU-only writes may not count the same way (see `large_scale`).
- `process_overhead_ms`: external process wall time minus `setup_ms` and `wall_ms`: OS launch, sign-in/framework initialization, and for FLUX the runtime MSL compile/pipeline setup before `main`. Native compile time is additionally reported by the native harness as its own trailing `compile_ns` output line.

Workloads: `vec_add` = 16,777,216 f32 out=a+b, 20 launches; `bandwidth` = 16,777,216 f32 copy, 20 launches; `matmul` = 512×512 f32, 5 iterations of a 4×4 register-blocked kernel plus a separate 16×16 shared-memory tiled variant; `reduce` = 16,777,216 i32 two-pass strided partial reduction plus 256-thread shared-memory tree reduction, 10 iterations; `image` = 2048×2048 i32 5-point stencil, 10 iterations, with checksum reduction outside the timed loop; `large_scale` = 67,108,864 i32 branching transform (2×256 MB buffers), 4 iterations; `multi` = 4 independent 2,097,152-element f32 adds × 10 batches, each batch batching 4 launches in one command buffer vs serialized sync-per-kernel; `fused` = 8,388,608 f32 fused affine `a*2+1` (1 launch, 2 passes) vs unfused scale+bias (2 launches, 4 passes, temp buffer), 20 iterations. Expected checksums: 200, 100, 32182, 805306320, 268369887, 1330, 524, 195; fused/unfused both `195`.

### Results: wall/GPU time and throughput

Median of 3 trials. GPU rows: `gpu_ms / wall_ms`; CPU rows: wall time only (GPU column `-`). Throughput for GPU rows uses GPU time; for CPU rows uses wall time.

| Workload | FLUX GPU / wall ms | Native Metal GPU / wall ms | C wall ms | C++ wall ms | Rust wall ms | FLUX throughput | Native throughput |
|---|---:|---:|---:|---:|---:|---:|---:|
| `vec_add` 16M f32 × 20 | 47.93 / 48.33 | 48.70 / 49.04 | 53.53 | 52.78 | 53.53 | 84.0 GB/s | 82.7 GB/s |
| `bandwidth` copy 16M f32 × 20 | 31.72 / 32.39 | 32.49 / 33.03 | 35.88 | 34.91 | 35.68 | 84.6 GB/s | 82.6 GB/s |
| `matmul` 512³ f32 × 5 | 4.07 / 4.77 | 2.19 / 2.52 | 46.30 | 46.27 | 46.36 | 329.7 GFLOPS | 612.5 GFLOPS |
| `reduce` 16M i32 × 10 | 10.65 / 11.22 | 11.89 / 12.38 | 13.44 | 12.34 | 11.15 | 63.0 GB/s | 56.4 GB/s |
| `image` 2048² stencil × 10 | 21.85 / 22.21 | 4.19 / 4.49 | 27.84 | 25.94 | 39.42 | 46.1 GB/s modeled | 240.4 GB/s modeled |
| `large_scale` 64M i32 × 4 | 25.82 / 26.18 | 25.16 / 25.71 | 34.99 | 30.04 | 33.34 | 83.2 GB/s | 85.4 GB/s |
| `multi` 4×2M add (batched) | 12.81 / 16.00 | 14.04 / 17.43 | 12.97 | 12.75 | 13.46 | 78.6 GB/s | 71.7 GB/s |
| `fused` affine 8M × 20 | 16.02 / 16.36 | 16.16 / 16.50 | 17.58 | 16.97 | 17.38 | 83.8 GB/s | 83.0 GB/s |

Wall-time ratios: FLUX beats Rust on `vec_add` (0.90× time, 1.11× faster), `bandwidth` (0.91×, 1.10× faster), `matmul` (0.10×, 9.7× faster), `image` (0.56×, 1.78× faster), `large_scale` (0.79×, 1.27× faster), and `fused` (0.94×, 1.06× faster); `reduce` is a near tie (11.22 vs 11.15 ms, 0.6% slower); FLUX is slower than Rust on `multi` (16.00 vs 13.46 ms, 1.19× time) because four small 8 MB kernels per batch are bound by per-kernel dispatch and sync overhead, and the CPU harness has no GPU setup/sync. FLUX beats native Metal's wall time on `vec_add` (48.33 vs 49.04 ms), `bandwidth` (32.39 vs 33.03 ms), `reduce` (11.22 vs 12.38 ms), `multi` (16.00 vs 17.43 ms), and `fused` (16.36 vs 16.50 ms); native is slightly faster on `large_scale` (25.71 vs 26.18 ms, 1.8%), and clearly faster on `matmul` (2.52 vs 4.77 ms, 1.9× wall; 1.86× GPU) and `image` (4.49 vs 22.21 ms, 4.9× wall). The C/C++/Rust CPU rows are optimized native loops with volatile guards that prevent dead-store or loop elimination; they have no GPU setup, transfer or dispatch cost.

### Setup, encode, utilization and peak memory

| Workload | Impl | Setup ms | Encode ms | GPU utilization | Peak RSS MB |
|---|---|---:|---:|---:|---:|
| `vec_add` | FLUX / native | 35.91 / 18.93 | 0.042 / 0.004 | 0.99 / 0.99 | 215.4 / 148.6 |
| `bandwidth` | FLUX / native | 23.02 / 11.39 | 0.046 / 0.005 | 0.98 / 0.98 | 148.3 / 81.5 |
| `matmul` | FLUX / native | 5.71 / 3.09 | 0.039 / 0.003 | 0.93 / 0.82 | 18.4 / 16.6 |
| `reduce` | FLUX / native | 10.43 / 10.48 | 0.038 / 0.006 | 0.95 / 0.96 | 81.2 / 81.5 |
| `image` | FLUX / native | 9.14 / 4.02 | 0.039 / 0.004 | 0.98 / 0.93 | 47.8 / 31.2 |
| `large_scale` | FLUX / native | 82.79 / 41.42 | 0.034 / 0.008 | 0.99 / 0.98 | 551.0 / 282.9 |
| `multi` | FLUX / native | 28.53 / 9.31 | 0.159 / 0.114 | 0.80 / 0.82 | 114.7 / 81.6 |
| `fused` | FLUX / native | 19.49 / 9.80 | 0.026 / 0.006 | 0.98 / 0.98 | 148.4 / 48.1 |

CPU peak RSS (MB): `vec_add` C/C++/Rust 203.1/203.0/203.3; `bandwidth` 135.9/135.9/136.1; `matmul` 4.9/4.8/5.1; `reduce` 68.8/68.8/69.0; `image` 35.3/35.3/35.5; `large_scale` 538.6/538.6/538.8; `multi` 102.5/102.5/102.7; `fused` 136.0/136.0/136.2. FLUX GPU peak RSS is higher than native on several workloads because FLUX `gpu.alloc` fills every buffer on the CPU (3×64 MB for `vec_add`, 2×256 MB for `large_scale`), whereas native allocates output buffers and lets the GPU write them; FLUX `large_scale` setup is correspondingly 82.8 ms vs native 41.4 ms, and RSS 551.0 vs 282.9 MB. Setup and encode are reported separately from GPU time; encode is only 0.026–0.159 ms per timed batch of 4–20 launches in FLUX and 0.003–0.114 ms in native, so host dispatch is a small fraction of these workloads. GPU utilization is 0.93–0.99 on sustained single GPU kernels; `multi` drops to 0.80 because it runs ten batches with one sync per batch (each batch has ~1.3 ms of GPU work and commit/wait gaps between batches; serialized sync-per-kernel utilization is 0.49–0.53).

### Build and runtime shader compilation

One measured build per implementation (includes driver startup/linking; excludes `cargo build --release` of `fluxc` itself):

| Implementation | Build time | Notes |
|---|---:|---|
| FLUX (`fluxc build` per workload) | 77.3–85.6 ms (median 80.7 ms) | eight program builds: 85.1, 85.6, 84.1, 77.3, 78.9, 78.4, 82.5, 78.4 ms |
| Native Objective-C/Metal | 308.7 ms | single binary for all workloads |
| C | 137.4 ms | `clang -O3` |
| C++ | 353.7 ms | `clang++ -O3 -std=c++17` |
| Rust | 267.4 ms | `rustc -O` |

Native Metal runtime shader compilation per workload measured inside the harness (trailing `compile_ns` line): median 1.47 ms (range 1.37–1.54 ms). FLUX compiles its MSL source in `__flux_gpu_init` before `main`, so `process_overhead_ms` includes that compile plus OS/Metal framework startup; measured FLUX overhead was 42.8–60.0 ms on most workloads (83.0 ms `multi`, 78.1 ms `fused`) vs native 41.9–48.5 ms typical (73.8 ms `multi`, 77.1 ms `fused`), showing that process/Metal startup dominates runtime shader compilation on this machine. These overheads are not included in `gpu_ms`, `wall_ms` or `setup_ms`; they are the gap to external process time.

### Matmul, batching and fusion details

| Case | FLUX GPU / wall ms | Native GPU / wall ms | C wall ms | C++ wall ms | Rust wall ms |
|---|---:|---:|---:|---:|---:|
| `matmul` 4×4 register block | 4.07 / 4.77 (329.7 GFLOPS GPU, 281.6 wall) | 2.19 / 2.52 (612.5 GPU, 533.5 wall) | 46.30 (29.0) | 46.27 (29.0) | 46.36 (29.0) |
| `matmul` 16×16 shared tile | 13.91 / 14.42 (96.5 GFLOPS GPU, 93.1 wall) | 3.77 / 4.26 (355.9 GPU, 315.1 wall) | — | — | — |
| `multi` batched (10 batches × 4 launches) | 12.81 / 16.00 | 14.04 / 17.43 | 12.97 | 12.75 | 13.46 |
| `multi` serialized sync-per-kernel | 13.63 / 28.01 | 13.86 / 25.93 | 14.60 | 13.81 | 13.47 |
| `fused` fused affine | 16.02 / 16.36 | 16.16 / 16.50 | 17.58 | 16.97 | 17.38 |
| `fused` unfused scale+bias | 32.31 / 32.79 | 32.69 / 33.03 | 36.48 | 35.07 | 35.97 |

- Both `matmul` FLUX variants verify checksum `32182`; both `multi` modes verify `524`; both `fused` modes verify `195` (the runner checks the fused and unfused checksums separately for all five implementations).
- FLUX register-blocked matmul is 3.4× faster in GPU time than FLUX's shared-memory tile (4.07 vs 13.91 ms); native's register-blocked kernel is 1.86× faster than FLUX's and its shared tile is 3.7× faster.
- Batching four independent kernels removes sync/wait gaps: FLUX wall drops 28.01 → 16.00 ms (**1.75× by medians**; runner median per-trial ratio 1.82×; GPU time 13.63 → 12.81 ms; utilization 0.49 → 0.80); native drops 25.93 → 17.43 ms (1.49×; GPU 13.86 → 14.04 ms; utilization 0.53 → 0.82). CPU rows show the host baseline without GPU dispatch.
- Fusion halves memory traffic and launches: FLUX 32.79 → 16.36 ms wall (2.01×), native 33.03 → 16.50 ms (2.00×); C/C++/Rust fused vs unfused are also ~2.0–2.1×. This uses an explicit fused FLUX kernel (`benchmarks/gpu/flux/fused.flux`), not an automatic compiler fusion pass.
- FLUX `large_scale` compiles with kernel `if/else` (fixed in Part 3 sema) and achieves 83.2 GB/s effective GPU throughput (82.0 GB/s wall) vs native 85.4 GB/s GPU (83.5 wall); C++ 71.5, Rust 64.4, C 61.4 GB/s wall.
- `image` gap: FLUX and native run the same stencil arithmetic, but FLUX emits per-statement slice bounds guards and 64-bit index temporaries for all five neighbor accesses; native has no bounds checks. FLUX is 17% faster than C++ wall and 25% faster than C, but native is 4.9× faster, showing the main remaining codegen target.

### Part 2 vs Part 3 before/after probes

To isolate codegen/runtime effects, identical probe sources were compiled with `fluxc` at commit `9948388` (Part 2) and at the Part 3 working tree, then run 3 times each on the M3. Raw data: [gpu_part3_baseline_probes.json](../benchmarks/results/gpu_part3_baseline_probes.json).

| Probe (same source, both compilers) | Part 2 fluxc wall ms | Part 3 fluxc wall ms | Change | Checksum |
|---|---:|---:|---:|---:|
| `vec_add` 16M f32 × 20 batched launches | 49.88 | 50.25 | within noise (+0.7%) | 200 both |
| `bandwidth` copy 16M f32 × 20 | 33.82 | 33.38 | within noise (−1.3%) | 100 both |
| `image` stencil 2048² × 10 | 23.76 | 23.43 | within noise (−1.4%) | 201 both |
| `matmul` naive one-thread-per-output 512³ × 5 | 37.16 | 20.33 | **1.83× faster** | 32182 both |
| `large_scale` branching transform 64M i32 × 4 | compile error (`if/else` rejected) | 27.80 | now compiles/runs | 1330 |

- The naive matmul kernel gains 1.83× from MSL guard batching and index-temp CSE alone, with the same checksum and same algorithm.
- Bandwidth-bound probes were already near the ~80–85 GB/s achievable on this 8 GB M3 memory configuration and did not move beyond noise; Part 3 did not hurt them. The legacy sync-per-launch `benchmarks/gpu_bandwidth.flux` re-run in Part 3 measured 57.1–60.6 ms warm (66.4–70.6 GB/s as printed), consistent with its Part 2 56.4–59.1 ms range; the new suite reports the batched timed window (48.33 ms wall / 84.0 GB/s GPU on `vec_add`), which is not directly comparable to sync-per-launch results.
- Combining the Part 2→Part 3 codegen improvement with the new explicit-grid 4×4 register-blocked kernel gives FLUX `matmul` 4.77 ms wall vs 37.16 ms for the old naive probe (7.8×), and vs 46.3 ms for the CPU C/C++/Rust harnesses (9.7×).
- What changed in Part 3: MSL guard batching/CSE and lexical bounds-fact elimination; guard flush before division/remainder loads and compound `/=`/`%=` zero guards; threadgroup shared memory (with compile-time 32 KB per-kernel cap), barriers, local/group builtins; explicit `gpu.launch_threads` grid/group plus runtime validation and source-order argument evaluation; auto threadgroup sizing aligned to `threadExecutionWidth`; runtime-filled hidden slice lengths; compute-encoder reuse across batched launches; locked launch/sync/last-GPU-time state; `gpu.last_gpu_ns()`; kernel `if/else` checking fix. No safety check was removed; OOB slice/shared guards and host validation tests remain.

### Verification in the final Part 3 run

- Full test suite: `cargo build --release && python3 tests/run.py` reports **0 failures**, including all examples, opt0/opt1/opt2 differential tests, CPU runtime/compile-fail tests, MallocScribble runs, GPU examples, `gpu_kernel_features.flux`, `gpu_div_guard_order.flux` (unequal-length guard-order and compound division/remainder checks), GPU reuse/failure tests, the expanded `gpu_runtime_safety.m` (allocation overflow, invalid/stale handle launch, bad grid/group, valid launch with hidden lengths and 1,000 repeated launches, 2,000-cycle alloc/launch/sync/read/free churn, `last_gpu_ns`), and threadgroup compile-fail tests (zero, oversized, total >32 KB, host-only). A separate probe confirms `gpu.launch_threads` evaluates `grid`, `group`, then kernel arguments in source order.
- Every benchmark output checksum matches across FLUX, native Metal, C, C++, and Rust; both matmul variants and both fused/unfused outputs are verified. All runs use real M3 Metal buffers and kernels.
- Not claimed: FLUX beats native Metal overall (native wins matmul by 1.9× wall and image by 4.9×), nor that CPU kernels are slower than GPUs on every small workload (`multi`: four 8 MB kernels favor CPU). Remaining GPU work is tracked in [GPU.md](GPU.md) and [ROADMAP.md](ROADMAP.md).

## Reproducibility notes

- The CPU runner raises an error if any language prints a different result for a benchmark; the Part 3 GPU runner verifies expected checksums for every implementation and both matmul variants.
- Part 3 GPU benchmarks were run with `python3 benchmarks/gpu/run.py --trials 3`; the CPU/memory suite used the separate `benchmarks/run.py` runner and its own `-O2` conventions. The Part 3 CPU harnesses use `clang -O3`/`rustc -O`, not the CPU suite's earlier `clang -O2`; compare throughput within the Part 3 run.
- `--opt 0` disables FLUX's own passes and compiles with `clang -O0`; corpora here use the default `--opt 2` (FLUX passes + `clang -O2`).
- The M3 has heterogeneous cores; macOS schedules the single-threaded benchmark processes on performance cores when possible, but this is not pinned. Run-to-run variance is large on millisecond-scale process runs (10–30% on absolute times between the last two runs); compare languages within one run. The large improvements on `sieve`/`matmul` over the old baseline are far above that variance. FLUX-vs-Rust differences of a few percent should be read as parity, not a stable lead or gap; `matmul` varied from ~1% to 16% between runs.
- These benchmarks are small microbenchmarks chosen to compare language implementations on identical algorithms. They do not cover all workloads (huge heaps, I/O, startup-heavy applications, long-running multithreaded scaling). Memory-copy volume is libc-call volume: inlined copies are invisible to the interposer, and `realloc` movement can appear in both `realloc_moved_bytes` and `copied_bytes` when libc calls the interposed `memmove`. Only `copied_bytes` is reported as `copy_bytes_total`; use `part2_baseline.json` vs `latest.json` for the same methodology.
- The macOS memory interposer requires `DYLD_INSERT_LIBRARIES`; builds are not run under it for timing, so timing and memory numbers are separate runs. Peak RSS uses `/usr/bin/time -l` (`ru_maxrss`), which reports resident pages including shared library/Metal startup memory. The GPU cache's 64 MB cap is a fixed policy, not a tuned optimum across all hardware; it was chosen to bound retention while keeping the measured 4 MB repeated-allocation case reused.
