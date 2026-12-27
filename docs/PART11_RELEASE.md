# FLUX Part 11 Release Report (December 27, 2026)

Scope: the Part 11 language-expansion milestone, including enums/pattern
matching, methods/traits, modules, closures, non-lexical lifetimes (NLL), the
`async fn`/`.await` foundation, the Part 11 FLUX-versus-Rust benchmarks, and the
final Part 11 audit. This is still an experimental pre-1.0 release; compiler
version remains `0.2.0` until the next versioned release.

Test machine: Apple M3, 8 logical CPUs (4 performance + 4 efficiency), 8 GB
unified memory, macOS 27.3.1 arm64, `fluxc 0.2.0` release build (clang 21.0.0
host linker), rustc 1.100.1. The machine is shared and unpinned.

## Part 11 language features

- **Enums and pattern matching:** unit, tuple-payload, named-field, generic and
  nested enums; monomorphized layouts with a 4-byte tag; exhaustive match
  checking with unreachable-arm diagnostics, guards, borrowed matching and
  ownership-aware payload moves/drops.
- **Methods, impls and traits:** inherent and trait impls, `self`/`&self`/
  `&mut self`, associated functions, `Self` paths, generic impls/methods,
  concrete-target specialization, required/default trait methods and trait
  bounds with static dispatch.
- **Modules and imports:** inline and file modules, nested modules, `use`
  paths/aliases/groups/globs/re-exports, `pub` item/module/field/method
  visibility, qualified paths, circular dependency diagnostics, and
  order-independent constant evaluation.
- **Closures:** `[move] |...| ...` literals, inferred parameters/returns,
  borrowed/mutable/move captures, callable `fn(...)`/`Fn`/`FnMut`/`FnOnce`
  types, generic `<F>` monomorphization, heap environments with generated drop
  helpers, once closures and non-escaping borrowed captures.
- **Non-lexical lifetimes (NLL):** holder-tracked loans released after the last
  live use on every control-flow path, including loops, branches, match arms,
  closures and receiver/argument evaluation order, plus dangling-reference
  backstop checks.
- **Async/await foundation:** `async fn` free functions and postfix `.await` on
  `Task<T>`.

## Async/await foundation

`async fn f(args...) -> R` is a free function (including inside modules). A call
checks and copies its arguments, schedules a generated outline on the existing
work-stealing task pool, and returns a move-only `Task<R>` handle. `.await` is a
postfix operator on a `Task<T>` expression; it joins the task, returns `T`, and
consumes the handle. `join(task)` is equivalent. Waiting workers help run queued
jobs, so nested awaits complete even with `FLUX_THREADS=1`.

The foundation supports `Copy` scalar parameters (`bool`, `i32`, `i64`, `u64`,
`usize`, `f32`, `f64`) and `Copy` scalar or unit returns. Async functions may
call and await other async functions, spawn and await ordinary tasks, use
loops/branches, and be called from normal functions, closures and module
functions.

Deliberate limits (also in `CHANGELOG.md` and `docs/LANGUAGE.md`):

- Eager tasks, not lazy `Future`/`poll` state machines; no general scheduler
  suspension points. Nested `.await`/`join` blocks the worker while it helps
  other queued work.
- No `async` blocks, async methods, async trait methods, generic async
  functions, async `main`, or `spawn` of an async function.
- No borrowed or owned non-scalar payloads; `Task<T>` has no destructor, so an
  unawaited/unjoined handle is not freed. `Task<T>` values also cannot be moved
  out of struct fields or other aggregates in this milestone (the general move
  rule).
- GPU async futures (`gpu.launch_async`, `sched.*_async`) are separate features.

Test coverage: `tests/runtime/language_async.flux` (basic calls, nested awaits,
recursion, unit return, scalar types, loops, module async function, closure
await, `spawn`/`join` interop, local `join` shadowing regression) runs
identically with `FLUX_THREADS=1/2/4/8` and under `MallocScribble`; compile-fail
tests cover double await, await of a non-task, non-scalar payloads, async
methods/trait methods/generics/main/blocks, `spawn` of an async function, and
await inside GPU functions.

## Benchmarks

Sources and runner are in `benchmarks/part11/`; raw data are in
`benchmarks/results/part11_language.json`; full tables, ranges and analysis are
in `docs/BENCHMARKS.md` (Part 11 section). The `async` workload now uses FLUX
`async fn`/`.await` against Rust `async fn` futures.

Final run medians (shared machine, unpinned, load average about 4–12):

| Workload | FLUX ms | Rust ms | FLUX/Rust | FLUX compile ms | Rust compile ms |
|---|---:|---:|---:|---:|---:|
| `enums` | 41.56 | 42.27 | 0.983× | 48.29 | 78.25 |
| `methods_traits` | 63.81 | 57.67 | 1.106× | 50.89 | 88.54 |
| `modules` | 25.13 | 25.18 | 0.998× | 48.13 | 103.89 |
| `closures` | 37.23 | 32.00 | 1.164× | 52.49 | 89.82 |
| `nll` | 2.17 (startup only) | 2.29 (startup only) | 0.949× | 80.08 | 126.41 |
| `async` | 256.39 | 235.17 | 1.090× | 53.40 | 195.87 |

Every variant passed its verified checksum on every warmup and timed run. FLUX
compiles all six workloads faster, makes smaller binaries (about 13× smaller on
the five single-feature workloads; 53.9 KB vs 483.6 KB for `async`) and has
lower peak RSS on every workload. Rust is faster on `methods_traits` and
`closures` in this run; `enums` and `modules` are near parity (within 2% with
overlapping ranges). The `nll` workload measures total compile time only; its
runtime checks only startup and a checksum. `async` wall time has high
run-to-run variance on the shared machine (CPU work is close: 1.44 vs 1.45 s;
the previous run measured FLUX faster and this run measured Rust faster), so
the wall ordering is not a stable ranking.

## Verification

- `cargo build --release --locked`: success, no compiler warnings.
- `cargo test --release --locked`: 5 passed, 0 failed.
- `python3 -u tests/run.py`: **433 PASS, 0 failures, 0 skips** on Apple M3
  macOS arm64, including optimizer differentials/regressions, runtime tests,
  worker-count determinism, compile-fail checks, concurrency/stdlib C harness
  runs under normal, ThreadSanitizer and ASan/UBSan builds, MallocScribble
  checks, and leak checks.
- `python3 -u benchmarks/part11/run.py`: all six pairs built and verified with
  matching outputs; final raw JSON written to
  `benchmarks/results/part11_language.json`.
- `git diff --check`: clean.

## Final Part 11 audit

One independent audit pass reviewed the full Part 11 async/await diff and
docs. It ran the async runtime test with `FLUX_THREADS=1` and `FLUX_THREADS=8`
and with `--opt 0`, ran all 11 `bad_async_*` compile-fail files, and ran extra
probes: unit-returning tail await, `f32`/`u64`/`usize` returns, a function
returning `Task<i64>`, file-module and nested-module async functions, `use`
aliases, loop/match/if awaits, move-closure awaits, `join`/`cancel`/unit join,
`spawn` of a module async function, non-scalar module parameters, GPU
rejection, await-then-move, struct-field `Task<T>` and const/comptime contexts.
It found no wrong results, crashes, or internal errors. Fixes made from the
audit report:

- Async signature validation now has one owner (`instantiate`); the duplicate
  checks in `check_async_call` and the unreachable generic-branch hook were
  removed. Module async-signature diagnostics now use the source-qualified
  function name (`mod::f`) instead of the flattened symbol (`mod__f`).
- The unused expression parameter was removed from `lower_task_spawn`.
- `tests/run.py` defines the async expected output once (`ASYNC_EXPECTED`).
- Docs: removed `async`/`await` from the "Not supported yet" list in
  `docs/LANGUAGE.md` (replaced with the actual remaining limits), documented
  that `Task<T>` cannot be moved out of struct fields or other aggregates in
  this milestone, and fixed the Part 11 section anchor in
  `docs/FINAL_BENCHMARKS.md`.

Post-audit verification: `cargo build --release --locked` succeeds without
warnings; `cargo test --release --locked` passes 5 tests; `python3 -u
tests/run.py` reports **433 PASS, 0 failures, 0 skips**; the async runtime test
still gives identical output for `FLUX_THREADS=1/2/4/8` and under
`MallocScribble`; `git diff --check` is clean. The benchmark JSON was produced
by the compiler after the `.await` fix and before the behavior-preserving audit
cleanup (which changed no code generation); every table value in this report
and in `docs/BENCHMARKS.md` matches it.

## Known limits

- Async/await limits above; async is a foundation, not a full lazy async
  runtime.
- Other Part 11 limits are listed in `CHANGELOG.md` and `docs/LANGUAGE.md`
  (static-only traits, no nested closures or GPU closures, conservative borrow
  and receiver rules, root-place loan granularity, no package manifest).
- CUDA/ROCm hardware execution and native vendor Vulkan remain unverified; this
  milestone changes no GPU backend code.
