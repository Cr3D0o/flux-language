#!/usr/bin/env python3
"""Run the Part 6 CPU/GPU/hybrid/auto scheduler benchmark and native Metal baseline."""
import argparse
import json
import os
import platform
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCHED_DIR = ROOT / "benchmarks" / "sched"
FLUXC = Path(os.environ.get("FLUXC", str(ROOT / "target" / "release" / "fluxc")))

MODES = [("auto", 0), ("cpu", 1), ("gpu", 2), ("hybrid", 3)]
WORKLOADS = ["add", "matmul", "image", "reduce", "multi", "mixed"]
EXPECTED = {"add": 9, "matmul": 1536, "image": 19, "reduce": 16777216, "multi": 12, "mixed": 518}

TRAFFIC = {
    "add": 3 * 4 * 16777216 * 10,
    "image": 6 * 4 * 2048 * 2048 * 10,
    "reduce": 4 * 16777216 * 10,
    "multi": 4 * 3 * 4 * 4194304 * 5,
}
MATMUL_FLOPS = 2 * 512 * 512 * 512 * 5
MIXED_FLOPS = 2 * 512 * 512 * 512 * 5
MIXED_BYTES = 6 * 4 * 2048 * 2048 * 5


def run(cmd, cwd=ROOT, timeout=300, env=None):
    return subprocess.run(cmd, cwd=str(cwd), capture_output=True, text=True, timeout=timeout, env=env)


def parse_time_l(stderr: str):
    m = re.search(r"(\d+\.\d+)\s+real\s+(\d+\.\d+)\s+user\s+(\d+\.\d+)\s+sys", stderr)
    real = float(m.group(1)) if m else None
    cpu = (float(m.group(2)) + float(m.group(3))) if m else None
    m = re.search(r"(\d+)\s+maximum resident set size", stderr)
    rss = int(m.group(1)) if m else None
    return real, cpu, rss


def run_trial(cmd):
    r = subprocess.run(["/usr/bin/time", "-l"] + cmd, cwd=str(ROOT), capture_output=True, text=True, timeout=300)
    if r.returncode != 0:
        raise RuntimeError(f"command failed ({r.returncode}): {' '.join(cmd)}\nstdout: {r.stdout[:500]}\nstderr: {r.stderr[:1500]}")
    lines = [ln.strip() for ln in r.stdout.splitlines() if ln.strip()]
    real, cpu_s, rss = parse_time_l(r.stderr)
    return lines, real, cpu_s, rss


def parse_flux(lines):
    out = {}
    i = 0
    while i < len(lines):
        if lines[i].startswith("W "):
            name = lines[i][2:].strip()
            if i + 12 >= len(lines):
                raise RuntimeError(f"truncated block for {name}: {lines[i:]}")
            vals = [int(x) for x in lines[i + 1:i + 13]]
            keys = ["checksum", "setup_ns", "wall_ns", "gpu_ns", "cpu_jobs", "gpu_jobs",
                    "hybrid_jobs", "skipped_gpu", "syncs", "sync_ns", "copies_bytes", "transfer_bytes"]
            rec = dict(zip(keys, vals))
            if rec["checksum"] != EXPECTED[name]:
                raise RuntimeError(f"checksum mismatch for {name}: {rec['checksum']} != {EXPECTED[name]}")
            out[name] = rec
            i += 13
        else:
            if lines[i] == "NOGPU":
                raise RuntimeError("GPU is not available for the scheduler benchmark")
            raise RuntimeError(f"unexpected output line: {lines[i]}")
    missing = [w for w in WORKLOADS if w not in out]
    if missing:
        raise RuntimeError(f"missing workload output: {missing}")
    return out


def parse_native(lines):
    out = {}
    i = 0
    while i < len(lines):
        if lines[i].startswith("W "):
            name = lines[i][2:].strip()
            if i + 4 >= len(lines):
                raise RuntimeError(f"truncated native block for {name}")
            checksum, setup_ns, wall_ns, gpu_ns = [int(x) for x in lines[i + 1:i + 5]]
            if checksum != EXPECTED[name]:
                raise RuntimeError(f"native checksum mismatch for {name}: {checksum} != {EXPECTED[name]}")
            out[name] = {"checksum": checksum, "setup_ns": setup_ns, "wall_ns": wall_ns, "gpu_ns": gpu_ns}
            i += 5
        else:
            raise RuntimeError(f"unexpected native output line: {lines[i]}")
    return out


def derive(name, rec, proc):
    wall = rec["wall_ns"]
    gpu = rec["gpu_ns"]
    d = {
        "checksum": rec["checksum"],
        "setup_ms": rec["setup_ns"] / 1e6,
        "wall_ms": wall / 1e6,
        "gpu_ms": (gpu / 1e6) if gpu is not None and gpu >= 0 else None,
        "process_real_s": proc["real"],
        "process_cpu_s": proc["cpu_s"],
        "process_cpu_cores": (proc["cpu_s"] / proc["real"]) if proc["cpu_s"] is not None and proc["real"] else None,
        "peak_rss_bytes": proc["rss"],
    }
    if gpu is not None and gpu >= 0 and wall > 0:
        d["gpu_utilization"] = gpu / wall
    else:
        d["gpu_utilization"] = None
    for k in ("cpu_jobs", "gpu_jobs", "hybrid_jobs", "skipped_gpu", "syncs", "copies_bytes", "transfer_bytes"):
        if k in rec:
            d[k] = rec[k]
    if "sync_ns" in rec:
        d["sync_ms"] = rec["sync_ns"] / 1e6
        d["sync_fraction"] = rec["sync_ns"] / wall if wall > 0 else None
    eff_ns = gpu if (gpu is not None and gpu > 0) else wall
    if name in TRAFFIC:
        d["gbps_wall"] = TRAFFIC[name] / wall if wall > 0 else None
        d["gbps_effective"] = TRAFFIC[name] / eff_ns if eff_ns > 0 else None
    elif name == "matmul":
        d["gflops_wall"] = MATMUL_FLOPS / wall if wall > 0 else None
        d["gflops_effective"] = MATMUL_FLOPS / eff_ns if eff_ns > 0 else None
    elif name == "mixed":
        d["gflops_wall"] = MIXED_FLOPS / wall if wall > 0 else None
        d["gbps_wall"] = MIXED_BYTES / wall if wall > 0 else None
    return d


def median_dict(values):
    """Median numeric fields (and keep non-numeric fields from the first trial)."""
    out = {}
    keys = set()
    for v in values:
        keys.update(v.keys())
    for k in sorted(keys):
        vals = [v[k] for v in values if v.get(k) is not None]
        if not vals:
            out[k] = None
        elif all(isinstance(x, (int, float)) for x in vals):
            # integers stay integers unless fractional data occurs
            m = statistics.median(vals)
            out[k] = int(m) if all(isinstance(x, int) for x in vals) and float(m).is_integer() else m
        else:
            out[k] = vals[0]
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--trials", type=int, default=3)
    ap.add_argument("--out", default=str(ROOT / "benchmarks" / "results" / "part6.json"))
    args = ap.parse_args()

    if not FLUXC.exists():
        raise SystemExit(f"fluxc not found at {FLUXC}; run cargo build --release first")

    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        template = (SCHED_DIR / "bench.flux").read_text()
        marker = "let bench_mode: i32 = 0;"
        if marker not in template:
            raise SystemExit("bench_mode placeholder missing from bench.flux")
        binaries = {}
        builds = {}
        for mode_name, mode_val in MODES:
            src = td / f"bench_{mode_name}.flux"
            src.write_text(template.replace(marker, f"let bench_mode: i32 = {mode_val};", 1))
            exe = td / f"bench_{mode_name}"
            t0 = time.perf_counter()
            r = run([str(FLUXC), "build", str(src), "-o", str(exe)])
            builds[mode_name] = (time.perf_counter() - t0) * 1000.0
            if r.returncode != 0:
                raise SystemExit(f"FLUX scheduler benchmark build failed for mode {mode_name}:\n{r.stderr}")
            binaries[mode_name] = exe
        native = td / "native_metal_sched"
        t0 = time.perf_counter()
        r = run(["clang", "-O2", "-fobjc-arc", "-framework", "Foundation", "-framework", "Metal",
                 str(SCHED_DIR / "native_metal_sched.m"), "-o", str(native)])
        builds["native_metal"] = (time.perf_counter() - t0) * 1000.0
        if r.returncode != 0:
            raise SystemExit(f"native Metal build failed:\n{r.stderr}")

        trials = {w: {k: [] for k in [m for m, _ in MODES] + ["native_metal"]} for w in WORKLOADS}
        auto_trials = {w: [] for w in WORKLOADS}
        for trial in range(args.trials):
            for mode_name, _mode_val in MODES:
                lines, real, cpu_s, rss = run_trial([str(binaries[mode_name])])
                parsed = parse_flux(lines)
                proc = {"real": real, "cpu_s": cpu_s, "rss": rss}
                for w in WORKLOADS:
                    rec = derive(w, parsed[w], proc)
                    trials[w][mode_name].append(rec)
                    if mode_name == "auto":
                        auto_trials[w].append({
                            "trial": trial,
                            "wall_ms": rec["wall_ms"],
                            "cpu_jobs": rec.get("cpu_jobs", 0),
                            "gpu_jobs": rec.get("gpu_jobs", 0),
                            "hybrid_jobs": rec.get("hybrid_jobs", 0),
                            "skipped_gpu": rec.get("skipped_gpu", 0),
                        })
            lines, real, cpu_s, rss = run_trial([str(native)])
            parsed = parse_native(lines)
            proc = {"real": real, "cpu_s": cpu_s, "rss": rss}
            for w in WORKLOADS:
                rec = dict(parsed[w])
                rec.setdefault("gpu_ns", None)
                trials[w]["native_metal"].append(derive(w, rec, proc))

    results = {
        "meta": {
            "date": time.strftime("%Y-%m-%d"),
            "platform": platform.platform(),
            "machine": platform.machine(),
            "processor": subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip(),
            "logical_cpus": os.cpu_count(),
            "fluxc": str(FLUXC),
            "trials": args.trials,
            "build_ms": builds,
            "workload_parameters": {
                "add": {"op": "sched.add_f32", "n": 16777216, "iters": 10, "bytes_model": "3*4*n*iters"},
                "matmul": {"op": "sched.matmul_f32", "n": 512, "iters": 5, "flops_model": "2*n^3*iters"},
                "image": {"op": "sched.stencil_i32", "size": "2048x2048", "iters": 10, "bytes_model": "6*4*w*h*iters"},
                "reduce": {"op": "sched.reduce_i32", "n": 16777216, "iters": 10, "bytes_model": "4*n*iters"},
                "multi": {"op": "4 independent sched.add_f32_async", "sets": 4, "n_per_set": 4194304, "iters": 5,
                          "bytes_model": "4*3*4*n*iters"},
                "mixed": {"op": "independent sched.stencil_i32_async (2048x2048) + sched.matmul_f32_async (512)",
                          "pairs": 5},
            },
            "metric_definitions": {
                "wall_ms": "Monotonic wall time for the timed loop, including final sync/waits.",
                "gpu_ms": "GPU kernel/command-buffer time from Metal GPUStartTime/GPUEndTime. Auto mode reports null for single-op workloads when the synchronous API does not expose an aggregate; multi/mixed sum task GPU times.",
                "gpu_utilization": "gpu_ms / wall_ms. For mixed concurrent command buffers this can exceed 1 because the metric sums active GPU time and does not account for GPU time-slicing.",
                "sync_ms": "Scheduler-reported wait time (sched.stats_sync_ns), excluding calibration/setup.",
                "setup_ms": "Buffer allocation, host fill and warm-up before the timed loop.",
                "process_cpu_cores": "(user+sys CPU seconds) / process real seconds from /usr/bin/time -l; 1.0 means one full core.",
                "peak_rss_bytes": "/usr/bin/time -l maximum resident set size (includes unified memory buffers).",
                "copies_bytes": "Scheduler staging-copy counter (shared unified storage should remain 0).",
                "transfer_bytes": "sched.last_transfer_bytes (0 on unified memory).",
                "energy": "Not available: macOS powermetrics requires elevation; left null.",
            },
            "energy_joules": None,
            "energy_note": "Energy was not measured because powermetrics needs administrator rights on this machine.",
        },
        "workloads": {},
        "summary": {},
        "auto_trials": auto_trials,
    }
    for w in WORKLOADS:
        results["workloads"][w] = {impl: median_dict(trials[w][impl]) for impl in trials[w]}
    summary = {}
    for w in WORKLOADS:
        row = results["workloads"][w]
        auto_wall = row["auto"]["wall_ms"]
        native_wall = row["native_metal"]["wall_ms"]
        best_mode = min(("cpu", "gpu", "hybrid"), key=lambda m: row[m]["wall_ms"])
        # Report one real trial's selection (the trial closest to the median
        # wall time) instead of median-ing independent selection counters,
        # which can otherwise combine different mixes into an impossible sum.
        at = auto_trials[w]
        rep = min(at, key=lambda r: abs(r["wall_ms"] - auto_wall)) if at else {}
        summary[w] = {
            "auto_wall_ms": auto_wall,
            "native_wall_ms": native_wall,
            "auto_vs_native": (native_wall / auto_wall) if auto_wall else None,
            "best_forced_mode": best_mode,
            "best_forced_wall_ms": row[best_mode]["wall_ms"],
            "auto_selection": {
                "cpu_jobs": rep.get("cpu_jobs", 0),
                "gpu_jobs": rep.get("gpu_jobs", 0),
                "hybrid_jobs": rep.get("hybrid_jobs", 0),
                "skipped_gpu": rep.get("skipped_gpu", 0),
                "trial": rep.get("trial"),
            },
            "auto_selection_trials": at,
        }
        if w == "image":
            summary[w]["cpu_vs_native_speedup"] = native_wall / row["cpu"]["wall_ms"] if row["cpu"]["wall_ms"] else None
        if w == "reduce":
            summary[w]["cpu_vs_native_speedup"] = native_wall / row["cpu"]["wall_ms"] if row["cpu"]["wall_ms"] else None
        if w == "add":
            summary[w]["gpu_vs_cpu_speedup"] = row["cpu"]["wall_ms"] / row["gpu"]["wall_ms"] if row["gpu"]["wall_ms"] else None
        if w == "matmul":
            summary[w]["gpu_vs_cpu_speedup"] = row["cpu"]["wall_ms"] / row["gpu"]["wall_ms"] if row["gpu"]["wall_ms"] else None
        if w == "mixed":
            summary[w]["auto_vs_native_speedup"] = native_wall / auto_wall if auto_wall else None
    results["summary"] = summary

    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(results, indent=2) + "\n")

    # Human-readable table.
    print(f"{'workload':8} {'impl':12} {'wall_ms':>9} {'gpu_ms':>8} {'setup_ms':>9} {'RSS_MB':>8} {'cores':>6} {'sel(c/g/h/skip)':>18}")
    for w in WORKLOADS:
        for impl in ["auto", "cpu", "gpu", "hybrid", "native_metal"]:
            r = results["workloads"][w][impl]
            gpu = f"{r['gpu_ms']:.2f}" if r.get("gpu_ms") is not None else "-"
            rss = f"{(r['peak_rss_bytes'] or 0) / (1024*1024):.1f}"
            cores = f"{r['process_cpu_cores']:.2f}" if r.get("process_cpu_cores") is not None else "-"
            if impl == "auto":
                s = summary[w]["auto_selection"]
                sel = f"{s['cpu_jobs']}/{s['gpu_jobs']}/{s['hybrid_jobs']}/{s['skipped_gpu']}"
            elif impl != "native_metal":
                sel = f"{r.get('cpu_jobs','-')}/{r.get('gpu_jobs','-')}/{r.get('hybrid_jobs','-')}/{r.get('skipped_gpu','-')}"
            else:
                sel = "-"
            print(f"{w:8} {impl:12} {r['wall_ms']:9.3f} {gpu:>8} {r['setup_ms']:9.3f} {rss:>8} {cores:>6} {sel:>18}")
    print(f"results written to {out_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
