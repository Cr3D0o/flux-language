#!/usr/bin/env python3
"""Build and run the FLUX cross-language benchmarks.

Usage: python3 benchmarks/run.py
Requires: FLUX release compiler (built automatically if missing), clang, clang++, rustc.
"""
import json
import os
import re
import resource
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH_DIR = Path(__file__).resolve().parent
BUILD = BENCH_DIR / "build"
RESULTS = BENCH_DIR / "results"

BENCHMARKS = {
    "fib": {"iters": 5, "warmup": 1},
    "sieve": {"iters": 7, "warmup": 1},
    "matmul": {"iters": 5, "warmup": 1},
    "array_sum": {"iters": 5, "warmup": 1},
    "mem_stream": {"iters": 5, "warmup": 1},
    "par_sum": {"iters": 7, "warmup": 1},
}


def run(cmd, cwd=None, check=True):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, check=check)


def build_fluxc():
    fluxc = ROOT / "target" / "release" / "fluxc"
    if not fluxc.exists():
        print("building fluxc (release)...", file=sys.stderr)
        run(["cargo", "build", "--release"], cwd=ROOT)
    return fluxc


def compile_one(lang, bench, fluxc):
    out_dir = BUILD / lang
    out_dir.mkdir(parents=True, exist_ok=True)
    exe = out_dir / bench
    src_dir = BENCH_DIR / lang
    if lang == "flux":
        src = src_dir / f"{bench}.flux"
        cmd = [str(fluxc), "build", str(src), "-o", str(exe)]
    elif lang == "rust":
        src = src_dir / f"{bench}.rs"
        cmd = ["rustc", "-O", str(src), "-o", str(exe)]
    elif lang == "c":
        src = src_dir / f"{bench}.c"
        cmd = ["clang", "-O2", str(src), "-o", str(exe), "-lm"]
    elif lang == "cpp":
        src = src_dir / f"{bench}.cpp"
        cmd = ["clang++", "-O2", "-std=c++17", str(src), "-o", str(exe), "-lm"]
    else:
        raise ValueError(lang)
    t0 = time.perf_counter()
    r = run(cmd, check=False)
    elapsed = time.perf_counter() - t0
    if r.returncode != 0:
        raise RuntimeError(f"compile failed: {' '.join(cmd)}\n{r.stdout}\n{r.stderr}")
    return exe, elapsed


def measure_rss(exe):
    """Return peak RSS in bytes using /usr/bin/time."""
    time_bin = "/usr/bin/time"
    if not os.path.exists(time_bin):
        return None
    if sys.platform == "darwin":
        r = run([time_bin, "-l", str(exe)], check=False)
        m = re.search(r"(\d+)\s+maximum resident set size", r.stderr)
        return int(m.group(1)) if m else None
    r = run([time_bin, "-v", str(exe)], check=False)
    m = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", r.stderr)
    return int(m.group(1)) * 1024 if m else None


def child_cpu_seconds():
    ru = resource.getrusage(resource.RUSAGE_CHILDREN)
    return ru.ru_utime + ru.ru_stime


def measure_time(exe, iters, warmup):
    for _ in range(warmup):
        r = run([str(exe)], check=False)
        if r.returncode != 0:
            raise RuntimeError(f"runtime failure: {exe}\n{r.stdout}\n{r.stderr}")
    times = []
    cpu_times = []
    cpu_percents = []
    output = None
    for _ in range(iters):
        cpu0 = child_cpu_seconds()
        t0 = time.perf_counter_ns()
        r = run([str(exe)], check=False)
        dt = time.perf_counter_ns() - t0
        cpu_used = max(0.0, child_cpu_seconds() - cpu0)
        if r.returncode != 0:
            raise RuntimeError(f"runtime failure: {exe}\n{r.stdout}\n{r.stderr}")
        wall_ms = dt / 1e6
        times.append(wall_ms)
        cpu_times.append(cpu_used * 1000.0)
        cpu_percents.append((cpu_used * 1000.0) / wall_ms * 100.0 if wall_ms > 0 else 0.0)
        output = r.stdout.strip()
    return times, cpu_times, cpu_percents, output


def main():
    fluxc = build_fluxc()
    BUILD.mkdir(exist_ok=True)
    RESULTS.mkdir(exist_ok=True)
    langs = ["flux", "rust", "c", "cpp"]
    results = {"benchmarks": {}, "system": {}}
    for bench, cfg in BENCHMARKS.items():
        results["benchmarks"][bench] = {}
        outputs = {}
        for lang in langs:
            exe, compile_s = compile_one(lang, bench, fluxc)
            times, cpu_times, cpu_percents, output = measure_time(exe, cfg["iters"], cfg["warmup"])
            rss = measure_rss(exe)
            outputs[lang] = output
            size = exe.stat().st_size if exe.exists() else None
            results["benchmarks"][bench][lang] = {
                "output": output,
                "median_ms": round(statistics.median(times), 3),
                "min_ms": round(min(times), 3),
                "max_ms": round(max(times), 3),
                "median_cpu_ms": round(statistics.median(cpu_times), 3),
                "cpu_percent": round(statistics.median(cpu_percents), 1),
                "compile_s": round(compile_s, 3),
                "peak_rss_bytes": rss,
                "binary_bytes": size,
                "runs_ms": [round(t, 3) for t in times],
            }
        if len(set(outputs.values())) != 1:
            raise RuntimeError(f"benchmark {bench} output mismatch: {outputs}")
        print(f"== {bench} (output {outputs['flux']}) ==")
        for lang in langs:
            r = results["benchmarks"][bench][lang]
            print(
                f"  {lang:5s} median {r['median_ms']:8.2f} ms  min {r['min_ms']:8.2f} ms  "
                f"cpu {r['median_cpu_ms']:8.2f} ms ({r['cpu_percent']:5.1f}%)  "
                f"compile {r['compile_s']:5.3f} s  rss {r['peak_rss_bytes']} B  size {r['binary_bytes']} B"
            )
    results["system"] = {
        "platform": sys.platform,
        "fluxc": run([str(fluxc), "version"]).stdout.strip(),
        "uname": run(["uname", "-a"]).stdout.strip(),
        "cpu": run(["sysctl", "-n", "machdep.cpu.brand_string"], check=False).stdout.strip(),
        "rustc": run(["rustc", "--version"]).stdout.strip(),
        "clang": run(["clang", "--version"]).stdout.splitlines()[0].strip(),
    }
    out = RESULTS / "latest.json"
    out.write_text(json.dumps(results, indent=2) + "\n")
    print(f"\nwrote {out}")


if __name__ == "__main__":
    main()
