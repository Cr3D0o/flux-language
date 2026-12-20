# FLUX Roadmap

## Stage 0 — Working foundation (done, v0.1.0)

- Independent frontend: lexer, parser, AST, type checker, monomorphization, comptime evaluation, borrow checker.
- Own typed SSA IR, optimizer passes, structural IR verifier, LLVM IR emitter, Metal Shading Language emitter.
- C runtime, pthread work-stealing pool, Objective-C Metal bridge with runtime MSL compilation.
- Ownership, moves, drop flags, lexical loans, bounds/division/shift guards, `unsafe` raw pointers and C FFI.
- Working GPU kernels (`f32`, `i32`) on the Apple M3, verified results and bandwidth measurement.
- Cross-language benchmark suite and committed raw results; honest README, language, architecture, GPU, and benchmark docs.

## Stage 1 — Performance: beat Rust on the measured loops without weakening safety

Highest priority, because the benchmark evidence shows a 1.38×–2.16× gap on indexed vector loops and no lead on `fib` yet:

1. **Bounds-check elimination (BCE)** — add range/induction analysis on FLUX IR for canonical loops (`for i in start..end`, `while i < end`, constant and affine indices). Prove `idx < len` when the bound relates to a length check or a stable vector length, and remove redundant checks. Otherwise keep checks. Add tests with both provable and unprovable loops.
2. **Loop versioning / `llvm.assume` hooks** — when the range cannot be proven statically, version the loop on a runtime check (`base + tripCount <= len`) so the hot loop has no per-element checks. Track aliasing between distinct `Vec` data pointers (allocator origin / `noalias` metadata) so LLVM can vectorize safely.
3. **Alias metadata for mutable borrowed slices and `Vec` pointers** — provide `noalias`/restrict information where FLUX's ownership rules guarantee distinct access, enabling SLP/loop vectorization.
4. **Specialize more hot runtime builtins** — inline growing-push slow path metadata, `String::push_str` fast path, `gpu.alloc` fill fast paths; keep runtime diagnostics in one place.
5. **Improve optimizer infrastructure** — dominator trees, loop analysis, use-def chains, scalar evolution, better inlining heuristics; add IR-level tests for each pass.
6. **Re-measure** with `benchmarks/run.py`. Target: within 10% of Rust on `sieve` and `matmul`, and ahead on `fib` only if a real measured difference appears (e.g., better code layout or call overhead). Update docs only after measurements.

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
