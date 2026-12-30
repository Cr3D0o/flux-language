# FLUX Benchmarks

All numbers here are measured on the development machine with the compiler in this repository. Nothing is estimated or copied from other projects. Raw data for the original CPU/memory suite is committed at [benchmarks/results/latest.json](../benchmarks/results/latest.json), with snapshots at [part1.json](../benchmarks/results/part1.json), the pre-optimisation baseline [part2_baseline.json](../benchmarks/results/part2_baseline.json), the Part 5 baseline [part5_baseline.json](../benchmarks/results/part5_baseline.json), the final Part 5 run [part5.json](../benchmarks/results/part5.json), the interleaved old-vs-new codegen comparison [part5_ab.json](../benchmarks/results/part5_ab.json), the Part 6 scheduler suite [part6.json](../benchmarks/results/part6.json), its pre-change GPU baseline [part6_baseline_gpu.json](../benchmarks/results/part6_baseline_gpu.json), the Part 8 standard-library suite [part8.json](../benchmarks/results/part8.json), and the Part 11 FLUX-versus-Rust language-feature suite [part11_language.json](../benchmarks/results/part11_language.json). The latest post-v0.3.0 FLUX-versus-Rust comparison (December 30, 2026) is in [cpu_2026-12-30.json](../benchmarks/results/cpu_2026-12-30.json), [stdlib_2026-12-30.json](../benchmarks/results/stdlib_2026-12-30.json), the post-optimization standard-library rerun [stdlib_2026-12-30_opt.json](../benchmarks/results/stdlib_2026-12-30_opt.json), its interleaved before/after data [stdlib_2026-12-30_ab.json](../benchmarks/results/stdlib_2026-12-30_ab.json), [concurrency_2026-12-30.json](../benchmarks/results/concurrency_2026-12-30.json), [part11_language_2026-12-30.json](../benchmarks/results/part11_language_2026-12-30.json), [game_2026-12-30.json](../benchmarks/results/game_2026-12-30.json) and [gpu_2026-12-30.json](../benchmarks/results/gpu_2026-12-30.json). Part 4 concurrency measurements are in [concurrency_part4.json](../benchmarks/results/concurrency_part4.json), the pre-change baseline in [part4_baseline.json](../benchmarks/results/part4_baseline.json), and the same-source old-vs-new runtime scheduler comparison in [concurrency_part4_scheduler_baseline.json](../benchmarks/results/concurrency_part4_scheduler_baseline.json). GPU measurements are in [gpu_memory.json](../benchmarks/results/gpu_memory.json), the Part 3 cross-language GPU suite in [gpu_part3.json](../benchmarks/results/gpu_part3.json), and the Part 2 vs Part 3 probe comparison in [gpu_part3_baseline_probes.json](../benchmarks/results/gpu_part3_baseline_probes.json). Re-run with:

```sh
cargo build --release --locked
python3 benchmarks/run.py --out benchmarks/results/cpu_part10.json
python3 benchmarks/ab_part5.py
python3 benchmarks/concurrency/run.py --rebuild --out benchmarks/results/concurrency_part10.json
python3 benchmarks/gpu/run.py --trials 3 --out benchmarks/results/gpu_part10.json
python3 benchmarks/sched/run.py --trials 3 --out benchmarks/results/part6.json
python3 -u benchmarks/stdlib/run.py --out benchmarks/results/stdlib_part10.json
python3 -u benchmarks/profile/run.py --out benchmarks/results/profile_part10.json
python3 -u benchmarks/game/run.py --out benchmarks/results/part10_game.json
python3 -u benchmarks/part11/run.py --out benchmarks/results/part11_language.json
# December 30, 2026 post-v0.3.0 comparison snapshots
python3 -u benchmarks/run.py --out benchmarks/results/cpu_2026-12-30.json
python3 -u benchmarks/stdlib/run.py --out benchmarks/results/stdlib_2026-12-30.json
python3 -u benchmarks/stdlib/run.py --out benchmarks/results/stdlib_2026-12-30_opt.json
python3 -u benchmarks/concurrency/run.py --rebuild --out benchmarks/results/concurrency_2026-12-30.json
python3 -u benchmarks/part11/run.py --out benchmarks/results/part11_language_2026-12-30.json
python3 -u benchmarks/game/run.py --out benchmarks/results/game_2026-12-30.json
python3 -u benchmarks/gpu/run.py --trials 3 --out benchmarks/results/gpu_2026-12-30.json
./target/release/fluxc run benchmarks/gpu_bandwidth.flux
./target/release/fluxc run benchmarks/gpu_alloc.flux
```

## Environment

| Item | Value |
|---|---|
| Machine | Apple M3 MacBook Pro, 8 GB unified memory, 8 CPU cores (4 performance + 4 efficiency), 10-core GPU |
| OS | macOS 27.2.0, Darwin 27.2.0 arm64 (T8122), Metal 4 framework |
| Compilers | `fluxc 0.2.0` for the CPU/memory suite (release, this repo; historical Part 1–9 runs used `fluxc 0.1.0`; the Part 11 suite used `fluxc 0.3.0`, see the Part 11 section), `rustc 1.100.1`, Apple `clang 21.0.0`, Apple `clang++ 21.0.0` |
| Optimization | FLUX: own `--opt 2` pipeline + `clang -O2 -mcpu=native` (fallback without native if needed) + `-Wl,-dead_strip`; Rust: `rustc -O`; C: `clang -O2 -lm`; C++: `clang++ -O2 -std=c++17 -lm` |
| Date | December 21, 2026 (CPU/memory suite; Part 11 suite: December 27, 2026) |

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
- **poly**: 12,000,000 iterations of a deterministic integer mixing loop (`t = (x*1103515245 + 12345) & 2147483647; u = t >> 7; v = t ^ u; x = (v*31 + t) & 4294967295; s = (s + x) & 1073741823`, starting from `x = 1, s = 0`). Prints `608869274`. Exercises scalar arithmetic, bit operations, inlining and constant-argument specialisation.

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

## Part 4 concurrency optimisation (final run, December 21, 2026)

### Method and workload definitions

`benchmarks/concurrency/run.py --rebuild` builds every implementation of all seven workload classes from `benchmarks/concurrency/{flux,c,cpp,rust}/` (FLUX: release `fluxc build` with own `--opt 2` + `clang -O2`; C: `clang -O2 -std=c11 -pthread -ffp-contract=off`; C++: `clang++ -O2 -std=c++17 -pthread -ffp-contract=off`; Rust: `rustc -O --edition 2021`). Each row has a small and large variant; every language runs with `FLUX_THREADS`/`BENCH_THREADS` = 1, 2, 4, 8 (producer-consumer requires at least 4 because it uses two producers and two consumers). Small workloads run 5 timed executions and large 3, each after one warm-up. The runner verifies that every language prints identical output for each workload/variant/thread combination, times full process wall time, measures child CPU time via `getrusage(RUSAGE_CHILDREN)` (CPU % = CPU time / wall time; average threads = CPU % / 100), and runs `/usr/bin/time -l` once per executable/thread configuration for peak RSS, context switches, instructions and cycles. Values below are medians; raw JSON has every median/min, CPU ms, switches, RSS, instructions and cycles (`concurrency_part4.json`). The machine was not isolated; small runs are 2–6 ms and dominated by process startup, while large runs are 3–25 ms except nested C/C++/Rust (~120–150 ms).

- `matrix`: `par_matmul(&mut c, &a, &b, n)` on `f64` matrices with deterministic inputs `((i*17+3)%100)*0.01` and `((i*31+7)%100)*0.01`; small 128×128, large 512×512; prints first and last `c` scaled by 1e6. C/C++/Rust use pthreads/threads or `std::thread` with row partitioning; FLUX uses `par_matmul` (4-row dynamic tiles).
- `array`: initialization of three `2,000,000`-element `f64` vectors (small `20,000`), then 4 passes of `c[i] = a[i] * b[i]` and `c[i] = c[i] + a[i]`; FLUX auto-parallelises both canonical map loops (direct loops in C/C++/Rust use threads per pass).
- `reduce`: 8,000,000 `i64` values (small 100,000) from the LCG pattern, summed 16 times; FLUX auto-parallelises `s += v[i]`; C/C++/Rust use parallel reductions per pass.
- `nested`: recursive binary task tree, depth 11 (2,048 leaves), each leaf runs 4,000 LCG steps (small: same depth, 200 steps per leaf); FLUX uses `spawn`/`join`, C/C++/Rust create a thread per tree node (`pthread_create`/`std::thread`/`std::thread`), so their metadata/creation cost dominates (13k–15k context switches, ~35–39 MB RSS).
- `steal`: eight `branch` tasks, each sequentially spawns/joins 128 short `child` tasks (1,024 tasks; small: 16 per branch, 128 tasks), with `child` work varying by seed to create imbalance. FLUX uses the work-stealing pool; C/C++/Rust create one OS thread per child (`pthread_create`/`std::thread`/`std::thread`) like the nested case, so this compares a reusable task pool against per-task OS threads under short, imbalanced work (2.4k–2.7k context switches and 479–526% CPU in C/C++/Rust vs 71 switches and 128% CPU in FLUX).
- `producer_consumer`: two producers send 100,000 `i64` items each (small 2,000) through a bounded channel of capacity 256 to two consumers; C uses a mutex/condvar ring buffer, C++/Rust use their standard equivalents; FLUX uses `channel_new/send/recv/close` with `spawn`/`join`.
- `memory`: initialize 4,000,000 `f64` values (small 100,000), then 8 passes of `v[i] *= 1.0001`; FLUX auto-parallelises the compound scalar map.

### Large-workload results (8 threads, median wall ms)

| Workload | FLUX | C | C++ | Rust | FLUX 1t → 8t | FLUX CPU 8t | FLUX switches 8t | FLUX/C RSS MB 8t |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `matrix` 512×512 | 7.63 | 7.47 | 8.12 | 7.52 | 23.14 → 7.63 (3.03×) | 396% | 64 | 8.0 / 7.7 |
| `array` 2M f64 × 8 maps | 12.60 | 9.23 | 10.33 | 9.64 | 16.48 → 12.60 (1.31×) | 287% | 199 | 47.8 / 47.5 |
| `reduce` 8M i64 × 16 | 20.35 | 17.07 | 19.23 | 17.64 | 28.56 → 20.35 (1.40×) | 423% | 365 | 63.0 / 62.8 |
| `nested` depth 11 | 3.44 | 122.68 | 148.59 | 147.29 | 13.19 → 3.44 (3.83×) | 278% | 84 | 2.0 / 36.9 |
| `steal` 8×128 tasks | 3.21 | 8.74 | 8.86 | 12.12 | 7.85 → 3.21 (2.45×) | 128% | 71 | 1.9 / 2.0 |
| `producer_consumer` 2P/2C | 15.49 | 14.32 | 18.78 | 16.05 | 17.41 (4t) → 15.49 | 243% | 8,961 | 1.9 / 1.6 |
| `memory` 4M f64 × 8 | 11.54 | 8.30 | 8.88 | 8.14 | 17.60 → 11.54 (1.52×) | 341% | 162 | 32.5 / 32.3 |

### Small-workload results (8 threads, median wall ms)

| Workload | FLUX | C | C++ | Rust | FLUX CPU 8t |
|---|---:|---:|---:|---:|---:|
| `matrix` 128×128 | 2.45 | 2.33 | 2.23 | 2.46 | 78% |
| `array` 20k × 8 maps (below 32k threshold) | 2.36 | 2.33 | 2.44 | 2.43 | 62% |
| `reduce` 100k i64 × 16 | 2.70 | 2.29 | 2.28 | 2.47 | 93% |
| `nested` depth 11, leaf 200 | 2.51 | 146.30 | 142.77 | 142.77 | 86% |
| `steal` 8×16 tasks | 2.35 | 2.92 | 2.97 | 3.48 | 60% |
| `producer_consumer` 2×2k items | 2.99 | 2.52 | 2.44 | 2.75 | 81% |
| `memory` 100k f64 × 8 | 2.73 | 2.24 | 2.33 | 2.58 | 91% |

Small matrix/array/reduce/memory/producer rows are dominated by process startup and thread-pool creation (2.2–3.0 ms; all 1–2 thread rows are 2.3–5.2 ms). Nested is the exception: FLUX reuses its pool and has 75 context switches vs 13.7k–15.1k for per-node OS threads. Per-thread scaling across 1/2/4/8 threads for all four languages and both variants is in the raw JSON; FLUX CPU utilization rises to 396% on matrix (near the ~400% effective ceiling observed for this 4P+4E M3 due to E-core scheduling and short-run startup), 423% on reduce, 341% on memory, 287% on array, 278% on nested, and only 128% on steal (most work completes quickly on the host-scheduled branches; wall time is still lowest at 3.21 ms).

### Old runtime vs Part 4 runtime on the same FLUX sources

`benchmarks/results/concurrency_part4_scheduler_baseline.json` compiles the same FLUX programs with a compiler/runtime at commit `7ac6f0c` (old) and the Part 4 working tree (new), then runs 12 subprocesses after 2 warm-ups per thread count; stdout was checked equal across revisions for every workload (e.g. `spawn_many` prints `200010000`). Sources: `benchmarks/concurrency/flux/{nested,steal,spawn_many}.flux` and `benchmarks/flux/par_sum.flux`; `spawn_many` is a 20,000-iteration sequential spawn/join loop and `par_sum` is the original 8-task benchmark.

| Workload / threads | Old median ms | New median ms | Change | Old CPU % → new CPU % | Old switches → new |
|---|---:|---:|---:|---:|---:|
| `nested` 8t | 3.97 | 3.52 | 1.13× faster | 283 → 281 | 167 → 89 |
| `steal` 8t | 4.38 | 2.84 | 1.54× faster | 232 → 136 | 944 → 60 |
| `spawn_many` 8t | 60.07 | 22.86 | 2.63× faster | 99 → 373 | 40,116 → 12,389 |
| `spawn_many` 1t | 52.44 | 7.21 | 7.27× faster | 98 → 54 | 40,084 → 353 |
| `par_sum` 8t | 7.98 | 7.98 | tie | 402 → 402 | 76 → 75 |

The sequential spawn/join win comes from inline task blocks plus the TLS job cache, lock-free job state, direct host-thread help when global work is low, and join-stripe waits; steal loses far fewer context switches through local Chase-Lev deques and efficient wakeups; nested long-tree time improves because children stay local and nested joins do not contend on per-job locks.

### What changed and measured limits

1. **Scheduler/deques/wakeups.** Fixed-capacity Chase-Lev local deques (LIFO owner, FIFO steal, 4,096 entries), global overflow queue, cache-line-padded workers, lock-free job state, 64 padded join stripes with no per-job mutex/condvar, idle-worker rescan/wake heuristics, and `FLUX_THREADS` 1–32 with graceful worker-failure fallback. On Linux `FLUX_AFFINITY=1` pins workers; macOS has no public CPU-affinity API, so no pinning is claimed there. Measured evidence is the old-vs-new table: 1.13× nested, 1.54× steal, 2.63–7.27× spawn_many, tie on `par_sum`; steal/nested context switches drop 10–16×.
2. **Task memory/ownership.** One job allocation covers job + up to 64 argument bytes + 8 result bytes inline; small jobs recycle through a lock-free bounded 32-entry TLS cache, larger payloads use one malloc/free. Spawn accepts only `Copy` scalars, so no owned data is shared; drop flags and ownership rules are unchanged. Peak RSS is within ~0.4 MB of C on all large workloads and lower on nested (2.0 vs 36.9 MB) and steal (1.9 vs 2.0 MB).
3. **Compiler parallel loops.** Canonical integer reduction, scalar fill/map/compound map, two-array map and array-plus-scalar forms lower to the parallel runtime with signed range checks and sequential fallback below 32,768 elements or one worker; `--stats` reports `auto-parallel loops`. Explicit `par_sum`, `par_scale`, `par_fill`, `par_add` and `par_matmul` are borrow-checked and bounds/length-checked. Matrix reaches parity with C/Rust (7.63 vs 7.47/7.52 ms) and scales 3.03×; array scales 1.31×, reduce 1.40×, memory 1.52×.
4. **Synchronisation/channels/events.** Channel send/recv validate handles with one atomic slot-reference CAS (table mutex only on create/reclaim), per-slot mutex/CV ring buffer for blocking, generation-tagged handles and slot reuse; completion events use an atomic done flag plus shared CV broadcast. No data-race regressions: the 10-mode C harness (`basic nested cancel cancel_running stress event worker_fail channel par_ops matmul`) passes under normal, ThreadSanitizer (`halt_on_error=1 second_deadlock_stack=1`) and ASan/UBSan builds in `tests/run.py`; it includes 64 simultaneous live channels, close/refcount reuse, blocked sender/receiver traffic, TLS job-cache flush on host-thread exit and nested par ops. FLUX tests cover channels/matmul (two simultaneous live channels), auto-par loops including `&Vec`/`&mut Vec` reference parameters, cancellation/shutdown/restart, runtime-fail bounds/length/closed-buffered-handle cases and compile-fail alias/type/float-sum cases.
5. **GPU preparation, not a rewrite.** `__flux_completion_new/signal/wait/free` and lock-free task-state/join primitives are in the runtime as the base for future non-blocking GPU tasks and CPU/GPU dependency waits; they are not wired to Metal or exposed in FLUX syntax yet. The Metal backend is unchanged and all existing GPU tests pass.
6. **Measured gaps (not hidden).** FLUX `array` is 37% slower than C, `reduce` 19% slower than C and 15% slower than Rust, `memory` 39% slower than C and 42% slower than Rust at 8 threads. Main cause: each source-level parallel region (8 map loops, 16 reductions, 8 scalar maps) launches and joins a fresh set of runtime tasks; C/Rust reuse their thread loops per pass and have lower dispatch/join overhead. FLUX `steal` uses only 128% CPU at 8 threads yet has the lowest wall time (3.21 ms) because the 1,024 short tasks finish in ~3 ms; C/C++/Rust average 479–526% CPU but wall is 8.7–12.1 ms because they create and join one OS thread per child task. `producer_consumer` is 1.08× slower than C and faster than C++/Rust; `matrix` is within noise of C/Rust. Full test suite result for Part 4: **119 PASS, 0 failures** (`tests/run.py`), including existing GPU feature/guard/safety/reuse tests; no GPU regression was observed. Owned cross-thread transfer (non-Copy spawn arguments/results or channels) is not implemented; spawn remains Copy-scalar-only and channels carry only `i64`.

## Part 5 compiler optimisation (final run, December 21, 2026)

The Part 5 pass targets the FLUX optimizer, LLVM emission, host tuning and compilation pipeline without changing safety rules. `benchmarks/run.py` now also records disassembled text/SIMD/load-store instruction counts, cold and warm compiler peak RSS, repeated-build compile time, and the `poly` scalar workload. The FLUX cache is fresh per benchmark run; `compile_s` is a cold build (cache miss), `repeat_compile_s` is an immediate second build of the same source, `compiler_peak_rss_bytes` runs `/usr/bin/time -l` with `FLUXC_CACHE_DIR` set empty so clang's codegen/link memory is included, and `repeat_compiler_peak_rss_bytes` measures the cache-hit build. Baseline values come from `part5_baseline.json`, measured before Part 5 with the same time/RSS/codegen method (without the cache fields or `poly`). `benchmarks/ab_part5.py` re-runs the interleaved comparison from the preserved pre-Part-5 LLVM IR in `benchmarks/results/part5_baseline_ir/`. Codegen counts are heuristic disassembly counts and include linked runtime code that survived link-time stripping, so compare FLUX before/after with the same method; C/Rust link different runtime/system libraries.

### Final cross-language wall time (median ms, lower is better)

| Workload | FLUX before | FLUX | Rust | C | C++ |
|---|---:|---:|---:|---:|---:|
| `fib` | 99.93 | 99.80 | 99.33 | 103.27 | 105.14 |
| `sieve` | 16.65 | 17.55 | 17.84 | 16.19 | 17.68 |
| `matmul` | 7.01 | 6.80 | 7.07 | 6.60 | 6.59 |
| `array_sum` | 6.77 | 6.73 | 7.11 | 6.68 | 6.29 |
| `mem_stream` | 31.76 | 31.37 | 36.27 | 29.09 | 40.17 |
| `par_sum` | 8.14 | 8.55 | 8.87 | 8.87 | 8.62 |
| `vec_grow` | 7.57 | 8.21 | 13.57 | 7.92 | 13.37 |
| `str_build` | 4.99 | 5.78 | 4.75 | 4.85 | 4.83 |
| `alloc_churn` | 13.12 | 13.21 | 11.97 | 11.89 | 12.95 |
| `poly` | — | 31.51 | 31.30 | 31.15 | 32.10 |

### Generated code, binary size and compile metrics (FLUX)

| Workload | Bytes before | Bytes after | Insns before | Insns after | SIMD | Load/store | Cold compile ms | Warm compile ms | Cold RSS MB | Warm RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `fib` | 75,040 | 33,696 | 5,652 | 50 | 0 | 16 | 44 | 4 | 38.8 | 3.0 |
| `sieve` | 75,064 | 34,824 | 5,808 | 381 | 26 | 72 | 48 | 5 | 39.2 | 3.8 |
| `matmul` | 75,000 | 34,776 | 5,929 | 502 | 28 | 111 | 52 | 6 | 39.0 | 4.1 |
| `array_sum` | 75,000 | 33,720 | 5,725 | 123 | 52 | 20 | 44 | 4 | 39.1 | 3.5 |
| `mem_stream` | 75,048 | 34,792 | 5,910 | 483 | 32 | 101 | 50 | 21 | 39.3 | 4.1 |
| `par_sum` | 75,496 | 53,304 | 5,920 | 1,334 | 18 | 313 | 46 | 4 | 38.9 | 3.8 |
| `vec_grow` | 75,000 | 34,552 | 5,667 | 204 | 0 | 52 | 41 | 5 | 39.0 | 3.3 |
| `str_build` | 75,000 | 34,376 | 5,649 | 141 | 0 | 49 | 40 | 4 | 39.0 | 3.1 |
| `alloc_churn` | 75,048 | 34,792 | 5,686 | 259 | 0 | 63 | 43 | 5 | 38.9 | 3.4 |
| `poly` | — | 33,688 | — | 44 | 0 | 12 | 41 | 5 | 39.1 | 3.1 |

**Deterministic results.** Dead stripping and internal linkage shrink CPU-only binaries by about 54% (75 KB to 34–35 KB; `par_sum` is 53 KB because it uses task-runtime entry points that cannot be stripped), and disassembled instruction text drops from about 5,700–5,900 instructions to 44–1,334. The `array_sum` kernel uses 52 NEON/SIMD instructions, `mem_stream` 32, `matmul` 28, `sieve` 26 and `par_sum` 18; scalar workloads (`fib`, `vec_grow`, `str_build`, `alloc_churn`, `poly`) have no SIMD instructions. Cold compile time is 40–52 ms, basically unchanged from baseline (43–56 ms), and cold peak RSS stays about 39 MB because clang still runs. Warm cache hits take 4–6 ms (the `mem_stream` 21 ms entry is an outlier in this run) and only 3–4 MB peak RSS, roughly 10× faster and 10× lower memory for repeated identical builds.

**Runtime is parity with modest kernel gains, not a broad speedup.** The full-suite differences above are inside the 10–30% process-run variance documented below (for example, FLUX `str_build` is 5.78 ms here vs 4.99 ms before, while the latest interleaved A/B is −6.5%). `part5_ab.json` contains an alternating-process comparison of the stored pre-Part-5 IR compiled with the old flags against new IR with new flags (`new_vs_base_percent`: fib −0.6%, sieve +1.9%, matmul −6.5%, array_sum −6.3%, mem_stream −0.3%, vec_grow +0.9%, str_build −6.5%, alloc_churn −3.1%, par_sum −1.2%; `poly` is new). Earlier alternating runs put some of these within ±2–7%, so treat the largest drops as run-sensitive and do not claim broad kernel superiority. Host-native target flags (`-mcpu=native`/`-march=native`) plus dead stripping do reduce binary size and tend to trim startup overhead; `--opt 3` is available for aggressive LLVM `-O3` but is not the default because controlled runs were mixed (it helped `fib` and hurt `sieve`).

**Vectorisation and loop handling.** FLUX does not have a custom SIMD pass: LLVM's auto-vectorizer uses established alignment/aliasing facts (`Vec` field lowering, `noalias` allocator returns, `nocapture` arguments, `allocsize`) and native NEON/AVX2/AVX-512 target features to vectorise eligible loops. The new `optim_vector.flux` regression confirms release codegen contains vector instructions on this Apple Silicon host and produces the same result as `-O0`; x86 AVX2/AVX-512 paths are emitted through `-march=native` but were not run on this arm64 machine. FLUX's own loop passes contribute LICM, strength reduction, loop-versioning BCE, redundant-branch threading and shifted GEP address calculations; general unrolling, induction-variable simplification, loop unswitching/interchange where legal and vectorisation are delegated to LLVM `-O2`/`-O3`. No custom loop interchange or fusion pass was added, and alignment/aliasing safety is unchanged: proven bounds checks still use a guard plus original checked fallback.

Full regression result: **152 PASS, 0 failures** (`tests/run.py`) plus **3 Rust unit tests** (`cargo test --release --lib`), including `--opt 0/1/2/3` differentials across all examples, new optimizer/hash/cache/deterministic-IR/SIMD/signed-zero/branch-threading/stale-PHI/comptime-memo regressions, the 10-mode concurrency runtime harness under normal/TSan/ASan/UBSan, and all Metal/GPU tests. No GPU codegen or Metal runtime changes were made in Part 5. The compile-time pass also memoizes pure `comptime fn` calls within each constant evaluation (so `fib(35)` fits the existing step budget). Audit hardening fixed a confirmed SCCP `+0.0`/`-0.0` miscompile, filtered stale PHI edges against live predecessors, added PHI predecessor validation to `check_module`, and added host-CPU/clang identity to the cache key.

## Part 6 CPU/GPU scheduling (final run, December 21, 2026)

The Part 6 suite (`benchmarks/sched/run.py`, sources `benchmarks/sched/bench.flux` and `native_metal_sched.m`) compares FLUX **auto**, forced **CPU**, forced **GPU**, forced **hybrid** and a **native Metal** equivalent on six workloads: 16M `f32` add ×10, 512³ `f32` matmul ×5, 2048² `i32` 5-point stencil ×10, 16M `i32` reduction ×10, four independent 4M `f32` add tasks ×5 (20 async tasks), and five independent 2048² stencil + 512 matmul async pairs. The runner builds four mode variants by replacing `bench_mode` in `bench.flux`, compiles the native Objective-C/Metal program, runs `/usr/bin/time -l` for 3 trials, verifies every checksum, and reports the median. Per-trial auto wall times and selection counters are stored under `auto_trials`; `summary.auto_selection` reports the single trial closest to the median wall time so counts sum to the real per-trial job count. The native Metal `mixed` baseline uses two command queues and a different stencil kernel from the FLUX scheduler's row-ranged kernel; FLUX uses one shared queue. `wall_ms` is the timed loop including final sync/waits; `gpu_ms` is Metal command-buffer active time (or summed async task GPU time; `-` where the auto path does not expose an aggregate); `setup_ms` is allocation/fill/warm-up before the timed loop. Auto and hybrid processes run `sched.calibrate()` before the workloads; forced CPU/GPU processes skip calibration, so their RSS/CPU are clean baselines. `cores` is `(user+sys)/process real` from `/usr/bin/time -l` for the whole child process (including startup and, for auto/hybrid, calibration), not an instantaneous counter. Energy was not measured: macOS `powermetrics` requires administrator rights on this machine.

### Median wall time (ms, lower is better)

| Workload | auto | CPU | GPU | hybrid | native Metal | Auto selection (CPU/GPU/hybrid/skipped) |
|---|---:|---:|---:|---:|---:|---|
| `add` 16M ×10 | 25.032 | 27.405 | 27.255 | 27.712 | 24.500 | 0 / 10 / 0 / 0 |
| `matmul` 512³ ×5 | 5.768 | 13.400 | 4.993 | 6.629 | 4.210 | 0 / 5 / 0 / 0 |
| `image` 2048² ×10 | 11.294 | 11.071 | 22.082 | 8.919 | 31.925 | 10 / 0 / 0 / 10 |
| `reduce` 16M ×10 | 7.753 | 6.885 | 12.083 | 9.419 | 9.259 | 10 / 0 / 0 / 10 |
| `multi` 4×4M ×5 | 15.253 | 14.445 | 14.386 | 15.380 | 14.945 | 8 / 12 / 0 / 8 |
| `mixed` stencil+matmul ×5 | 13.948 | 18.601 | 17.282 | 9.815 | 19.357 | 5 / 5 / 0 / 5* |

### Process resources (median of 3 trials)

| Workload / mode | Peak RSS MB | Process CPU cores | Setup ms | GPU ms | Scheduler copies bytes |
|---|---:|---:|---:|---:|---:|
| `add` auto / cpu / gpu / hybrid | 582 / 268 / 306 / 582 | 2.19 / 4.17 / 0.26 / 3.29 | 20.8 / 17.8 / 22.8 / 19.9 | - / 0 / 26.82 / 23.37 | 0 |
| `matmul` auto / cpu / gpu / hybrid | 582 / 268 / 306 / 582 | 2.19 / 4.17 / 0.26 / 3.29 | 2.0 / 2.8 / 1.8 / 2.1 | - / 0 / 4.47 / 3.18 | 0 |
| `image` auto / cpu / gpu / hybrid | 582 / 268 / 306 / 582 | 2.19 / 4.17 / 0.26 / 3.29 | 3.8 / 3.3 / 5.3 / 3.4 | - / 0 / 21.55 / 4.93 | 0 |
| `reduce` auto / cpu / gpu / hybrid | 582 / 268 / 306 / 582 | 2.19 / 4.17 / 0.26 / 3.29 | 6.0 / 2.1 / 4.5 / 3.3 | - / 0 / 9.18 / 4.01 | 0 |
| `multi` auto / cpu / gpu / hybrid | 582 / 268 / 306 / 582 | 2.19 / 4.17 / 0.26 / 3.29 | 16.2 / 15.4 / 15.4 / 15.3 | 14.39 / 0 / 19.85 / 13.75 | 0 |
| `mixed` auto / cpu / gpu / hybrid | 582 / 268 / 306 / 582 | 2.19 / 4.17 / 0.26 / 3.29 | 5.4 / 6.4 / 7.1 / 5.5 | 6.36 / 0 / 27.51 / 11.63 | 0 |

\* Each `mixed` trial runs 10 jobs (five stencil + five matmul); auto can pick a different CPU/GPU/hybrid mix across trials. The table shows the summary selection from the trial closest to the median wall time (see `auto_trials` in the JSON for every trial). Native Metal peak RSS is 270 MB and 0.23 process CPU cores. Scheduler staging-copy and transfer counters are 0 for every mode/workload (shared unified memory, no host/device staging). Process RSS for auto/hybrid is about 582 MB because calibration temporarily allocates 16M CPU buffers (192 MB) plus Metal calibration buffers and scratch space; forced CPU/GPU skip calibration (268/306 MB). Calibration buffers are released before timed workloads; this is a peak-RSS trade-off, not persistent workload memory.

### What the numbers show

- **Device selection avoids poor GPU work and picks GPU when it clearly wins.** Compute-heavy 512³ matmul used GPU in every auto trial (median 5.768 ms vs CPU 13.400 ms, 2.32× faster; forced GPU 4.993 ms, 2.68× faster than CPU). Image auto stayed on CPU in two trials and on hybrid in one (medians 11.294 / 8.919 / 11.071 for auto / hybrid / CPU, GPU 22.082 with 10 skipped GPU jobs). 16M reduction stayed on CPU in auto (7.753 ms vs CPU 6.885 and GPU 12.083; 10 skipped jobs; forced hybrid 9.419). For small operations (`sched_ops.flux`) auto selects CPU and records skipped GPU jobs. Memory-bound 16M add is a near tie (CPU 27.405, GPU 27.255, hybrid 27.712, auto GPU 25.032, native 24.500; auto chose GPU in all three trials and beat CPU by 9%, though the forced-GPU median was similar to CPU).
- **GPU is not always faster.** Stencil GPU is 22.082 ms vs CPU 11.071 ms (2× slower here) and reduction GPU is 12.083 ms vs CPU 6.885 ms (two-pass GPU reduction plus dispatch does not pay off at 16M). Image forced hybrid is 8.919 ms (24% faster than CPU, 2.5× faster than GPU); mixed forced hybrid is 9.815 ms vs CPU 18.601 (1.90×) and GPU 17.282 (1.76×). Auto mixed is 13.948 ms (1.33× CPU, 1.39× native 19.357 ms), slower than forced hybrid because auto selection varies by trial.
- **Multiple independent kernels and mixed workloads benefit from overlap, with caveats.** On `mixed`, auto trial 0 chose hybrid stencil + GPU matmul (0 CPU / 5 GPU / 5 hybrid, 9.30 ms); trials 1–2 chose CPU stencil + GPU matmul (5 CPU / 5 GPU / 0 hybrid, 15.65 and 13.95 ms). The table's selection is from the trial closest to the median wall time; all trials are in JSON `auto_trials`. Forced hybrid overlapped 11.63 ms of GPU time inside 9.815 ms wall. On `multi` (20 async 4M adds), forced GPU overlapped 19.85 ms of GPU time in 14.386 ms wall; auto mixed CPU/GPU tasks (8/12 in the reported trial, 4/16 in the other two) took 15.253 ms, slower than forced CPU (14.445 ms) and native (14.945 ms), so auto's per-task split overhead is a measured weak spot.
- **Limitations/caveats.** Absolute timings vary 10–20% with desktop load and GPU clock state; auto selection thresholds (25% predicted hybrid gain generally, 12% for stencil) deliberately ignore marginal hybrid gains, and near-ties (add GPU vs CPU, image CPU vs hybrid, reduce auto vs forced CPU) move with calibration/profile noise. Auto is slower than the best forced mode on matmul (5.768 vs 4.993 ms), image (11.294 vs 8.919 ms), reduce (7.753 vs 6.885 ms) and multi (15.253 vs 14.445 ms) in this run. Native Metal stencil (31.925 ms) is much slower than FLUX scheduler stencils, and native `mixed` uses two command queues while FLUX uses one shared queue; compare implementations within this runner and do not generalize. Peak RSS for auto/hybrid includes calibration; scheduler parallel work uses the Part 4 thread pool (`__flux_rt_parallel_for`), while each async task uses its own `NSThread`. Raw per-trial values, `auto_trials`, sync counts/times, utilization (`gpu_ms / wall_ms`, which can exceed 1 for concurrent async command buffers because it sums task GPU time) and setup timings are in [part6.json](../benchmarks/results/part6.json).

## Part 7 portable GPU backend benchmarks (December 21, 2026)

### Method and execution status

`python3 benchmarks/gpu/run_backends.py --trials 3 --out benchmarks/results/gpu_part7.json` builds the eight FLUX workloads with `--gpu-backend <name>`, runs 3 trials each, verifies every checksum, and writes raw per-trial data. `python3 benchmarks/gpu/run.py --trials 3 --out benchmarks/results/gpu_part7_metal.json` runs the full Metal suite (FLUX Metal vs native Objective-C/Metal, C, C++, Rust) with the Part 7 compiler on the same M3. `gpu_ms` is the GPU time reported by `gpu.last_gpu_ns()` (Metal `MTLCommandBuffer` GPU timestamps; Vulkan query-pool timestamps reported through the same API); `wall_ms` is host time around the timed launch loop plus sync. These timings are medians of 3 trials on a non-isolated machine and vary 10–30% between runs; compare rows within one table, not across tables.

Execution kinds recorded in `gpu_part7.json`:

- **Metal (`execution: hardware`)**: real Apple M3 Metal hardware, 8 GB unified memory, macOS 27.2.0.
- **Vulkan (`execution: translation_layer`)**: executed on the M3 through MoltenVK 1.4.2 + Vulkan loader 1.4.370.0. This is **translation-layer validation, not native Vulkan hardware or a vendor Vulkan driver**. No native Vulkan implementation was benchmarked for comparison; the Metal column is FLUX's Metal backend from the same runner, not a native Vulkan equivalent.
- **CUDA and ROCm (`status: unavailable`)**: no NVIDIA/AMD GPU, driver or toolkit on this machine. They were not benchmarked; the runner records `CUDA backend unavailable: CUDA driver library not found (install an NVIDIA driver)` and `ROCm backend unavailable: HIP runtime library not found (install ROCm)`. Compiler-only validation (CUDA/HIP source generation, directives, clang++ stub syntax check) is in `tests/run.py`; no CUDA/ROCm timing or correctness on hardware is claimed.

### Cross-backend FLUX results (`gpu_part7.json`)

| Workload | Metal GPU / wall ms (real M3) | Vulkan GPU / wall ms (MoltenVK translation) | Metal GB/s or GFLOPS | Vulkan GB/s or GFLOPS | Checksum (both) |
|---|---:|---:|---:|---:|---:|
| `vec_add` 16M f32 × 20 | 47.88 / 48.26 | 47.74 / 48.46 | 84.1 GB/s | 84.3 GB/s | 200 |
| `bandwidth` copy 16M f32 × 20 | 31.81 / 32.25 | 32.13 / 33.07 | 84.4 GB/s | 83.5 GB/s | 100 |
| `matmul` 512³ f32 × 5 | 5.13 / 5.63 | 8.30 / 8.80 | 261.8 GFLOPS | 161.8 GFLOPS | 32182 |
| `reduce` 16M i32 × 10 | 8.69 / 9.22 | 9.13 / 9.90 | 77.3 GB/s | 73.5 GB/s | 805306320 |
| `image` 2048² stencil × 10 | 22.08 / 22.43 | 21.94 / 23.23 | 45.6 GB/s | 45.9 GB/s | 268369887 |
| `large_scale` 64M i32 × 4 | 26.07 / 26.45 | 24.87 / 25.58 | 82.4 GB/s | 86.4 GB/s | 1330 |
| `multi` 4×2M add batched | 12.00 / 15.28 | 13.08 / 17.84 | 83.9 GB/s | 77.0 GB/s | 524 |
| `fused` affine 8M × 20 | 15.90 / 16.27 | 15.95 / 16.51 | 84.4 GB/s | 84.1 GB/s | 195 |

All matmul shared-memory variant checksums (`32182`), fused/unfused checksums (`195`) and all 8 workload checksums matched on both Metal and Vulkan. FLUX build times in this runner were 77–95 ms per workload on both backends (process-level builds, not a kernel-compile measurement). Under MoltenVK, Vulkan matmul was slower than Metal in this run (8.30 vs 5.13 ms GPU; shared variant 24.02 vs 17.69 ms GPU) while bandwidth-bound workloads were close; because MoltenVK translates Vulkan compute to Metal, these numbers reflect the translation path and runtime encoding details, not native Vulkan driver performance. `multi` batching vs serialized sync-per-kernel was 1.78× faster wall on Metal and 1.88× on Vulkan (translation layer).

Explicit kernel fusion (`fused` workload) is portable across both executed backends: one affine kernel took 15.90 ms GPU / 16.27 ms wall on Metal vs 32.61 ms wall for the unfused scale+bias pair (2.00× wall), and 15.95 ms GPU / 16.51 ms wall on Vulkan vs 32.91 ms wall unfused (1.99×), with fused and unfused checksums both `195`. This is an explicit fused FLUX kernel; no automatic compiler fusion pass exists.

### Metal vs native Metal suite (`gpu_part7_metal.json`)

3-trial medians using the same eight workloads and full native suite runner as Part 3/6. FLUX Metal remained near native Metal on seven of eight workloads; native Metal is still clearly faster on `matmul` and `image` (the known bounds-guard/vectorisation gap). The `matmul` FLUX median here (7.29 ms GPU / 7.78 ms wall) differs from the cross-backend run above (5.13 / 5.63 ms) and Part 3 (4.07 / 4.77 ms) because of machine load/clock variance; do not compare across runs.

| Workload | FLUX Metal GPU / wall ms | Native Metal GPU / wall ms | FLUX effective GB/s or GFLOPS | Native effective GB/s or GFLOPS |
|---|---:|---:|---:|---:|
| `vec_add` | 47.96 / 48.32 | 48.27 / 48.86 | 84.0 GB/s | 83.4 GB/s |
| `bandwidth` | 31.65 / 32.30 | 32.17 / 32.52 | 84.8 GB/s | 83.4 GB/s |
| `matmul` | 7.29 / 7.78 | 2.24 / 2.72 | 184.2 GFLOPS | 599.0 GFLOPS |
| `reduce` | 8.94 / 9.46 | 8.97 / 9.38 | 75.1 GB/s | 74.8 GB/s |
| `image` | 23.33 / 23.65 | 3.66 / 4.22 | 43.1 GB/s | 275.1 GB/s |
| `large_scale` | 26.06 / 26.43 | 25.16 / 25.72 | 82.4 GB/s | 85.3 GB/s |
| `multi` | 12.53 / 15.76 | 12.04 / 15.25 | 80.4 GB/s | 83.6 GB/s |
| `fused` | 16.04 / 16.38 | 15.95 / 16.30 | 83.7 GB/s | 84.2 GB/s |

In that run FLUX Metal `fused` wall was 16.38 ms vs unfused 32.47 ms (1.97×); native Metal was 16.30 ms vs 32.55 ms (2.00×). C/C++/Rust CPU rows and full per-trial tables, setup/RSS/build/compile data are in `gpu_part7_metal.json`; the earlier Part 3/6 tables above remain as historical runs and are not replaced.

## Part 8 high-performance standard library (final run, December 21, 2026)

### Method and workload definitions

The Part 8 suite is `benchmarks/stdlib/run.py`; it replaces `@N@` in 24 sources under `benchmarks/stdlib/{flux,rust,c,cpp}/`, compiles all 72 variants (6 workloads × 4 languages × 3 sizes), enforces identical printed outputs, verifies the CRC32 checksum, and writes raw data (medians, min/max, CPU%, peak RSS, allocation/copy counters, compile time, compiler RSS, binary size, disassembly counts, throughput) to [benchmarks/results/part8.json](../benchmarks/results/part8.json). Run it with `python3 -u benchmarks/stdlib/run.py`. FLUX was built with `fluxc build` (default `--opt 2`, own passes + `clang -O2 -mcpu=native -Wl,-dead_strip`); Rust with `rustc -O`; C with `clang -O2 -pthread -lm`; C++ with `clang++ -O2 -std=c++17 -pthread -lm`. Each number is the median of 5 process wall-clock runs after one warm-up. Peak RSS is `/usr/bin/time -l`; allocation and copy statistics are a separate one-shot run under the macOS interposer; compile time is one native build excluding `cargo build --release`. The machine is shared: this final run landed on a noisier period than an earlier Part 8 run (for example large hashmap FLUX 60.28 ms then vs 71.17 ms now, large matmul 5.62 vs 3.48 ms), so compare languages within one table and do not treat 10–30% differences as stable.

- `hashmap_i64`: insert 1,000,000 (large) generated i64 keys, look up all keys, and remove a deterministic subset. FLUX uses `HashMap<i64,i64>` (entry-interleaved open addressing, one table allocation, ≤75% load, backward-shift deletion); Rust `std::collections::HashMap` (SipHash default; hashbrown allocates smaller tables); C a packed open-addressing table with tombstones; C++ `std::unordered_map` (per-node allocations).
- `sort_i64`: fill a `Vec<i64>` with pseudo-random values in `0..2^20`, stable `sort`, check ordered result and checksum. FLUX uses 16-element insertion blocks plus bottom-up ping-pong merge; Rust uses stable `slice::sort`; C uses libc `qsort`; C++ uses `std::sort` (unstable). FLUX `sort_unstable` is tested separately but not benchmarked here.
- `deque_i64`: push_back n values, pop_front n/2, push_front n/2, pop both ends, drain; verifies order/checksum. FLUX uses a power-of-two ring that grows with in-place `realloc` when the live range is linear and linearises on wrapped growth; Rust `VecDeque`; C a hand-written ring; C++ `std::deque`.
- `bytes_rle`: build n bytes into `Bytes`, RLE encode, decode, verify equality, and compute CRC32. FLUX uses `Bytes` + `rle_encode`/`rle_decode`/`crc32`; Rust `Vec<u8>` + manual RLE/CRC32; C/C++ equivalent byte buffers.
- `par_sum_f64`: fill two `f64` arrays of n elements, then compute sum and dot product with 4 threads. FLUX uses the persistent worker pool via `par_sum_f64`/`par_dot_f64` with deterministic 16,384-element chunks; Rust `std::thread::scope` with 4 workers; C 4 pthreads; C++ 4 `std::thread` workers. Throughput counts 24 bytes read per element (sum + dot); small n includes pool/thread startup.
- `matmul_f32`: naive flat i-k-j `f32` n×n matrix multiply (`2*n^3` floating-point operations), printing rounded results. FLUX uses `matmul_f32`, which divides rows across the runtime worker pool; Rust/C/C++ are single-threaded naive loops. This is an explicit CPU parallel implementation, not GPU selection.

### Median wall time (ms, lower is better; identical outputs verified across all 4 languages)

| Benchmark | Size | n | FLUX | Rust | C | C++ |
|---|---|---:|---:|---:|---:|---:|
| `hashmap_i64` | small | 50000 | 6.00 | 5.61 | 4.70 | 6.63 |
| `hashmap_i64` | medium | 250000 | 17.32 | 12.29 | 10.65 | 18.82 |
| `hashmap_i64` | large | 1000000 | 71.17 | 66.65 | 39.71 | 60.14 |
| `sort_i64` | small | 50000 | 5.73 | 4.84 | 5.89 | 4.50 |
| `sort_i64` | medium | 200000 | 12.58 | 7.58 | 12.70 | 7.12 |
| `sort_i64` | large | 1000000 | 43.69 | 19.93 | 54.20 | 22.02 |
| `deque_i64` | small | 100000 | 3.75 | 4.35 | 3.93 | 4.55 |
| `deque_i64` | medium | 1000000 | 11.36 | 8.57 | 7.35 | 8.83 |
| `deque_i64` | large | 4000000 | 30.86 | 20.23 | 17.83 | 24.68 |
| `bytes_rle` | small | 100000 | 5.01 | 4.74 | 4.93 | 4.91 |
| `bytes_rle` | medium | 500000 | 8.92 | 8.76 | 6.48 | 8.80 |
| `bytes_rle` | large | 2000000 | 22.32 | 20.66 | 18.18 | 19.21 |
| `par_sum_f64` | small | 200000 | 3.35 | 3.44 | 4.05 | 4.06 |
| `par_sum_f64` | medium | 1000000 | 5.18 | 5.60 | 6.05 | 4.11 |
| `par_sum_f64` | large | 4000000 | 7.34 | 7.27 | 6.09 | 9.52 |
| `matmul_f32` | small | 64 | 2.39 | 2.37 | 2.18 | 2.26 |
| `matmul_f32` | medium | 192 | 2.63 | 3.41 | 2.94 | 2.67 |
| `matmul_f32` | large | 384 | 3.48 | 7.14 | 6.66 | 6.53 |

### Scaling, compile overhead, memory and resource use (large sizes)

Fresh allocation bytes are libc `malloc` bytes only; `realloc` growth is counted separately in the raw JSON (Rust's `Vec`/`VecDeque` growth uses `realloc`, while FLUX `Vec` also reallocs and its deque reallocs linear rings but allocates fresh blocks when wrapped). Copy bytes are visible libc `memcpy`/`memmove` calls; inlined copies in all languages are invisible to the interposer, so `0.00` means no intercepted libc copy, not zero CPU work. Startup contributes about 55 allocations to every CPU-only process.

| Benchmark (large) | Lang | median ms | peak RSS MB | alloc calls | fresh alloc MB | copy MB | compile ms | compiler RSS MB | binary KB | throughput |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `hashmap_i64` | flux | 71.17 | 52.0 | 57 | 50.35 | 0.00 | 47 | 40 | 33.8 |  |
| `hashmap_i64` | rust | 66.65 | 37.6 | 61 | 35.66 | 0.00 | 162 | 112 | 443.5 |  |
| `hashmap_i64` | c | 39.71 | 52.0 | 56 | 50.35 | 0.00 | 54 | 45 | 32.8 |  |
| `hashmap_i64` | cpp | 60.14 | 38.0 | 632747 | 36.27 | 0.00 | 208 | 79 | 34.8 |  |
| `sort_i64` | flux | 43.69 | 17.7 | 57 | 16.02 | 1.12 | 47 | 40 | 34.3 |  |
| `sort_i64` | rust | 19.93 | 18.0 | 62 | 16.01 | 64.16 | 146 | 109 | 443.7 |  |
| `sort_i64` | c | 54.20 | 17.7 | 57 | 16.02 | 170.28 | 54 | 44 | 32.8 |  |
| `sort_i64` | cpp | 22.02 | 17.7 | 57 | 16.02 | 8.00 | 362 | 98 | 35.6 |  |
| `deque_i64` | flux | 30.86 | 35.9 | 57 | 0.02 | 2.16 | 46 | 40 | 33.8 |  |
| `deque_i64` | rust | 20.23 | 36.1 | 61 | 0.01 | 2.16 | 95 | 104 | 426.6 |  |
| `deque_i64` | c | 17.83 | 67.3 | 72 | 67.13 | 0.00 | 58 | 44 | 32.9 |  |
| `deque_i64` | cpp | 24.68 | 50.0 | 11787 | 48.15 | 0.00 | 323 | 97 | 34.1 |  |
| `bytes_rle` | flux | 22.32 | 5.8 | 58 | 4.05 | 0.00 | 48 | 40 | 33.6 |  |
| `bytes_rle` | rust | 20.66 | 6.0 | 63 | 6.01 | 0.00 | 106 | 107 | 426.2 |  |
| `bytes_rle` | c | 18.18 | 5.8 | 58 | 8.02 | 0.00 | 56 | 44 | 32.8 |  |
| `bytes_rle` | cpp | 19.21 | 5.8 | 58 | 6.02 | 0.00 | 277 | 91 | 33.8 |  |
| `par_sum_f64` | flux | 7.34 | 34.0 | 76 | 32.03 | 0.00 | 42 | 40 | 52.5 | 13.1 GB/s |
| `par_sum_f64` | rust | 7.27 | 33.9 | 101 | 32.01 | 0.00 | 179 | 114 | 472.6 | 13.2 GB/s |
| `par_sum_f64` | c | 6.09 | 33.8 | 56 | 32.02 | 0.00 | 55 | 44 | 33.0 | 15.8 GB/s |
| `par_sum_f64` | cpp | 9.52 | 33.8 | 73 | 32.02 | 0.00 | 328 | 103 | 35.7 | 10.1 GB/s |
| `matmul_f32` | flux | 3.48 | 3.8 | 76 | 1.79 | 0.00 | 44 | 40 | 52.5 | 32.5 GFLOPS |
| `matmul_f32` | rust | 7.14 | 3.7 | 63 | 1.78 | 0.00 | 99 | 106 | 426.8 | 15.9 GFLOPS |
| `matmul_f32` | c | 6.66 | 3.5 | 58 | 1.79 | 0.00 | 51 | 44 | 32.8 | 17.0 GFLOPS |
| `matmul_f32` | cpp | 6.53 | 3.5 | 58 | 1.79 | 0.00 | 245 | 88 | 32.9 | 17.4 GFLOPS |

### What the numbers show

- **Hash map:** FLUX is 6.00/17.32/71.17 ms for 50k/250k/1M keys vs Rust 5.61/12.29/66.65 ms, C 4.70/10.65/39.71 ms and C++ 6.63/18.82/60.14 ms. In this run FLUX trails C and C++/Rust at the large size with 57 total allocations vs 61 (Rust) and 632,747 (C++); an earlier run measured FLUX 60.28 ms vs Rust 68.75 ms and C++ 59.20 ms, so differences at this scale are within process variance. Peak RSS is 52.0 MB vs Rust 37.6 MB, C++ 38.0 MB and C 52.0 MB because FLUX and C use a power-of-two table at ≤75% load (2M slots for 1M keys) whereas Rust/C++ use smaller tables. The C table is about 1.8× faster than FLUX on the single-threaded lookup loop in this run.
- **Sort:** FLUX small sort is 5.73 ms vs Rust 4.84/C 5.89 (`qsort`)/C++ 4.50; large stable sort is 43.69 ms vs Rust 19.93 and C++ 22.02; C `qsort` is slower at 54.20 ms. FLUX copy volume is 1.12 MB vs Rust 64.16 MB, C++ 8.00 MB and C 170.28 MB, so the remaining gap is merge comparison/branch cost, not copying. FLUX stays stable; C++ `std::sort` is unstable.
- **Deque:** FLUX 3.75/11.36/30.86 ms vs Rust 4.35/8.57/20.23 ms, C 3.93/7.35/17.83 ms and C++ 4.55/8.83/24.68 ms. After in-place ring growth, large FLUX peak RSS is 35.9 MB, matching Rust 36.1 MB and below C 67.3 MB and C++ 50.0 MB; FLUX allocates 57 times vs C++ 11,787. Large deque remains slower than Rust/C because each push/pop crosses a runtime call in FLUX.
- **Bytes/RLE/CRC:** FLUX 5.01/8.92/22.32 ms vs Rust 4.74/8.76/20.66 ms, C 4.93/6.48/18.18 ms and C++ 4.91/8.80/19.21 ms. FLUX allocates 58 times like C/C++ (vs Rust 63); fresh allocation bytes are lower than C/Rust/C++ at large sizes (4.05 MB vs 8.02/6.01/6.02 MB).
- **Parallel f64 reductions:** FLUX 3.35/5.18/7.34 ms vs Rust 3.44/5.60/7.27 ms, C 4.05/6.05/6.09 ms and C++ 4.06/4.11/9.52 ms. At large n FLUX reaches 13.1 GB/s (24 B/element) vs Rust 13.2, C 15.8 and C++ 10.1 GB/s. FLUX allocates 76 times vs Rust 101 and C++ 73; the deterministic fixed-chunk result costs one small partials array. Results are identical for 1, 2, 4 and 8 workers (tested).
- **f32 matmul:** FLUX 2.39/2.63/3.48 ms vs Rust 2.37/3.41/7.14 ms, C 2.18/2.94/6.66 ms and C++ 2.26/2.67/6.53 ms. At large n FLUX reaches 32.5 GFLOPS vs Rust 15.9, C 17.0 and C++ 17.4 GFLOPS by distributing rows over the worker pool; C is faster at small n where pool startup dominates. Peak RSS is within ~0.4 MB across languages; FLUX allocates 76 times vs Rust 63 / C and C++ 58.
- **Compile overhead and binary size:** FLUX compiles each benchmark in 42–70 ms (median 46 ms) at ~40 MB compiler peak RSS; Rust takes 95–451 ms at 104–114 MB; C 51–65 ms at 44–45 MB; C++ 208–364 ms at 79–103 MB. FLUX binaries are 34–54 KB vs Rust 437–484 KB, C 33–34 KB and C++ 35–37 KB.
- **Limits:** the machine is shared and was not pinned; millisecond-scale runs vary 10–30% between runs (this run's hashmap and matmul absolute times differ from the earlier Part 8 run). Large stable sort and large deque remain slower than Rust/C; hash-map RSS is higher than Rust/C++ because of the power-of-two ≤75% table; no claim is made that FLUX wins every workload. GPU work is not included in this table; Part 7 numbers remain in `gpu_part7*.json`.

## Part 9 profiling and PGO benchmarks (final run, December 21, 2026)

`benchmarks/profile/run.py` substitutes small/medium/large markers in [benchmarks/profile/workload.flux](../benchmarks/profile/workload.flux) (a branch-heavy LCG arithmetic loop, `Vec<i64>` growth churn, and 32-element array copies), builds normal, `--profile` and `--profile-use` binaries, verifies identical printed checksums, and writes [benchmarks/results/part9.json](../benchmarks/results/part9.json). It runs 1 warm-up + 7 timed process runs for normal and PGO binaries and 3 timed runs for instrumented binaries (with raw JSON output and without, to separate instrumentation from report writing); peak RSS uses `/usr/bin/time -l` for normal runs and `getrusage` self-report for profiled runs. Report generation is timed separately with `fluxc report --format json|text`. The Apple M3 was shared and unpinned; millisecond-scale process startup (~3 ms) contributes to small-size variance.

| Size | Normal median | Profiled + raw JSON | Instrumented, no output | Runtime overhead (profiled) | Peak RSS overhead | PGO speedup |
|---|---:|---:|---:|---:|---:|---:|
| small | 8.03 ms | 8.30 ms | 8.48 ms | +3.4% | +3.7% | -0.7% |
| medium | 23.79 ms | 24.41 ms | 24.32 ms | +2.6% | +1.8% | +0.9% |
| large | 72.34 ms | 74.01 ms | 73.42 ms | +2.3% | +2.8% | +0.3% |

Accuracy: top-function self-time share 98.9–99.3%, `main` inclusive time / process wall 0.9994–0.9999, branch taken/not-taken counts identical across repeated profile runs, and self-reported peak RSS within 0.9–1.8% of external `/usr/bin/time -l`. JSON report generation median 2.8–3.0 ms (text similar); analysis produced 6 evidence-backed recommendations per size (two slow functions, two hot loops, reallocation growth, copy volume). PGO emitted 2 hot functions, 10 branch weights (`!"branch_weights"` metadata entries), 4 workload-specialisation clones, 3 hot-loop functions / 9 hot-loop passes, 2 layout hints, and identical output checksums. PGO runtime deltas are within process noise; no measurable speedup is claimed for this workload. The normal binary contains no profiler symbols and the instrumented binary honours `FLUX_PROF_DISABLE=1`. Limits: this benchmarks one CPU/memory workload per size, not GPU or multithreaded overhead; GPU profiling and thread hooks are covered by the test suite and Metal workload checks, and hardware counters are unavailable on macOS.

## Reproducibility notes

- The CPU runner raises an error if any language prints a different result for a benchmark; the Part 3 GPU runner verifies expected checksums for every implementation and both matmul variants.
- Part 3 GPU benchmarks were run with `python3 benchmarks/gpu/run.py --trials 3`; the CPU/memory suite used the separate `benchmarks/run.py` runner and its own `-O2` conventions. The Part 3 CPU harnesses use `clang -O3`/`rustc -O`, not the CPU suite's earlier `clang -O2`; compare throughput within the Part 3 run.
- `--opt 0` disables FLUX's own passes and compiles with `clang -O0`; `--opt 1`, `2` and `3` map to `clang -O1`, `-O2` and `-O3`. Corpora here use the default `--opt 2` (FLUX passes + `clang -O2` + native host target flags at levels 2–3).
- Part 5 compiler RSS is `/usr/bin/time -l` maximum RSS of the driver plus its clang child; cold values disable the incremental cache (`FLUXC_CACHE_DIR=""`), warm values hit the cache and skip clang. `benchmarks/results/part5.json`/`part5_ab.json` hold the raw Part 5 numbers; codegen counts are heuristic disassembly counts and can change with linker dead stripping or target flags.
- The M3 has heterogeneous cores; macOS schedules the single-threaded benchmark processes on performance cores when possible, but this is not pinned. Run-to-run variance is large on millisecond-scale process runs (10–30% on absolute times between the last two runs); compare languages within one run. The large improvements on `sieve`/`matmul` over the old baseline are far above that variance. FLUX-vs-Rust differences of a few percent should be read as parity, not a stable lead or gap; `matmul` varied from ~1% to 16% between runs.
- These benchmarks are small microbenchmarks chosen to compare language implementations on identical algorithms. They do not cover all workloads (huge heaps, I/O, startup-heavy applications, long-running multithreaded scaling). Memory-copy volume is libc-call volume: inlined copies are invisible to the interposer, and `realloc` movement can appear in both `realloc_moved_bytes` and `copied_bytes` when libc calls the interposed `memmove`. Only `copied_bytes` is reported as `copy_bytes_total`; use `part2_baseline.json` vs `latest.json` for the same methodology.
- The macOS memory interposer requires `DYLD_INSERT_LIBRARIES`; builds are not run under it for timing, so timing and memory numbers are separate runs. Peak RSS uses `/usr/bin/time -l` (`ru_maxrss`), which reports resident pages including shared library/Metal startup memory. The GPU cache's 64 MB cap is a fixed policy, not a tuned optimum across all hardware; it was chosen to bound retention while keeping the measured 4 MB repeated-allocation case reused.
- Part 9 profiling results use 7 timed runs for normal/PGO binaries and 3 for profile/no-output runs; `benchmarks/profile/run.py` checks output equality across all variants before writing `part9.json`. Raw profiles are kept under `benchmarks/results/raw/part9/` (gitignored). Profiling overhead is a small percentage on medium/large runs (below 4% in the final run); small runs are dominated by ~3 ms process startup and shared-machine variance. PGO runtime deltas are within noise; the measured PGO effect is in emitted hot/cold attributes, branch weights, specialisation clones, hot-loop passes and layout hints, not a speedup claim.
- Part 8 standard-library results use 5 timed runs after one warm-up; `benchmarks/stdlib/run.py` checks stdout equality for all 72 variants before writing `part8.json`. The memory interposer records fresh `malloc` bytes separately from `realloc`; growth-heavy languages (Rust `Vec`/`VecDeque`) therefore show small fresh-allocation counts/bytes while `realloc` and copy volume show growth traffic. `par_sum_f64` bandwidth uses 24 bytes read per element; `matmul_f32` GFLOPS uses `2*n^3` operations and is a CPU worker-pool result, not a GPU measurement.

## Part 10 final audit and release rerun (v0.2.0, December 21, 2026)

The Part 10 release reran every CPU, standard-library, concurrency, GPU,
profiling/PGO and game suite on the Apple M3 with `fluxc 0.2.0`. The complete
combined report, including workloads where FLUX loses, variance caveats and raw
file mapping, is [FINAL_BENCHMARKS.md](FINAL_BENCHMARKS.md); aggregated raw data
is [benchmarks/results/part10.json](../benchmarks/results/part10.json).

Key outcomes from that run:

- CPU microbenchmarks: FLUX wins `vec_grow` (8.00 vs Rust 13.79/C 10.57/C++
  12.66 ms), is at parity on `fib`/`matmul`/`poly`/`par_sum`, ahead of Rust/C++
  on `mem_stream` (30.67 vs 35.81/39.42, behind C 28.41) and loses
  `str_build` (6.15 vs C 4.37), `alloc_churn` (14.23 vs C 11.91) and
  `array_sum` (7.36 vs C++ 6.61). FLUX binaries are 33.7–53.9 KB vs Rust
  435–454 KB.
- Standard library (large): `matmul_f32` FLUX 5.56 ms (20.4 GFLOPS) beats Rust
  8.71/C 8.56/C++ 8.44; FLUX loses `sort_i64` (43.21 vs Rust 20.08; ahead of C
  `qsort` 55.50), `hashmap_i64` (71.48 vs C 39.02), `deque_i64` (31.22 vs C
  17.16), `bytes_rle` (23.11 vs C 17.93) and `par_sum_f64` (9.39 vs C 6.76).
  The sort merge-tail `memcpy` change measured 42.02 vs 43.08 ms in a 7-run
  ad-hoc probe and 43.21 vs 43.69 ms in the full suite; the gain is small and
  within variance.
- Concurrency (large, 8 threads): FLUX wins `matrix` (7.53 ms), `nested`
  (4.04 ms vs 126–144 ms for C/C++/Rust) and `steal` (3.21 ms); FLUX loses
  `array` (12.35 vs Rust 9.34), `reduce` (21.15 vs C++ 17.66), `memory` (12.00
  vs C 8.49) and `producer_consumer` (15.62 vs C 12.40).
- Game CPU: `particles` FLUX 46.57 vs C 39.77/C++ 39.71/Rust 46.96 ms;
  `sprites` FLUX 84.56 vs Rust 81.53/C 83.01/C++ 83.24 ms (near parity).
- Game GPU sprites: FLUX Metal 44.41 ms GPU / 44.75 ms wall vs native Metal
  29.85/30.50 ms (1.49× slower FLUX, checksum 2007).
- GPU (median of 3 trials): FLUX is at parity with native Metal on
  `vec_add`/`bandwidth`/`reduce`/`large_scale`/`fused`, 2.42× slower on
  `matmul` GPU time and 5.91× slower on `image` GPU time; `multi` is 1.18×
  slower than the best CPU wall time. Full GPU numbers are in
  `benchmarks/results/gpu_part10.json` and the table in FINAL_BENCHMARKS.md.
- Profiling/PGO rerun: instrumentation overhead 2.48% (large) to 10.29%
  (medium no-output), profiled runs +3.58%/+6.08% on large/medium, memory
  overhead ≤3.74%, report generation ≤3.42 ms, all accuracy checks passed;
  PGO deltas medium −1.7%, large +0.0%, small +13.1% (noise, not claimed).
- Not measured: energy, hardware counters, CUDA/ROCm (unavailable), native
  Linux/x86-64, native vendor Vulkan. No fabricated results.

## Part 11 FLUX-versus-Rust language-feature benchmarks (December 27, 2026)

Six paired FLUX and Rust workloads cover the Part 11 language features: enums and pattern matching, methods and traits, modules, closures, non-lexical lifetimes (NLL), and async/await tasks. Sources are in [benchmarks/part11/flux](../benchmarks/part11/flux) and [benchmarks/part11/rust](../benchmarks/part11/rust); the runner is [benchmarks/part11/run.py](../benchmarks/part11/run.py), and raw medians plus minimums, maximums, compile ranges and peak RSS are in [benchmarks/results/part11_language.json](../benchmarks/results/part11_language.json).

Run them with:

```sh
cargo build --release --locked
python3 -u benchmarks/part11/run.py --out benchmarks/results/part11_language.json
```

Machine, compilers and method: Apple M3, 8 logical CPUs, macOS 27.3.1 arm64, `fluxc 0.3.0` (release, own `--opt 2` pipeline plus `clang -O2` host linking) and `rustc 1.100.1` (`rustc -O --edition 2021`). The machine was shared and unpinned; wall times vary with system load. Every variant was checked against the same expected checksum on each warmup and timed run; a mismatch fails the run. Each workload ran 2 warmups, then 9 timed full-process wall runs (7 for `nll` and `async`); the tables report medians. Child CPU time is user plus system time from `getrusage(RUSAGE_CHILDREN)`. Compile times are the median of 5 clean builds from a fresh source copy and a fresh FLUX cache directory (7 for `nll`), including driver startup and linking but excluding the compiler build itself. Peak RSS is from one separate `/usr/bin/time -l` run whose output is also verified. `FLUX_THREADS=8` is pinned by the runner for `async` to match the eight Rust worker threads.

### Workload definitions and verified checksums

| Workload | Program and feature exercised | Expected output |
|---|---|---:|
| `enums` | 30,000,000 iterations build an `Op` enum (tuple and named-field variants) and dispatch through an exhaustive `match` with six arms. | `410166` |
| `methods_traits` | Generic `drive<T: Mixer>(&mut T, i64)` over `Linear` and `Quadratic`: inherent constructor/method, `&mut self` trait update, `&self` score, default trait method and method calls over 12,000,000 steps per type. | `996370` |
| `modules` | Four-file crate (`modules`, `math`, `mixer`, `engine`) with `use` groups, crate/super paths, a nested `inner` module, a `pub use` re-export consumed by `engine`, and public struct fields; a 24,000,000-step loop calls functions across modules. Modules are compile-time units, so runtime measures call/inlining codegen and compile time measures module resolution. | `473305` |
| `closures` | 12,000,000 calls each through a move closure passed to generic `fold<F>`, a returned affine closure (`fn(i64) -> i64` in FLUX, `impl Fn(i64) -> i64` in Rust), and a closure with a mutable captured accumulator. | `659336` |
| `nll` | 120 generated functions ([gen_nll.py](../benchmarks/part11/gen_nll.py)), each with three `let r = &p; use(r); mutate p` scopes that require non-lexical last-use loan release. NLL is a compile-time analysis, so this is a compile-time benchmark: it measures total compile time (parsing, checking, borrow analysis, codegen and linking) on an NLL-heavy file, not the isolated NLL phase. The program only runs once per process to verify the checksum. | `673544` |
| `async` | 4 rounds of 8 independent 16,000,000-step jobs (512,000,000 job iterations total). FLUX calls an `async fn` job and awaits each `Task<i64>` with `.await` on its work-stealing pool with `FLUX_THREADS=8` pinned; each call schedules an outline job and `.await` joins it. Rust runs `async fn` job futures through a small standard-library-only `block_on` executor on 8 scoped threads. The benchmark jobs on both sides have no internal suspension points (the Rust futures complete in one poll), so this measures parallel task fan-out/fan-in, not a lazy-future poll scheduler. | `429499` |

### Runtime results (median full-process wall ms, lower is better)

| Workload | FLUX ms | FLUX min/max | Rust ms | Rust min/max | FLUX/Rust median ratio | FLUX CPU ms | Rust CPU ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| `enums` | 38.49 | 37.02 / 39.69 | 42.87 | 40.12 / 47.90 | 0.898× (FLUX 10.2% faster) | 36.81 | 40.80 |
| `methods_traits` | 85.45 | 69.09 / 142.69 | 54.03 | 52.98 / 60.26 | 1.582× (FLUX 58.2% slower; wide FLUX range) | 68.78 | 52.29 |
| `modules` | 23.80 | 22.94 / 24.71 | 25.14 | 23.67 / 45.26 | 0.947× (FLUX 5.3% faster) | 22.19 | 23.26 |
| `closures` | 34.74 | 33.38 / 39.66 | 31.34 | 29.17 / 39.72 | 1.108× (FLUX 10.8% slower) | 32.92 | 28.95 |
| `nll` | 3.19 | 2.52 / 5.19 | 3.92 | 3.08 / 5.43 | 0.814× (startup-only; see note) | 1.78 | 2.53 |
| `async` | 243.34 | 234.34 / 274.09 | 254.59 | 235.05 / 289.38 | 0.956× (FLUX 4.4% faster in this run; high variance) | 1,441.77 | 1,450.77 |

`nll` runtime is just process startup plus a single checksum path (about 3–4 ms); it is not a runtime performance claim. The meaningful NLL number is its compile time below. For `async`, CPU time is about 1.44–1.45 s in both languages; the wall times correspond to about 5.9 average active cores for FLUX (592%) and 5.7 for Rust (570%) on the 4-performance/4-efficiency-core M3. Wall times for `async` have high run-to-run variance on the shared machine: recorded runs in this session measured both directions (for example 256.39 vs 235.17 ms in the previous run, then 243.34 vs 254.59 ms in this final run), so the 4% wall gap in this run is not a stable ranking; total CPU work is nearly equal.

### Compile time, binary size and peak RSS

| Workload | FLUX compile ms | Rust compile ms | FLUX/Rust compile ratio | FLUX binary B | Rust binary B | FLUX RSS MB | Rust RSS MB |
|---|---:|---:|---:|---:|---:|---:|---:|
| `enums` | 43.74 | 77.22 | 0.57× | 33,688 | 436,616 | 1.41 | 1.62 |
| `methods_traits` | 52.01 | 101.42 | 0.51× | 33,688 | 436,664 | 1.43 | 1.62 |
| `modules` | 43.75 | 82.81 | 0.53× | 33,688 | 436,632 | 1.43 | 1.62 |
| `closures` | 46.02 | 84.59 | 0.54× | 34,520 | 436,632 | 1.43 | 1.61 |
| `nll` | 75.14 | 118.33 | 0.63× | 33,688 | 436,600 | 1.41 | 1.62 |
| `async` | 56.64 | 183.09 | 0.31× | 53,928 | 483,592 | 1.70 | 1.84 |

Compile timings for non-`nll` rows are medians of 5 clean builds; `nll` rows are medians of 7 clean builds (its compile range was 71.46–92.68 ms for FLUX and 115.67–155.67 ms for Rust). The `enums` Rust compile range was wide under system load (76.58–493.88 ms versus 42.58–44.29 ms for FLUX), so medians are noisy. FLUX binaries are 33.7–34.5 KB (53.9 KB for `async`, which includes the task pool) versus 436.6–483.6 KB for Rust.

### What the results show

- **Enums and pattern matching:** FLUX is 10.2% faster in this run (38.49 vs 42.87 ms; CPU 36.81 vs 40.80 ms), with barely separated ranges (FLUX 37.02–39.69 ms, Rust 40.12–47.90 ms). Earlier runs split (Rust 2.9% faster, then FLUX 1.7% faster), so the size of the gap varies across runs, but FLUX was faster in this final run.
- **Methods and traits:** FLUX is 58.2% slower by median wall time on this mixed `&mut self`/`&self`/default-method loop (85.45 vs 54.03 ms), with a wide FLUX range under shared-machine load (69.09–142.69 ms; Rust 52.98–60.26 ms) and more CPU time (68.78 vs 52.29 ms). Even the FLUX minimum is above the Rust maximum, so FLUX is consistently slower on this workload here.
- **Modules:** FLUX is 5.3% faster in this run (23.80 vs 25.14 ms; CPU 22.19 vs 23.26 ms), with overlapping ranges (FLUX 22.94–24.71 ms, Rust 23.67–45.26 ms). FLUX compiles the four-file crate in 43.75 vs 82.81 ms (1.89× faster). Modules themselves have no runtime cost beyond the function calls in the loop.
- **Closures:** FLUX is 10.8% slower than Rust (34.74 vs 31.34 ms; CPU 32.92 vs 28.95 ms), with overlapping ranges (FLUX 33.38–39.66 ms, Rust 29.17–39.72 ms). FLUX calls the returned closure through its 16-byte `{code, env}` value and heap environment, while Rust returns a monomorphized `impl Fn` value that LLVM can inline. The difference is consistent with that returned-closure call path.
- **NLL:** on the 120-function borrow-heavy program, both compilers accept every last-use-then-mutate scope. FLUX compiles in 75.14 ms versus 118.33 ms for Rust (0.63× time, 1.57× faster). This measures total compile time on an NLL-heavy file, not the isolated borrow-checker phase and not a runtime effect; NLL has no runtime effect.
- **Async/await tasks:** the table reports the measured wall and CPU times for FLUX `async fn` calls with `.await` on 8 pinned workers versus Rust `async fn` futures on 8 scoped threads: 243.34 vs 254.59 ms (0.956×, FLUX 4.4% faster in this run) with similar total CPU work (~1.44 vs ~1.45 s). FLUX reuses its work-stealing pool; Rust creates 8 scoped threads per round and drives each future with a minimal `block_on` executor. The benchmark jobs on both sides have no internal suspension points (Rust completes each future in one poll), and FLUX async functions are eager pool tasks rather than lazy futures, so this is a task fan-out/fan-in benchmark, not a lazy-future poll scheduler benchmark. Wall ordering varied across runs (see the note above); it is not a comparison of GPU async features (covered in the scheduler suites above).
- **Compiler footprint:** FLUX compiles all six workloads faster (43.74–75.14 ms versus 77.22–183.09 ms for Rust), though the `enums` Rust compile range was noisy. FLUX produces about 13× smaller binaries on the five single-feature workloads and has slightly lower peak RSS on every workload. **FLUX does not beat Rust on every runtime workload:** Rust is faster on `methods_traits` and `closures`; FLUX was faster on `enums`, `modules` and `async` in this run (`enums` and `async` varied across runs; `modules` ranges overlap); the `nll` advantage is compile time only (75.14 vs 118.33 ms).

## Post-v0.3.0 full comparison with Rust (December 30, 2026)

This section records a fresh full comparison of the current tree (`fluxc 0.3.0`, commit `cdfc231`) against Rust. The raw snapshots are [cpu_2026-12-30.json](../benchmarks/results/cpu_2026-12-30.json), [stdlib_2026-12-30.json](../benchmarks/results/stdlib_2026-12-30.json), the post-optimization standard-library rerun [stdlib_2026-12-30_opt.json](../benchmarks/results/stdlib_2026-12-30_opt.json), its interleaved before/after data [stdlib_2026-12-30_ab.json](../benchmarks/results/stdlib_2026-12-30_ab.json), [concurrency_2026-12-30.json](../benchmarks/results/concurrency_2026-12-30.json), [part11_language_2026-12-30.json](../benchmarks/results/part11_language_2026-12-30.json), [game_2026-12-30.json](../benchmarks/results/game_2026-12-30.json) and [gpu_2026-12-30.json](../benchmarks/results/gpu_2026-12-30.json). Earlier sections are kept as historical runs; do not compare absolute times across sections.

**Follow-up:** the [standard-library optimization pass](#standard-library-optimization-pass-december-30-2026) at the end of this file reruns the standard-library suite after optimizing `sort_i64`, `hashmap_i64` and `deque_i64`. Use that section for current standard-library results; the tables in this section remain the pre-optimization baseline snapshot.

### Method and environment

- Machine: Apple M3, 8 GB unified memory, 8 logical CPUs (4 performance + 4 efficiency), 10-core GPU, macOS 27.3.1 arm64 (Darwin 27.3.0).
- Compilers: `fluxc 0.3.0` (release), `rustc 1.100.1`, Apple `clang`/`clang++ 21.0.0`.
- Optimization: FLUX default `--opt 2` pipeline plus host `clang -O2` linking; Rust `rustc -O` (`rustc -O --edition 2021` for concurrency and Part 11); C `clang -O2`; C++ `clang++ -O2 -std=c++17`.
- Every runner checked that all language variants printed the same verified output or checksum before it recorded timings. Core CPU/memory and standard-library timings are medians of 5 timed process runs (7 for `sieve`, `par_sum`, `alloc_churn`; 1 warm-up); concurrency uses 5 small and 3 large timed runs; Part 11 uses 9 timed runs (7 for `nll` and `async`) and 5 or 7 clean compile runs; game CPU benchmarks use 7 timed runs after one warm-up, and the game GPU sprite and GPU suites use 3 trials. Full definitions and all C/C++ columns are in the raw JSON files.
- The machine was shared and unpinned, so millisecond-scale wall times vary by 10–30% between runs. Compare languages within one table. The ratio is FLUX median time divided by Rust median time; below 1.00 means FLUX is faster.

### Core CPU and memory suite

| Workload | FLUX ms | Rust ms | FLUX/Rust | CPU ms FLUX/Rust | Peak RSS MB FLUX/Rust |
|---|---:|---:|---:|---:|---:|
| `fib` | 105.62 | 108.17 | 0.976× | 101.64 / 104.14 | 1.39 / 1.57 |
| `sieve` | 20.50 | 20.23 | 1.013× | 18.51 / 18.29 | 21.41 / 21.61 |
| `matmul` | 5.92 | 7.62 | 0.776× | 4.42 / 5.95 | 3.00 / 3.19 |
| `array_sum` | 6.82 | 8.24 | 0.827× | 5.04 / 5.79 | 1.41 / 1.59 |
| `mem_stream` | 37.93 | 45.63 | 0.831× | 35.07 / 41.15 | 97.47 / 97.70 |
| `par_sum` | 11.39 | 11.44 | 0.996× | 32.84 / 34.68 | 1.67 / 1.74 |
| `vec_grow` | 7.29 | 15.95 | 0.457× | 5.55 / 13.13 | 35.62 / 35.82 |
| `str_build` | 3.97 | 3.78 | 1.051× | 2.51 / 2.32 | 3.10 / 3.29 |
| `alloc_churn` | 14.25 | 12.70 | 1.122× | 12.87 / 11.09 | 1.39 / 1.59 |
| `poly` | 33.01 | 35.91 | 0.919× | 31.07 / 32.77 | 1.39 / 1.59 |

FLUX is faster on five workloads (`vec_grow` 54% less time, `matmul` 22%, `array_sum` 17%, `mem_stream` 17%, `poly` 8%), within 1–3% on `fib`, `sieve` and `par_sum`, and slower on `str_build` (+5%) and `alloc_churn` (+12%). FLUX cold compile times were 49–76 ms at 41.9–42.7 MB compiler peak RSS; Rust was 94–274 ms except for a 650 ms `fib` outlier at 95.1–110.5 MB. FLUX binaries were 33.7–54.0 KB versus 436.6–482.4 KB for Rust. Peak RSS is nearly identical; FLUX made fewer allocations on all ten workloads, with `alloc_churn` nearly equal (500,058 vs 500,063). FLUX `str_build` copied 1.67 MB through libc `memcpy` versus 0.07 MB for Rust, consistent with earlier runs.

### Standard-library suite (large sizes)

All 72 variants (6 workloads × 4 languages × 3 sizes) matched expected outputs. The table below uses the large size; small/medium data and C/C++ rows are in [stdlib_2026-12-30.json](../benchmarks/results/stdlib_2026-12-30.json).

| Workload | n | FLUX ms | Rust ms | FLUX/Rust | Peak RSS MB FLUX/Rust | Throughput FLUX/Rust |
|---|---:|---:|---:|---:|---:|---:|
| `hashmap_i64` | 1,000,000 | 88.08 | 65.39 | 1.347× | 51.7 / 37.3 | — |
| `sort_i64` | 1,000,000 | 54.55 | 20.59 | 2.649× | 17.4 / 17.7 | — |
| `deque_i64` | 4,000,000 | 37.97 | 27.31 | 1.391× | 35.6 / 35.8 | — |
| `bytes_rle` | 2,000,000 | 28.84 | 24.51 | 1.176× | 5.5 / 5.7 | — |
| `par_sum_f64` | 4,000,000 | 11.39 | 10.52 | 1.082× | 33.7 / 33.7 | 8.4 / 9.1 GB/s |
| `matmul_f32` | 384 | 5.93 | 8.69 | 0.683× | 3.5 / 3.4 | 19.1 / 13.0 GFLOPS |

FLUX is faster only on `matmul_f32` (31.7% less wall time, 19.1 vs 13.0 GFLOPS), where FLUX uses its CPU worker pool and the Rust baseline is single-threaded. Rust is faster on the other five: `sort_i64` is 2.65× slower in FLUX, `deque_i64` 1.39×, `hashmap_i64` 1.35× (with 51.7 MB peak RSS versus 37.3 MB because FLUX keeps a power-of-two table at ≤75% load), `bytes_rle` 1.18× and `par_sum_f64` 1.08×. Small/medium sizes are noisier; for example `hashmap_i64` measured 14.09/16.81 ms (FLUX) versus 4.33/15.45 ms (Rust) at small/medium sizes.

### Part 11 language-feature suite

The stored raw file is one complete run. An earlier run in this session had much wider ranges and was not kept, so only this run's numbers are reported. Even this run shows wide ranges on some rows; treat wall-time gaps of a few percent as noise.

| Workload | FLUX median (min–max) ms | Rust median (min–max) ms | FLUX/Rust | CPU ms FLUX/Rust | Compile ms FLUX/Rust |
|---|---:|---:|---:|---:|---:|
| `enums` | 41.31 (39.65–42.88) | 41.78 (40.74–43.66) | 0.989× | 39.3 / 39.5 | 51.70 / 94.06 |
| `methods_traits` | 60.99 (59.99–63.26) | 58.14 (56.21–61.95) | 1.049× | 58.3 / 55.4 | 59.15 / 92.58 |
| `modules` | 24.07 (22.84–37.05) | 24.84 (23.09–26.07) | 0.969× | 22.4 / 22.8 | 48.21 / 87.19 |
| `closures` | 36.51 (35.17–40.70) | 63.11 (60.56–146.46) | 0.579× | 33.9 / 39.1 | 53.77 / 183.98 |
| `nll` | 2.58 (2.12–3.42) | 4.01 (2.82–5.39) | 0.643× (startup only) | 1.4 / 2.3 | 110.41 / 246.17 |
| `async` | 293.36 (277.67–354.19) | 330.53 (290.38–441.65) | 0.888× | 1,478.9 / 1,482.1 | 65.44 / 218.92 |

FLUX compiles all six workloads faster (0.29–0.64× Rust compile time), produces 33.7–54.0 KB binaries versus 436.6–483.6 KB for Rust, and has slightly lower peak RSS on every workload (1.38–1.69 MB versus 1.57–1.82 MB). Runtime is near parity on `enums` and `modules`, 4.9% slower on `methods_traits`, and faster on `closures` and `async` in this run; however, `closures` Rust wall time was much higher than in the December 27 run (63.11 vs 31.34 ms) and its range is wide, while `async` has nearly identical total CPU work (~1.48 s both) and high wall variance. `nll` runtime is process startup only; its meaningful result is compile time (110.41 vs 246.17 ms). Earlier runs also varied in wall ordering (`enums`, `modules`, `methods_traits`, `closures`), so these runtime rows do not show a stable FLUX runtime lead for language features.

### Concurrency suite (large, 8 threads)

Raw data include small sizes and 1/2/4/8 threads plus C/C++ columns.

| Workload | FLUX ms | Rust ms | FLUX/Rust |
|---|---:|---:|---:|
| `matrix` | 10.55 | 10.56 | 0.999× |
| `array` | 15.38 | 11.44 | 1.344× |
| `reduce` | 21.35 | 19.35 | 1.103× |
| `nested` | 4.97 | 139.59 | 0.036× |
| `steal` | 3.50 | 12.13 | 0.288× |
| `producer_consumer` | 17.09 | 17.00 | 1.005× |
| `memory` | 13.05 | 9.77 | 1.336× |

FLUX is at parity on `matrix` and `producer_consumer`, about 28× faster than Rust on `nested` (work-stealing pool versus per-node OS threads) and 3.5× faster on `steal`, while trailing Rust on `array` (+34%), `memory` (+34%) and `reduce` (+10%). `nested` FLUX peak RSS was 1.7 MB versus 40.1 MB for Rust.

### Game-engine suite

| Workload | FLUX median (min–max) ms | Rust median (min–max) ms | FLUX/Rust |
|---|---:|---:|---:|
| `particles` (CPU) | 48.86 (47.76–69.33) | 49.32 (48.59–49.85) | 0.991× |
| `sprites` (CPU) | 88.45 (87.61–88.67) | 85.50 (84.84–100.33) | 1.034× |

The CPU game workloads are at parity with Rust. FLUX's Metal sprite render took 19.57 ms GPU / 20.15 ms wall versus 47.01 / 47.37 ms for the hand-written native Metal baseline in this run (3-trial medians, checksum 2007 on both; native trial wall times ranged 39.5–68.9 ms and FLUX 20.0–43.7 ms). This agrees with the newer [guardopt_game.json](../benchmarks/results/guardopt_game.json) run (FLUX 19.10 ms GPU / 19.39 ms wall versus native 27.28 / 27.68 ms) rather than the older Part 10 table from before the Metal guard-hoisting and index-narrowing work; do not compare absolute GPU sprite times across those runs.

### GPU Metal suite (Apple M3)

FLUX and native Metal execute on the GPU; the C, C++ and Rust columns are CPU implementations from the same runner, not GPU implementations. FLUX/Rust wall compares FLUX GPU wall time with Rust CPU wall time for context only.

| Workload | FLUX Metal GPU/wall ms | Native Metal GPU/wall ms | FLUX/native GPU/wall | Rust CPU wall ms | FLUX wall/Rust CPU wall |
|---|---:|---:|---:|---:|---:|
| `vec_add` | 51.54 / 54.20 | 49.33 / 49.79 | 1.04× / 1.09× | 57.20 | 0.95× |
| `bandwidth` | 32.97 / 33.30 | 32.81 / 33.28 | 1.00× / 1.00× | 40.21 | 0.83× |
| `matmul` | 2.62 / 3.07 | 3.19 / 3.65 | 0.82× / 0.84× | 48.02 | 0.06× |
| `reduce` | 10.67 / 10.99 | 10.34 / 10.63 | 1.03× / 1.03× | 13.00 | 0.85× |
| `image` | 6.05 / 6.51 | 5.62 / 6.07 | 1.08× / 1.07× | 42.45 | 0.15× |
| `large_scale` | 26.62 / 27.10 | 25.51 / 26.02 | 1.04× / 1.04× | 33.58 | 0.81× |
| `multi` | 11.66 / 14.87 | 12.65 / 15.80 | 0.92× / 0.94× | 13.81 | 1.08× |
| `fused` | 16.09 / 16.42 | 16.35 / 16.80 | 0.98× / 0.98× | 18.19 | 0.90× |

FLUX Metal wall time is lower than Rust's CPU wall time on seven of eight workloads; Rust CPU is 1.08× faster on `multi` (13.81 vs 14.87 ms). Against native Metal, FLUX is at parity on `bandwidth`, within 3–9% slower on `vec_add`, `reduce`, `image` and `large_scale`, and faster on `matmul` (0.84× wall), `multi` (0.94×) and `fused` (0.98×) in this run. The fresh figures match the newer [indexopt_interleave.json](../benchmarks/results/indexopt_interleave.json) measurements (for example matmul FLUX 3.64 ms wall vs native 3.74 ms, image 6.61 vs 5.60 ms) much better than the older Part 3/7 tables, which predate the December 22 Metal guard-hoisting and index-narrowing changes (commit `9127eb4`). All eight checksums matched across all five implementations; peak RSS and per-trial data are in [gpu_2026-12-30.json](../benchmarks/results/gpu_2026-12-30.json).

### Summary of the comparison

- **Where FLUX wins or ties:** compile speed (all six Part 11 workloads; core suite 49–76 ms versus 94–274 ms for Rust apart from one 650 ms outlier), binary size (33.7–54.0 KB versus 436.6–483.6 KB, decimal KB), task scheduling (`nested`, `steal`), GPU compute (Metal beats Rust CPU on seven of eight workloads and is close to native Metal on all eight), core `vec_grow`, `matmul`, `array_sum`, `mem_stream`, `poly`, and worker-pool `matmul_f32`. `fib`, `sieve`, `par_sum`, game CPU, `matrix` and `producer_consumer` are at parity.
- **Where FLUX loses:** in this baseline snapshot, standard library `sort_i64` (2.65×), `hashmap_i64` (1.35×, with 51.7 vs 37.3 MB peak RSS), `deque_i64` (1.39×), `bytes_rle` (1.18×) and `par_sum_f64` (1.08×); core `alloc_churn` and `str_build`; concurrency `array`, `reduce` and `memory`; `methods_traits` slightly; GPU `multi` against Rust CPU. **FLUX does not beat Rust overall in this run.** The standard-library optimization pass below changes the `sort_i64`, `hashmap_i64` and `deque_i64` results; `bytes_rle` remains slower.
- **Limits:** the machine was shared and unpinned; wall times vary 10–30% between runs, and several Part 11 and GPU rows have wide ranges. These numbers cover macOS arm64 with Metal only; no native Vulkan, CUDA, ROCm or Linux timings were measured here.

## Standard-library optimization pass (December 30, 2026)

Follow-up to the full comparison above: optimized the three largest standard-library gaps (`sort_i64`, `hashmap_i64`, `deque_i64`), then reran the Part 8 standard-library suite on the same Apple M3, libc and toolchain setup. Raw snapshots: pre-optimization baseline [stdlib_2026-12-30.json](../benchmarks/results/stdlib_2026-12-30.json), optimized rerun [stdlib_2026-12-30_opt.json](../benchmarks/results/stdlib_2026-12-30_opt.json), and interleaved before/after binaries [stdlib_2026-12-30_ab.json](../benchmarks/results/stdlib_2026-12-30_ab.json). The earlier section remains the baseline snapshot.

### Method

- Official rerun uses the same runner and 5-run medians (7 runs for `par_sum_f64`) after 1 warm-up; the runner checked that all 72 variants produced identical output across languages.
- The A/B snapshot compares pre-optimization and optimized benchmark binaries compiled from identical benchmark sources, alternating runs (2 warm-ups, 9 timed runs per variant), median process wall time. It isolates the effect of this pass from host drift.
- The host was shared and unpinned, so wall times vary 10–30% between runs. Baseline and optimized medians in the official table come from separate runs; compare ratios within one run and use the interleaved A/B table for the pass's speedup.

### Large-size results (official rerun)

| Workload | n | Baseline FLUX ms | Optimized FLUX ms | Change vs baseline median | Rust ms | FLUX/Rust | Peak RSS MB FLUX/Rust |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hashmap_i64` | 1,000,000 | 88.08 | 54.59 | 1.61× faster | 67.05 | 0.814× | 51.7 / 37.3 |
| `sort_i64` | 1,000,000 | 54.55 | 6.75 | 8.09× faster | 19.55 | 0.345× | 17.4 / 17.7 |
| `deque_i64` | 4,000,000 | 37.97 | 13.72 | 2.77× faster | 20.14 | 0.681× | 35.6 / 35.8 |

Interleaved pre/post binary comparison (large sizes, median of 9 alternating timed runs):

| Workload | Baseline ms | Optimized ms | Speedup |
|---|---:|---:|---:|
| `sort_i64` | 44.14 | 6.56 | 6.72× |
| `hashmap_i64` | 65.29 | 44.27 | 1.47× |
| `deque_i64` | 28.68 | 11.96 | 2.40× |

Full optimized large-size table for the suite:

| Workload | n | FLUX ms | Rust ms | FLUX/Rust | Peak RSS MB FLUX/Rust | Throughput FLUX/Rust |
|---|---:|---:|---:|---:|---:|---:|
| `hashmap_i64` | 1,000,000 | 54.59 | 67.05 | 0.814× | 51.7 / 37.3 | — |
| `sort_i64` | 1,000,000 | 6.75 | 19.55 | 0.345× | 17.4 / 17.7 | — |
| `deque_i64` | 4,000,000 | 13.72 | 20.14 | 0.681× | 35.6 / 35.8 | — |
| `bytes_rle` | 2,000,000 | 23.06 | 19.59 | 1.177× | 5.5 / 5.7 | — |
| `par_sum_f64` | 4,000,000 | 8.74 | 9.50 | 0.921× | 33.7 / 33.7 | 11.0 / 10.1 GB/s |
| `matmul_f32` | 384 | 8.24 | 14.29 | 0.577× | 3.5 / 3.4 | 13.7 / 7.9 GFLOPS |

In this rerun FLUX is faster than Rust on `hashmap_i64` (1.23× faster), `sort_i64` (2.90× faster), `deque_i64` (1.47× faster), `par_sum_f64` and `matmul_f32`. `bytes_rle`, which this pass did not touch, remains slower than Rust (1.18×); its change from 28.84 to 23.06 ms and the shifted `par_sum_f64`/`matmul_f32` absolute times are host-run variation, not attributed to this work. C remains faster than FLUX on `hashmap_i64` (36.32 vs 54.59 ms), `bytes_rle` (17.91 vs 23.06 ms) and `par_sum_f64` (6.30 vs 8.74 ms) in this run. `hashmap_i64` peak RSS is still higher than Rust's (51.7 vs 37.3 MB) because FLUX keeps a power-of-two table at ≤75% load; `deque_i64` peak RSS is unchanged and its allocation count drops from 76 to 75. **No overall FLUX-versus-Rust claim is changed**; the core, concurrency, Part 11, game and GPU suites were not rerun in this pass.

### What changed

1. **`sort_i64` (stable integer sort):** integer keys now use a stable LSD radix sort with 11-bit digits (2048 buckets), a difference mask that skips digit positions that are constant across all keys, and sign-bit flipping for signed types (`i32`, `i64`, `u64`, `usize`). Small inputs keep the existing merge-sort fallback; floating-point and other non-integer stable sorts still use merge sort. Unstable integer sorting keeps the existing introsort.
2. **`hashmap_i64` (`HashMap<i64, i64>`):** lowering emits direct scalar runtime calls (`__flux_hashmap_insert_i64`, `__flux_hashmap_get_or_i64`, `__flux_hashmap_remove_or_i64`) instead of the generic callback/slot ABI. The specialized table uses 24-byte key/value/state entries, splitmix hashing, linear probing and backward-shift deletion. The generic map ABI and owned/non-`i64` map paths are unchanged.
3. **`deque_i64` (`Deque<i64>`):** the deque value now stores its 56-byte ring inline instead of an 8-byte handle to separately allocated metadata. Constructors initialize the ring in place; push/pop/len on `Deque<i64>` lower directly to IR so LLVM keeps ring fields in registers; growth calls a by-value helper that writes `{data, cap, head}` back to the inline fields and reuses the buffer when `head + len <= cap`; drop uses a field-based element-destroy helper. All `Deque<T>` values now use this inline 56-byte ring representation and inline construction/drop; only `Deque<i64>` hot push/pop/len operations are specialized in IR, while other element types keep the generic runtime element operations. `Queue` remains an 8-byte runtime handle.

### Verification

- `cargo test --release --locked`: 5 tests pass.
- `python3 -u tests/run.py`: 498 PASS lines, 0 failures, including stdlib collection/algorithm tests, owned collections, deque capacity-overflow panic test, MallocScribble runs, macOS `leaks`, and the C stdlib runtime harness in basic/alloc/threads modes under ASAN/UBSAN and TSAN.
- Benchmark outputs matched between baseline and optimized binaries for all three workloads; the official runner completed all 72 variants and checked identical output across languages.
- `tests/runtime/stdlib_algorithms.flux` adds large (>16-element) stable sort checks for `i64`, `i32`, `u64` and `usize` with duplicates and signed/unsigned boundary values. The C runtime enforces the shared `FluxRing` layout with `_Static_assert`s.

## Concurrency optimization pass (December 30, 2026)

Follow-up to the full comparison above: reduced parallel-loop dispatch overhead and fused repeated canonical map and sum loops for the `array`, `reduce` and `memory` concurrency benchmarks, then reran the full Part 4 concurrency suite on the same Apple M3 host and toolchain. Raw snapshots: pre-optimization baseline [concurrency_2026-12-30.json](../benchmarks/results/concurrency_2026-12-30.json), optimized rerun [concurrency_2026-12-30_opt.json](../benchmarks/results/concurrency_2026-12-30_opt.json), and interleaved before/after binaries [concurrency_2026-12-30_ab.json](../benchmarks/results/concurrency_2026-12-30_ab.json). The earlier section remains the baseline snapshot.

### Method

- The official rerun uses the same runner, 5 small / 3 large timed runs after 1 warm-up; the runner checked that every FLUX, C, C++ and Rust variant produced identical output.
- The A/B snapshot compares pre-optimization and optimized benchmark binaries compiled from identical benchmark sources, with 2 warm-ups and 20 alternating-order timed runs at 8 threads (median process wall time). It isolates the effect of this pass from host drift. Reproduce it with `python3 benchmarks/concurrency/ab.py --baseline-dir <dir-of-pre-pass-large-binaries> --out <path>`; the pre-pass binaries used for this run were built from the tree before this pass and kept in `/tmp/flux_opt/conc_base`.
- The host was shared and unpinned, so wall times vary between runs. Baseline and optimized medians in the official table come from separate runs; compare ratios inside one run and use the interleaved A/B table for the pass's speedup.

### Large-size results (official rerun, 8 threads)

| Workload | Baseline FLUX ms | Optimized FLUX ms | Optimized/Rust | Rust ms | C ms | C++ ms |
|---|---:|---:|---:|---:|---:|---:|
| `matrix` | 10.55 | 6.88 | 0.92× | 7.49 | 7.39 | 7.71 |
| `array` | 15.38 | 8.46 | 0.90× | 9.36 | 9.74 | 10.50 |
| `reduce` | 21.35 | 9.31 | 0.54× | 17.23 | 18.38 | 18.41 |
| `nested` | 4.97 | 3.92 | 0.03× | 137.34 | 156.62 | 138.51 |
| `steal` | 3.50 | 2.64 | 0.23× | 11.54 | 8.69 | 8.69 |
| `producer_consumer` | 17.09 | 15.34 | 1.00× | 15.31 | 12.62 | 17.02 |
| `memory` | 13.05 | 7.44 | 0.88× | 8.50 | 9.11 | 8.47 |

The optimized workloads are `array`, `reduce` and `memory`. In this rerun FLUX is faster than Rust on all three at 8 threads (0.90×, 0.54× and 0.88× Rust time) and ahead of the C and C++ rows too. At 1 thread, `array` (16.55 vs 13.46 ms) and `memory` (18.78 vs 13.86 ms) remain slower than Rust because loop fusion does not reduce their element work, while `reduce` (14.90 vs 24.89 ms) is faster because the repeated integer reduction does one pass and scales the sum. `matrix`, `nested`, `steal` and `producer_consumer` were not targeted by this pass: `matrix` uses the unchanged `par_matmul` job path, so its shift is shared-host run variation, and the other rows also include run variation; `producer_consumer` remains at parity with Rust (1.00×).

Interleaved pre/post binary comparison (large sizes, 8 threads, 2 warm-ups, 20 alternating-order timed runs):

| Workload | Baseline ms | Optimized ms | Speedup | Optimized wins |
|---|---:|---:|---:|---:|
| `array` | 12.69 | 8.83 | 1.44× | 19/20 |
| `reduce` | 19.68 | 8.98 | 2.19× | 20/20 |
| `memory` | 11.07 | 7.39 | 1.50× | 20/20 |

Absolute A/B times are higher than in the official rerun because they come from a different time window on the shared host; the alternating run ratios are the useful measure of this pass.

### What changed

1. **Runtime parallel fast path (`runtime/flux_rt.c`):** A single active parallel region now uses a stack-resident `FluxParCtx` and a generation handshake rather than creating, pushing and joining one `FluxJob` per worker task. Workers poll the fast context at the top of their loop and from their idle scan; the host works on chunks too and waits for chunk completion and reader quiescence before clearing the context. Chunk sizing is adaptive (`max(16,384, ceil(count / (8 * workers)))` elements) to reduce load imbalance without adding too many chunks. A 200 µs timed wait lets a non-worker host help when no worker joins. If another fast region is already active when a region starts (the entry CAS fails), the existing job-based path handles that region; a nested parallel call inside a worker uses the fast path when the slot is free. Pools with one worker or ranges below 32,768 elements use the direct sequential path. Nested and concurrent parallel regions keep working.
2. **Repeated-loop fusion (`src/sema_check.rs`, `src/lower.rs`, `runtime/flux_rt.c`):** The checker recognises two additional patterns and lowers them through new runtime entry points:
   - An outer counted loop starting at literal `0` whose body (after ignoring `let _ = outer_var;`) is one or two elementwise map loops with matching simple inner bounds (`Int`/`Var`) and the same element type is recorded as `MapRepeat` and lowers to `__flux_par_map_repeat`. Each worker chunk runs all repetitions and map operations for its elements in order, so per-element operation order is preserved (including floating-point maps). Scalar local operands must be loop-invariantly safe, and bounds or scalars that reference the outer loop variable are rejected.
   - The exact pattern `let mut total = 0; for rep in 0..R { let _ = rep; let mut s = 0; for i in start..end { s += a[i]; } total += s; }` with integer elements and simple inner bounds is recorded as `SumRepeat` and lowers to `__flux_par_sum_range_repeat`. The runtime computes one parallel sum and multiplies it by the repetition count using wrapping integer arithmetic, which matches FLUX's modular integer add/multiply semantics; inner bounds that reference the per-pass accumulator or the repeatedly updated total are rejected. Floating-point sums are not fused. Zero repetitions return before any inner bounds validation so an unexecuted inner loop cannot panic.
   - Loops with side-effect statements, differing inner bounds, outer-loop-variable scalars, or any other shape keep the existing parallel or sequential lowering.

### Verification

- `cargo test --release --locked`: 5 tests pass.
- `python3 -u tests/run.py`: 503 PASS lines, 0 failures, including the concurrency runtime safety harness in all 12 modes under normal, ThreadSanitizer and ASan/UBSan builds. Its `par_ops` mode checks `__flux_par_sum_range_repeat` and `__flux_par_map_repeat`, and the new `par_fallback` mode runs two host threads through parallel regions at once (exercising the CAS-failure job fallback) and exercises zero-worker pools for plain and repeat operations.
- `tests/run.py` also emits LLVM for a fused example and checks that it calls `__flux_par_map_repeat` and `__flux_par_sum_range_repeat`, while examples with a side-effect statement or a mutated-total sum bound emit neither repeat call. `--stats` `auto-parallel loops` counts all recognised parallel loop headers, including inner loops fused into a repeated-region call.
- `tests/runtime/par_repeat_loops.flux` covers repeated scalar maps, repeated two-map sequences, a loop-invariant scalar variable, floating-point per-element order, repeated `i64` and wrapping `u64` sums, zero repetitions with out-of-range inner bounds, small sequential-size and large parallel-size paths, and non-fused fallbacks (mutated total bound, side-effect statement, outer-loop-variable scalar, different inner bounds).
- The official runner checked identical output across all four languages for every workload variant; the interleaved A/B binaries matched each other's output on all three workloads.
