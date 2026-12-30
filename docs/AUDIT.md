# FLUX 0.2.0 Final Audit (Part 10)

Date: 2026-12-21. Scope: final technical and performance audit of the FLUX
compiler, runtime, tests, benchmarks, CLI, supported-platform chains and release
artifacts before the 0.2.0 release. Test machine: Apple M3, 8 CPU cores, 8 GB
unified memory, macOS arm64, Apple clang 21.0.0, rustc 1.100.1.

This release remains an experimental pre-1.0 language. The audit below records
what was changed from evidence, what was verified on this machine, and what
remains unverified or unsupported. For the Part 11 closure, NLL, async/await and
benchmark audit, see [PART11_RELEASE.md](PART11_RELEASE.md); this document stays
the Part 10 baseline audit.

## Findings and changes

### 1. Stable sort merge overhead (performance) — fixed

`runtime/flux_std.c` copied the remaining tail of an exhausted merge run with a
scalar loop. It now uses `memcpy` for the tail of both `flux_stable_i64` and
`flux_stable_f64`. In an ad-hoc 7-run median on 1,000,000 `i64` values, FLUX
sort moved from 43.08 ms to 42.02 ms (checksum unchanged). Increasing the block
size from 16 to 32 was tested and rejected (43.23 ms, slower).

Scope of change: runtime stable sort only; ordering, NaN/-0.0 total order and
stability rules are unchanged. The full standard-library suite is re-run in
`docs/FINAL_BENCHMARKS.md`.

### 2. CLI help and diagnostics (developer experience) — fixed

`fluxc -h`, `--help` and `help` printed usage to stderr with exit status 2, the
same as a usage error. They now print usage to stdout and exit 0. Unknown
commands still print usage to stderr and exit 2. `fluxc doctor` was added to
report host target, `clang` path/version, `ar` path, default GPU backend and
overall readiness (exit 0 when build tools are present, exit 1 otherwise).
Missing input files produced a `cannot read ...` error string from the driver, but
the `check` command discarded that error and exited 1 silently; it now prints
`error: cannot read ...` and still exits 1 (new regression test).

### 3. Compiler warnings and dead code hygiene (quality) — fixed

`cargo build --release` emitted 10 warnings in the library: unused mutability in
`borrow.rs` and `metal.rs`, an unused `init` binding in `sema_check.rs`, dead
SPIR-V constants and helpers in `gpu/spirv.rs`, unused lowering helpers,
`FnCtx.current_fn`, and an unused `FnCtx::depth` method. All were removed or
corrected. Release builds are now warning-free.

### 4. Profiler comments (documentation accuracy) — fixed

Comments in `runtime/flux_prof.c` described a weak-reference design that did not
match the implementation, and a duplicated `__linux__` preprocessor condition
existed. Comments now state that weak no-op hook defaults in `runtime/flux_rt.c`
keep profiler code out of normal builds; the Windows priority guard is unchanged
semantically. Behaviour of profiled and normal builds is unchanged and covered
by Part 9 tests.

### 5. Missing game-engine evidence (benchmark coverage) — fixed

The benchmark portfolio had CPU kernels, standard-library, concurrency,
scheduler, profiling and GPU suites, but no game-engine workloads. Added
`benchmarks/game/` with:

- `particles`: deterministic 2D particle physics (gravity, drag, integration,
  boundary bounces), 1.2M particles × 60 steps, FLUX/Rust/C/C++.
- `sprites`: world-to-screen sprite transform and viewport culling checksum,
  1.2M sprites × 50 frames, FLUX/Rust/C/C++.
- `sprite_gpu`: 64 soft sprites rasterized into a 1920×1080 `f32` framebuffer,
  10 renders per trial, FLUX Metal vs a hand-written native Metal kernel with
  the same algorithm.

All language variants must match checksums exactly. The suite includes an
honest loss: FLUX Metal is slower than native Metal on the sprite render (see
`docs/FINAL_BENCHMARKS.md` for measured values). Both GPU programs use the same
Metal shader compiler on this machine; the gap is attributed to FLUX's generated
guards/index arithmetic, consistent with earlier GPU image/matmul gaps, and is
not hidden.

Test stability: the synthetic profiler worker harness (`profile_runtime.c`)
recorded sub-tick calls that could round `function_ns` to zero on a busy machine,
causing an intermittent failure of the existing pthread worker timing test. The
harness now keeps each synthetic call longer than the timer granularity; the
assertion was not weakened.

### 6. Release/install documentation gap — fixed

Added `CHANGELOG.md`, `docs/INSTALL.md`, `docs/FINAL_BENCHMARKS.md`, this audit,
`scripts/install.sh`, `Makefile`, version `0.2.0`, and updated README and
language/architecture/GPU/benchmark docs with status and limitations. The
install script is covered by a test that installs to a temporary prefix and
compiles/runs `examples/hello.flux` with the installed binary.

## Technical audit summary

### Compiler and memory safety

- The compiler pipeline remains lexer → parser → type checker/generics/comptime
  → ownership and borrow checking (currently NLL in Part 11) → typed SSA IR → optimizer passes and
  IR verifier → textual LLVM IR via system `clang`. GPU kernels go through the
  same frontend/semantics and then MSL, CUDA/HIP or SPIR-V emission.
- Existing safety rules are intact: array/`Vec`/slice bounds checks, signed
  division overflow and zero-divisor traps, shift-count guards, use-after-move
  and borrow errors, allocation-overflow checks, GPU handle generation checks
  and host read/write/fill bounds, explicit `unsafe` for raw pointers.
- Existing optimizer, differential (`--opt 0..3`), compile-fail, runtime-fail,
  GPU safety and profiler tests pass without failures or skips on macOS arm64
  (see final test result below). No new miscompile or safety defect was found
  during this audit; no safety check was weakened to gain performance.
- Optimisation changes in this release are limited to the sort tail copy and
  tooling; no speculative codegen rewrite was made.

### Benchmarks and measurement limits

- Final suites all run on an unpinned shared Apple M3 machine. Millisecond
  timings vary by 10–30% under load, so differences below that range are
  treated as noise, not claimed speedups.
- Energy was not measured: macOS `powermetrics` requires administrator rights
  and no battery energy counter was available to this process. Hardware
  performance counters are unavailable on this machine; the profiler and
  benchmark report unavailable metrics with explicit reasons where applicable.
- CPU benchmark caveats: parallel workloads use the FLUX runtime worker pool
  versus scoped/pthread/std::thread workers in Rust/C/C++; C/C++ use `clang -O2`
  (the same optimization level as FLUX's default), Rust uses `rustc -O`, native
  Metal is hand-written. Compile times include compiler processes; peak RSS is
  measured with `/usr/bin/time -l`; FLUX binaries are much smaller because they
  link a minimal C runtime instead of language runtime/standard libraries.
- GPU benchmark caveats: shaders are compiled at runtime on both FLUX and
  native Metal since the Metal CLI toolchain is absent. Vulkan numbers are
  MoltenVK translation-layer results, not native Vulkan driver results. CUDA
  and ROCm are `unavailable` because there is no hardware or driver here.
- Workloads where FLUX loses are listed explicitly in
  `docs/FINAL_BENCHMARKS.md` (for example native Metal on image/matmul/GPU
  sprites, C/C++ on several stdlib and game workloads, and PGO runtime gains
  within noise).

### Cross-platform verification status

| Target | Status |
|---|---|
| macOS arm64 CPU + runtime | Verified on Apple M3 (this machine) |
| macOS arm64 Metal GPU | Verified on real Apple M3 GPU (GPU, scheduler, profiler and game suites) |
| macOS arm64 Vulkan | Verified only through MoltenVK translation |
| macOS x86-64 | Code paths present; not tested |
| Linux x86-64 / arm64 CPU | Code paths present (pthread, ELF, optional affinity, `time -v` parsing); not tested on this machine |
| Linux Vulkan | Code paths present; not tested on this machine |
| Windows | Unsupported |
| CUDA | Code present; unavailable/unverified (no NVIDIA GPU, no CUDA/NVRTC) |
| ROCm/HIP | Code present; unavailable/unverified (no AMD GPU, no HIP/hipRTC) |

## Known limitations (not fixed in 0.2.0)

Language and compiler:

- No packages, standard-library file/network I/O or runtime process
  arguments; programs can use single files or modules/imports. Enums, `match`,
  traits/interfaces, user-defined methods/`impl` and closures are implemented
  in Part 11. Closure limits: no nested closures, no closures in GPU kernels,
  borrowed captures cannot escape, and closures are move-only.
- No debug information (`-g`) or source-level debugger integration.
- Borrow checking was lexical in Part 10 and now uses liveness-based
  non-lexical lifetimes (NLL) in Part 11, including closure capture loans and
  non-escaping borrowed captures; there is still no lifetime-parameter syntax. Raw pointers require `unsafe`; shared mutable concurrency through raw
  pointers remains the programmer's responsibility (no atomics or mutex
  builtins).
- `spawn`/`join` and `async fn` tasks support owned payloads/results and a
  `Task<T>` destructor; channels carry only `i64` with a fixed 64-slot live
  table. The unreleased async completion adds unawaited-task cleanup, owned
  payloads/results, async inherent/associated methods and generic async
  functions; lazy `Future`/`poll` scheduling, async blocks/trait methods,
  borrowed/scoped payloads and task error propagation remain absent.
- GPU element types are `f32` and `i32`; no atomics, textures, multiple
  queues/streams, device-side dynamic parallelism, `float4` vector loads or
  automatic kernel fusion. `sched.*` adaptive scheduling is Metal-only.
- CUDA/ROCm backends are unverified on hardware. Vulkan is verified only under
  MoltenVK. Native Linux and Windows toolchains are untested/unsupported.
- Compiler diagnostics are source-line based and do not include caret spans on
  every error; no JSON diagnostic output or fix-it suggestions.

Release and tooling:

- No semantic versioning promise before 1.0. No binary release packaging or
  code signing; install from source with the script or `cargo`.
- The optional profiler adds instrumentation overhead (Part 9: 1.5–5.7%
  measured) and is absent from normal builds. PGO codegen changes were measured
  within noise in Part 9; no runtime speedup from PGO is claimed.
- Bit-for-bit reproducible binaries across different clang/linker/SDK versions
  are not guaranteed.
- Hardware performance counters, GPU utilisation/bandwidth hardware counters
  (when unavailable through the OS API) and energy measurement remain
  unavailable or unmeasured with reasons recorded.

## Final verification (2026-12-21, Apple M3, macOS arm64)

- `cargo build --release --locked`: success, zero warnings, version 0.2.0.
- `cargo test --release --locked`: 5 passed, 0 failed (optimizer, profiler
  and analysis unit tests; 0 doc tests).
- `python3 -u tests/run.py`: **308 PASS, 0 FAIL, 0 SKIP** on macOS arm64. This
  includes all examples and `--opt 0/1/2/3` differentials, optimizer and
  memory-safety regressions, runtime-fail and compile-fail tests, concurrency,
  GPU Metal, Metal profiler/PGO, portable backend compile/validation checks,
  and the new Part 10 CLI/doctor/install tests.

## Independent audit follow-up

An independent audit of commit `a861144` reproduced the warning-free build,
Rust unit tests, 307-test suite at that commit, CLI behaviour, install script
and Metal sprite checksum, then found these issues, all fixed before release:

- `fluxc doctor` accepted non-executable files named `clang`/`ar` and did not
  fail when `clang --version` failed. It now requires executable files and a
  successful `clang --version`; a new regression test checks missing,
  non-executable and failing tools with a restricted `PATH`.
- `benchmarks/release_report.py` filtered profile records with the wrong keys
  and dropped runtime/PGO/memory/reporting data from `part10.json`; it also
  hardcoded machine/version metadata and fell back silently to historical
  `part9.json`. It now preserves the complete profiling workload records,
  fails clearly when an input is missing, and derives version/machine metadata
  from `Cargo.toml` and the raw results.
- `docs/INSTALL.md` said the install script used `--locked` while the script did
  not. Both `scripts/install.sh` and `Makefile` now use `--locked` build/test
  commands, matching the documentation.
- CPU, stdlib, profile and game runners now accept `--out`, and the reproduction
  steps write Part 10 snapshot names directly instead of overwriting historical
  Part 1–9 raw files. `make bench` runs the full Part 10 chain.
- The game GPU build clears the FLUX build cache so both builds are cold; the
  suite was rerun and its final numbers replace the cached-build figure.
- Stale version/overclaim text was corrected in `README.md`,
  `docs/ARCHITECTURE.md`, `docs/LANGUAGE.md` and `docs/ROADMAP.md`; historical
  milestone counts are labelled as such.

After these fixes the full suite reports **308 PASS, 0 FAIL, 0 SKIP**; see
`docs/FINAL_BENCHMARKS.md` for the rerun game values.
- Install smoke test: `scripts/install.sh` into a temporary prefix; installed
  `fluxc version`, compiled `examples/hello.flux` and ran it (`Hello, FLUX!`).
- Benchmark suites: all completed with matching checksums; results and losses
  are recorded in `docs/FINAL_BENCHMARKS.md` and `benchmarks/results/`.
- Post-change independent audit: performed with the project auditor subagent;
  findings and resolutions are recorded in the release commit history and final
  reply.
