#!/usr/bin/env python3
"""Aggregate the Part 10 release benchmark suites into part10.json.

Inputs (written by the individual suite runners):
  benchmarks/results/cpu_part10.json
  benchmarks/results/stdlib_part10.json
  benchmarks/results/concurrency_part10.json
  benchmarks/results/gpu_part10.json
  benchmarks/results/profile_part10.json
  benchmarks/results/part10_game.json
"""
import datetime
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent
RESULTS = ROOT / "results"
LANGS = ("flux", "rust", "c", "cpp")


def load(name):
    path = RESULTS / name
    return json.loads(path.read_text()) if path.exists() else None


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
                    "peak_rss_bytes", "gpu_utilization", "gbps_effective", "gflops_effective",
                    "shared_gflops_gpu", "fusion_speedup_gpu", "serial_speedup_wall",
                    "batched_speedup_wall",
                )
                if k in med
            }
            row[impl] = keep
        out["workloads"][name] = row
    return out


def summarize_profile(raw):
    if not raw:
        return None
    return {
        "source": "profile_part10.json",
        "schema": raw.get("schema"),
        "summary": raw.get("summary", {}),
        "workloads": {
            name: {
                k: v
                for k, v in entry.items()
                if k in ("n", "normal_ms", "profiled_ms", "pgo_ms", "no_output_ms",
                         "runtime_overhead_pct", "instrumentation_overhead_pct", "pgo_speedup_pct",
                         "accuracy", "outputs_match")
            }
            for name, entry in raw.get("workloads", {}).items()
        },
    }


def main():
    raw_profile = load("profile_part10.json") or load("part9.json")
    part10 = {
        "schema": "flux-part10-final-v1",
        "generated_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "fluxc_version": "0.2.0",
        "machine": "Apple M3, 8 CPU cores, 8 GB unified memory, macOS arm64",
        "notes": [
            "All numbers are single-run medians on a shared, unpinned machine; millisecond-scale variance is 10-30%.",
            "C/C++ use clang -O2 (C++17 for C++), Rust uses rustc -O, native Metal is hand-written, FLUX uses --opt 2 + clang -O2 -mcpu=native.",
            "Energy and hardware performance counters were not available on this machine.",
            "CUDA and ROCm were unavailable (no hardware/driver); Vulkan numbers are MoltenVK translation-layer results.",
            "Historical Part 1-9 raw files are unchanged; the Part 10 re-runs are stored under *_part10.json names.",
        ],
        "suites": {
            "cpu": summarize_cpu(load("cpu_part10.json")),
            "stdlib": summarize_stdlib(load("stdlib_part10.json")),
            "concurrency": summarize_concurrency(load("concurrency_part10.json")),
            "gpu": summarize_gpu(load("gpu_part10.json")),
            "profile": summarize_profile(raw_profile),
            "game": load("part10_game.json"),
        },
    }
    out = RESULTS / "part10.json"
    out.write_text(json.dumps(part10, indent=2) + "\n")
    print(f"wrote {out} ({out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
