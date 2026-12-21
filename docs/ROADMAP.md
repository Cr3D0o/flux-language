# FLUX Roadmap

## Stage 0 — Working foundation (done, v0.1.0)

- Independent frontend: lexer, parser, AST, type checker, monomorphization, comptime evaluation, borrow checker.
- Own typed SSA IR, optimizer passes, structural IR verifier, LLVM IR emitter, Metal Shading Language emitter.
- C runtime, pthread work-stealing pool, Objective-C Metal bridge with runtime MSL compilation.
- Ownership, moves, drop flags, lexical loans, bounds/division/shift guards, `unsafe` raw pointers and C FFI.
- Working GPU kernels (`f32`, `i32`) on the Apple M3, verified results and bandwidth measurement.
- Cross-language benchmark suite and committed raw results; honest README, language, architecture, GPU, and benchmark docs.

## Stage 1 — Performance: match or beat Rust on the measured loops without weakening safety (in progress; CPU, memory, GPU, concurrency and compiler-optimisation passes done)

The December 2026 CPU pass closed most of the measured gap without removing memory-safety checks:

- **Done:** field-based `Vec` lowering (`__flux_vec_alloc`, `__flux_vec_push_grow`, direct field stores/loads, `__flux_free`) so `{ptr,len,cap}` stays in SSA and does not escape to runtime calls.
- **Done:** LLVM declarations with `nocapture`, `noalias` allocator returns, `nounwind`, and `noreturn cold nounwind` bounds failure, enabling metadata promotion and LLVM auto-vectorization of inner loops.
- **Done:** safe innermost-loop bounds-check elimination by loop versioning: a preheader range guard proves `index < len` for the whole range, a cloned fast loop drops proven checks, and the original checked loop remains as the fallback. Tests cover guard-true and guard-false paths; `--stats` reports removed checks.
- **Done:** DCE dead-phi cycle cleanup; benchmark suite expanded to `fib`, `sieve`, `matmul`, `array_sum`, `mem_stream`, and `par_sum` across FLUX/Rust/C/C++, with wall time, peak RSS, compile time, CPU time, and CPU utilisation recorded in `benchmarks/results/latest.json`.
- **Result (latest run, microbenchmarks):** FLUX 18.06 ms vs Rust 18.44 ms on `sieve` (was 26.06 vs 18.83) and 7.02 vs 7.03 ms on `matmul` (was 14.24 vs 6.59); parity on `fib` (0.99×) and `array_sum` (1.02×), ahead on `mem_stream` (0.89×) and `par_sum` (0.90×). Absolute times vary 10–30% with machine load; an earlier run measured `sieve` 14.44 vs 15.76 ms and `matmul` 5.59 vs 4.83 ms. See [BENCHMARKS.md](BENCHMARKS.md) for variance and caveats.

The December 2026 memory pass (Part 2) kept the CPU work above and removed measured allocation/copy overhead without changing ownership, bounds checks or adding a GC:

- **Done:** `__flux_alloc`/`__flux_realloc` now use libc `malloc`/`realloc` when alignment fits `max_align_t` (all current FLUX layouts), keeping `posix_memalign` + copy only for larger alignments. `Vec` growth can extend in place; `String::reserve` uses `__flux_realloc` with an overflow-checked `len + extra + 1` and copies only live bytes in the fallback.
- **Done:** `__flux_task_spawn` allocates one zeroed block for the job, argument slots and result instead of three allocations; `join` frees it once.
- **Done:** Metal handles are generation-tagged with reusable slots, stale handles are rejected, and freed buffers use a bounded exact-size cache (64 MB total, 4 per size, 64 distinct sizes). Host/device shared-memory zero-copy is unchanged.
- **Done:** macOS interposer (`benchmarks/mem_track.c`) integrated into `benchmarks/run.py`; three cross-language workloads (`vec_grow`, `str_build`, `alloc_churn`) measure peak RSS, allocation counts/bytes and copy volume; GPU allocation churn (`gpu_alloc`) measured separately.
- **Result:** `vec_grow` peak RSS 67.49 → 35.90 MB, copy volume 33.56 → 2.17 MB, time 9.86 → 7.30 ms (matches C at 7.55 ms, RSS within 0.2 MB of Rust/C; baseline matched C++'s allocate-copy-free RSS); `str_build` RSS 5.57 → 3.39 MB, growth copies ~2.1 MB → 65 KB (time 5.55 → 5.67 ms, within noise; Rust/C append inlining still faster); `alloc_churn` `posix_memalign` calls 500,003 → 3 with the same 500,055 allocations and time 15.72 → 13.42 ms; `par_sum` allocation events 88 → 72. GPU `gpu_alloc` (48 × 4 MB cycles) 13.98 ms / 214.78 MB peak RSS → 2.08 ms / 17.56 MB, while `gpu_bandwidth` stayed 56.4–59.1 ms (68–71 GB/s). Full test suite: 0 failures, including new string/nested-vector growth, repeated spawn/join and GPU reuse tests, plus MallocScribble runs. See [BENCHMARKS.md](BENCHMARKS.md) for raw data (`part2_baseline.json`, `latest.json`, `gpu_memory.json`).

The December 2026 GPU pass (Part 3) kept the CPU and memory work above and improved the Metal backend and code generator without weakening safety:

- **Done:** `gpu.launch_threads(kernel, grid, group, args...)` explicit launch configuration; `gpu.threadgroup::<T>(len)` shared memory, `gpu.local_id()`, `gpu.group_id()`, `gpu.group_size()`, `gpu.barrier()`; fixed kernel `if`/`else` block checking; runtime validation for invalid/stale launch handles, grid/group bounds and oversized threadgroups.
- **Done:** MSL emitter combines per-statement slice/shared guards into one branch, CSEs index temporaries, applies lexical bounds facts from immutable `if i < slice.len()` / `for k in 0..slice.len()`, falls back to sequential guards for nested indices, flushes guards before division/remainder loads, and guards compound `/=`/`%=` divisors. Threadgroup arrays are compile-time limited to 32 KB total per kernel. Runtime fills hidden slice lengths from stored buffer counts, reuses one compute encoder per pending command buffer under a lock, sizes automatic threadgroups from `threadExecutionWidth` starting at 256, validates launches, evaluates `grid`/`group` before kernel arguments, and reports GPU batch time with `gpu.last_gpu_ns()`.
- **Done:** eight-workload GPU suite (`vec_add`, `bandwidth`, `matmul`, `reduce`, `image`, `large_scale`, `multi`, `fused`) compared with native Objective-C/Metal, C, C++, and Rust; runner verifies checksums, separates setup/encode/GPU/wall/process/compile time, records peak RSS and utilization (`benchmarks/gpu/run.py`, `benchmarks/results/gpu_part3.json`). Before/after probes vs commit `9948388` are in `benchmarks/results/gpu_part3_baseline_probes.json`.
- **Result:** FLUX `vec_add` 47.93 ms GPU / 48.33 ms wall (84.0 GB/s) vs native 48.70/49.04 ms (82.7 GB/s), Rust/C/C++ 52.8–53.5 ms; `matmul` 4.07 ms GPU / 4.77 ms wall (330 GFLOPS) vs native 2.19/2.52 ms (613 GFLOPS), C/C++/Rust ~46.3 ms (29 GFLOPS); fusion 32.79 → 16.36 ms wall (2.01×); batched vs serialized launches 28.01 → 16.00 ms (1.75× by medians); naive matmul probe 37.16 → 20.33 ms (1.83×) from MSL guard codegen alone. Native Metal remains faster on `image` (4.49 vs 22.21 ms wall) and `matmul` (2.52 vs 4.77 ms); remaining gap is bounds-guard/vector codegen quality. Full test suite: 0 failures, including `gpu_kernel_features.flux`, `gpu_div_guard_order.flux`, threadgroup compile-fail checks, and expanded runtime launch/overflow/churn safety harness. See [BENCHMARKS.md](BENCHMARKS.md) and [GPU.md](GPU.md).

The December 2026 concurrency pass (Part 4) keeps the CPU, memory and GPU work above and rebuilds the CPU task runtime:

- **Done:** fixed-capacity Chase-Lev lock-free local deques per padded worker, global overflow queue, lock-free job state, 64 padded join wait-stripes (no per-job mutex/condvar), idle-worker rescan/wake heuristics, bounded thread-local cache for small task blocks, single-allocation large payloads, optional Linux affinity (`FLUX_AFFINITY=1`, unavailable on macOS), and `FLUX_THREADS` 1–32 with graceful worker-creation failure fallback.
- **Done:** `cancel(task)`, `shutdown_threads()` with pool restart, runtime one-shot completion events (`__flux_completion_*`, C ABI for future CPU/GPU dependencies), and bounded MPMC `i64` channels (64 slots, generation handles, atomic slot-ref fast path, close/reclaim).
- **Done:** compiler auto-parallel lowering for canonical numeric loops (integer reduction, scalar fill/map/compound map, two-array map, scalar map) with 32,768-element threshold, 16,384-element dynamic chunks and sequential fallback; explicit `par_sum`, `par_scale`, `par_fill`, `par_add`, `par_matmul`; borrow-checked non-aliasing and runtime bounds/length checks. `--stats` reports auto-parallel loops.
- **Done:** seven-class concurrency benchmark suite (`benchmarks/concurrency/run.py`: matrix, array, reduce, nested, steal, producer_consumer, memory; small/large, 1/2/4/8 threads, FLUX/C/C++/Rust) recording wall time, CPU/thread utilisation, context switches, peak RSS, instructions/cycles and output parity; raw results in `benchmarks/results/concurrency_part4.json`, scheduler old-vs-new comparison in `concurrency_part4_scheduler_baseline.json`, pre-change baseline in `part4_baseline.json`.
- **Result:** FLUX `matrix` 7.63 ms (3.03× from 1 to 8 threads, 396% CPU, parity with C/Rust 7.47–7.52 ms); `nested` 3.44 ms vs C 122.68/Rust 147.29 ms; `steal` 3.21 ms vs C 8.74/Rust 12.12 ms; `producer_consumer` 15.49 ms vs C 14.32/C++ 18.78/Rust 16.05 ms; `array` 12.60 vs C 9.23, `reduce` 20.35 vs C 17.07, `memory` 11.54 vs C 8.30 ms remain loop-dispatch slower. Same-source old runtime → Part 4: `nested` 3.97→3.52 ms, `steal` 4.38→2.84 ms, sequential spawn/join 60.07→22.86 ms at 8 threads (52.44→7.21 ms at 1), `par_sum` tie 7.98 ms. Part 4 full suite: **119 PASS, 0 failures**, including the 10-mode concurrency runtime harness under normal, ThreadSanitizer and ASan/UBSan, nested/cancel/shutdown/worker-failure/channel/par/reference-parameter tests, and existing GPU checks. See [BENCHMARKS.md](BENCHMARKS.md).

The December 2026 compiler optimisation pass (Part 5) keeps the earlier work and strengthens the FLUX SSA optimizer, LLVM codegen and compilation pipeline without changing safety rules:

- **Done:** sparse conditional constant propagation (SCCP), dominator-scoped structural-hash GVN/CSE, alias-conservative alloca DSE, CFG simplification/trampoline removal preserving loop preheaders, redundant-branch threading, redundant cast elimination, power-of-two strength reduction, trivial-phi cleanup, all-block LICM (excluding trapping/poison-prone div/rem/float-to-int), constant-argument function specialisation, reachability-based dead-function removal, and existing mem2reg/inlining/BCE passes. Pure `comptime fn` calls are memoized within each constant evaluation (so `fib(35)` fits the existing step budget); each new pass has a `--stats` counter and optimizer regression coverage.
- **Done:** LLVM emission improvements: sorted extern declarations for deterministic IR, `internal nounwind` non-`main` definitions, `allocsize` allocator attributes, shifted GEPs for power-of-two `AddrIndex` strides; driver maps `--opt 0..3` to matching `clang -O0..-O3`, adds `-mcpu=native` (aarch64) / `-march=native` (x86-64) at levels 2–3 with retry fallback, uses `-Wl,-dead_strip`/`-Wl,--gc-sections`, and caches native executables keyed by exact optimised LLVM IR, runtime archive, host triple, opt level and GPU flag in `FLUXC_CACHE_DIR` (default system temp `fluxc-cache`; empty disables).
- **Done:** `poly` scalar benchmark added to FLUX/Rust/C/C++; `benchmarks/run.py` records disassembled instruction/SIMD/load-store counts, cold and warm compiler peak RSS, repeated-build time and the fresh-cache build path; raw results in `benchmarks/results/part5.json`, baseline in `part5_baseline.json`, controlled interleaved comparison in `part5_ab.json` (reproducible with `benchmarks/ab_part5.py` and preserved IR in `part5_baseline_ir/`).
- **Result:** FLUX CPU binaries shrink from ~75 KB to 34–35 KB (53 KB for task-using `par_sum`) and disassembled text instructions fall from ~5,700–5,900 to 44–1,334; `array_sum`/`mem_stream`/`matmul`/`sieve`/`par_sum` contain 52/32/28/26/18 SIMD instructions. Cold compile stays 40–52 ms at ~39 MB peak RSS; warm cached builds take 4–6 ms (one 21 ms outlier) and 3–4 MB peak RSS. Runtime remains at parity with modest kernel gains within the suite's 10–30% variance (latest interleaved A/B: −6.5% to +1.9%, with matmul/array_sum/str_build around −6% and earlier runs varying); no broad kernel speedup is claimed. The single audit hardening fixed a confirmed SCCP signed-zero miscompile via bitwise float identity, filtered stale PHI edges against live predecessors, added predecessor validation to the IR verifier, strengthened cache keys with host CPU/clang identity, and added unit and signed-zero/branch-threading regressions. Full suite: **152 PASS, 0 failures** plus 3 Rust unit tests, including `--opt 0/1/2/3` differentials, new optimizer/SIMD/cache tests and all existing Metal/GPU tests. See [BENCHMARKS.md](BENCHMARKS.md).

Remaining work (CPU after Part 5; GPU follow-ups are in Stage 4):

1. **Generalize BCE and parallel loop fusion** — extend BCE beyond canonical innermost loops, and reduce repeated parallel-region dispatch/join cost on small successive loops (the main measured gap on `array`, `reduce` and `memory`).
2. **Alias metadata for borrowed slices** — add `noalias`/restrict information where FLUX ownership rules guarantee distinct access; investigate remaining small gaps against Rust/C and verify x86-64/AVX2/AVX-512 and Linux paths on real hardware.
3. **Specialize more hot runtime builtins** — `String::push_str` fast path (still a runtime call and libc `memcpy` per append; measured `str_build` near 4.8–5.8 ms vs C/Rust 4.0–4.9 ms), `gpu.alloc` fill fast paths, and reduce remaining runtime call overhead; keep old runtime entry points compatible.
4. **Memory follow-ups** — measure and, only where beneficial, tune the GPU cache bound/TTL for different workloads, reduce over-allocation when constructing exact-size `String` values (current growth policy starts at 8 bytes and doubles), and evaluate a small-object reuse strategy only if a new benchmark shows allocator churn is still material. Do not rewrite the allocator without evidence or weaken drop/ownership guarantees.
5. **Optimizer infrastructure** — add scalar evolution and broader range analysis, explicit loop interchange/fusion/unswitching and custom vectorisation where LLVM's pipeline is insufficient, revisit inlining heuristics for small multi-block functions and call overhead, strengthen IR type/dominance verification, and add property tests plus optimizer differential coverage for every new transformation.
6. **Re-measure for stability and cache scope** — run repeated alternating measurements on the ten workloads (including peak RSS and copy volume); target stable parity or lead on all, and keep peak RAM at or below Rust. Expand the whole-program cache toward dependency-level incremental compilation and garbage-collect stale cache entries. Update docs only after measurements.

## Stage 2 — Language completeness

- Enums with payloads, `match`, destructuring, exhaustive checking.
- Traits/interfaces, generic bounds, operator naming; user-defined methods/`impl` blocks.
- Closures and function values, function pointers in FFI, callbacks.
- Modules, imports, visibility, separate compilation, package manifest.
- Standard library: file/console/process arguments and environment, integer parsing/formatting, string formatting, iterators, maps/sets, basic math/time.
- `u8`/`u32`/`i8`/`i16`/`u16` integer types with explicit casts and overflow semantics.
- Better compile-time evaluation: arrays/structs in constants, loops in comptime functions where safe, const generics beyond array lengths.

## Stage 3 — Ownership and memory model

- Non-lexical lifetimes (NLL) and borrow checker at control-flow joins.
- Returning references with explicit lifetimes or inferred region restrictions.
- References in struct fields/arrays/`Vec` where sound, plus slicing `&[T]` on CPU.
- Drop elaboration for all partially moved paths; `Task` handle Drop (join or cancel); `gpu.sync`/error propagation.
- Checked arithmetic operators or explicit wrapping/saturating variants, with LLVM overflow intrinsics; decide default semantics.
- Safe shared-memory concurrency primitives (atomics, mutex/rwlock, barriers) and typed/owned channels on top of the Part 4 thread pool (`cancel`, `shutdown_threads`, bounded `i64` channels and canonical parallel loops/builtins are done); scoped tasks, task error propagation and `Task` Drop.

## Stage 4 — GPU expansion

- **Done in Part 3:** explicit grid/threadgroup sizes (`gpu.launch_threads`), threadgroup shared memory and barriers, local/group/threadgroup builtins, automatic threadgroup configuration, `gpu.last_gpu_ns()` GPU timing, runtime-filled hidden lengths, command-encoder reuse, MSL guard batching/CSE and lexical bounds-fact elimination, and a native-Metal/C/C++/Rust benchmark suite.
- Broader GPU range/bounds-fact analysis and vector (`float4`) loads to close the remaining `image`/`matmul` gap against native Metal without removing safety checks; automatic kernel fusion pass (Part 3 fusion is explicit).
- Kernel helper functions with inlining; shared device functions; constant buffers/structs; typed scalar parameters beyond current set (without `f64` unless Metal adds it); atomics; simdgroup operations; texture support.
- Async launch handles and per-kernel errors instead of fatal errors; multiple queues; pipelining; better shared-memory/cache policy tuning. The runtime completion-event primitive added in Part 4 is the base for CPU/GPU dependency waits (not yet wired to Metal).
- Precompile MSL at `fluxc` build time if/when the Metal CLI toolchain is available, while keeping runtime compilation as fallback; compile-time MSL syntax checks.
- Other GPU backends (CUDA/HIP/WebGPU) behind clean interfaces; no fake results. CUDA/Vulkan/ROCm are out of scope for Part 3.

## Stage 5 — Tooling and platform

- Debug info (DWARF) and stack traces with source spans; runtime panic messages with file/line.
- Language server, formatter, package manager, dependency-level incremental compilation (the Part 5 whole-program IR-keyed build cache is done), cache pruning/eviction.
- Test x86-64 macOS, Linux (arm64/x86-64), Windows; CI matrix; fuzz the parser/typechecker/optimizer; sanitizer runs for the runtime and generated code.
- Verify the IR verifier against deliberately broken IR; property tests for optimizer passes (semantics preservation on deterministic test inputs).
- Stabilize ABI v1 and document the runtime interface.

## Non-goals for now

- Claiming performance superiority without reproducible measurements in `benchmarks/results/`.
- Replacing the LLVM backend with a custom machine-code backend until the frontend, optimizer, and standard library are richer; a self-hosted backend is a long-term option, not a prerequisite for a useful systems language.
- Fake GPU results, simulated Metal, or benchmarks that skip bounds checks only for FLUX while comparing to safe Rust.
