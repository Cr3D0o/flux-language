# FLUX

**FLUX is an experimental systems programming language and compiler written from scratch.** It aims at fast native code, real GPU compute, low memory use, compile-time evaluation, and memory safety with an explicit `unsafe` boundary.

Version: **0.3.0** (December 27, 2026). This is a working foundation, not a production-ready language. Everything below marked "implemented" was compiled and run on the test machine; items under "not yet" are not implemented. Release notes are in [CHANGELOG.md](CHANGELOG.md), installation in [docs/INSTALL.md](docs/INSTALL.md), the final audit in [docs/AUDIT.md](docs/AUDIT.md), the Part 10 benchmark report in [docs/FINAL_BENCHMARKS.md](docs/FINAL_BENCHMARKS.md), the Part 11 release report in [docs/PART11_RELEASE.md](docs/PART11_RELEASE.md), and the latest full FLUX-versus-Rust benchmark run (December 30, 2026) in [docs/BENCHMARKS.md](docs/BENCHMARKS.md#post-v030-full-comparison-with-rust-december-30-2026).

## From scratch, honestly

The compiler (`fluxc`) has its own:

- lexer, parser, AST, and source spans
- type checker with generic monomorphization and compile-time function evaluation
- ownership, move, drop, non-lexical-lifetime (NLL) borrow checker, and closures with borrowed, mutable and moved captures
- typed SSA intermediate representation (IR)
- optimizer passes (constant folding and algebraic simplification, SCCP, GVN/CSE, DCE with dead-phi cleanup, alias-conservative DSE, CFG simplification and branch threading, cast/peephole elimination, strength reduction, mem2reg, inlining, constant-argument function specialisation, dead-function removal, LICM, loop-versioning bounds-check elimination, IR verifier)
- LLVM IR emitter for CPU code with deterministic extern ordering, internal/nounwind definitions, `allocsize` allocator attributes and target-native tuning with fallback
- incremental native-build cache in the driver (keyed by exact optimised LLVM IR, runtime archive, host triple, opt level and GPU mode)
- Metal Shading Language (MSL) emitter for GPU kernels
- command-line driver
- C runtime and Objective-C Metal bridge

FLUX is **not** a wrapper around Rust, a Rust transpiler, or a modified Rust compiler. For the first CPU backend, FLUX's own IR is lowered to textual LLVM IR, and the system `clang` is used for LLVM optimization, object code, and linking. On GPU programs, `clang` links Foundation/Metal and FLUX compiles MSL kernels at runtime with the Metal framework because the optional Metal command-line toolchain is not installed on this machine.

## Status

| Area | State |
|---|---|
| Functions, recursion, `let`/`let mut`, `if`/`else`, `while`, `for a..b`, `loop`, `break`, `continue`, `return` | Implemented and tested |
| Types: `bool`, `i32`, `i64`, `u64`, `usize`, `f32`, `f64`, `str`, `String`, `Vec<T>`, `HashMap<K,V>`, `HashSet<K>`, `Deque<T>`, `Queue<T>`, `PriorityQueue<T>`, `LinkedList<T>`, `Bytes`, arrays `[T; N]`, structs, raw pointers `*T`/`*mut T`, references `&T`/`&mut T`, `Task<T>`, `GpuBuf<T>` | Implemented; see limits in [docs/LANGUAGE.md](docs/LANGUAGE.md) |
| Generic functions and structs (monomorphized), explicit turbofish or inferred type parameters | Implemented and tested |
| Native enums: unit, tuple-payload, named-field, generic, and nested enums; `match` with integer/bool/enum/nested patterns, guards, exhaustiveness checking, unreachable-arm errors, and ownership-aware payload moves/drops | Implemented and tested (CPU; not yet in GPU kernels); borrowed matching (`match self`/`match &x`) copies only `Copy` payloads; tuple types and or-patterns are not yet implemented |
| Standard prelude types: `Option<T>` (`None`/`Some`), `Result<T, E>` (`Ok`/`Err`), unit payloads and postfix `?` error propagation | Implemented and tested on CPU; `?` works in functions, methods, async functions and closures with a known return type, requires matching return kind (and `Result` error type) with no error conversion, supports mismatched success payload types, and is rejected in GPU kernels; no helper methods yet |
| User methods, `impl` blocks and traits: inherent and trait impls, `self`/`&self`/`&mut self` receivers, associated functions and `Self::` paths, generic impls/methods, concrete-target specialization, generic functions with trait bounds, required/default trait methods, static dispatch | Implemented and tested (CPU; static dispatch only, no trait objects or generic trait declarations) |
| Modules and imports: inline and file modules, nested modules and namespaces, `use` imports (paths, aliases, groups, globs, `pub use` re-exports, `crate`/`self`/`super`), item/module/field/method `pub` visibility, multi-segment qualified calls and constructors, circular module/import diagnostics, module tests | Implemented and tested (CPU; `use` is module-scope only; qualified type annotations need a `use` import; named enum-variant fields do not enforce `pub` yet; GPU kernels inside modules are not verified) |
| `comptime fn`, `const`, compile-time array lengths | Implemented and tested |
| Ownership: move semantics, destructors for `Vec`/`String`/`GpuBuf`, Part 8 collections (including recursive drops/deep clones for owned `HashMap` keys/values and `Deque`/`LinkedList` elements), closures and `Task<T>`, drop flags, use-after-move errors | Implemented and tested |
| Closures and callable types: closure literals with an optional `move` prefix, typed parameters and return types, `fn(T, ...) -> R` types, borrowed/mutable/move captures, type inference, closures as function arguments and return values, generic `<F>` monomorphization, 16-byte closure values with heap environments and generated drop helpers | Implemented and tested (CPU; closures are move-only; once closures, no nested closures, closures are rejected in GPU kernels, borrowed captures cannot escape) |
| Borrow checker: NLL loans released after the last live holder on each control-flow path, holder tracking for copied/moved references and closures, loop fixed-point liveness, dangling-reference checks, double-mutable-borrow and mutate-while-borrowed errors | Implemented and tested; loans stay root-place granular |
| Memory safety: bounds checks, division/remainder guards, shift-count guards, GPU host read/write bounds and allocation-overflow checks, raw pointers only via `unsafe` | Implemented and tested |
| `unsafe { ... }`, `ptr_read`, `ptr_write`, `extern "C"` calls | Implemented and tested |
| `spawn`/`join`, `cancel`, `threads()`, `shutdown_threads()`, `time_ns()` | Implemented and tested; fixed-capacity Chase-Lev work-stealing deques, global overflow queue, lock-free job state, striped join waiters, TLS job cache, owned task payloads/results and `Task<T>` cleanup hooks |
| Async/await and `Task<T>` ownership (Part 11 foundation plus unreleased memory completion): `async fn` free functions, inherent/associated methods, generic functions/methods, postfix `.await` | Implemented and tested; calls schedule eager tasks on the worker pool and `.await`/`join`/`cancel` consume the handle. Payloads and results are owned values (scalars, `String`, `Vec`, collections, structs, enums, arrays, nested `Task<T>`; unit results allowed). `Task<T>` has a destructor that cancels pending work or joins running work, drops unevaluated payloads/unclaimed results, and frees the task block, so unawaited tasks do not leak. Not yet: lazy futures/poll scheduling, async trait methods/blocks, borrowed/scoped payloads (`&T`/`&mut self` async methods are rejected); see [docs/LANGUAGE.md](docs/LANGUAGE.md) |
| Concurrency and parallel execution (Part 4) | Auto-parallel canonical loops, `par_sum`, `par_scale`, `par_fill`, `par_add`, `par_matmul`, bounded `i64` channels, cancellation, pool shutdown/restart, runtime completion events; see below |
| GPU kernels (`gpu fn`), `gpu.alloc::<T>`, `gpu.launch`, `gpu.launch_threads`, `gpu.read`, `gpu.write`, `gpu.sync`, `gpu.available`, `gpu.thread_id`, `gpu.local_id`, `gpu.group_id`, `gpu.group_size`, `gpu.barrier`, `gpu.threadgroup::<T>(len)`, `gpu.last_gpu_ns` | Implemented and tested on the real Apple M3 GPU via Metal; elements `f32` and `i32` only; host read/write/fill bounds, alloc overflow, explicit launch grid/group and stale handles are checked |
| GPU codegen and runtime optimisations | Part 3: MSL guard batching/CSE and lexical bounds-fact elimination, threadgroup shared memory, explicit/automatic threadgroup sizing, reused compute encoder, runtime-filled hidden lengths, pipeline caching, bounded buffer cache; measured against native Metal, C, C++ and Rust below |
| Compiler optimisation (Part 5) | Sparse conditional constant propagation, dominator-scoped GVN/CSE, DSE, CFG simplification/branch threading, LICM, strength reduction, redundant cast elimination, constant-argument specialisation, dead-function removal, dead stripping, native target tuning (`-mcpu=native`/`-march=native` at `--opt >= 2`, with fallback), and incremental build cache; see below |
| Incremental native builds | Whole-program build cache enabled by default in the system temp `fluxc-cache` directory; set `FLUXC_CACHE_DIR` to change it or to an empty string to disable it. The key includes exact LLVM IR, runtime archive, host triple, host CPU model, clang identity, opt level and GPU mode. Frontend and optimizer still run; repeated native builds skip clang codegen and linking |
| Standard library (Part 8) | Collections (`HashMap` with scalar/`str`/`String` keys and owned values, `Deque`/`LinkedList` with `String`/`Vec`/struct/owned elements plus proper drop/clone handling, `HashSet`, `Queue`, `PriorityQueue`, `Bytes`, `Vec`/`String` capacity helpers), stable/unstable sort, binary search, dedup, hashing, RLE, CRC32, floating reductions/statistics, deterministic parallel f32/f64 reductions, `matmul_f64`/`matmul_f32`, explicit `gpu.upload`/`gpu.download`; see [docs/LANGUAGE.md](docs/LANGUAGE.md) and [docs/BENCHMARKS.md](docs/BENCHMARKS.md) |
| Basic I/O, arguments, environment and text (unreleased) | Whole-file `read_file`/`write_file`, process `args()` (program name first), `env_var`/`env_or`/`env_has`/`set_env`, `format` with `{}` substitution and `{{`/`}}` escapes, strict `parse_i64`/`parse_u64`/`parse_f64`, and recursive `print`/`println` for structs and enums; see [docs/LANGUAGE.md](docs/LANGUAGE.md) |
| Automated profiling and performance intelligence (Part 9) | Opt-in CPU/GPU/memory/thread profiler (`fluxc profile`, `fluxc report`), evidence-backed recommendations, PGO (`--profile-use`), text/JSON reports and before/after comparisons; normal release builds contain no profiler object or instrumentation; see [docs/PROFILING.md](docs/PROFILING.md) |
| Final audit, game-engine benchmarks and release tooling (Part 10) | `fluxc doctor`, help on stdout with exit 0, warning-free release build, stable-sort merge tail `memcpy`, `scripts/install.sh`, `Makefile`, game suite (particles, sprites, Metal sprite render vs native Metal), release docs/changelog; **308 PASS, 0 failures**; see [docs/AUDIT.md](docs/AUDIT.md) and [docs/FINAL_BENCHMARKS.md](docs/FINAL_BENCHMARKS.md) |
| Benchmarks against Rust, C, C++ and native Metal | Implemented; CPU, standard-library, concurrency, scheduler, profiling/PGO, game, GPU and Part 11 language-feature (enums/pattern matching, methods/traits, modules, closures, NLL, async/await tasks) suites; results in [docs/FINAL_BENCHMARKS.md](docs/FINAL_BENCHMARKS.md) and [docs/BENCHMARKS.md](docs/BENCHMARKS.md) |
| Network I/O, streaming/directory file APIs, debug info, lazy future scheduling | **Not implemented** (basic whole-file I/O, process arguments, environment variables, formatting and number parsing are implemented; failures abort at runtime) |
| Returning references, references in fields/enums/arrays/`Vec`, borrows escaping blocks | **Not implemented** (rejected with diagnostics) |
| GPU `f64`, atomics, textures, kernel helper calls, automatic kernel fusion, MSL compiler CLI | **Not implemented** (`f64` is rejected because Metal does not support `double`; explicit `gpu.launch_threads`, threadgroup memory, barriers and subgroup operations are supported). CUDA/HIP backends exist but are **unverified on hardware**; Vulkan is verified only through MoltenVK translation (see [docs/GPU.md](docs/GPU.md)) |
| Bounds-check elimination | Implemented for innermost loops whose index range fits a stable length: a preheader guard selects a check-free fast loop, and the original checked loop stays as the fallback; general range analysis is still limited |
| Loop vectorization | No custom SIMD pass in `fluxc`; LLVM auto-vectorization emits NEON on Apple Silicon (verified by a codegen regression test) and uses AVX2/AVX-512 on x86 hosts where supported through the native target flags. Field-based `Vec` lowering, `nocapture`/`noalias` runtime declarations and `allocsize` attributes supply alignment and aliasing facts |
| Platform support | **Verified:** macOS arm64 (Apple M3) CPU and Metal GPU; macOS arm64 and Linux arm64/x86-64 build, `cargo test --release --locked` and the FLUX suite pass in GitHub Actions (no physical Vulkan device on CI runners). **Present but untested:** macOS x86-64 and Linux `FLUX_AFFINITY=1` tuning. **Unverified on hardware:** Vulkan on a vendor driver, CUDA and ROCm/HIP. **Unsupported:** Windows. Full table in [docs/INSTALL.md](docs/INSTALL.md) |

## Quick start

Requirements: Rust/Cargo, `clang` and `ar` to build `fluxc`; macOS GPU programs also need the Metal framework supplied by the OS. Install with `./scripts/install.sh` (defaults to `~/.local/bin/fluxc`), or build locally. See [docs/INSTALL.md](docs/INSTALL.md) for installation, platform status, reproducible-build steps and uninstall notes.

```sh
./scripts/install.sh            # optional: installs to ~/.local/bin/fluxc
cargo build --release --locked
./target/release/fluxc doctor
./target/release/fluxc version
./target/release/fluxc run examples/hello.flux
./target/release/fluxc run examples/gpu_add.flux
```

CLI:

```text
fluxc check <file.flux> [--opt 0|1|2|3]
fluxc build <file.flux> [-o <output>] [--opt 0|1|2|3] [--emit-llvm] [--emit-msl] [--stats] [--profile] [--profile-use <profile.json>]
fluxc run <file.flux> [--opt 0|1|2|3] [--stats] [--profile] [--profile-out <raw.json>] [--profile-use <profile.json>] [-- <program args...>]
fluxc profile <file.flux> [--out <raw.json>] [--format text|json] [--report-out <report.json>] [--compare <baseline.json>] [--profile-use <profile.json>] [--opt 0|1|2|3] [--gpu-backend <name>] [-- <program args...>]
fluxc report <profile.json> [--format text|json] [--compare <baseline.json>] [--out <file>]
fluxc version
```

`--opt 0` skips FLUX passes and uses `clang -O0`; levels 1, 2 (default) and 3 run the FLUX optimizer pipeline and use the matching `clang -O1`, `-O2` and `-O3`. Levels 2 and 3 also specialise constant-argument functions, remove unused functions, inline small functions, run LICM and pass a host-native target flag to clang (with automatic fallback to the baseline target). Repeated `build` calls reuse the incremental cache in `FLUXC_CACHE_DIR` (default: system temp `fluxc-cache`); an empty value disables the cache.

Run the tests and benchmarks:

```sh
cargo test --release        # Rust optimizer, profiler and analysis unit tests
python3 tests/run.py        # examples, opt0/1/2/3 differentials, optimizer regressions, SIMD codegen, cache, runtime and compile-fail tests
python3 benchmarks/run.py   # builds and times FLUX, Rust, C, C++ CPU versions
python3 benchmarks/concurrency/run.py --rebuild  # Part 4 concurrency suite: FLUX, C, C++, Rust
python3 benchmarks/gpu/run.py --trials 3   # GPU suite: FLUX, native Metal, C, C++, Rust
python3 benchmarks/profile/run.py          # Part 9 profiling/PGO benchmarks (small/medium/large)
python3 benchmarks/part11/run.py           # Part 11 FLUX vs Rust language-feature benchmarks
./target/release/fluxc run benchmarks/gpu_bandwidth.flux
./target/release/fluxc run benchmarks/gpu_alloc.flux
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

### Latest full comparison with Rust (December 30, 2026)

Fresh rerun of the current tree (`fluxc 0.3.0`, commit `cdfc231`) on Apple M3, macOS 27.3.1, against `rustc 1.100.1`. Every language variant printed the same verified output or checksum. Full tables, ranges, compile/memory data and caveats: [docs/BENCHMARKS.md](docs/BENCHMARKS.md#post-v030-full-comparison-with-rust-december-30-2026). Raw snapshots: [CPU](benchmarks/results/cpu_2026-12-30.json), [standard library](benchmarks/results/stdlib_2026-12-30.json), [concurrency](benchmarks/results/concurrency_2026-12-30.json), [Part 11 language features](benchmarks/results/part11_language_2026-12-30.json), [game](benchmarks/results/game_2026-12-30.json), [GPU](benchmarks/results/gpu_2026-12-30.json).

| Suite | FLUX versus Rust (median wall time) |
|---|---|
| Core CPU (10 workloads) | FLUX faster on 5 (`vec_grow` 0.46×, `matmul` 0.78×, `array_sum` 0.83×, `mem_stream` 0.83×, `poly` 0.92×), parity on 3 (`fib`, `sieve`, `par_sum`), slower on 2 (`str_build` 1.05×, `alloc_churn` 1.12×) |
| Standard library, large (6 workloads) | Baseline snapshot before the optimization follow-up below; see that follow-up for current `sort_i64`, `hashmap_i64` and `deque_i64` results. In the optimized rerun FLUX is faster on five of six workloads; only `bytes_rle` remains slower (1.18×) |
| Part 11 language features (6 workloads) | Wall time mixed and noisy (near parity within 5% on `enums`, `methods_traits` and `modules`; `closures` and `async` varied in range and ordering across runs, so their ratios are not a stable ranking); `nll` is compile-time only; FLUX compiles all 6 faster (0.29–0.64× compile time) |
| Concurrency, large, 8 threads (7 workloads) | Parity on `matrix` (1.00×) and `producer_consumer` (1.00×); FLUX much faster on `nested` (0.04×) and `steal` (0.29×); slower on `array` 1.34×, `reduce` 1.10×, `memory` 1.34× (baseline snapshot; the concurrency follow-up below updates `array`, `reduce` and `memory`) |
| Game CPU (2 workloads) | Parity: `particles` 0.99×, `sprites` 1.03×; FLUX Metal sprite render 19.6 ms GPU / 20.2 ms wall vs native Metal 47.0 / 47.4 ms |
| GPU Metal (8 workloads) | FLUX Metal wall time below Rust CPU on 7 of 8 (Rust rows are CPU baselines); within 0.84–1.09× of native Metal wall time, faster on `matmul` and `multi` in this run |

FLUX compiles faster (core CPU cold compile 49–76 ms versus 94–274 ms for Rust apart from one 650 ms outlier; Part 11 compile time 0.29–0.64× Rust) and produces 33.7–54.0 KB binaries versus 436.6–483.6 KB for Rust on these suites (decimal KB), but **FLUX does not beat Rust overall**: in the original full comparison, Rust was faster on standard-library sort, hash map, deque, RLE and parallel reductions, on `alloc_churn` and `str_build`, and on array/reduce/memory concurrency loops. The standard-library optimization follow-up below changes the `sort_i64`, `hashmap_i64` and `deque_i64` results; `bytes_rle` remains slower. The concurrency optimization follow-up below changes the `array`, `reduce` and `memory` results. Timings come from a shared, unpinned machine, so small differences are noise.

### Standard-library optimization follow-up (December 30, 2026)

Follow-up rerun after optimizing the three largest standard-library gaps. Large sizes, same Apple M3 host and methodology; the runner checked that all 72 variants produced identical output across languages. Full tables, code changes and caveats: [docs/BENCHMARKS.md](docs/BENCHMARKS.md#standard-library-optimization-pass-december-30-2026). Raw snapshots: [optimized stdlib](benchmarks/results/stdlib_2026-12-30_opt.json), [baseline stdlib](benchmarks/results/stdlib_2026-12-30.json), [interleaved A/B](benchmarks/results/stdlib_2026-12-30_ab.json).

| Workload (large) | FLUX optimized | FLUX baseline | Rust | Optimized FLUX / Rust | Interleaved A/B speedup |
|---|---:|---:|---:|---:|---:|
| `sort_i64` (1,000,000) | 6.75 ms | 54.55 ms | 19.55 ms | 0.35× | 6.72× |
| `hashmap_i64` (1,000,000) | 54.59 ms | 88.08 ms | 67.05 ms | 0.81× | 1.47× |
| `deque_i64` (4,000,000) | 13.72 ms | 37.97 ms | 20.14 ms | 0.68× | 2.40× |

On the official rerun, FLUX is faster than Rust on all three optimized workloads, plus `par_sum_f64` and `matmul_f32`; `bytes_rle` remains 1.18× slower. Baseline and optimized medians come from separate runs on a shared machine (10–30% run-to-run variation), so the interleaved pre/post binary runs (2 warm-ups, 9 alternating runs, median wall time) isolate the speedup better. `sort_i64` now uses stable radix sort for integer types, `HashMap<i64, i64>` uses direct scalar runtime operations, and `Deque<i64>` keeps its ring inline with inlined hot operations. These optimizations specialize integer sort and `HashMap<i64, i64>`/`Deque<i64>` operations; floating-point stable sort keeps merge sort, non-`i64` maps keep the generic callback ABI, and non-`i64` deques keep generic element operations on the new inline ring (all `Deque<T>` values use the inline 56-byte ring). No overall FLUX-versus-Rust claim is changed.

### Concurrency optimization follow-up (December 30, 2026)

Follow-up rerun after reducing parallel-loop dispatch overhead and fusing repeated canonical map and sum loops. Full tables, changes and caveats: [docs/BENCHMARKS.md](docs/BENCHMARKS.md#concurrency-optimization-pass-december-30-2026). Raw snapshots: [optimized concurrency](benchmarks/results/concurrency_2026-12-30_opt.json), [baseline concurrency](benchmarks/results/concurrency_2026-12-30.json), [interleaved A/B](benchmarks/results/concurrency_2026-12-30_ab.json).

| Workload (large, 8 threads) | FLUX optimized | FLUX baseline | Rust | Optimized FLUX / Rust | Interleaved A/B speedup |
|---|---:|---:|---:|---:|---:|
| `array` | 8.46 ms | 15.38 ms | 9.36 ms | 0.90× | 1.44× |
| `reduce` | 9.31 ms | 21.35 ms | 17.23 ms | 0.54× | 2.19× |
| `memory` | 7.44 ms | 13.05 ms | 8.50 ms | 0.88× | 1.50× |

On the official rerun FLUX is faster than Rust on all three optimized workloads at 8 threads and ahead of the C and C++ rows in that run; at 1 thread `array` and `memory` remain slower than Rust, while `reduce` is faster because the repeated integer sum does one pass and scales the result. Baseline and optimized medians come from separate runs on a shared machine, so the interleaved pre/post binary runs (2 warm-ups, 20 alternating-order runs at 8 threads, median wall time) isolate the speedup better. The runtime fast path uses a stack context and generation handshake instead of one job per task for a single active parallel region; compiler fusion handles repeated same-bounds map loops and invariant-bound integer repeated sums only, and other loop shapes keep existing lowering and fallback semantics. The rest of the concurrency suite (`matrix`, `nested`, `steal`, `producer_consumer`) was rerun too; `producer_consumer` remains at parity and the other rows remain ahead of Rust, though their shifts are not attributed to this pass; no overall FLUX-versus-Rust claim is changed.

### Earlier CPU/memory pass (Part 1–2, December 21, 2026)

Machine: Apple M3, 8 GB unified memory, 8 CPU cores (4P + 4E), 10-core GPU, macOS 27.2.0 (Darwin 27.2.0), `rustc 1.100.1`, Apple `clang 21.0.0`. FLUX and Rust were built with `-O2`-class optimization; C/C++ with `clang -O2`. The original CPU/memory suite is in `benchmarks/results/latest.json` (latest Part 5 run in `part5.json`, pre-Part-5 baseline in `part5_baseline.json`, interleaved old-vs-new codegen comparison in `part5_ab.json`; Part 1 at `part1.json`, pre-Part-2 baseline at `part2_baseline.json`); the Part 4 concurrency suite is in `benchmarks/results/concurrency_part4.json`, with pre-change baseline at `part4_baseline.json` and old-vs-new runtime scheduler comparison at `concurrency_part4_scheduler_baseline.json`. Each timing is the median of 5 or 7 process runs after one warm-up; all variants print the same verified output. Memory figures come from a macOS interposer over process-wide `malloc`/`realloc` and libc `memcpy`/`memmove` and include startup allocations (about 55 for a CPU-only program). Full data, definitions and caveats: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

Median wall time (lower is better):

| Workload | FLUX | Rust | C | C++ |
|---|---:|---:|---:|---:|
| `fib(38)` recursive (`i64`) | 101.6 ms | 101.1 ms | 104.2 ms | 104.7 ms |
| Sieve of Eratosthenes to 5,000,000 (`Vec<i32>`) | 17.5 ms | 19.6 ms | 16.7 ms | 16.6 ms |
| 256×256 `f64` matrix multiply (`Vec<f64>`) | 6.7 ms | 6.9 ms | 6.4 ms | 6.7 ms |
| 4096-element array update/sum, 2000 passes | 7.0 ms | 6.8 ms | 6.5 ms | 6.3 ms |
| 3×4,000,000 `f64` stream add, 10 passes | 32.7 ms | 35.3 ms | 29.5 ms | 40.6 ms |
| 8 tasks × 4,000,000 LCG steps (`spawn`/threads) | 8.4 ms | 10.2 ms | 8.1 ms | 8.1 ms |
| `Vec<i64>` growth to 4,000,000 pushes | 7.3 ms | 14.2 ms | 7.5 ms | 13.4 ms |
| `String` append of 200,000 × 8 bytes | 5.7 ms | 4.1 ms | 3.5 ms | 5.3 ms |
| 500,000 short `Vec` allocate/fill/drop cycles | 13.4 ms | 12.6 ms | 11.6 ms | 13.0 ms |

Peak RSS (MB, 10^6 bytes) and process-wide allocation events:

| Workload | FLUX RSS | Rust RSS | C RSS | C++ RSS | FLUX allocs | Rust allocs | C allocs | C++ allocs |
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

FLUX memory before (baseline runtime) → after (Part 2 runtime):

| Workload | Time (ms) | Peak RSS (MB) | Copy volume (MB) | Realloc calls | `posix_memalign` calls |
|---|---|---|---|---|---|
| `vec_grow` | 9.86 → 7.30 | 67.49 → 35.90 | 33.56 → 2.17 | 0 → 21 | 24 → 3 |
| `str_build` | 5.55 → 5.67 (noise) | 5.57 → 3.39 | 3.70 → 1.67 | 0 → 18 | 21 → 3 |
| `alloc_churn` | 15.72 → 13.42 | 1.72 → 1.69 | 0 → 0 | 0 → 0 | 500,003 → 3 |
| `par_sum` | 8.61 → 8.39 | 1.95 → 1.95 | 0 → 0 | 0 → 0 | 3 → 3 (alloc events 88 → 72) |

Memory-copy volume is libc-observed `memcpy`/`memmove` bytes; copies inlined into loads/stores are not visible. In `str_build`, FLUX's runtime copies each 8-byte append through libc (1.60 MB), while Rust/C inline those appends, so the meaningful change is the growth-copy component: about 2.1 MB before, 65 KB after. `realloc`-moved bytes are reported separately in the raw JSON and are not added to `copied_bytes` because libc `realloc` can call the interposed `memmove` when it moves a block.

**What changed in Part 2:** (1) `__flux_alloc`/`__flux_realloc` use `malloc`/`realloc` when alignment fits `max_align_t`, so vector and string growth can extend in place; `posix_memalign` remains only for larger alignments. (2) String growth uses `__flux_realloc` with an overflow-checked `len + extra + 1`, and the old buffer copy/free is gone. (3) A spawned task allocates one zeroed block for the job, argument slots and result instead of three separate allocations. (4) Metal buffer slots are reused with generation-tagged handles (stale handles are rejected), and freed buffers enter a bounded exact-size cache (64 MB total, at most 4 per size and 64 distinct sizes; otherwise released immediately). All ownership, drop-flag and bounds checks are unchanged. `tests/run.py` passes all examples, `--opt 0/1/2` differential checks, runtime/GPU checks and compile-fail tests with **0 failures**, including new `string_growth`, `vec_nested_grow`, `repeated_spawn` and `gpu_reuse` tests, MallocScribble runs of owned/string/vector growth paths, and a GPU runtime safety harness for cache bounds and stale/double-free handles. No garbage collector was added.

The Part 1 CPU pass changes remain in place: field-based `Vec` lowering, LLVM `nocapture`/`noalias` declarations, safe loop-versioning bounds-check elimination, and dead-phi cleanup. Absolute timings vary 10–30% between full runs, so the unchanged workloads above are not evidence of a CPU speedup; FLUX stays at parity with Rust on the original six microbenchmarks, and its binaries remain about 8× smaller than Rust's. **We do not claim FLUX beats Rust overall.**

Real GPU result on the same machine (December 21, 2026 run): `examples/gpu_add.flux` computes float vector add, SAXPY with an `f32` scalar argument, and `i32` scaling on the M3 GPU and prints `3, 3, 10.5, 7, 42`. A 16,777,216-element `f32` vector-add loop (20 launches, 64 MB per buffer) took 56.4–59.1 ms across three runs, about 68–71 GB/s effective bandwidth including launch/sync overhead (`benchmarks/gpu_bandwidth.flux`). `benchmarks/gpu_alloc.flux` performs 48 cycles of allocating, filling, reading and dropping a 4 MB shared buffer: the old bridge took 13.98 ms median and 214.78 MB peak RSS; slot reuse plus the bounded buffer cache reduced that to 2.08 ms median and 17.56 MB peak RSS with output `48` (`benchmarks/results/gpu_memory.json`). The CPU/GPU shared-memory zero-copy path is unchanged; the win comes from reusing Metal buffers instead of allocating fresh backing pages every cycle.

### Part 3 GPU pass (December 21, 2026)

`python3 benchmarks/gpu/run.py --trials 3` builds and verifies eight real M3 GPU workloads across FLUX, native Objective-C/Metal, C, C++ and Rust. Each row is: GPU ms / wall ms; CPU rows are wall ms. Raw medians and trials: `benchmarks/results/gpu_part3.json`; full definitions and caveats: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

| Workload | FLUX GPU / wall ms | Native Metal GPU / wall ms | C ms | C++ ms | Rust ms |
|---|---:|---:|---:|---:|---:|
| `vec_add` 16M f32 × 20 | 47.93 / 48.33 (84.0 GB/s) | 48.70 / 49.04 (82.7 GB/s) | 53.53 | 52.78 | 53.53 |
| `bandwidth` copy 16M f32 × 20 | 31.72 / 32.39 (84.6 GB/s) | 32.49 / 33.03 (82.6 GB/s) | 35.88 | 34.91 | 35.68 |
| `matmul` 512³ f32 × 5 | 4.07 / 4.77 (330 GFLOPS) | 2.19 / 2.52 (613 GFLOPS) | 46.30 | 46.27 | 46.36 |
| `reduce` 16M i32 × 10 | 10.65 / 11.22 | 11.89 / 12.38 | 13.44 | 12.34 | 11.15 |
| `image` 2048² stencil × 10 | 21.85 / 22.21 | 4.19 / 4.49 | 27.84 | 25.94 | 39.42 |
| `large_scale` 64M i32 × 4 | 25.82 / 26.18 | 25.16 / 25.71 | 34.99 | 30.04 | 33.34 |
| `multi` 4×2M add batched | 12.81 / 16.00 | 14.04 / 17.43 | 12.97 | 12.75 | 13.46 |
| `fused` affine 8M × 20 | 16.02 / 16.36 | 16.16 / 16.50 | 17.58 | 16.97 | 17.38 |

Measured findings: FLUX fuses scale+bias into one affine kernel for a **2.01×** wall-time reduction vs the unfused two-kernel sequence (native 2.00×; fused and unfused outputs both verified); batching four independent 2M-element adds per batch (10 batches) cuts wall time **1.75×** by medians vs sync-per-kernel (native 1.49×); 4×4 register blocking gives 4.07 ms GPU vs 13.91 ms for the 16×16 shared-memory tile with the same checksum; naive matmul probes show **1.83×** faster MSL from Part 2 to Part 3 guard batching/CSE alone (37.16 → 20.33 ms), and the explicit-grid 4×4 kernel reaches 4.77 ms wall. GPU utilization is 0.93–0.99 on sustained single workloads (`gpu_ms / wall_ms`, command-buffer active fraction; 0.80 for `multi`), encode overhead is 0.026–0.159 ms per timed batch of 4–20 launches, and peak RSS/setup are reported separately. Native Metal remains faster on `image` (4.9× wall) and `matmul` (1.9× wall); closing that gap needs broader GPU bounds/vector codegen, not fewer checks. Tests pass with **0 failures**, including `gpu_kernel_features.flux`, `gpu_div_guard_order.flux`, threadgroup compile-fail checks, and runtime safety tests for allocation overflow, invalid/stale launch handles, bad grid/group, hidden-length launch, repeated execution, churn and GPU timing (`benchmarks/results/gpu_part3_baseline_probes.json` preserves the before/after probe data).

### Part 4 concurrency pass (December 21, 2026)

The runtime scheduler now uses per-worker bounded Chase-Lev lock-free deques (LIFO local push/pop, FIFO stealing), a mutex-protected overflow global queue only on overflow, cache-line-padded workers, lock-free job state, 64 padded join wait-stripes (no per-job mutex/condvar), idle-worker rescan and wake heuristics, and a bounded 32-entry thread-local cache for small task blocks. `FLUX_THREADS` selects 1..32 workers (default logical CPU count); `shutdown_threads()` joins workers and a later spawn restarts the pool. Worker creation failures fall back cleanly (including to inline execution with zero workers). On Linux, `FLUX_AFFINITY=1` optionally pins workers; macOS exposes no public affinity API, so migration is reduced by local LIFO queues instead.

The compiler detects canonical innermost numeric loops over arrays/`Vec`s and reference parameters (`acc += a[i]` integer reduction, scalar map, in-place maps, two-array maps and scalar maps) and lowers them to dynamically chunked runtime loops (threshold 32,768 elements, 16,384-element chunks, atomic chunk counter, worker-count tasks). Explicit builtins `par_sum`, `par_scale`, `par_fill`, `par_add` and `par_matmul` cover integer/float numeric arrays and `Vec`s; `par_matmul` is `f64` with exact `n*n` lengths and borrow-checked non-aliasing. Small inputs or one worker take the sequential path. Bounded MPMC channels carry `i64` values (maximum 64 live slots, generation-tagged handles, atomic slot-reference fast path; close wakes blocked waiters and immediately invalidates the handle). Runtime completion events (`__flux_completion_new/signal/wait/free`) are ready for future CPU/GPU dependencies; the Metal backend was not rewritten.

Part 4 concurrency suite (`python3 benchmarks/concurrency/run.py --rebuild`, median wall ms, 8 threads; full small/large × 1/2/4/8-core data, CPU %, switches and RSS in `benchmarks/results/concurrency_part4.json`):

| Workload (large) | FLUX 8t | C 8t | C++ 8t | Rust 8t | FLUX 1t → 8t | FLUX CPU 8t |
|---|---:|---:|---:|---:|---:|---:|
| `matrix` 512×512 f64 | 7.63 | 7.47 | 8.12 | 7.52 | 23.14 → 7.63 ms (3.03×) | 396% |
| `array` 2M f64 × 2 maps × 4 passes | 12.60 | 9.23 | 10.33 | 9.64 | 16.48 → 12.60 ms (1.31×) | 287% |
| `reduce` 8M i64 × 16 | 20.35 | 17.07 | 19.23 | 17.64 | 28.56 → 20.35 ms (1.40×) | 423% |
| `nested` depth-11 binary tree | 3.44 | 122.68 | 148.59 | 147.29 | 13.19 → 3.44 ms (3.83×) | 278% |
| `steal` 8×128 branches | 3.21 | 8.74 | 8.86 | 12.12 | 7.85 → 3.21 ms (2.45×) | 128% |
| `producer_consumer` 2P/2C, 100k items each | 15.49 | 14.32 | 18.78 | 16.05 | 17.41 (4t) → 15.49 ms | 243% |
| `memory` 4M f64 × 8 passes | 11.54 | 8.30 | 8.88 | 8.14 | 17.60 → 11.54 ms (1.52×) | 341% |

Small workloads at 8 threads are startup-bound (FLUX 2.36–2.99 ms; nested 2.51 ms vs 127–150 ms for per-node OS threads). Same-source old-runtime (`7ac6f0c`) → Part 4 runtime medians: `nested` 3.97 → 3.52 ms (1.13×), `steal` 4.38 → 2.84 ms (1.54×), sequential spawn/join `spawn_many` 60.07 → 22.86 ms at 8 threads (2.63×) and 52.44 → 7.21 ms at 1 thread (7.27×), `par_sum` 7.98 → 7.98 ms (tie within noise). FLUX is at parity on matrix, faster than C/C++/Rust on nested and stealing and competitive on producer-consumer, while array, reduce and memory loops remain 15–42% slower than the best C/Rust loop because each separate parallel region pays job dispatch and join cost; context switches are far lower on nested (84 vs 13,540–14,955) and steal (71 vs 2,439–2,707). No claim is made that FLUX wins all workloads. The Part 4 suite reported **119 PASS, 0 failures**, including the 10-mode runtime safety harness under normal, ThreadSanitizer and ASan/UBSan builds, concurrency compile-fail/runtime-fail tests, reference-parameter auto-par tests and existing GPU checks; the Part 5 suite below reports 152 PASS, 0 failures plus 3 Rust unit tests. At the time of the Part 4 pass `spawn` accepted only Copy scalar arguments; the unreleased async completion now moves owned payloads/results and adds a `Task<T>` destructor (see the Async/await status row and [docs/LANGUAGE.md](docs/LANGUAGE.md)), while channels still carry only `i64` values.

### Part 5 compiler optimisation pass (December 21, 2026)

The optimizer now runs sparse conditional constant propagation (SCCP), dominator-scoped structural-hash GVN/CSE, alias-conservative dead-store elimination (DSE), CFG simplification with trampolines removed (preserving loop preheaders), redundant-branch threading, redundant cast elimination, power-of-two strength reduction (`mul`/unsigned `div`/`rem` to `shl`/`shr`/`and`), clearer PHI cleanup, LICM over all blocks of natural loops, constant-argument function specialisation, reachability-based dead-function removal, pure comptime call memoization (for example `fib(35)` now evaluates within the step budget), and the existing mem2reg, inlining and loop-versioning BCE passes. The LLVM backend now emits non-`main` functions as `internal nounwind`, sorts extern declarations for deterministic IR, adds `allocsize` attributes to the allocator runtime declarations and uses shifted GEPs for power-of-two `AddrIndex` strides. The driver maps `--opt 0..3` to matching `clang -O0..-O3`, uses `-mcpu=native` (aarch64) or `-march=native` (x86-64) at levels 2–3 with a retry without native on failure, links with `-Wl,-dead_strip` (macOS) or `-Wl,--gc-sections` (Linux), and caches native executables keyed by the exact optimised LLVM IR, runtime archive, host triple, opt level and GPU mode. `--stats` reports each pass's work; new regression programs cover SCCP, GVN/CSE, DSE, LICM/strength reduction, specialisation/dead functions, loop-parameter safety, CFG/casts, nested generics/borrowing, SIMD codegen and cache determinism.

Final CPU suite (`benchmarks/run.py`, same machine; `poly` added; medians in ms):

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

Runtime stays at parity within the suite's 10–30% run-to-run variance; do not read the small differences as a speedup. The deterministic compiler gains are larger: dead stripping cuts CPU-only FLUX binaries from about 75 KB to 34–35 KB (53 KB for `par_sum`, which uses the task runtime), disassembled text instructions from 5,652–5,929 to 44–1,334, with 52 SIMD instructions in `array_sum`, 32 in `mem_stream`, 28 in `matmul`, 26 in `sieve` and 18 in `par_sum`. Cold compile time stays 40–52 ms with about 39 MB peak compiler RSS (clang plus fluxc, unchanged from baseline); a warm cached build takes 4–6 ms (one 21 ms outlier) and 3–4 MB peak RSS. In an interleaved before/after A/B run (`part5_ab.json`, reproducible with `python3 benchmarks/ab_part5.py` from preserved pre-Part-5 IR), latest changes were −6.5% to +1.9% (matmul −6.5%, array_sum −6.3%, str_build −6.5%, alloc_churn −3.1%; others within ±2%), while earlier alternating runs showed different ±1–7% noise; this supports modest kernel gains, not a broad speedup. Tests pass with **152 PASS, 0 failures** plus 3 Rust unit tests, including `--opt 0/1/2/3` differentials across all examples and new optimizer programs, signed-zero/phi/comptime-memo regressions, Metal/GPU tests and the SIMD codegen check. Full methods, caveats and per-workload compiler metrics are in [docs/BENCHMARKS.md](docs/BENCHMARKS.md); architecture details are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

The December 2026 Part 6 pass adds CPU/GPU execution and scheduling. Non-blocking GPU futures (`gpu.launch_async`, `gpu.submit`, `gpu.wait/done/future_gpu_ns`) and an adaptive `sched.*` API run `add_f32`, `scale_f32`, `stencil_i32`, `matmul_f32` and `reduce_i32` on CPU, GPU or a hybrid split over shared-storage `GpuBuf` handles (zero staging copies on Apple unified memory). The runtime calibrates sustained CPU/GPU rates, encode/dispatch/roundtrip overheads and per-op hybrid contention, updates the profile online, falls back to CPU under memory pressure, and exposes stats/telemetry; async tasks are real `NSThread` workers with per-buffer dependencies, buffer lifetime pinning and bounded 256-slot generation tables. Measured on the M3 (`benchmarks/results/part6.json`, 3 trials, median): 512³ matmul runs 2.68× faster on forced GPU than CPU (4.993 vs 13.400 ms), auto picks GPU (5.768 ms); 16M reduction stays on CPU in auto (7.753 ms vs GPU 12.083 ms) and image mostly uses CPU/hybrid (auto 11.294, hybrid 8.919, GPU 22.082 ms); forced hybrid mixed stencil+matmul is 9.815 ms vs CPU 18.601 ms and native Metal 19.357 ms; auto mixed is 13.948 ms (1.39× native). All scheduler modes report 0 staging copies/transfers; auto/hybrid peak RSS is 582 MB vs 268–306 MB forced because calibration buffers are included. Auto selection varies with calibration noise, and auto is slower than the best forced mode on matmul/image/reduce/multi in this run (`multi` auto 15.253 vs CPU 14.445 ms); these limits are documented in [docs/BENCHMARKS.md](docs/BENCHMARKS.md) and [docs/GPU.md](docs/GPU.md). Tests pass with **160 PASS, 0 failures**, including async futures, scheduler ops/async/cpu-only tests, sync-after-async dependency ordering and C safety harness modes.

The December 2026 Part 7 pass adds a modular cross-platform GPU backend layer for Apple Metal, NVIDIA CUDA, Vulkan Compute and AMD ROCm/HIP. `--gpu-backend auto|metal|cuda|vulkan|rocm` (or `FLUX_GPU_BACKEND`) selects the backend; `auto` stays Metal on macOS and Vulkan elsewhere. Each backend owns device discovery, capability queries, device selection, kernel compilation, buffers, command submission, synchronisation/futures, error reporting and cleanup behind one runtime vtable (`runtime/gpu_backend.h`, `runtime/gpu_dispatch.c`) and compiler interface (`src/gpu/`). Portable language additions: host `gpu.backend()`, `gpu.device_count()`, `gpu.device_index()`, `gpu.select_device()`, `gpu.cap_unified_memory/max_threads/shared_bytes/subgroup_size/global_bytes()`, `gpu.cleanup()`; kernel `gpu.subgroup_size()`, `gpu.lane_id()`, `gpu.shuffle_i32/f32()`, and compile-time validated `gpu.directive("name", value)` tuning for CUDA, ROCm, Vulkan and Metal. Emit/inspection flags: `--emit-msl`, `--emit-cuda`, `--emit-hip`, `--emit-spirv <path>`.

Validation is explicit about hardware: **Metal** ran on the real Apple M3; **Vulkan** ran on the M3 only through MoltenVK 1.4.2 translation (not native Vulkan hardware or a vendor driver); **CUDA** and **ROCm/HIP** were validated only at the compiler level plus graceful unavailable diagnostics because no NVIDIA/AMD GPU or CUDA/ROCm toolkit exists here. Full details and limits are in [docs/GPU.md](docs/GPU.md). All 8 GPU workloads matched expected checksums on Metal and Vulkan (`benchmarks/results/gpu_part7.json`): FLUX Metal `vec_add` 47.88/48.26 ms GPU/wall and `fused` 15.90/16.27 ms; Vulkan via MoltenVK `vec_add` 47.74/48.46 ms and `fused` 15.95/16.51 ms (explicit fused kernel vs 32.9 ms unfused). The full Metal suite (`benchmarks/results/gpu_part7_metal.json`) keeps FLUX near native Metal on bandwidth-bound workloads (`vec_add` 47.96/48.32 vs 48.27/48.86 ms; `fused` 16.04/16.38 vs 15.95/16.30 ms) while native remains faster on `matmul` and `image`. CUDA/ROCm are recorded as unavailable and were not benchmarked. No automatic cross-kernel fusion pass was added; explicit fused kernels are portable. Full suite: **205 PASS, 0 failures, 0 skips**, including all pre-existing Metal tests plus new compiler/SPIR-V/directive, Vulkan runtime/safety-harness and unavailable-backend tests.

### Part 8 standard-library pass (December 21, 2026)

The standard library now has owned `HashMap`/`HashSet` (entry-interleaved open addressing with backward-shift deletion), `Deque`/`Queue` (power-of-two rings with in-place growth), `PriorityQueue`, `LinkedList` (arena blocks with node reuse), `Bytes`, `Vec`/`String` capacity helpers, stable and unstable sort, binary search, dedup, deterministic hashing, RLE, CRC32, floating statistics/reductions, deterministic parallel f32/f64 reductions, `matmul_f64`/`matmul_f32`, and explicit `gpu.upload`/`gpu.download` for f32/i32 buffers. `HashMap` supports `String` keys and owned values (`String`, `Bytes`, `Vec<T>`, and supported structs/enums); `Deque` and `LinkedList` support `String`, `Vec<T>`, and supported struct/enum elements, with compiler-generated drop/clone callbacks for recursive cleanup and cloned accessors. Ownership, move/drop and borrow checking extend to every collection; float ordering, NaN/signed-zero, dedup equality, chunked parallel reductions, and GPU transfer contracts are documented in [docs/LANGUAGE.md](docs/LANGUAGE.md). Tests now report **271 PASS, 0 failures, 0 skips** (plus 3 Rust unit tests), including collection/algorithm/numeric tests, 22 new compile-fail checks, runtime-fail bounds/capacity/length/empty tests, allocation-failure injection, a model-checked C runtime harness under ASAN/UBSAN and TSAN, concurrency modes, macOS `leaks` (0 leaks) and Metal GPU upload tests.

Part 8 benchmarks (`python3 -u benchmarks/stdlib/run.py`, raw data `benchmarks/results/part8.json`; 72 output-verified variants, medians of 5 runs): large `hashmap_i64` FLUX 71.17 ms vs Rust 66.65/C 39.71/C++ 60.14 ms (57 allocations vs C++ 632,747; FLUX RSS 52.0 MB vs Rust 37.6 MB due to its ≤75% power-of-two table); stable `sort_i64` FLUX 43.69 ms vs Rust 19.93/C++ 22.02/C `qsort` 54.20 ms (copy volume 1.12 MB vs Rust 64.2/C 170.3 MB); `deque_i64` FLUX 30.86 ms vs Rust 20.23/C 17.83/C++ 24.68 ms with RSS matching Rust (35.9 vs 36.1 MB); `bytes_rle` FLUX 22.32 ms vs Rust 20.66/C 18.18/C++ 19.21 ms; `par_sum_f64` FLUX 7.34 ms / 13.1 GB/s vs Rust 7.27/C 6.09/C++ 9.52 ms; `matmul_f32` n=384 FLUX 3.48 ms / 32.5 GFLOPS vs Rust 7.14/C 6.66/C++ 6.53 ms (FLUX uses the CPU worker pool; the other baselines are single-threaded). FLUX compiles these benchmarks in 42–70 ms (median 46 ms) at ~40 MB compiler RSS with 34–54 KB binaries vs Rust 95–451 ms/104–114 MB/437–484 KB. Large hash map, stable sort and deque show FLUX behind Rust/C or varying within run noise; every run's process-variance caveat and full per-size tables are in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

### Part 9 profiling and performance intelligence pass (December 21, 2026)

FLUX now has an opt-in profiler integrated into the compiler and runtime. `fluxc profile` instruments LLVM IR (function enter/exit timing, inline `atomicrmw` branch counters, memcpy hooks), runs the program and writes a `flux-profile-v1` JSON profile; `fluxc report` renders text or `flux-analysis-v1` JSON with CPU, GPU, memory, allocation, thread and copy sections plus evidence-backed recommendations and optional before/after comparisons. Normal builds link no profiler object, emit no profiler IR, and pay no locks, timers or memory tracking; `FLUX_PROF_DISABLE=1` disables an instrumented binary. CPU profiling measures function calls/self/total/max time, process/CPU utilisation, per-thread worker utilisation, exact branch counts, task joins/idle/steals and allocation/memcpy patterns; hardware cache/branch/cycle counters are read on Linux via `perf_event_open` and reported as `null` with a reason when unavailable (macOS). Memory profiling tracks allocation/reallocation/free calls and bytes, size histogram, peak live/RSS, lifetime, leak samples and internal fragmentation. Metal GPU profiling uses real command-buffer timestamps, transfers, encode/submit/sync/dependency waits, GPU memory and scheduler job counters; unavailable hardware utilisation/bandwidth counters are never fabricated. `--profile-use` applies PGO: hot/cold attributes, hot-first inlining/specialisation, branch weights metadata, code layout, extra hot-loop passes and a CPU scheduler hint when measured GPU overhead exceeds kernel time, all validated before emission and checked for output equivalence.

Part 9 benchmarks (`python3 benchmarks/profile/run.py`, raw data `benchmarks/results/part9.json`; medians of 7 normal/PGO runs and 3 profiled runs) on the Apple M3: small 8.03 ms normal vs 8.30 ms profiled (+3.4%), medium 23.79 vs 24.41 ms (+2.6%), large 72.34 vs 74.01 ms (+2.3%); instrumentation-only/no-output overhead is 5.7%/2.3%/1.5%, peak RSS overhead 1.8–3.7%, JSON/text report generation 2.8–3.0 ms, and accuracy checks passed (top-function share 99%, main-time/wall 0.999+, repeatable branch counts, self-reported RSS within 1.8% of `/usr/bin/time -l`). PGO outputs match normal outputs and emit 2 hot functions, 10 branch weights, 4 specialisation clones, 9 hot-loop passes and 2 layout hints; measured PGO runtime deltas are within noise (-0.7% to +0.9%), so no speedup is claimed. Metal GPU tests on real hardware verify kernel timestamps, sync delay, upload/download bytes and memory tracking while reporting unavailable hardware utilisation/bandwidth honestly. Full limits and schemas are in [docs/PROFILING.md](docs/PROFILING.md).

### Part 10 final audit, game benchmarks and release pass (0.2.0, December 21, 2026)

The release audit removed all 10 compiler warnings, fixed `fluxc help` (stdout, exit 0), added `fluxc doctor`, `scripts/install.sh` and `Makefile`, replaced the stable-sort merge tail copy with `memcpy`, and added game-engine workloads (2D particles, sprite transform/culling, and a Metal soft-sprite render compared to native Metal). Final reruns of all suites are aggregated in `benchmarks/results/part10.json` and reported with losses in [docs/FINAL_BENCHMARKS.md](docs/FINAL_BENCHMARKS.md). Highlights on Apple M3: FLUX wins `vec_grow` and beats Rust/C++ on `mem_stream`, is at parity on `fib`/`matmul`/`poly`/`par_sum`, loses `sieve`/`array_sum` to C/C++ and `str_build`/`alloc_churn` to C, and wins `matmul_f32` (5.56 ms, 20.4 GFLOPS); it loses on stdlib `sort_i64` vs Rust (43.21 vs 20.08 ms), `hashmap_i64`/`deque_i64` vs C (~1.8×), game `particles` vs C/C++ (1.17×), concurrency `memory`/`array`/`reduce`/`producer_consumer`, GPU `image` (22.66 vs native Metal 4.22 ms) and `matmul` (4.48 vs 2.14 ms), and the game GPU sprite render (44.41 vs native Metal 29.85 ms, 1.49× slower) with matching checksums. PGO runtime deltas were within noise (medium −1.7%, large +0.0%; small +13.1% is startup noise and not claimed). CUDA/ROCm remain unverified without hardware, Vulkan only tested through MoltenVK, Linux and macOS x86-64 untested, and Windows unsupported. Full test suite: **308 PASS, 0 failures, 0 skips**; zero compiler warnings; install script smoke-tested.

### Part 11 language expansion and 0.3.0 release (December 27, 2026)

Part 11 adds native enums and pattern matching, methods/impls/traits, modules and imports with visibility, closures and callable types, non-lexical lifetimes, and an `async fn`/`.await` foundation built on the existing task pool. The Part 11 FLUX-versus-Rust suite benchmarks six paired workloads with verified checksums, compile time, binary size and peak RSS; results go both ways, and the async benchmark measures eager task fan-out/fan-in, not a lazy poll scheduler. Final verification is **433 PASS, 0 failures, 0 skips** plus 5 Rust tests, with a warning-free release build. Feature details, limits, benchmark tables and the Part 11 audit are in [docs/PART11_RELEASE.md](docs/PART11_RELEASE.md); release notes are in [CHANGELOG.md](CHANGELOG.md).

## Repository layout

```text
src/            fluxc compiler (lexer, parser, sema, borrow, IR, opt, LLVM emitter, Metal emitter, gpu/ backend emitters, driver)
runtime/        C runtime (flux_rt.c, flux_std.c, profiler flux_prof.c/.h with weak defaults), GPU dispatcher/backend ABI (gpu_backend.h, gpu_dispatch.c), Metal bridge (flux_metal.m), dynamic CUDA/Vulkan/ROCm runtimes (flux_cuda.c, flux_vulkan.c, flux_rocm.c)
examples/       working FLUX programs
tests/          example runner, opt0-vs-opt3 differentials, optimizer/SIMD/cache regressions, runtime-fail/GPU tests, Part 7 backend compiler/runtime/safety tests, compile-fail safety tests
benchmarks/     FLUX/Rust/C/C++ CPU benchmark sources/results; benchmarks/stdlib/ has the Part 8 standard-library suite (6 workloads × 4 languages × 3 sizes); benchmarks/profile/ has the Part 9 profiler/PGO suite; benchmarks/concurrency/ has the Part 4 concurrency suite; benchmarks/gpu/ has the GPU suite (Part 3 FLUX/native Metal/C/C++/Rust runner plus Part 7 run_backends.py cross-backend runner); benchmarks/sched/ has the Part 6 CPU/GPU/hybrid/auto scheduler suite; benchmarks/game/ has the Part 10 game-engine suite (particles, sprites, Metal sprite render)
scripts/        install.sh release installer
Makefile        build, test, install, bench and release-check targets
docs/           language, architecture, GPU, benchmarks, profiling, install, audit, final benchmarks and roadmap documentation
```

## Documentation

- [docs/LANGUAGE.md](docs/LANGUAGE.md) — syntax, types, ownership, builtins, GPU restrictions
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — compiler pipeline, IR, optimizer, runtime ABI
- [docs/GPU.md](docs/GPU.md) — Metal execution model, Part 7 portable GPU backend architecture, APIs, directives, validation status and limits
- [docs/PROFILING.md](docs/PROFILING.md) — Part 9 profiler architecture, CLI, schemas, recommendations, PGO and benchmarks
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md) — methodology, full results, analysis
- [docs/FINAL_BENCHMARKS.md](docs/FINAL_BENCHMARKS.md) — Part 10 final release benchmark report with losses, caveats and raw-data map
- [docs/INSTALL.md](docs/INSTALL.md) — installation, platform status, reproducible build instructions and limits
- [docs/AUDIT.md](docs/AUDIT.md) — Part 10 audit findings, fixes, verification and known limitations
- [docs/PART11_RELEASE.md](docs/PART11_RELEASE.md) — Part 11 release report: features, limits, benchmarks, audit and verification
- [CHANGELOG.md](CHANGELOG.md) — version history
- [docs/ROADMAP.md](docs/ROADMAP.md) — what is needed to beat Rust safely

## License

Apache-2.0. See [LICENSE](LICENSE).
