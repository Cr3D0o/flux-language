# FLUX 0.2.0 Final Benchmark Report (Part 10)

Date: 2026-12-21 (machine clock during the automated rerun rolled to
2026-12-22 UTC in raw runner timestamps; the release date is 2026-12-21).
Machine: Apple M3, 8 CPU cores (4 performance + 4 efficiency), 8 GB unified
memory, 10-core GPU, macOS arm64. Toolchain: `fluxc 0.2.0` (release),
Apple clang/clang++ 21.0.0, rustc 1.100.1, Python 3. The machine is shared and
unpinned; millisecond-scale variation is 10–30%. Every language variant was
checked for identical output before its numbers were recorded.

Raw aggregated data: [benchmarks/results/part10.json](../benchmarks/results/part10.json).
Part 11 FLUX-versus-Rust language-feature benchmarks (enums/pattern matching,
methods/traits, modules, closures, NLL and async/await tasks) are recorded in
[BENCHMARKS.md](BENCHMARKS.md#part-11-flux-versus-rust-language-feature-benchmarks-december-27-2026)
and [benchmarks/results/part11_language.json](../benchmarks/results/part11_language.json).
The Part 11 async/await foundation, final audit, test count and release checks are
in [PART11_RELEASE.md](PART11_RELEASE.md).
Individual Part 10 snapshots: `cpu_part10.json`, `stdlib_part10.json`,
`concurrency_part10.json`, `gpu_part10.json`, `profile_part10.json`,
`part10_game.json` (all in `benchmarks/results/`). Historical Part 1–9 raw
files (`latest.json`, `part8.json`, `concurrency_part4.json`, `gpu_part3.json`,
`part9.json`) are left unchanged. `profile_part10.json` records the parent
commit `2447134` as provenance because it was produced from the uncommitted
release tree; Part 10 did not change optimizer or runtime timing paths, and the
same tree passed all tests before release. The game suite was rerun after the
release audit made the FLUX GPU build cold and explicit; its final values are
those below.

## Reproducing

Every runner now accepts `--out`, so the commands below write directly to the
Part 10 snapshot names without changing historical result files:

```sh
cargo build --release --locked
python3 -u benchmarks/run.py --out benchmarks/results/cpu_part10.json
python3 -u benchmarks/stdlib/run.py --out benchmarks/results/stdlib_part10.json
python3 -u benchmarks/concurrency/run.py --rebuild --out benchmarks/results/concurrency_part10.json
python3 -u benchmarks/gpu/run.py --trials 3 --out benchmarks/results/gpu_part10.json
python3 -u benchmarks/profile/run.py --out benchmarks/results/profile_part10.json
python3 -u benchmarks/game/run.py --out benchmarks/results/part10_game.json
python3 benchmarks/release_report.py              # writes benchmarks/results/part10.json
```

`make bench` runs the same seven commands.

Energy was not measured: no battery/energy counter was available and
`powermetrics` requires administrator rights on this machine. Hardware
performance counters were unavailable; the profiler reports them as
unavailable with a reason. CUDA and ROCm were unavailable (no hardware or
driver). Vulkan was executable only through MoltenVK and is not included in
the table below; see [GPU.md](GPU.md) for the MoltenVK translation-layer
results and caveats.

## 1. CPU suite (median process wall ms, lower is better)

| Workload | FLUX | Rust | C | C++ | FLUX vs best other |
|---|---:|---:|---:|---:|---|
| `fib` | 100.50 | **99.81** | 104.69 | 103.98 | 1.007× slower (parity) |
| `sieve` | 17.79 | 18.57 | 17.61 | **15.96** | 1.115× slower than C++ |
| `matmul` | 7.14 | 7.20 | 7.32 | **7.08** | 1.008× slower (parity) |
| `array_sum` | 7.36 | 7.65 | 6.66 | **6.61** | 1.114× slower |
| `mem_stream` | 30.67 | 35.81 | **28.41** | 39.42 | 1.080× slower than C; ahead of Rust/C++ |
| `par_sum` | **7.95** | 8.36 | 9.74 | 8.05 | 1.3% ahead of C++ |
| `vec_grow` | **8.00** | 13.79 | 10.57 | 12.66 | fastest |
| `str_build` | 6.15 | 4.78 | **4.37** | 5.24 | 1.407× slower than C |
| `alloc_churn` | 14.23 | 12.28 | **11.91** | 12.98 | 1.195× slower than C |
| `poly` | 31.07 | 31.54 | **30.87** | 31.05 | 1.006× slower (parity) |

FLUX compile time cold was 40–53 ms per workload, repeat cached build 5–6 ms,
and compiler peak RSS 39.9–40.6 MB. FLUX binary size was 33.7–53.9 KB (Rust
435–454 KB; C/C++ 33–36 KB; `par_sum` is larger due to the worker pool).
FLUX peak RSS ranged from 1.6 MB (`fib`, `poly`, `par_sum`) to 97.8 MB
(`mem_stream`, large streaming buffers), and 21.7 MB on `sieve`.
Disassembled instructions for FLUX ranged from 44 (`poly`) to 1,395 (`par_sum`);
SIMD instructions appeared in `sieve` (26), `matmul` (28), `array_sum` (52),
`mem_stream` (32) and `par_sum` (18).

**Where FLUX loses:** `str_build` (0.72× C speed), `alloc_churn` (0.84× C) and
`array_sum` (0.90× C/C++). **Where FLUX wins or ties:** `vec_grow` clearly;
`fib`, `matmul`, `poly` are within millisecond noise; `par_sum` is within noise
of C++ and ahead of Rust/C; `mem_stream` is ahead of Rust/C++ but behind C.

## 2. Standard-library suite (large size, median wall ms, lower is better)

| Workload (large) | FLUX | Rust | C | C++ | FLUX vs best other |
|---|---:|---:|---:|---:|---|
| `hashmap_i64` (1M ops) | 71.48 | 70.77 | **39.02** | 66.86 | 1.83× slower than C |
| `sort_i64` (1M values) | 43.21 | **20.08** | 55.50 | 22.14 | 2.15× slower than Rust; faster than C `qsort` |
| `deque_i64` (4M ops) | 31.22 | 19.95 | **17.16** | 24.17 | 1.82× slower than C |
| `bytes_rle` (2M bytes) | 23.11 | 19.90 | **17.93** | 19.16 | 1.29× slower than C |
| `par_sum_f64` (4M elements) | 9.39 | 9.48 | **6.76** | 11.78 | 1.39× slower than C; ~parity with Rust |
| `matmul_f32` (384×384) | **5.56** | 8.71 | 8.56 | 8.44 | fastest (20.36 GFLOPS) |

FLUX peak RSS on the large stdlib runs: 52.0 MB hashmap, 17.7 MB sort,
35.9 MB deque, 5.8 MB bytes_rle, 34.0 MB par_sum_f64, 3.8 MB matmul_f32;
compile time 45–51 ms; binary size 34.7–54.7 KB.

**Sort change evidence:** the Part 10 stable-sort merge-tail `memcpy` edit
measured 42.02 ms vs 43.08 ms in an ad-hoc 7-run probe on 1,000,000 `i64`
values; the full suite measured 43.21 ms vs 43.69 ms in the prior committed
Part 8 run. Both are consistent with a small gain, but the difference is inside
the machine's 10–30% variance, so no larger improvement is claimed. The checksum
is unchanged. A block-size increase to 32 was tested and rejected (43.23 ms).

**Where FLUX loses:** `sort_i64` is ~2.15× slower than Rust, `hashmap_i64` and
`deque_i64` are ~1.8× slower than C, `bytes_rle` is 1.29× slower than C, and
`par_sum_f64` is 1.39× slower than C. FLUX wins `matmul_f32` in this run.

## 3. Concurrency suite (large, 8 threads, median wall ms, lower is better)

| Workload (large) | FLUX 8t | C 8t | C++ 8t | Rust 8t | FLUX 1t → 8t | FLUX CPU 8t |
|---|---:|---:|---:|---:|---:|---:|
| `matrix` (512×512 f64) | **7.53** | 7.95 | 7.80 | 8.30 | 23.77 → 7.53 ms (3.16×) | 397% |
| `array` (2M f64 maps) | 12.35 | 9.56 | 10.22 | **9.34** | 15.46 → 12.35 ms (1.25×) | 309% |
| `reduce` (8M i64 × 16) | 21.15 | 18.02 | **17.66** | 18.20 | 28.10 → 21.15 ms (1.33×) | 410% |
| `nested` (depth-11 tree) | **4.04** | 138.65 | 126.63 | 144.43 | 13.87 → 4.04 ms (3.44×) | 259% |
| `steal` | **3.21** | 9.04 | 8.76 | 11.71 | 8.23 → 3.21 ms (2.57×) | 135% |
| `producer_consumer` | 15.62 | **12.40** | 18.75 | 17.97 | n/a | n/a |
| `memory` | 12.00 | **8.49** | 8.63 | 8.71 | 18.23 → 12.00 ms (1.52×) | 356% |

**Where FLUX loses:** `array` (1.32× slower than Rust), `reduce` (1.20× slower
than C++), `producer_consumer` (1.26× slower than C) and `memory` (1.41× slower
than C). FLUX wins `matrix`, `nested` and `steal`; the `nested` gap against
C/C++/Rust is mostly their extra thread-creation overhead on that small tree.

## 4. Game-engine workloads (new in Part 10)

### CPU variants (median wall ms, lower is better; checksums identical)

| Workload | FLUX | Rust | C | C++ | FLUX vs best other |
|---|---:|---:|---:|---:|---|
| `particles` (1.2M particles × 60 steps) | 46.57 | 46.96 | 39.77 | **39.71** | 1.17× slower than C++; ~tie with Rust |
| `sprites` (1.2M sprites × 50 frames) | 84.56 | **81.53** | 83.01 | 83.24 | 1.04× slower than Rust (near parity) |

FLUX `particles`: peak RSS 20.9 MB, compile 64 ms, binary 35.1 KB. FLUX
`sprites`: peak RSS 1.7 MB, compile 45 ms, binary 33.7 KB. Rust binaries were
437–454 KB; C/C++ binaries 33.4–33.7 KB.

### GPU soft-sprite render: FLUX Metal vs hand-written native Metal

Same algorithm and checksum (2007): 64 soft sprites rasterized into a
1920×1080 `f32` framebuffer, 10 renders per trial, median of 3 process trials.

| Implementation | GPU ms | Wall ms | Setup ms | Encode ms | Build s | Checksum |
|---|---:|---:|---:|---:|---:|---:|
| FLUX Metal | 44.41 | 44.75 | 9.39 | 0.033 | 0.080 | 2007 |
| Native Metal | **29.85** | **30.50** | 6.37 | 0.043 | 0.319 | 2007 |

Both builds are cold (the FLUX GPU build cache is cleared before the measured
build). **FLUX loses this GPU game workload:** FLUX is 1.49× slower than native
Metal on GPU time (0.67× speed) with matching output. Both use the same Metal shader
compiler; the gap is consistent with FLUX's emitted bounds/index guards in the
sprite loop, as in earlier `image` and `matmul` GPU gaps. No safety check was
removed to hide this gap.

## 5. GPU suite (8 workloads, median of 3 trials, lower is better)

Wall times in ms; GPU times for FLUX/native Metal are Metal command-buffer
`GPUEndTime - GPUStartTime`. CPU C/C++/Rust are CPU implementations of the same
workloads, not GPU code.

| Workload | FLUX wall | Native Metal wall | FLUX GPU | Native GPU | C | C++ | Rust | FLUX vs native GPU | FLUX vs best CPU wall |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `vec_add` (16M f32 × 20) | 48.45 | 49.09 | 48.04 | 48.76 | 53.41 | 52.36 | 53.13 | 0.99× (ahead) | 0.93× (faster) |
| `bandwidth` (16M f32 copy × 20) | 32.54 | 32.63 | 31.66 | 32.20 | 35.97 | 34.86 | 35.22 | 0.98× (ahead) | 0.93× (faster) |
| `matmul` (512³ f32 × 5) | 4.48 | 2.14 | 3.99 | 1.65 | 46.03 | 45.93 | 45.91 | **2.42× slower** | 0.10× (GPU faster) |
| `reduce` (16M i32) | 9.67 | 10.38 | 9.18 | 9.90 | 11.26 | 11.11 | 10.70 | 0.93× (ahead) | 0.90× (faster) |
| `image` (2048² stencil) | 22.66 | 4.22 | 21.94 | 3.71 | 28.18 | 25.39 | 39.73 | **5.91× slower** | 0.89× (faster) |
| `large_scale` (64M i32) | 26.46 | 26.72 | 26.11 | 26.37 | 33.10 | 29.97 | 33.34 | 0.99× (ahead) | 0.88× (faster) |
| `multi` (4 sets batched) | 15.49 | 15.64 | 12.18 | 12.27 | **13.35** | 13.31 | 13.12 | 0.99× (ahead) | **1.18× slower** |
| `fused` (fused vs 2 launches) | 16.52 | 16.56 | 16.11 | 16.06 | 17.45 | 16.99 | 17.59 | 1.00× (tie) | 0.97× (faster) |

All checksums matched (`200, 100, 32182, 805306320, 268369887, 1330, 524,
195`). Throughput examples: `vec_add` 83.8 GB/s GPU, `bandwidth` 84.8 GB/s,
`matmul` 336.5 GFLOPS GPU (native 1.65 ms implies ~813 GFLOPS), `image`
45.9 GB/s GPU, `reduce` 73.1 GB/s, `fused` fusion speedup 2.02× GPU vs
unfused, `multi` batched speedup 1.64× wall. FLUX peak RSS on `large_scale`
was 550.6 MB (unified memory includes both 256 MB buffers).

**Where FLUX loses:** native Metal beats FLUX on `image` (5.91× GPU time),
`matmul` (2.42× GPU time) and the new game GPU sprite render (1.49× GPU time).
`multi` has near-identical GPU time to native Metal, but the C/C++/Rust CPU
implementations are 1.18× faster in wall time than FLUX's GPU path. On the
other workloads FLUX and native Metal are within 1–7% (near parity); do not
read sub-7% differences as stable wins. Earlier Part 7/9 GPU results and
Vulkan-via-MoltenVK numbers are in [GPU.md](GPU.md) and [BENCHMARKS.md](BENCHMARKS.md).

## 6. Profiling and PGO suite (Part 9 rerun on 0.2.0)

Median runtime ms; 7 runs for normal/PGO, 3 for profiled runs.

| Size | Normal | Instrumented, no output | Profiled with raw JSON | PGO | Instrumentation overhead | Profiled overhead | PGO delta | Memory overhead | Report JSON ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| small | 10.31 | 11.24 | 9.04 | 8.96 | +9.04% | −12.27% | +13.08% | +3.74% | 3.12 |
| medium | 23.74 | 26.18 | 25.18 | 24.14 | +10.29% | +6.08% | −1.70% | +3.67% | 3.42 |
| large | 72.12 | 73.91 | 74.70 | 72.09 | +2.48% | +3.58% | +0.04% | +3.67% | 2.79 |

All accuracy checks passed and all PGO outputs matched normal outputs. PGO
emitted 2 hot functions, 10 branch sites with weights, 4 specialisation clones,
9 hot-loop passes and 2 layout hints; max instrumentation overhead was 10.29%
on small/medium runs and 2.48% on large. Small-size profiled/PGO numbers are
dominated by process startup and noise: the negative "profiled overhead" and
+13.08% small PGO delta are not credible speedups, while medium/large PGO
deltas are −1.7%/+0.0%. No PGO runtime speedup is claimed. Memory overhead was
≤3.74%, JSON report generation ≤3.42 ms. Details and schema are in
[PROFILING.md](PROFILING.md); new raw data is `profile_part10.json`.

## Summary of losses and caveats

- **FLUX loses clearly on:** standard-library `sort_i64` vs Rust (~2.15×),
  `hashmap_i64`/`deque_i64` vs C (~1.8×), `par_sum_f64` vs C (1.39×); CPU
  `str_build` vs C (1.41×), `alloc_churn` vs C (1.20×), game `particles` vs
  C/C++ (1.17×); concurrency `memory` vs C (1.41×), `array` vs Rust (1.32×),
  `producer_consumer` vs C (1.26×), `reduce` vs C++ (1.20×); GPU `image`
  (5.91× slower than native Metal), `matmul` (2.42×) and game GPU sprites
  (1.49×); `multi` GPU path vs CPU implementations (1.18×).
- **FLUX wins or is at parity on:** core CPU microbenchmarks (`fib`, `matmul`,
  `poly`, `par_sum`, `mem_stream` vs Rust/C++, `vec_grow`), stdlib
  `matmul_f32`, concurrency `matrix`/`nested`/`steal`, game `sprites` parity,
  and GPU `vec_add`/`bandwidth`/`reduce`/`large_scale`/`fused` (near parity
  with native Metal and ahead of CPU baselines).
- **Variance:** differences under ~7–10% on this machine are within shared-host
  noise; all comparisons were run once in each suite with checksums verified.
- **Not measured:** energy/battery use, hardware performance counters, CUDA and
  ROCm execution, native Linux/macOS x86-64 builds, and native vendor Vulkan
  drivers. These are not claimed.
- **Tooling limits:** C/C++ use `clang -O2`, Rust `rustc -O`, native Metal is
  hand-written and FLUX uses `--opt 2` with `clang -O2 -mcpu=native`; FLUX
  binaries are much smaller than Rust and use lower compile time than Rust/C++
  here, but compile time is not a runtime performance claim.
