#!/usr/bin/env python3
"""Cross-language concurrency benchmarks for FLUX (Part 4).

Usage:
  python3 benchmarks/concurrency/run.py [--out results.json] [--rebuild]
      [--iters-small N] [--iters-large N] [--threads 1,2,4,8]
      [--workloads matrix,array,...] [--variants small,large]

Every workload has FLUX, C, C++ and Rust implementations and a small and a
large input. BENCH_THREADS / FLUX_THREADS select the worker count for the
array, reduction, memory and matrix workloads; producer-consumer uses two
producers and two consumers and therefore runs with at least four workers.
"""
import argparse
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

ROOT = Path(__file__).resolve().parents[2]
BENCH = Path(__file__).resolve().parent
BUILD = BENCH / "build"
RESULTS = ROOT / "benchmarks" / "results"
FLUXC = ROOT / "target" / "release" / "fluxc"

WORKLOADS = ["matrix", "array", "reduce", "nested", "steal", "producer_consumer", "memory"]
LANGS = ["flux", "c", "cpp", "rust"]


def run(cmd, env=None, timeout=180):
    return subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=timeout)


def build_all(rebuild=False):
    BUILD.mkdir(parents=True, exist_ok=True)
    # FLUX compiler is expected to be built by the caller (cargo build --release).
    if not FLUXC.exists():
        raise RuntimeError(f"missing {FLUXC}; run cargo build --release first")
    for lang in ("flux", "c", "cpp", "rust"):
        (BUILD / lang).mkdir(parents=True, exist_ok=True)
    for w in WORKLOADS:
        for variant in ("small", "large"):
            if lang_needs_build("flux", w, variant, rebuild):
                src = BENCH / "flux" / (f"{w}.flux" if variant == "large" else f"{w}_small.flux")
                out = BUILD / "flux" / f"{w}_{variant}"
                r = run([str(FLUXC), "build", str(src), "-o", str(out)])
                if r.returncode != 0:
                    raise RuntimeError(f"flux build failed for {src}:\n{r.stderr}")
        if lang_needs_build("c", w, "large", rebuild):
            r = run(["clang", "-O2", "-std=c11", "-pthread", "-ffp-contract=off",
                     str(BENCH / "c" / f"{w}.c"), "-o", str(BUILD / "c" / w)])
            if r.returncode != 0:
                raise RuntimeError(f"c build failed for {w}:\n{r.stderr}")
        if lang_needs_build("cpp", w, "large", rebuild):
            r = run(["clang++", "-O2", "-std=c++17", "-pthread", "-ffp-contract=off",
                     str(BENCH / "cpp" / f"{w}.cpp"), "-o", str(BUILD / "cpp" / w)])
            if r.returncode != 0:
                raise RuntimeError(f"cpp build failed for {w}:\n{r.stderr}")
        if lang_needs_build("rust", w, "large", rebuild):
            r = run(["rustc", "-O", "--edition", "2021",
                     str(BENCH / "rust" / f"{w}.rs"), "-o", str(BUILD / "rust" / w)])
            if r.returncode != 0:
                raise RuntimeError(f"rust build failed for {w}:\n{r.stderr}")


def lang_needs_build(lang, workload, variant, rebuild):
    if lang == "flux":
        out = BUILD / "flux" / f"{workload}_{variant}"
        if rebuild or not out.exists():
            return True
        src = BENCH / "flux" / (f"{workload}.flux" if variant == "large" else f"{workload}_small.flux")
        return src.stat().st_mtime > out.stat().st_mtime
    out = BUILD / lang / workload
    if rebuild or not out.exists():
        return True
    ext = {"c": "c", "cpp": "cpp", "rust": "rs"}[lang]
    src = BENCH / lang / f"{workload}.{ext}"
    return src.stat().st_mtime > out.stat().st_mtime


def exe_for(lang, workload, variant):
    if lang == "flux":
        return BUILD / "flux" / f"{workload}_{variant}"
    return BUILD / lang / workload


def make_env(lang, threads, variant):
    env = dict(os.environ)
    env["FLUX_THREADS"] = str(threads)
    env["BENCH_THREADS"] = str(threads)
    env["BENCH_SIZE"] = variant
    return env


def child_usage():
    ru = resource.getrusage(resource.RUSAGE_CHILDREN)
    return ru.ru_utime + ru.ru_stime, ru.ru_nvcsw + ru.ru_nivcsw


def measure(exe, env, iters, warmup):
    for _ in range(warmup):
        r = run([str(exe)], env=env)
        if r.returncode != 0:
            raise RuntimeError(f"warmup failed: {exe}\n{r.stderr}")
    walls, cpus, pcts, switches = [], [], [], []
    output = None
    for _ in range(iters):
        cpu0, sw0 = child_usage()
        t0 = time.perf_counter_ns()
        r = run([str(exe)], env=env)
        dt = time.perf_counter_ns() - t0
        cpu1, sw1 = child_usage()
        if r.returncode != 0:
            raise RuntimeError(f"runtime failed: {exe}\n{r.stderr}")
        wall_ms = dt / 1e6
        cpu_ms = max(0.0, (cpu1 - cpu0) * 1000.0)
        walls.append(wall_ms)
        cpus.append(cpu_ms)
        pcts.append(100.0 * cpu_ms / wall_ms if wall_ms > 0 else 0.0)
        switches.append(max(0, sw1 - sw0))
        output = r.stdout.strip()
    return {
        "median_ms": round(statistics.median(walls), 3),
        "min_ms": round(min(walls), 3),
        "cpu_ms": round(statistics.median(cpus), 3),
        "cpu_percent": round(statistics.median(pcts), 1),
        "avg_threads": round(statistics.median(pcts) / 100.0, 2),
        "context_switches": int(statistics.median(switches)),
        "output": output,
    }


def parse_time_l(stderr):
    out = {}
    def grab(pattern, key, cast=int):
        m = re.search(pattern, stderr)
        if m:
            out[key] = cast(m.group(1))
    grab(r"(\d+)\s+maximum resident set size", "max_rss_bytes")
    grab(r"(\d+)\s+peak memory footprint", "peak_memory_bytes")
    grab(r"(\d+)\s+voluntary context switches", "voluntary_switches")
    grab(r"(\d+)\s+involuntary context switches", "involuntary_switches")
    grab(r"(\d+)\s+instructions retired", "instructions")
    grab(r"(\d+)\s+cycles elapsed", "cycles")
    return out


def measure_resources(exe, env):
    if not os.path.exists("/usr/bin/time"):
        return {}
    r = run(["/usr/bin/time", "-l", str(exe)], env=env)
    if r.returncode != 0:
        raise RuntimeError(f"resource run failed: {exe}\n{r.stderr}")
    return parse_time_l(r.stderr)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(RESULTS / "concurrency_part4.json"))
    ap.add_argument("--rebuild", action="store_true")
    ap.add_argument("--iters-small", type=int, default=5)
    ap.add_argument("--iters-large", type=int, default=3)
    ap.add_argument("--warmup", type=int, default=1)
    ap.add_argument("--threads", default="1,2,4,8")
    ap.add_argument("--workloads", default=",".join(WORKLOADS))
    ap.add_argument("--variants", default="small,large")
    ap.add_argument("--skip-resources", action="store_true")
    args = ap.parse_args()

    workloads = [w for w in args.workloads.split(",") if w]
    variants = [v for v in args.variants.split(",") if v]
    threads_list = [int(t) for t in args.threads.split(",") if t]
    build_all(args.rebuild)

    result = {
        "date": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "machine": platform.platform(),
        "cpu_count": os.cpu_count(),
        "iters": {"small": args.iters_small, "large": args.iters_large},
        "workloads": {},
    }
    expected = {}
    for w in workloads:
        wres = {"small": {}, "large": {}}
        for variant in variants:
            for threads in threads_list:
                if w == "producer_consumer" and threads < 4:
                    continue
                tres = {}
                key = f"{w}:{variant}:{threads}"
                for lang in LANGS:
                    exe = exe_for(lang, w, variant)
                    env = make_env(lang, threads, variant)
                    iters = args.iters_small if variant == "small" else args.iters_large
                    m = measure(exe, env, iters, args.warmup)
                    if not args.skip_resources:
                        m.update(measure_resources(exe, env))
                    out = m.pop("output")
                    if lang == "flux":
                        expected[key] = out
                    elif key in expected and out != expected[key]:
                        raise RuntimeError(
                            f"output mismatch {key} {lang}: flux={expected[key]!r} {lang}={out!r}"
                        )
                    m["output_sha"] = str(hash(out) & 0xffffffff)
                    tres[lang] = m
                    print(f"{w:18s} {variant:5s} t={threads} {lang:4s} "
                          f"{m['median_ms']:8.2f} ms  cpu={m['cpu_percent']:5.1f}% "
                          f"sw={m['context_switches']}", file=sys.stderr, flush=True)
                wres[variant].setdefault(str(threads), {}).update(tres)
        result["workloads"][w] = wres

    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text(json.dumps(result, indent=2) + "\n")
    print(f"wrote {args.out}", file=sys.stderr)


if __name__ == "__main__":
    main()
