#!/usr/bin/env python3
"""Part 11 language-feature benchmarks: FLUX versus Rust.

Six paired workloads exercise enums and pattern matching, methods and traits,
modules, closures, non-lexical lifetimes (NLL), and async/task concurrency.
Every variant must print the same verified checksum before measurements are
recorded. Results are written to benchmarks/results/part11_language.json.

Usage: python3 -u benchmarks/part11/run.py [--out results.json] [--only name,...]
"""
import argparse
import datetime
import json
import os
import platform
import re
import resource
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
BENCH_DIR = HERE.parent
ROOT = BENCH_DIR.parent
BUILD = HERE / "build"
RESULTS = BENCH_DIR / "results"
FLUXC = ROOT / "target" / "release" / "fluxc"

WORKLOADS = {
    "enums": {
        "description": "Enum construction and exhaustive match dispatch over six variants in a 30M-step interpreter loop",
        "expected": "410166",
        "iters": 9,
        "warmup": 2,
        "entry": {"flux": "enums.flux", "rust": "enums.rs"},
    },
    "methods_traits": {
        "description": "Generic trait-bounded methods, mutable &mut self update, inherent methods and a default trait method over 12M steps per type",
        "expected": "996370",
        "iters": 9,
        "warmup": 2,
        "entry": {"flux": "methods_traits.flux", "rust": "methods_traits.rs"},
    },
    "modules": {
        "description": "Multi-file modules with imports, nested modules, a public re-export and public fields; 24M-step loop across module functions",
        "expected": "473305",
        "iters": 9,
        "warmup": 2,
        "entry": {"flux": "modules.flux", "rust": "modules.rs"},
    },
    "closures": {
        "description": "Move closures, a returned closure, a generic closure-taking function and a mutable capture over 12M calls each",
        "expected": "659336",
        "iters": 9,
        "warmup": 2,
        "entry": {"flux": "closures.flux", "rust": "closures.rs"},
    },
    "nll": {
        "description": "Compile-time NLL stress: 120 functions each with three borrow-last-use-then-mutate scopes. Measures total compile time on an NLL-heavy file, not the isolated NLL phase; runtime validates the checksum only",
        "expected": "673544",
        "iters": 7,
        "warmup": 2,
        "compile_iters": 7,
        "entry": {"flux": "nll.flux", "rust": "nll.rs"},
    },
    "async": {
        "description": "Task fan-out/fan-in: 4 rounds of 8 independent 16M-step jobs; FLUX uses async fn calls and .await on 8 pinned worker threads, Rust runs async fn futures with no suspension points (one poll each) on 8 scoped threads through a minimal block_on executor",
        "expected": "429499",
        "iters": 7,
        "warmup": 2,
        "entry": {"flux": "async_tasks.flux", "rust": "async_tasks.rs"},
        "env": {"FLUX_THREADS": "8"},
    },
}


def run(cmd, cwd=None, env=None, timeout=180):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, env=env, timeout=timeout)


def compiler_version(cmd):
    try:
        r = run(cmd, timeout=20)
        text = (r.stdout or r.stderr).strip().splitlines()
        return text[0] if text else "unknown"
    except Exception:
        return "unknown"


def build_variant(lang, name, cfg, fluxc):
    bench_dir = BUILD / name / lang
    if bench_dir.exists():
        shutil.rmtree(bench_dir)
    bench_dir.mkdir(parents=True)
    exe = bench_dir / "bench"
    entry = cfg["entry"][lang]
    compile_iters = cfg.get("compile_iters", 5)
    times = []
    for i in range(compile_iters):
        src_dir = bench_dir / f"src_{i}"
        shutil.copytree(HERE / lang, src_dir)
        env = dict(os.environ)
        if lang == "flux":
            cache_dir = bench_dir / f"cache_{i}"
            env["FLUXC_CACHE_DIR"] = str(cache_dir)
            cmd = [str(fluxc), "build", str(src_dir / entry), "-o", str(exe)]
        else:
            cmd = ["rustc", "-O", "--edition", "2021", str(src_dir / entry), "-o", str(exe)]
        t0 = time.perf_counter()
        r = run(cmd, env=env)
        elapsed_ms = (time.perf_counter() - t0) * 1000.0
        if r.returncode != 0:
            raise RuntimeError(f"compile failed for {lang}/{name}: {' '.join(cmd)}\n{r.stdout}\n{r.stderr}")
        times.append(elapsed_ms)
        shutil.rmtree(src_dir)
        if lang == "flux":
            cache_dir = bench_dir / f"cache_{i}"
            if cache_dir.exists():
                shutil.rmtree(cache_dir)
    return exe, times


def peak_rss_bytes(exe, expected, env=None):
    time_bin = "/usr/bin/time"
    if not os.path.exists(time_bin):
        return None
    if sys.platform == "darwin":
        r = run([time_bin, "-l", str(exe)], env=env, timeout=120)
        m = re.search(r"(\d+)\s+maximum resident set size", r.stderr)
        rss = int(m.group(1)) if m else None
    else:
        r = run([time_bin, "-v", str(exe)], env=env, timeout=120)
        m = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", r.stderr)
        rss = int(m.group(1)) * 1024 if m else None
    if r.returncode != 0 or r.stdout.strip() != expected:
        raise RuntimeError(
            f"output mismatch during peak RSS run for {exe}: rc={r.returncode} "
            f"stdout={r.stdout[:200]!r} stderr={r.stderr[:300]!r}"
        )
    return rss


def measure_variant(exe, expected, iters, warmup, env=None):
    for _ in range(warmup):
        r = run([str(exe)], env=env, timeout=120)
        if r.returncode != 0 or r.stdout.strip() != expected:
            raise RuntimeError(
                f"output mismatch for {exe}: rc={r.returncode} stdout={r.stdout[:200]!r} stderr={r.stderr[:300]!r}"
            )
    walls_ms = []
    cpus_ms = []
    for _ in range(iters):
        r0 = resource.getrusage(resource.RUSAGE_CHILDREN)
        t0 = time.perf_counter()
        r = run([str(exe)], env=env, timeout=120)
        wall_ms = (time.perf_counter() - t0) * 1000.0
        r1 = resource.getrusage(resource.RUSAGE_CHILDREN)
        if r.returncode != 0 or r.stdout.strip() != expected:
            raise RuntimeError(
                f"output mismatch for {exe}: rc={r.returncode} stdout={r.stdout[:200]!r} stderr={r.stderr[:300]!r}"
            )
        walls_ms.append(wall_ms)
        cpus_ms.append(((r1.ru_utime - r0.ru_utime) + (r1.ru_stime - r0.ru_stime)) * 1000.0)
    rss = peak_rss_bytes(exe, expected, env)
    return walls_ms, cpus_ms, rss


def machine_info():
    cpu = platform.processor() or platform.machine()
    if sys.platform == "darwin":
        try:
            brand = run(["sysctl", "-n", "machdep.cpu.brand_string"], timeout=10).stdout.strip()
            if brand:
                cpu = brand
        except Exception:
            pass
    return {
        "platform": platform.platform(),
        "cpu": cpu,
        "logical_cpus": os.cpu_count(),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default=str(RESULTS / "part11_language.json"))
    parser.add_argument("--only", default="", help="comma-separated workload names")
    parser.add_argument("--iters", type=int, default=0, help="override run iterations")
    args = parser.parse_args()

    if not FLUXC.exists():
        raise SystemExit(f"fluxc not found at {FLUXC}; run cargo build --release --locked first")

    selected = [n for n in WORKLOADS if not args.only or n in args.only.split(",")]
    if not selected:
        raise SystemExit("no matching workloads")

    BUILD.mkdir(parents=True, exist_ok=True)
    results = {
        "meta": {
            "title": "Part 11 FLUX versus Rust language-feature benchmarks",
            "date": datetime.date.today().isoformat(),
            "machine": machine_info(),
            "compilers": {
                "fluxc": compiler_version([str(FLUXC), "version"]),
                "rustc": compiler_version(["rustc", "--version"]),
            },
            "optimization": {
                "flux": "release fluxc (own --opt 2 pipeline) + clang -O2 host linking",
                "rust": "rustc -O --edition 2021",
            },
            "metric_definitions": {
                "median_ms": "median full process wall time over the timed runs, after warmups",
                "min_ms": "minimum full process wall time over the timed runs",
                "max_ms": "maximum full process wall time over the timed runs",
                "median_cpu_ms": "median child CPU time (user + system) from getrusage(RUSAGE_CHILDREN)",
                "compile_ms_median": "median measured build time to native binary across compile iterations; excludes compiler build itself",
                "peak_rss_bytes": "maximum resident set size from one separate /usr/bin/time run",
                "binary_bytes": "size of the compiled native executable",
            },
            "notes": [
                "Every timed and warmup run must print the same verified checksum for both languages; a mismatch fails the run.",
                "The machine is shared and unpinned; millisecond-scale wall times carry run-to-run noise.",
                "FLUX implements async fn and .await as eager tasks on its work-stealing pool with FLUX_THREADS=8 pinned by the runner: each async call schedules an outline job and returns Task<T>, and .await joins it (helping queued jobs while waiting). Rust runs async fn futures on 8 scoped threads through a small standard-library-only block_on executor. The benchmark jobs on both sides have no internal suspension points (the Rust futures complete in one poll), so this benchmark measures parallel task fan-out/fan-in, not a lazy-future poll scheduler.",
                "NLL is a compile-time analysis, so the nll workload is a compile-time benchmark. It measures total compile time (parsing, checking, borrow analysis, codegen and linking) on a 120-function NLL-heavy file, not the isolated NLL phase; its runtime only validates the checksum.",
            ],
        },
        "workloads": {},
    }

    print(f"FLUX {results['meta']['compilers']['fluxc']} vs {results['meta']['compilers']['rustc']}")
    print(f"machine: {results['meta']['machine']['cpu']} ({results['meta']['machine']['logical_cpus']} logical CPUs)")

    for name in selected:
        cfg = WORKLOADS[name]
        iters = args.iters if args.iters > 0 else cfg["iters"]
        row = {
            "description": cfg["description"],
            "expected_output": cfg["expected"],
            "iters": iters,
            "warmup": cfg["warmup"],
        }
        run_env = dict(os.environ)
        run_env.update(cfg.get("env", {}))
        for lang in ("flux", "rust"):
            exe, compile_times = build_variant(lang, name, cfg, FLUXC)
            walls, cpus, rss = measure_variant(exe, cfg["expected"], iters, cfg["warmup"], run_env)
            row[lang] = {
                "median_ms": round(statistics.median(walls), 3),
                "min_ms": round(min(walls), 3),
                "max_ms": round(max(walls), 3),
                "median_cpu_ms": round(statistics.median(cpus), 3),
                "compile_ms_median": round(statistics.median(compile_times), 3),
                "compile_ms_min": round(min(compile_times), 3),
                "compile_ms_max": round(max(compile_times), 3),
                "compile_runs": len(compile_times),
                "binary_bytes": exe.stat().st_size,
                "peak_rss_bytes": rss,
            }
            print(
                f"{name:14s} {lang:4s} median {row[lang]['median_ms']:8.2f} ms "
                f"(min {row[lang]['min_ms']:7.2f}, max {row[lang]['max_ms']:8.2f}) "
                f"cpu {row[lang]['median_cpu_ms']:8.2f} ms "
                f"compile {row[lang]['compile_ms_median']:7.2f} ms "
                f"bin {row[lang]['binary_bytes']} B"
            )
        f = row["flux"]["median_ms"]
        r = row["rust"]["median_ms"]
        row["flux_vs_rust_time_ratio"] = round(f / r, 4) if r > 0 else None
        results["workloads"][name] = row

    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(results, indent=2) + "\n")
    print(f"wrote {out_path}")


if __name__ == "__main__":
    main()
