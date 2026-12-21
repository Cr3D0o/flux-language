#!/usr/bin/env python3
"""Build and run the FLUX cross-language benchmarks.

Usage: python3 benchmarks/run.py [--out results.json]
Requires: FLUX release compiler (built automatically if missing), clang, clang++, rustc.
On macOS, a small interposer dylib records process-wide allocation and copy
statistics for each benchmark language variant.
"""
import argparse
import json
import os
import re
import resource
import shutil
import statistics
import subprocess
import sys
import tempfile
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
    "vec_grow": {"iters": 5, "warmup": 1},
    "str_build": {"iters": 5, "warmup": 1},
    "alloc_churn": {"iters": 7, "warmup": 1},
    "poly": {"iters": 5, "warmup": 1},
}


def run(cmd, cwd=None, check=True, env=None):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, check=check, env=env)


def build_fluxc():
    fluxc = ROOT / "target" / "release" / "fluxc"
    if not fluxc.exists():
        print("building fluxc (release)...", file=sys.stderr)
        run(["cargo", "build", "--release"], cwd=ROOT)
    return fluxc


def build_memtrack():
    if sys.platform != "darwin":
        return None
    src = BENCH_DIR / "mem_track.c"
    out = BUILD / "libmemtrack.dylib"
    r = run(
        ["clang", "-O2", "-dynamiclib", "-fPIC", "-Wno-deprecated-declarations", str(src), "-o", str(out)],
        check=False,
    )
    if r.returncode != 0:
        raise RuntimeError(f"mem_track build failed:\n{r.stdout}\n{r.stderr}")
    return out


def compile_one(lang, bench, fluxc, env=None):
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
    r = run(cmd, check=False, env=env)
    elapsed = time.perf_counter() - t0
    if r.returncode != 0:
        raise RuntimeError(f"compile failed: {' '.join(cmd)}\n{r.stdout}\n{r.stderr}")
    return exe, elapsed, cmd


def measure_command_rss(cmd, cwd=None, env=None):
    """Return peak RSS in bytes of a compiler invocation."""
    time_bin = "/usr/bin/time"
    if not os.path.exists(time_bin):
        return None
    if sys.platform == "darwin":
        r = run([time_bin, "-l"] + [str(c) for c in cmd], cwd=cwd, check=False, env=env)
        m = re.search(r"(\d+)\s+maximum resident set size", r.stderr)
        return int(m.group(1)) if m else None
    r = run([time_bin, "-v"] + [str(c) for c in cmd], cwd=cwd, check=False, env=env)
    m = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", r.stderr)
    return int(m.group(1)) * 1024 if m else None


def codegen_stats(exe):
    """Count disassembled instructions, SIMD instructions and load/store ops.

    Counts are heuristic and include linked runtime code that survived dead
    stripping. ARM64 and x86-64 syntax are both handled by objdump on Linux and
    otool on macOS.
    """
    if sys.platform == "darwin":
        r = run(["otool", "-tV", str(exe)], check=False)
    else:
        r = run(["objdump", "-d", str(exe)], check=False)
    total = simd = mem = 0
    for line in r.stdout.splitlines():
        parts = line.strip().split()
        if len(parts) < 2:
            continue
        if sys.platform == "darwin":
            if not re.fullmatch(r"[0-9a-fA-F]+", parts[0]):
                continue
            mnemonic = parts[1]
            operands = " ".join(parts[2:])
        else:
            if not re.fullmatch(r"[0-9a-fA-F]+:", parts[0]):
                continue
            mnemonic = parts[1]
            operands = " ".join(parts[2:])
        if mnemonic.startswith((".", ";", "//")):
            continue
        total += 1
        low = mnemonic.lower()
        if sys.platform == "darwin":
            if re.search(r"\.(?:2d|4d|2s|4s|8h|4h|16b|8b|2f|4f)\b", low) or re.search(
                r"\b[qv]\d+\b", operands.lower()
            ):
                simd += 1
            if low.startswith(("ldr", "str", "ldp", "stp", "ldur", "stur", "ldnp", "stnp", "ldrs", "ldrb", "strb", "ldrh", "strh")):
                mem += 1
        else:
            if re.search(r"\b(?:xmm|ymm|zmm)\d+\b", operands.lower()) and re.match(r"v?[a-z]", low):
                simd += 1
            if "[" in operands and not low.startswith("lea") and not low.startswith("nop"):
                mem += 1
    return {
        "text_instructions": total,
        "simd_instructions": simd,
        "load_store_instructions": mem,
    }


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


def measure_memory(exe, memtrack, expected_output=None):
    """Run one process under the allocation/copy interposer and read its stats."""
    if not memtrack:
        return None
    with tempfile.TemporaryDirectory() as td:
        out = Path(td) / "mem.json"
        env = dict(os.environ)
        env["DYLD_INSERT_LIBRARIES"] = str(memtrack)
        env["MEMTRACK_OUT"] = str(out)
        r = run([str(exe)], check=False, env=env)
        if r.returncode != 0:
            raise RuntimeError(f"memory tracking failed: {exe}\n{r.stdout}\n{r.stderr}")
        if expected_output is not None and r.stdout.strip() != expected_output.strip():
            raise RuntimeError(
                f"memory tracking changed output for {exe}: "
                f"expected {expected_output.strip()!r}, got {r.stdout.strip()!r}\n{r.stderr}"
            )
        if not out.exists():
            raise RuntimeError(f"memory tracker wrote no data for {exe}")
        return json.loads(out.read_text())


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
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(RESULTS / "latest.json"))
    args = ap.parse_args()
    fluxc = build_fluxc()
    BUILD.mkdir(exist_ok=True)
    RESULTS.mkdir(exist_ok=True)
    memtrack = build_memtrack()
    langs = ["flux", "rust", "c", "cpp"]
    results = {"benchmarks": {}, "system": {}}
    # Use a fresh cache for the cold build, then measure an identical rebuild
    # to record the incremental compile time without stale entries.
    with tempfile.TemporaryDirectory() as cache_root:
        compile_env = dict(os.environ)
        compile_env["FLUXC_CACHE_DIR"] = str(Path(cache_root) / "fluxc-cache")
        for bench, cfg in BENCHMARKS.items():
            results["benchmarks"][bench] = {}
            outputs = {}
            for lang in langs:
                exe, compile_s, compile_cmd = compile_one(lang, bench, fluxc, env=compile_env)
                # Measure cold peak memory with the incremental cache disabled so
                # clang's codegen and link memory are included.
                cold_rss_env = dict(compile_env)
                cold_rss_env["FLUXC_CACHE_DIR"] = ""
                compiler_rss = measure_command_rss(compile_cmd, env=cold_rss_env)
                codegen = codegen_stats(exe)
                times, cpu_times, cpu_percents, output = measure_time(exe, cfg["iters"], cfg["warmup"])
                rss = measure_rss(exe)
                memory = measure_memory(exe, memtrack, output)
                t0 = time.perf_counter()
                rr = run(compile_cmd, check=False, env=compile_env)
                repeat_compile_s = time.perf_counter() - t0
                if rr.returncode != 0:
                    raise RuntimeError(f"repeat compile failed: {' '.join(compile_cmd)}\n{rr.stderr}")
                repeat_compiler_rss = measure_command_rss(compile_cmd, env=compile_env)
                median_ms = statistics.median(times)
                if memory is not None:
                    events = memory["alloc_calls"] + memory["realloc_calls"]
                    total_bytes = memory["alloc_bytes"] + memory["realloc_bytes"]
                    # libc realloc can call the interposed memmove when it moves a
                    # block, so realloc_moved_bytes may overlap copied_bytes.
                    # Report the directly observed copy volume to avoid double counting.
                    copy_bytes = memory["copied_bytes"]
                    median_s = median_ms / 1000.0
                    memory["allocation_events"] = events
                    memory["allocation_bytes_total"] = total_bytes
                    memory["copy_bytes_total"] = copy_bytes
                    memory["allocation_events_per_s"] = round(events / median_s, 1) if median_s > 0 else 0.0
                    memory["copy_bytes_per_s"] = round(copy_bytes / median_s, 1) if median_s > 0 else 0.0
                outputs[lang] = output
                size = exe.stat().st_size if exe.exists() else None
                results["benchmarks"][bench][lang] = {
                    "output": output,
                    "median_ms": round(median_ms, 3),
                    "min_ms": round(min(times), 3),
                    "max_ms": round(max(times), 3),
                    "median_cpu_ms": round(statistics.median(cpu_times), 3),
                    "cpu_percent": round(statistics.median(cpu_percents), 1),
                    "compile_s": round(compile_s, 3),
                    "repeat_compile_s": round(repeat_compile_s, 3),
                    "compiler_peak_rss_bytes": compiler_rss,
                    "repeat_compiler_peak_rss_bytes": repeat_compiler_rss,
                    "peak_rss_bytes": rss,
                    "binary_bytes": size,
                    "codegen": codegen,
                    "runs_ms": [round(t, 3) for t in times],
                    "memory": memory,
                }
            if len(set(outputs.values())) != 1:
                raise RuntimeError(f"benchmark {bench} output mismatch: {outputs}")
            print(f"== {bench} (output {outputs['flux']}) ==")
            for lang in langs:
                r = results["benchmarks"][bench][lang]
                mem = r["memory"]
                mem_s = ""
                if mem:
                    mem_s = (
                        f"  allocs {mem['allocation_events']} ({mem['allocation_events_per_s']:.0f}/s)"
                        f" bytes {mem['allocation_bytes_total'] / 1e6:.2f} MB"
                        f" copy {mem['copy_bytes_total'] / 1e6:.2f} MB"
                        f" realloc {mem['realloc_calls']}"
                    )
                print(
                    f"  {lang:5s} median {r['median_ms']:8.2f} ms  min {r['min_ms']:8.2f} ms  "
                    f"cpu {r['median_cpu_ms']:8.2f} ms ({r['cpu_percent']:5.1f}%)  "
                    f"compile {r['compile_s']:5.3f} s (repeat {r['repeat_compile_s']:5.3f} s)  "
                    f"compiler_rss {r['compiler_peak_rss_bytes']} B  "
                    f"rss {r['peak_rss_bytes']} B  size {r['binary_bytes']} B  "
                    f"insns {r['codegen']['text_instructions']} (simd {r['codegen']['simd_instructions']}, "
                    f"mem {r['codegen']['load_store_instructions']}){mem_s}"
                )
    results["system"] = {
        "platform": sys.platform,
        "fluxc": run([str(fluxc), "version"]).stdout.strip(),
        "uname": run(["uname", "-a"]).stdout.strip(),
        "cpu": run(["sysctl", "-n", "machdep.cpu.brand_string"], check=False).stdout.strip(),
        "rustc": run(["rustc", "--version"]).stdout.strip(),
        "clang": run(["clang", "--version"]).stdout.splitlines()[0].strip(),
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(results, indent=2) + "\n")
    print(f"\nwrote {out}")


if __name__ == "__main__":
    main()
