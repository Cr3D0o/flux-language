#!/usr/bin/env python3
"""Reproducible Part 9 profiling benchmarks.

Usage: python3 benchmarks/profile/run.py [--out results.json]

For small, medium and large versions of benchmarks/profile/workload.flux the
runner builds a normal binary, an instrumented (--profile) binary and a PGO
binary (--profile-use), verifies that all three print the same checksum, and
measures runtime, memory, profiler overhead, accuracy indicators, report
generation time and PGO effectiveness. Results are written to
benchmarks/results/part9.json.
"""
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
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
RESULTS = ROOT / "benchmarks" / "results"
FLUXC = Path(os.environ.get("FLUXC", str(ROOT / "target" / "release" / "fluxc")))
TEMPLATE = HERE / "workload.flux"

SIZES = {
    "small": {"N": 150000, "N2": 75000, "CHURN": 40, "LEN": 50, "COPY": 500},
    "medium": {"N": 600000, "N2": 300000, "CHURN": 100, "LEN": 90, "COPY": 2000},
    "large": {"N": 2000000, "N2": 1000000, "CHURN": 260, "LEN": 120, "COPY": 5000},
}
REPEATS = 7
PROFILE_REPEATS = 3


def run(cmd, env=None, timeout=180):
    return subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=timeout)


def time_command(cmd, env=None, repeats=REPEATS, warmup=1):
    times = []
    last = None
    for i in range(warmup + repeats):
        t0 = time.perf_counter()
        r = run(cmd, env=env)
        dt = time.perf_counter() - t0
        if r.returncode != 0:
            raise RuntimeError(f"command failed ({r.returncode}): {' '.join(map(str, cmd))}\n{r.stderr}")
        if i >= warmup:
            times.append(dt)
        last = r
    return times, last


def rss_command(cmd, env=None):
    """Peak RSS of one child via /usr/bin/time when available."""
    exe = "/usr/bin/time"
    if not Path(exe).exists() or sys.platform not in ("darwin", "linux"):
        return None
    flag = "-l" if sys.platform == "darwin" else "-v"
    r = run([exe, flag] + [str(c) for c in cmd], env=env)
    if r.returncode != 0:
        return None
    if sys.platform == "darwin":
        m = re.search(r"(\d+)\s+maximum resident set size", r.stderr)
        return int(m.group(1)) if m else None
    m = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", r.stderr)
    return int(m.group(1)) * 1024 if m else None


def make_workload(td, label, params):
    text = TEMPLATE.read_text()
    for key, value in params.items():
        text = text.replace(f"@{key}@", str(value))
    src = td / f"{label}.flux"
    src.write_text(text)
    return src


def build(src, out, extra=None, env=None):
    cmd = [str(FLUXC), "build", str(src), "-o", str(out)] + (extra or [])
    t0 = time.perf_counter()
    r = run(cmd, env=env)
    dt = time.perf_counter() - t0
    if r.returncode != 0:
        raise RuntimeError(f"build failed: {' '.join(map(str, cmd))}\n{r.stderr}")
    return dt, r.stderr


def parse_pgo_stats(stderr):
    wanted = (
        "PGO profile loaded (function records)",
        "PGO hot functions",
        "PGO branch sites with weights",
        "PGO workload specialisation clones",
        "PGO hot-loop functions",
        "PGO hot-loop passes",
        "PGO hot-loop optimizations",
        "PGO branch weights emitted",
        "PGO code layout hints",
    )
    stats = {}
    for line in stderr.splitlines():
        s = line.strip()
        for key in wanted:
            if s.startswith(key + ":") or s.startswith(key + " ("):
                tail = s.rsplit(":", 1)[-1].strip()
                try:
                    stats[key] = int(tail)
                except ValueError:
                    pass
    return stats


def median_ms(times):
    return round(statistics.median(times) * 1000.0, 3)


def bench_one(td, label, params, raw_dir):
    info = {"params": params}
    src = make_workload(td, label, params)
    normal_exe = td / f"{label}_normal"
    prof_exe = td / f"{label}_prof"
    pgo_exe = td / f"{label}_pgo"

    info["build_s"] = {"normal": round(build(src, normal_exe)[0], 3)}
    prof_build_s, _ = build(src, prof_exe, ["--profile"])
    info["build_s"]["profile"] = round(prof_build_s, 3)

    normal_times, normal_last = time_command([str(normal_exe)])
    expected = normal_last.stdout.strip()
    info["checksum"] = expected

    no_out_env = dict(os.environ)
    no_out_env.pop("FLUX_PROF_OUT", None)
    no_out_env.pop("FLUX_PROF_DISABLE", None)
    no_out_times, no_out_last = time_command([str(prof_exe)], env=no_out_env, repeats=PROFILE_REPEATS)
    if no_out_last.stdout.strip() != expected:
        raise RuntimeError(f"{label}: instrumented output differs from normal output")

    raw_path = raw_dir / f"{label}.json"
    prof_times = []
    branch_repeats = []
    raw = None
    raw_text = ""
    for _ in range(PROFILE_REPEATS):
        env = dict(os.environ)
        env.pop("FLUX_PROF_DISABLE", None)
        env["FLUX_PROF_OUT"] = str(raw_path)
        t0 = time.perf_counter()
        r = run([str(prof_exe)], env=env)
        prof_times.append(time.perf_counter() - t0)
        if r.returncode != 0 or r.stdout.strip() != expected:
            raise RuntimeError(f"{label}: profiled run failed or changed output: {r.stderr}")
        raw_text = raw_path.read_text()
        raw = json.loads(raw_text)
        branch_repeats.append(sorted((b["function"], b["block"], b["taken"], b["not_taken"]) for b in raw["branches"]))
    info["profile_json_bytes"] = len(raw_text)
    info["branch_repeatable"] = all(b == branch_repeats[0] for b in branch_repeats)
    info["branch_events"] = sum(b["taken"] + b["not_taken"] for b in raw["branches"])

    normal_med = statistics.median(normal_times)
    prof_med = statistics.median(prof_times)
    no_out_med = statistics.median(no_out_times)
    info["runtime_ms"] = {
        "normal_median": round(normal_med * 1000.0, 3),
        "instrumented_no_output_median": round(no_out_med * 1000.0, 3),
        "profiled_with_output_median": round(prof_med * 1000.0, 3),
        "normal_runs": [round(t * 1000.0, 3) for t in normal_times],
        "profiled_runs": [round(t * 1000.0, 3) for t in prof_times],
    }
    info["overhead_pct"] = {
        "instrumentation_no_output": round((no_out_med / normal_med - 1.0) * 100.0, 2),
        "profile_run_with_raw_json": round((prof_med / normal_med - 1.0) * 100.0, 2),
    }

    normal_rss = rss_command([str(normal_exe)])
    prof_env = dict(os.environ)
    prof_env["FLUX_PROF_OUT"] = str(raw_path)
    prof_rss_ext = rss_command([str(prof_exe)], env=prof_env)
    prof_rss_self = raw["process"]["peak_rss_bytes"]
    info["memory"] = {
        "normal_peak_rss_bytes": normal_rss,
        "profiled_peak_rss_bytes_self": prof_rss_self,
        "profiled_peak_rss_bytes_external": prof_rss_ext,
        "overhead_bytes": (prof_rss_self - normal_rss) if normal_rss else None,
        "overhead_pct": round((prof_rss_self / normal_rss - 1.0) * 100.0, 2) if normal_rss else None,
    }

    funcs = raw["functions"]
    total_self = sum(f["self_ns"] for f in funcs) or 1
    top = max(funcs, key=lambda f: f["self_ns"]) if funcs else {"name": "", "self_ns": 0}
    hot_share = sum(f["self_ns"] for f in funcs if "hot_work" in f["name"]) / total_self
    main_rec = next((f for f in funcs if f["name"] == "main"), None)
    main_total_over_wall = (main_rec["total_ns"] / raw["process"]["wall_ns"]) if main_rec and raw["process"]["wall_ns"] else None
    rss_error = (
        abs(prof_rss_self - prof_rss_ext) / prof_rss_ext * 100.0
        if prof_rss_ext else None
    )
    info["accuracy"] = {
        "function_count": len(funcs),
        "top_function": top["name"],
        "top_self_share": round(top["self_ns"] / total_self, 4),
        "hot_work_self_share": round(hot_share, 4),
        "main_total_over_wall": round(main_total_over_wall, 4) if main_total_over_wall is not None else None,
        "self_reported_vs_external_rss_error_pct": round(rss_error, 2) if rss_error is not None else None,
        "branch_repeatable": info["branch_repeatable"],
        "alloc_calls": raw["memory"]["alloc_calls"],
        "alloc_bytes": raw["memory"]["alloc_bytes"],
        "peak_live_bytes": raw["memory"]["peak_live_bytes"],
        "memcpy_bytes": raw["copies"]["memcpy_bytes"],
    }
    info["accuracy"]["pass"] = bool(
        info["branch_repeatable"]
        and main_total_over_wall is not None and 0.8 <= main_total_over_wall <= 1.05
        and hot_share >= 0.35
        and (rss_error is None or rss_error <= 5.0)
    )

    t0 = time.perf_counter()
    r_pgo = run([str(FLUXC), "build", str(src), "-o", str(pgo_exe), "--profile-use", str(raw_path), "--stats", "--emit-llvm"])
    pgo_build_s = time.perf_counter() - t0
    if r_pgo.returncode != 0:
        raise RuntimeError(f"{label}: PGO build failed: {r_pgo.stderr}")
    pgo_stderr = r_pgo.stderr
    ir_text = r_pgo.stdout
    pgo_times, pgo_last = time_command([str(pgo_exe)])
    if pgo_last.stdout.strip() != expected:
        raise RuntimeError(f"{label}: PGO output differs from normal output")
    pgo_med = statistics.median(pgo_times)
    info["pgo"] = {
        "build_s": round(pgo_build_s, 3),
        "stats": parse_pgo_stats(pgo_stderr),
        "ir_branch_weight_metadata": ir_text.count('!"branch_weights"'),
        "ir_hot_attrs": len(re.findall(r"@[^\s(]+\([^)]*\)[^\n{]*\bhot\b", ir_text)),
        "ir_cold_attrs": len(re.findall(r"@[^\s(]+\([^)]*\)[^\n{]*\bcold\b", ir_text)),
        "runtime_ms": round(pgo_med * 1000.0, 3),
        "runtime_runs": [round(t * 1000.0, 3) for t in pgo_times],
        "output_matches_normal": pgo_last.stdout.strip() == expected,
        "speedup_pct": round((normal_med - pgo_med) / normal_med * 100.0, 2),
    }

    report_path = td / f"{label}_report.json"
    report_times = []
    report_text_times = []
    rep = None
    for _ in range(3):
        t0 = time.perf_counter()
        r = run([str(FLUXC), "report", str(raw_path), "--format", "json", "--out", str(report_path)])
        report_times.append(time.perf_counter() - t0)
        if r.returncode != 0:
            raise RuntimeError(f"{label}: report generation failed: {r.stderr}")
        rep = json.loads(report_path.read_text())
        t0 = time.perf_counter()
        r = run([str(FLUXC), "report", str(raw_path), "--format", "text"])
        report_text_times.append(time.perf_counter() - t0)
        if r.returncode != 0:
            raise RuntimeError(f"{label}: text report failed: {r.stderr}")
    info["reporting"] = {
        "report_json_ms_median": median_ms(report_times),
        "report_text_ms_median": median_ms(report_text_times),
        "recommendation_count": len(rep.get("recommendations", [])),
        "recommendation_ids": [x["id"] for x in rep.get("recommendations", [])],
    }
    # Cleanup profile outputs other than the final raw copy kept in raw dir.
    return info


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(RESULTS / "part9.json"))
    args = ap.parse_args()
    if not FLUXC.exists():
        print(f"fluxc not found at {FLUXC}; run cargo build --release first", file=sys.stderr)
        return 2
    RESULTS.mkdir(parents=True, exist_ok=True)
    raw_dir = RESULTS / "raw" / "part9"
    raw_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as td_str:
        td = Path(td_str)
        workloads = {}
        for label, params in SIZES.items():
            t0 = time.perf_counter()
            workloads[label] = bench_one(td, label, params, raw_dir)
            workloads[label]["total_bench_s"] = round(time.perf_counter() - t0, 2)
            w = workloads[label]
            print(
                f"{label}: normal {w['runtime_ms']['normal_median']} ms, "
                f"profiled {w['runtime_ms']['profiled_with_output_median']} ms "
                f"(overhead {w['overhead_pct']['profile_run_with_raw_json']:+.1f}%), "
                f"PGO {w['pgo']['runtime_ms']} ms ({w['pgo']['speedup_pct']:+.1f}%), "
                f"accuracy={'ok' if w['accuracy']['pass'] else 'FAIL'}, "
                f"report {w['reporting']['report_json_ms_median']} ms"
            )
    try:
        commit = run(["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"]).stdout.strip()
    except Exception:
        commit = ""
    summary = {
        "max_profiled_runtime_overhead_pct": max(w["overhead_pct"]["profile_run_with_raw_json"] for w in workloads.values()),
        "max_instrumentation_overhead_pct": max(w["overhead_pct"]["instrumentation_no_output"] for w in workloads.values()),
        "max_memory_overhead_pct": max((w["memory"]["overhead_pct"] or 0.0) for w in workloads.values()),
        "max_report_json_ms": max(w["reporting"]["report_json_ms_median"] for w in workloads.values()),
        "all_accuracy_pass": all(w["accuracy"]["pass"] for w in workloads.values()),
        "all_outputs_match": all(w["pgo"]["output_matches_normal"] for w in workloads.values()),
        "pgo_speedup_pct_by_size": {k: w["pgo"]["speedup_pct"] for k, w in workloads.items()},
        "runtime_overhead_pct_by_size": {k: w["overhead_pct"] for k, w in workloads.items()},
    }
    result = {
        "schema": "flux-part9-bench-v1",
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "platform": {
            "system": platform.system(),
            "release": platform.release(),
            "machine": platform.machine(),
            "python": platform.python_version(),
            "commit": commit,
        },
        "method": {
            "workload": "benchmarks/profile/workload.flux (hot branch loop, Vec growth churn, array copies)",
            "normal_repeats": REPEATS,
            "profile_repeats": PROFILE_REPEATS,
            "pgo_repeats": REPEATS,
            "runtime_timing": "Python perf_counter around complete process, median after 1 warmup",
            "rss": "/usr/bin/time peak RSS where available; self-reported getrusage peak for profiled runs",
        },
        "workloads": workloads,
        "summary": summary,
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, indent=2) + "\n")
    print(f"wrote {out}")
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
