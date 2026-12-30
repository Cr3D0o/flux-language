# FLUX Profiling and Performance Intelligence (Part 9)

FLUX has an opt-in profiler for CPU, memory, threads and GPU work, an automated
analysis engine with evidence-backed recommendations, profile-guided
optimisation (PGO), and text/JSON developer tooling. Normal release builds do
not link the profiler.

## Quick start

```sh
# Profile a program: writes a raw flux-profile-v1 JSON file and prints text.
./target/release/fluxc profile examples/vec_growth.flux --out /tmp/p.json

# Machine-readable analysis, optionally with a before/after comparison.
./target/release/fluxc profile program.flux --out raw.json --format json \
    --report-out analysis.json
./target/release/fluxc report raw.json --format text --compare baseline.json
./target/release/fluxc report raw.json --format json --out analysis.json

# Profile-guided rebuild and run.
./target/release/fluxc run program.flux --profile --profile-out raw.json
./target/release/fluxc build program.flux -o program.pgo --profile-use raw.json --stats
./target/release/fluxc run program.flux --profile-use raw.json --stats

# Real Metal timestamps and profiling of GPU work.
./target/release/fluxc profile tests/runtime/profile_gpu.flux --gpu-backend metal
```

CLI options:

- `fluxc profile <file> [--out raw.json] [--format text|json] [--report-out report.json] [--compare baseline.json] [--profile-use profile.json] [--opt 0..3] [--gpu-backend name] [-- args...]`
  builds an instrumented executable, runs it, writes the raw profile, and
  renders the analysis report (text to stdout by default).
- `fluxc report <profile.json> [--format text|json] [--compare baseline.json] [--out file]`
  analyses an existing raw profile without running the program.
- `fluxc build|run ... --profile [--profile-out raw.json]` keeps profiling
  active for a normal invocation. The runtime also reads `FLUX_PROF_OUT` (raw
  JSON destination) and `FLUX_PROF_DISABLE=1` (disable hooks and output).
- `--profile-use <raw.json>` applies PGO during the FLUX optimizer and LLVM
  emission stages. Malformed, missing, unsupported-schema, or empty profiles
  fail compilation with a diagnostic.

## Instrumentation and zero-cost normal builds

`--profile` makes `src/llvm.rs` emit instrumentation into textual LLVM IR:

- `__flux_prof_init()` once at the start of `main`, followed by branch-site
  registration and a function enter/exit pair around every FLUX function.
- Branch counters are direct LLVM globals (`@flux_prof_br_taken_N` /
  `@flux_prof_br_not_N`) updated inline with `atomicrmw add ... monotonic`
  while `@__flux_prof_active` is nonzero. No runtime function call is made on
  each branch. `FLUX_PROF_DISABLE=1` sets the flag to zero, so branch IR skips
  the atomic updates.
- A `memcpy` hook call around compiler-generated copies.

The profiler implementation lives in `runtime/flux_prof.c`. `runtime/flux_prof.h`
declares weak no-op hook defaults defined in `runtime/flux_rt.c`; a normal link
pulls none of the profiler object, has no constructor, no locks, no timers and
no profiler symbols. Only instrumented IR makes strong references to
`__flux_prof_init`/`enter`/`exit`/`register_branch`, pulling `flux_prof.o` from
`libfluxrt.a`; its strong hook definitions then override the weak defaults.
`tests/run.py` verifies that normal IR contains no profiler hooks, a normal
binary carries no profiler symbols and writes no profile even when
`FLUX_PROF_OUT` is set, and a disabled instrumented binary writes nothing.

## Metrics and schemas

Raw profiles use schema `flux-profile-v1`; analysis reports use
`flux-analysis-v1`. Both are JSON. The raw profile is organised as:

- `process`: wall time, user/system/total CPU time, CPU utilisation, peak RSS
  (`getrusage`), tracked live bytes/usable bytes, thread count.
- `hardware_counters`: requested cycles, instructions, branches, branch misses,
  cache references and cache misses. Linux probes `perf_event_open`; macOS has
  no public per-process hardware counter API. When unavailable (the macOS case),
  `available` is `false`, `reason` explains why, and every counter value is
  `null` with `present` flags `false`. Values are never filled with estimates.
- `functions`: per function calls, self time, inclusive time, maximum self time
  and share of self time, sorted by self time.
- `branches`: per-site function, FLUX IR block id, taken and not-taken counts.
- `memory`: allocation/reallocation/free calls and bytes, realloc moves, live
  bytes/blocks, peak live bytes, allocation frequency, size histogram buckets,
  lifetime statistics, leak blocks/bytes/samples, and fragmentation
  (requested vs allocator usable bytes for live tracked blocks, plus a
  `measurable` flag and method string).
- `copies`: compiler-generated `memcpy` calls/bytes plus GPU upload/download
  calls/bytes and totals.
- `threads`: registered main/worker/async threads with role, function time,
  task busy time, top-level call count and utilisation share of wall time.
- `tasks`: spawned/executed tasks, execution time, join calls/wall/wait time,
  join sleeps, idle time and steals.
- `gpu`: backend/device/availability/used, kernel launches and kernel events,
  real GPU kernel time, encode time and working-set bytes, submit calls/time,
  sync calls/wall/gpu/delay time, future waits, dependency waits, upload and
  download calls/bytes/time, GPU allocation live/peak bytes, derived kernel
  utilisation, scheduler jobs/cpu/gpu/skipped counts, and explicit
  `hardware_utilization` / `memory_bandwidth` objects with `available` and
  `reason` fields (non-fabricated: unavailable metrics stay unavailable).

### CPU, threads and contention

Function timing uses a thread-local call stack (`CLOCK_MONOTONIC`) with atomic
self/total/max accumulation, bounded depth 256 and overflow tracking. Thread CPU
comes from `getrusage(RUSAGE_SELF)`; worker utilisation combines top-level
function time with measured task execution time. Task runtime hooks record
spawn, execute, join wall/wait/sleep, idle and steal events, which expose
scheduling overhead and contention. Single-active-region fast-path parallel
loops bypass job creation and these task hooks, so their chunk work is not
included in `tasks` spawn/execute/join counters; fallback job-path regions are
counted normally. Function timing is wall-based per thread;
the profile separately reports system/user CPU time and CPU utilisation.

### GPU (Metal and portable backends)

Metal hooks in `runtime/flux_metal.m` and the generic dispatcher
`runtime/gpu_dispatch.c`/`flux_metal.m` record:

- Real kernel GPU timestamps from Metal command-buffer completion
  (`GPUStartTime`/`GPUEndTime` via future completion) and `gpu.last_gpu_ns()`;
  non-Metal backends report kernel time only when the backend exposes real
  timing.
- CPU encode time, working-set bytes, command submission time, synchronous
  `gpu.sync` wall time vs GPU work and the resulting sync delay, future waits,
  and dependency waits in command-batch/task collection paths.
- Buffer allocation/free bytes and live/peak GPU memory, upload/download
  wall time and bytes, and scheduler CPU/GPU/hybrid/skipped job counters.

Unavailable metrics are explicit. On Metal, per-process hardware GPU utilisa-
tion counters and per-kernel DRAM traffic counters are not public APIs, so
`gpu.hardware_utilization.available` and `gpu.memory_bandwidth.available` are
`false` with reasons; `kernel_utilization` is reported only when derived from
nonzero real GPU timestamps, and the working-set rate is labelled separately.
CUDA/ROCm/Vulkan hardware profiling is not tested on NVIDIA/AMD hardware here;
those backends emit no fabricated metrics.

### Memory

`runtime/flux_rt.c` and `runtime/flux_std.c` call allocator hooks with
requested and (where the allocator exposes `malloc_usable_size`, i.e. glibc)
usable sizes. The profiler keeps a mutex-protected live-allocation table,
tracks realloc moves, accumulates lifetime samples on free, and samples live
blocks at flush as leaks. Size distribution counts allocation and reallocation
requests across eight buckets. Fragmentation is internal waste
(`usable - requested`) for live tracked blocks; it is not a full heap walk.
Only FLUX runtime allocations and compiler-generated copies are tracked; raw
libc calls made inside runtime helpers (e.g. stdio) are outside the table.

## Automated analysis and recommendations

`src/profile.rs` analyses raw profiles and produces recommendations only when
thresholds backed by measurements are crossed; every recommendation carries
`id`, `category`, `severity`, `title`, `suggestion` and an `evidence` map whose
values are the measured numbers. Implemented checks include:

- `slow-function-<name>` (cpu): function self-time share.
- `hot-loop-<name>` (loops): high branch activity in a hot function.
- `allocation-reallocation`, `allocation-small-churn` (allocation): repeated
  growth reallocations or high-frequency small allocations.
- `memory-leak`, `memory-fragmentation` (memory): live blocks and bytes at exit,
  or usable-vs-requested waste.
- `copy-volume` (copies): compiler-generated copy volume and rate.
- `copy-gpu-roundtrip` (gpu): upload+download bytes exceeding GPU working set.
- `parallel-scaling` (threads): worker idle/join wait, low worker utilisa-
  tion and high per-element task spawn counts.
- `gpu-sync-overhead`, `gpu-submission-overhead`, `gpu-transfer-overhead`,
  `gpu-dependency-waits` (gpu): sync delay vs real kernel time, submission time
  per launch, transfer time vs kernel time, dependency wait counts/time.
- `scheduler-cpu-preference`, `scheduler-gpu-underuse` (scheduler): measured
  GPU overhead vs kernel time, or skipped GPU jobs while worker threads idle.
- `cache-miss-rate`, `branch-miss-rate`: only when hardware counters are
  actually available and measured.

Reports include CPU/GPU/memory/allocation/thread sections and optional
before/after `comparison.metrics` (wall, CPU, peak RSS, allocation calls/bytes,
peak live, copy bytes, task join wait, GPU kernel time) with before, after,
delta, delta percentage and `lower_is_better`. Text and JSON renderers are in
`src/profile.rs`; JSON is what `--format json` prints and `--out` writes.

## Profile-guided optimisation

`--profile-use raw.json` is parsed by `src/profile.rs` (`PgoData`) and applied
in `src/opt.rs` (`optimize_module_with_pgo`, `inline_module_pgo`,
`specialize_module_pgo`) and `src/llvm.rs` (`emit_llvm_with_profile`):

- Hot functions (at least 5% of measured self time, or the single hottest
  function) receive hot/inlinehint treatment; functions absent from the profile
  are cold. Profile clone names (`__flux_spec_N_flux_*`) are mapped back to
  base names so PGO also works at lower optimisation levels.
- PGO inlining prioritises calls to hot callees; constant-argument
  specialisation prioritises hot callers and clones.
- Loops in measured hot functions rerun semantics-preserving LICM, bounds-check
  elimination and strength reduction after the normal pipeline; stats report
  hot-loop functions, passes and actual optimisations.
- Recorded conditional-branch taken/not-taken ratios become LLVM
  `!"branch_weights"` metadata (clamped to 1..1,000,000); hot functions are
  emitted first, cold last; LLVM selects hot/cold attributes and inlining
  hints. These guide LLVM block layout and branch placement.
- Workload-aware CPU/GPU decision: when GPU scheduling jobs ran and measured GPU
  overhead (encode + submit + sync delay + transfers) exceeds real kernel GPU
  time, `PgoData.prefer_cpu_sched` is set and instrumented `main` calls
  `__flux_sched_apply_profile_hint(1)`, making scheduler auto mode prefer CPU.
- Every transformation runs on FLUX IR guarded by `opt::check_module` and the
  existing semantics-preserving passes; tests compare normal and PGO output
  checksums/e stdout and reject invalid profiles. PGO never weakens bounds,
  ownership or safety checks.

## Benchmarks (Part 9)

`benchmarks/profile/run.py` replaces `@N@` markers in
`benchmarks/profile/workload.flux` (branch-heavy arithmetic loop, `Vec` growth
churn, 32-element array copies) for small/medium/large sizes, builds normal,
`--profile` and `--profile-use` binaries, verifies identical checksums, and
writes `benchmarks/results/part9.json` (raw profiles under
`benchmarks/results/raw/part9/`). The final measured run on the Apple M3:

| Size | Normal median | Profiled + raw JSON | Instrumented, no output | Runtime overhead | Peak RSS overhead | PGO speedup |
|---|---:|---:|---:|---:|---:|---:|
| small | 8.03 ms | 8.30 ms | 8.48 ms | +3.4% | +3.7% | -0.7% |
| medium | 23.79 ms | 24.41 ms | 24.32 ms | +2.6% | +1.8% | +0.9% |
| large | 72.34 ms | 74.01 ms | 73.42 ms | +2.3% | +2.8% | +0.3% |

Accuracy checks all passed: top function self share ~99%, main inclusive time
vs process wall 0.999+, branch counts repeatable across runs, and self-reported
peak RSS within 0.9–1.8% of `/usr/bin/time -l`. Report generation (JSON or
text) takes 2.8–3.0 ms; analysis produced 6 evidence-backed recommendations
per workload. PGO runtime deltas are within noise on this workload; PGO's
measured effects here are compile-time/IR effects (2 hot functions, 10 branch
weights emitted, 4 workload-specialisation clones, 3 hot-loop functions /
9 hot-loop passes, 2 code-layout hints, 10 `!"branch_weights"` metadata
entries) with identical outputs. Small runs include ~3 ms process startup and
shared-machine variance, so overhead percentages at small sizes are noisy; the
conclusion is that overhead is a few percent on medium/large runs (below 4% in
this run), not that PGO gives a measurable speedup.

## Tests

`tests/run.py` Part 9 (30 added checks, total suite **301 PASS, 0 failures**)
covers: normal IR/binary free of profiler hooks and output; the disable switch;
CPU function/branch/memory/copy capture; evidence-backed recommendations;
unavailable hardware counters reported as null with reasons; CPU-only GPU
reports; all text report sections; the C hook harness (allocation, realloc,
free, peak, lifetime, leak, fragmentation, size histogram, nested functions,
branches, pthread worker, tasks, GPU hook counters, hardware unavailability,
leak recommendation, disable switch); multithreaded FLUX profiling; real Metal
GPU timestamps/memory/transfers/sync/analysis; PGO output equivalence, hot
attributes, branch weights, layout/specialisation stats, malformed/empty/
missing profile rejection, and the scheduler CPU hint; JSON/text comparison
reports. The harness builds with `clang -O2 -std=c11 -I runtime
runtime/flux_prof.c tests/runtime/profile_runtime.c -pthread`.
