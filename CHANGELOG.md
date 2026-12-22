# Changelog

All notable changes to FLUX are recorded here. Versions are pre-1.0 and may
change language or CLI behaviour without compatibility guarantees.

## Unreleased — Part 11 language expansion

### Added

- Native enums: unit, tuple-payload, named-field, generic and nested enum declarations and construction; monomorphized `EnumInstance` types; 4-byte tag plus aligned payload layout; active-variant recursive destruction; `Copy` analysis and move checking.
- `match` expressions and patterns: enum (including nested) patterns, integer/negative-integer literals, booleans, wildcards, variable bindings, named-field shorthand and guards. Exhaustiveness checking uses a structural pattern matrix; unreachable arms are diagnosed. Lowering emits branch chains with single scrutinee evaluation, pattern-binding materialization and ownership-aware payload moves/drops.
- Runtime test `tests/runtime/language_enums_match.flux` and compile-fail coverage for non-exhaustive/unreachable matches, wrong payload types and use-after-move of matched enum values.

- Guard safety: non-Copy moves inside a match guard are rejected, guard temporaries drop cleanup on both true and false branches, and pattern reachability now uses a usefulness matrix (catching nested unreachable patterns). Added regression tests for these cases.

### Limits

- Tuple types/patterns, or-patterns, rest patterns and enum/`match` inside GPU kernels are not implemented yet. Match guards on non-Copy enum scrutinees are rejected. Enums use a 4-byte tag (not byte-packed).

## 0.2.0 — 2026-12-21

Final performance engineering release (Part 10): audit, measured optimisations,
game-engine benchmarks, release tooling and documentation. Still experimental
and not production-ready.

### Added

- Game-engine benchmark suite in `benchmarks/game/`: 2D particle physics and
  sprite transform/culling compared across FLUX, Rust, C and C++, plus a Metal
  soft-sprite render workload compared against hand-written native Metal.
- `fluxc doctor`: reports host target, `clang` path/version, `ar` path, default
  GPU backend and readiness with exit status 0 or 1.
- Installation script `scripts/install.sh` (installs to `$HOME/.local` or
  `--prefix DIR`), `Makefile` convenience targets, `docs/INSTALL.md`,
  `docs/AUDIT.md` and `docs/FINAL_BENCHMARKS.md`.
- CLI, diagnostics, installation smoke tests and game-benchmark sources.
- Stabilized the synthetic profiler pthread timing harness so `function_ns`
  cannot round to zero below timer granularity on a busy machine.
- `--out` option on the CPU, standard-library, profiling and game benchmark
  runners so release reruns write Part 10 snapshots without overwriting
  historical Part 1–9 raw result files; `make bench` runs the full chain and
  `make profile-bench` reruns only profiling/PGO.

### Changed

- `fluxc --help`, `fluxc -h` and `fluxc help` now print usage to stdout and exit
  0. Unknown commands still print usage to stderr and exit 2. `fluxc check` now
  prints input read errors (for example a missing file) instead of silently
  exiting with status 1. `fluxc doctor` requires executable `clang`/`ar` and a
  successful `clang --version` before reporting ready.
- Stable sort merges now copy the remaining tail of an exhausted run with
  `memcpy` instead of a scalar loop (median 43.08 → 42.02 ms for 1,000,000 i64
  values in an ad-hoc 7-run probe on Apple M3; full-suite numbers in
  `docs/FINAL_BENCHMARKS.md`).
- Removed 10 compiler warnings and dead helper code in the optimizer, borrow
  checker, lowering, semantics and SPIR-V backend. `cargo build --release` is
  warning-free.
- Corrected profiler comments to match the weak no-op hook design; no
  profiler code is linked into normal builds.
- `benchmarks/release_report.py` preserves full profiling workload data
  (runtime, overhead, PGO, memory, reporting, accuracy) and derives release
  version/machine metadata from the inputs instead of hardcoding it.
- Version bumped to 0.2.0 with complete release, install, platform-status,
  benchmark and known-limitation documentation.

### Verified

- Apple M3, macOS arm64: CPU suite, standard-library suite, concurrency suite,
  profiling/PGO suite, game suite, Metal GPU suite and Vulkan via MoltenVK.
- Full test suite and Rust unit tests: see `docs/AUDIT.md` for the exact final
  pass count and the list of platforms and GPU backends that remain untested.

## 0.1.0 — 2026-12-21

Initial working release covering Parts 1–9:

- Part 1: lexer, parser, type checker, ownership/move/drop, lexical borrow
  checker, SSA IR, LLVM IR backend via system `clang`, C runtime, Metal MSL
  backend, core types (`Vec`, `String`, structs, arrays, generics, `comptime`,
  `unsafe` pointers, `extern "C"`).
- Part 2: memory-safety guards and compile-fail/runtime-fail regression tests.
- Part 3: Metal GPU runtime optimisations (bounds-guard batching, threadgroup
  memory, pipeline/buffer caching, encoder reuse) and native Metal comparison.
- Part 4: work-stealing task pool, auto-parallel loops, explicit parallel
  builtins, bounded channels and concurrency benchmarks against C/C++/Rust.
- Part 5: optimizer passes (SCCP, GVN, DSE, CFG/branch threading, LICM, cast
  elimination, specialisation, dead-function removal), LLVM codegen hardening,
  native target tuning, dead stripping and incremental build cache.
- Part 6: GPU async futures, CPU/GPU/hybrid adaptive scheduler (`sched.*`) and
  scheduler benchmarks.
- Part 7: modular Metal/CUDA/Vulkan/ROCm backends, `--gpu-backend` and
  `--emit-*` flags, SPIR-V generation, runtime dispatch layer; Metal and
  Vulkan-via-MoltenVK benchmarked, CUDA/ROCm not executable on test hardware.
- Part 8: standard library collections, sorting/searching, hashing, RLE, CRC32,
  statistics, deterministic parallel reductions and matrix multiplication, plus
  the four-language stdlib benchmark suite.
- Part 9: opt-in CPU/GPU/memory/thread profiler, automated analysis and
  evidence-backed recommendations, PGO (`--profile-use`), JSON/text reports,
  before/after comparison and profiling benchmarks.
