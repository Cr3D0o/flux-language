#!/usr/bin/env python3
"""Build, verify and measure the Part 8 standard library benchmarks.

Usage: python3 benchmarks/stdlib/run.py [--out results.json]

Each benchmark has equivalent FLUX, Rust, C and C++ programs in
benchmarks/stdlib/{flux,rust,c,cpp}. The token @N@ in each source is replaced
with the dataset size for the small, medium and large scaling runs. Every
language variant must print the same result before its measurements are saved.
Time, peak RSS, allocation counts/bytes, throughput/bandwidth, compile time,
compiler peak RSS and codegen statistics are written to
benchmarks/results/part8.json.
"""
import argparse
import importlib.util
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
BENCH_DIR = HERE.parent
ROOT = BENCH_DIR.parent
BUILD = HERE / "build"
RESULTS = BENCH_DIR / "results"

spec = importlib.util.spec_from_file_location("flux_bench_common", BENCH_DIR / "run.py")
common = importlib.util.module_from_spec(spec)
spec.loader.exec_module(common)

LANGS = ("flux", "rust", "c", "cpp")
EXT = {"flux": "flux", "rust": "rs", "c": "c", "cpp": "cpp"}

BENCHMARKS = {
    "hashmap_i64": {
        "sizes": {"small": 50000, "medium": 250000, "large": 1000000},
        "iters": 5, "warmup": 1, "unit": "operations",
        "work": lambda n: n + n + n // 4,
        "description": "HashMap/HashMap<i64,i64> insert, lookup and removal",
    },
    "sort_i64": {
        "sizes": {"small": 50000, "medium": 200000, "large": 1000000},
        "iters": 5, "warmup": 1, "unit": "elements",
        "work": lambda n: n,
        "description": "stable sort of pseudo-random i64 values",
    },
    "deque_i64": {
        "sizes": {"small": 100000, "medium": 1000000, "large": 4000000},
        "iters": 5, "warmup": 1, "unit": "operations",
        "work": lambda n: 3 * n,
        "description": "ring deque push_back/push_front/pop_front/pop_back",
    },
    "bytes_rle": {
        "sizes": {"small": 100000, "medium": 500000, "large": 2000000},
        "iters": 5, "warmup": 1, "unit": "input bytes",
        "work": lambda n: n,
        "description": "Bytes build, RLE encode, RLE decode and CRC32",
    },
    "par_sum_f64": {
        "sizes": {"small": 200000, "medium": 1000000, "large": 4000000},
        "iters": 5, "warmup": 1, "unit": "input bytes read",
        "work": lambda n: n * 8 * 3,
        "bandwidth": True,
        "description": "parallel f64 sum and dot product (4 worker threads in Rust/C/C++)",
    },
    "matmul_f32": {
        "sizes": {"small": 64, "medium": 192, "large": 384},
        "iters": 5, "warmup": 1, "unit": "floating-point operations",
        "work": lambda n: 2 * n * n * n,
        "description": "f32 n*n matrix multiplication",
    },
}


def run(cmd, cwd=None, env=None):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, check=False, env=env)


def compile_variant(lang, bench, size_label, n, fluxc, memtrack_unused=None):
    src_dir = HERE / lang
    src_path = src_dir / f"{bench}.{EXT[lang]}"
    text = src_path.read_text().replace("@N@", str(n))
    work = BUILD / bench / size_label / lang
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    src = work / f"{bench}.{EXT[lang]}"
    src.write_text(text)
    exe = work / bench
    env = dict(os.environ)
    cache_dir = work / "flux-cache"
    if lang == "flux":
        env["FLUXC_CACHE_DIR"] = str(cache_dir)
        cmd = [str(fluxc), "build", str(src), "-o", str(exe)]
    elif lang == "rust":
        cmd = ["rustc", "-O", str(src), "-o", str(exe)]
    elif lang == "c":
        cmd = ["clang", "-O2", "-pthread", str(src), "-o", str(exe), "-lm"]
    else:
        cmd = ["clang++", "-O2", "-std=c++17", "-pthread", str(src), "-o", str(exe), "-lm"]
    t0 = time.perf_counter()
    r = run(cmd, env=env)
    compile_s = time.perf_counter() - t0
    if r.returncode != 0:
        raise RuntimeError(f"compile failed: {' '.join(cmd)}\n{r.stdout}\n{r.stderr}")
    # Cold compiler peak RSS with no FLUX incremental cache hits.
    cold_env = dict(env)
    if lang == "flux":
        cold_env["FLUXC_CACHE_DIR"] = ""
    compiler_rss = common.measure_command_rss(cmd, env=cold_env)
    return exe, compile_s, cmd, compiler_rss


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(RESULTS / "part8.json"))
    args = ap.parse_args()
    fluxc = common.build_fluxc()
    common.BUILD.mkdir(parents=True, exist_ok=True)
    BUILD.mkdir(parents=True, exist_ok=True)
    RESULTS.mkdir(parents=True, exist_ok=True)
    memtrack = common.build_memtrack()
    results = {
        "suite": "Part 8 standard library",
        "system": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "processor": platform.processor(),
            "cpu_count": os.cpu_count(),
            "python": sys.version.split()[0],
            "fluxc": str(fluxc),
        },
        "notes": {
            "timing": "median of process wall-clock runs after one warmup",
            "memory": "peak RSS via /usr/bin/time -l; allocation counts via interposer on macOS" if memtrack else "peak RSS via /usr/bin/time; allocation tracking unavailable on this platform",
            "parallelism": "FLUX par_sum_f64 uses the persistent runtime worker pool; Rust/C/C++ use 4 scoped/pthread/std::thread workers.",
            "throughput": "par_sum_f64 work is 24 bytes read per element (sum + dot); matmul_f32 work is 2*n^3 floating-point operations.",
        },
        "benchmarks": {},
    }
    if os.path.exists("/usr/bin/time"):
        results["system"]["time_binary"] = "/usr/bin/time"
    for tool in ("clang", "clang++", "rustc"):
        p = shutil.which(tool)
        if p:
            rr = run([p, "--version"])
            results["system"][tool] = rr.stdout.splitlines()[0] if rr.stdout else p
    for bench, cfg in BENCHMARKS.items():
        results["benchmarks"][bench] = {"description": cfg["description"], "unit": cfg["unit"], "sizes": {}}
        for size_label, n in cfg["sizes"].items():
            outputs = {}
            per_lang = {}
            for lang in LANGS:
                exe, compile_s, cmd, compiler_rss = compile_variant(lang, bench, size_label, n, fluxc)
                times, cpu_times, cpu_percents, output = common.measure_time(exe, cfg["iters"], cfg["warmup"])
                rss = common.measure_rss(exe)
                memory = common.measure_memory(exe, memtrack, output)
                codegen = common.codegen_stats(exe)
                median_ms = statistics.median(times)
                median_s = median_ms / 1000.0 if median_ms > 0 else 1e-12
                work = cfg["work"](n)
                if memory is not None:
                    events = memory["alloc_calls"] + memory["realloc_calls"]
                    total_bytes = memory["alloc_bytes"] + memory["realloc_bytes"]
                    memory["allocation_events"] = events
                    memory["allocation_bytes_total"] = total_bytes
                    memory["allocation_events_per_s"] = round(events / median_s, 1) if median_ms > 0 else 0.0
                    memory["copy_bytes_total"] = memory["copied_bytes"]
                    memory["copy_bytes_per_s"] = round(memory["copied_bytes"] / median_s, 1) if median_ms > 0 else 0.0
                entry = {
                    "n": n,
                    "output": output,
                    "median_ms": round(median_ms, 4),
                    "min_ms": round(min(times), 4),
                    "max_ms": round(max(times), 4),
                    "median_cpu_ms": round(statistics.median(cpu_times), 4),
                    "cpu_percent": round(statistics.median(cpu_percents), 1),
                    "runs_ms": [round(t, 4) for t in times],
                    "peak_rss_bytes": rss,
                    "compile_s": round(compile_s, 4),
                    "compiler_peak_rss_bytes": compiler_rss,
                    "binary_bytes": exe.stat().st_size if exe.exists() else None,
                    "codegen": codegen,
                    "memory": memory,
                    "work_units": work,
                    "throughput_per_s": round(work / median_s, 2) if median_ms > 0 else 0.0,
                }
                if cfg.get("bandwidth"):
                    entry["bandwidth_bytes_per_s"] = round(work / median_s, 2) if median_ms > 0 else 0.0
                    entry["bandwidth_gb_per_s"] = round((work / median_s) / 1e9, 4) if median_ms > 0 else 0.0
                if bench == "matmul_f32":
                    entry["gflops"] = round((work / median_s) / 1e9, 4) if median_ms > 0 else 0.0
                outputs[lang] = output
                per_lang[lang] = entry
            if len(set(outputs.values())) != 1:
                raise RuntimeError(f"{bench} {size_label}: output mismatch across languages: {outputs}")
            results["benchmarks"][bench]["sizes"][size_label] = {
                "n": n,
                "expected_output": outputs["flux"],
                "languages": per_lang,
            }
            print(f"== {bench} [{size_label} n={n}] output={outputs['flux']!r} ==")
            for lang in LANGS:
                e = per_lang[lang]
                mem = e["memory"]
                mem_s = ""
                if mem:
                    mem_s = (
                        f"  allocs={mem['allocation_events']} bytes={mem['allocation_bytes_total'] / 1e6:.2f}MB"
                        f" copy={mem['copy_bytes_total'] / 1e6:.2f}MB"
                    )
                sr = "x" if rss is None else ""
                extra = ""
                if "gflops" in e:
                    extra = f" {e['gflops']:.2f} GFLOPS"
                if "bandwidth_gb_per_s" in e:
                    extra = f" {e['bandwidth_gb_per_s']:.2f} GB/s"
                print(
                    f"  {lang:5s} {e['median_ms']:8.3f} ms  cpu {e['cpu_percent']:5.1f}%  "
                    f"rss {e['peak_rss_bytes']} B  compile {e['compile_s']:.3f} s "
                    f"compiler_rss {e['compiler_peak_rss_bytes']} B{extra}{mem_s}"
                )
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(results, indent=2) + "\n")
    print(f"\nwrote {out}")


if __name__ == "__main__":
    main()
