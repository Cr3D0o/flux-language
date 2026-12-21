#!/usr/bin/env python3
"""Aggregate the Part 10 release benchmark suites into part10.json.

Inputs (written by the individual suite runners with --out):
  benchmarks/results/cpu_part10.json
  benchmarks/results/stdlib_part10.json
  benchmarks/results/concurrency_part10.json
  benchmarks/results/gpu_part10.json
  benchmarks/results/profile_part10.json
  benchmarks/results/part10_game.json

Usage: python3 benchmarks/release_report.py [--out results/part10.json]
"""
import argparse
import datetime
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
RESULTS = ROOT / "results"
LANGS = ("flux", "rust", "c", "cpp")


def load(name):
    path = RESULTS / name
    if not path.exists():
        raise SystemExit(f"missing benchmark input: {path}")
    return json.loads(path.read_text())


def median(value):
    return round(value, 4) if isinstance(value, (int, float)) else value


def summarize_cpu(raw):
    out = {"source": "cpu_part10.json", "system": raw.get("system", {}), "workloads": {}}
    for name, entry in raw.get("benchmarks", {}).items():
        row = {}
        for lang in LANGS:
            e = entry.get(lang)
            if not isinstance(e, dict):
                continue
            row[lang] = {
                "median_ms": median(e.get("median_ms")),
                "min_ms": median(e.get("min_ms")),
                "max_ms": median(e.get("max_ms")),
                "cpu_percent": e.get("cpu_percent"),
                "peak_rss_bytes": e.get("peak_rss_bytes"),
                "compile_s": e.get("compile_s"),
                "repeat_compile_s": e.get("repeat_compile_s"),
                "compiler_peak_rss_bytes": e.get("compiler_peak_rss_bytes"),
                "binary_bytes": e.get("binary_bytes"),
                "codegen": e.get("codegen"),
            }
        out["workloads"][name] = row
    return out


def summarize_stdlib(raw):
    out = {"source": "stdlib_part10.json", "system": raw.get("system", {}), "workloads": {}}
    for name, cfg in raw.get("benchmarks", {}).items():
        sizes = {}
        for size, entry in cfg.get("sizes", {}).items():
            row = {}
            for lang in LANGS:
                e = entry.get("languages", {}).get(lang)
                if not e:
                    continue
                keep = {
                    k: e.get(k)
                    for k in (
                        "median_ms", "min_ms", "max_ms", "cpu_percent", "peak_rss_bytes",
                        "compile_s", "compiler_peak_rss_bytes", "binary_bytes", "gflops",
                        "bandwidth_gb_per_s",
                    )
                    if k in e
                }
                if e.get("memory"):
                    keep["allocation_events"] = e["memory"].get("allocation_events")
                    keep["allocation_bytes_total"] = e["memory"].get("allocation_bytes_total")
                    keep["copy_bytes_total"] = e["memory"].get("copy_bytes_total")
                row[lang] = keep
            sizes[size] = {"n": entry.get("n"), "expected_output": entry.get("expected_output"), "languages": row}
        out["workloads"][name] = {"description": cfg.get("description"), "unit": cfg.get("unit"), "sizes": sizes}
    return out


def summarize_concurrency(raw):
    out = {
        "source": "concurrency_part10.json",
        "machine": raw.get("machine"),
        "cpu_count": raw.get("cpu_count"),
        "iters": raw.get("iters"),
        "workloads": {},
    }
    for name, sizes in raw.get("workloads", {}).items():
        row = {}
        for size, threads in sizes.items():
            size_row = {}
            for t, impls in threads.items():
                size_row[t] = {
                    lang: {
                        k: e.get(k)
                        for k in ("median_ms", "min_ms", "cpu_percent", "avg_threads", "max_rss_bytes", "instructions", "cycles")
                        if k in e
                    }
                    for lang, e in impls.items()
                }
            row[size] = size_row
        out["workloads"][name] = row
    return out


def summarize_gpu(raw):
    out = {
        "source": "gpu_part10.json",
        "meta": raw.get("meta", {}),
        "builds": raw.get("builds", {}),
        "workloads": {},
    }
    for name, impls in raw.get("results", {}).items():
        row = {}
        for impl, data in impls.items():
            med = data.get("median", {}) if isinstance(data, dict) else {}
            keep = {
                k: med.get(k)
                for k in (
                    "checksum", "wall_ms", "gpu_ms", "setup_ms", "encode_ms", "process_ms",
                    "peak_rss_bytes", "gpu_utilization", "gbps_gpu", "gbps_wall",
                    "gbps_effective", "gflops_gpu", "gflops_wall", "gflops_effective",
                    "shared_gflops_gpu", "fusion_speedup_gpu", "fusion_speedup_wall",
                    "batched_speedup_wall", "serial_speedup_wall",
                )
                if k in med
            }
            row[impl] = keep
        out["workloads"][name] = row
    return out


def summarize_profile(raw):
    # Preserve the full profiling workload records (runtime_ms, overhead_pct,
    # pgo, accuracy, memory, reporting, build_s) instead of filtering by a
    # stale field list.
    return {
        "source": "profile_part10.json",
        "schema": raw.get("schema"),
        "generated_utc": raw.get("generated_utc"),
        "platform": raw.get("platform", {}),
        "method": raw.get("method", {}),
        "summary": raw.get("summary", {}),
        "workloads": raw.get("workloads", {}),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(RESULTS / "part10.json"))
    args = ap.parse_args()
    cpu_raw = load("cpu_part10.json")
    stdlib_raw = load("stdlib_part10.json")
    conc_raw = load("concurrency_part10.json")
    gpu_raw = load("gpu_part10.json")
    profile_raw = load("profile_part10.json")
    game_raw = load("part10_game.json")
    version_match = re.search(r'^version\s*=\s*"([^"]+)"', (ROOT.parent / "Cargo.toml").read_text(), re.M)
    fluxc_version = version_match.group(1) if version_match else None
    cpu_system = cpu_raw.get("system", {})
    gpu_meta = gpu_raw.get("meta", {})
    stdlib_system = stdlib_raw.get("system", {})
    game_system = game_raw.get("system", {})
    machine = {
        "processor": gpu_meta.get("processor") or cpu_system.get("cpu"),
        "platform": gpu_meta.get("platform") or cpu_system.get("uname"),
        "machine": gpu_meta.get("machine"),
        "cpu_count": stdlib_system.get("cpu_count") or game_system.get("cpu_count"),
        "compilers": {
            "fluxc": cpu_system.get("fluxc"),
            "rustc": cpu_system.get("rustc"),
            "clang": cpu_system.get("clang"),
        },
    }
    part10 = {
        "schema": "flux-part10-final-v1",
        "generated_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "fluxc_version": fluxc_version,
        "machine": machine,
        "notes": [
            "All numbers are single-run medians on a shared, unpinned machine; millisecond-scale variance is 10-30%.",
            "C/C++ use clang -O2 (C++17 for C++), Rust uses rustc -O, native Metal is hand-written, FLUX uses --opt 2 + clang -O2 -mcpu=native.",
            "Energy and hardware performance counters were not available on this machine.",
            "CUDA and ROCm were unavailable (no hardware/driver); Vulkan numbers are MoltenVK translation-layer results.",
            "Historical Part 1-9 raw files are unchanged; the Part 10 re-runs use *_part10.json names.",
        ],
        "suites": {
            "cpu": summarize_cpu(cpu_raw),
            "stdlib": summarize_stdlib(stdlib_raw),
            "concurrency": summarize_concurrency(conc_raw),
            "gpu": summarize_gpu(gpu_raw),
            "profile": summarize_profile(profile_raw),
            "game": game_raw,
        },
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(part10, indent=2) + "\n")
    print(f"wrote {out} ({out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
