#!/usr/bin/env python3
"""Alternating before/after timing for the concurrency optimization pass.

Compares large workload binaries built before the pass (for example from a
pre-pass worktree) with the current benchmark binaries produced by
benchmarks/concurrency/run.py, alternating execution order per run to reduce
shared-host drift. Baseline directory must contain <workload>_large binaries;
current directory defaults to benchmarks/concurrency/build/flux.

Example:
  python3 benchmarks/concurrency/ab.py \\
      --baseline-dir /tmp/flux_base_build/flux \\
      --out benchmarks/results/concurrency_2026-12-30_ab.json
"""
import argparse
import json
import os
import platform
import statistics
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BENCH = Path(__file__).resolve().parent
DEFAULT_CURRENT = BENCH / "build" / "flux"
DEFAULT_OUT = ROOT / "benchmarks" / "results" / "concurrency_2026-12-30_ab.json"


def measure(exe, env):
    r = subprocess.run([str(exe)], env=env, capture_output=True, text=True, check=True)
    return r.stdout


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--baseline-dir", required=True)
    ap.add_argument("--current-dir", default=str(DEFAULT_CURRENT))
    ap.add_argument("--out", default=str(DEFAULT_OUT))
    ap.add_argument("--workloads", default="array,reduce,memory")
    ap.add_argument("--threads", type=int, default=8)
    ap.add_argument("--warmups", type=int, default=2)
    ap.add_argument("--runs", type=int, default=20)
    args = ap.parse_args()

    baseline_dir = Path(args.baseline_dir)
    current_dir = Path(args.current_dir)
    workloads = [w for w in args.workloads.split(",") if w]
    env = dict(os.environ)
    env["FLUX_THREADS"] = str(args.threads)
    env["BENCH_THREADS"] = str(args.threads)
    env["BENCH_SIZE"] = "large"
    res = {
        "date": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "machine": platform.platform(),
        "threads": args.threads,
        "warmups": args.warmups,
        "runs": args.runs,
        "method": "alternating order per run; median process wall time, ms",
        "baseline_dir": str(baseline_dir),
        "current_dir": str(current_dir),
        "workloads": {},
    }
    for w in workloads:
        base = baseline_dir / f"{w}_large"
        current = current_dir / f"{w}_large"
        for exe in (base, current):
            if not exe.exists():
                raise RuntimeError(f"missing benchmark binary: {exe}")
        for _ in range(args.warmups):
            base_out = measure(base, env)
            current_out = measure(current, env)
        if base_out != current_out:
            raise RuntimeError(f"{w}: baseline and current output differ")
        base_times, current_times = [], []
        for run_index in range(args.runs):
            order = (
                ((base, base_times), (current, current_times))
                if run_index % 2 == 0
                else ((current, current_times), (base, base_times))
            )
            for exe, samples in order:
                t0 = time.perf_counter_ns()
                out = measure(exe, env)
                samples.append((time.perf_counter_ns() - t0) / 1e6)
                if (exe == base and out != base_out) or (exe == current and out != current_out):
                    raise RuntimeError(f"{w}: output changed during A/B run")
        base_median = statistics.median(base_times)
        current_median = statistics.median(current_times)
        wins = sum(1 for base_ms, current_ms in zip(base_times, current_times) if current_ms < base_ms)
        res["workloads"][w] = {
            "base_ms": round(base_median, 3),
            "opt_ms": round(current_median, 3),
            "diff_ms": round(current_median - base_median, 3),
            "speedup": round(base_median / current_median, 3),
            "opt_wins": wins,
            "runs": args.runs,
            "output": base_out.strip(),
        }
        print(
            f"{w:18s} base {base_median:7.3f} ms  opt {current_median:7.3f} ms  "
            f"speedup {base_median / current_median:5.3f}x  wins {wins}/{args.runs}"
        )
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(res, indent=2) + "\n")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
