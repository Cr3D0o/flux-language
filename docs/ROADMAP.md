# FLUX Roadmap

## Stage 0 — Working foundation (done, v0.1.0)

- Independent frontend: lexer, parser, AST, type checker, monomorphization, comptime evaluation, borrow checker.
- Own typed SSA IR, optimizer passes, structural IR verifier, LLVM IR emitter, Metal Shading Language emitter.
- C runtime, pthread work-stealing pool, Objective-C Metal bridge with runtime MSL compilation.
- Ownership, moves, drop flags, lexical loans, bounds/division/shift guards, `unsafe` raw pointers and C FFI.
- Working GPU kernels (`f32`, `i32`) on the Apple M3, verified results and bandwidth measurement.
- Cross-language benchmark suite and committed raw results; honest README, language, architecture, GPU, and benchmark docs.

## Stage 1 — Performance: match or beat Rust on the measured loops without weakening safety (in progress; CPU and memory passes done)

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

Remaining work:

1. **Generalize BCE** — extend beyond canonical innermost loops: nested/outer loops, loops with live-out values, multiple indices/induction variables, wider affine offsets, and hoisting guards out of enclosing loops to reduce per-k guard cost in `matmul`.
2. **Alias metadata for borrowed slices** — add `noalias`/restrict information where FLUX ownership rules guarantee distinct access; investigate the remaining `matmul` and `array_sum` gap against Rust/C.
3. **Specialize more hot runtime builtins** — `String::push_str` fast path (still a runtime call and libc `memcpy` per append; measured `str_build` 5.67 ms vs Rust 4.13 ms / C 3.50 ms), `gpu.alloc` fill fast paths, and reduce remaining runtime call overhead; keep old runtime entry points compatible.
4. **Memory follow-ups** — measure and, only where beneficial, tune the GPU cache bound/TTL for different workloads, reduce over-allocation when constructing exact-size `String` values (current growth policy starts at 8 bytes and doubles), and evaluate a small-object reuse strategy only if a new benchmark shows allocator churn is still material. Do not rewrite the allocator without evidence or weaken drop/ownership guarantees.
5. **Optimizer infrastructure** — add scalar evolution and broader range analysis, revisit inlining heuristics for small multi-block functions and call overhead, and add IR-level pass tests plus optimizer differential coverage for every new transformation.
6. **Re-measure for stability** — run repeated alternating measurements on the nine workloads (including peak RSS and copy volume); target stable parity or lead on all, and keep peak RAM at or below Rust. Update docs only after measurements.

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
- Safe shared-memory concurrency primitives (atomics, mutex, channels) on top of the existing thread pool; scoped tasks and task cancellation/error propagation.

## Stage 4 — GPU expansion

- Explicit grid/threadgroup sizes and threadgroup memory; typed scalar parameters beyond current set (without `f64` unless Metal adds it).
- Kernel helper functions with inlining; shared device functions; constant buffers/structs; atomics; simdgroup operations.
- Async launch handles and per-kernel errors instead of fatal errors; multiple queues; pipelining.
- Precompile MSL at `fluxc` build time if/when the Metal CLI toolchain is available, while keeping runtime compilation as fallback; compile-time MSL syntax checks.
- Other GPU backends (CUDA/HIP/WebGPU) behind clean interfaces; no fake results.

## Stage 5 — Tooling and platform

- Debug info (DWARF) and stack traces with source spans; runtime panic messages with file/line.
- Language server, formatter, package manager, incremental compilation, build cache.
- Test x86-64 macOS, Linux (arm64/x86-64), Windows; CI matrix; fuzz the parser/typechecker/optimizer; sanitizer runs for the runtime and generated code.
- Verify the IR verifier against deliberately broken IR; property tests for optimizer passes (semantics preservation on deterministic test inputs).
- Stabilize ABI v1 and document the runtime interface.

## Non-goals for now

- Claiming performance superiority without reproducible measurements in `benchmarks/results/`.
- Replacing the LLVM backend with a custom machine-code backend until the frontend, optimizer, and standard library are richer; a self-hosted backend is a long-term option, not a prerequisite for a useful systems language.
- Fake GPU results, simulated Metal, or benchmarks that skip bounds checks only for FLUX while comparing to safe Rust.
