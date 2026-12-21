#!/usr/bin/env python3
"""Build, verify and record the FLUX GPU benchmark workloads per backend.

This runner executes the same eight FLUX workloads with `--gpu-backend <name>`
for each selected backend. It verifies every checksum, records build time,
setup/encode/wall/GPU time and derived throughput, and records backends that
cannot run on this machine as unavailable instead of producing fake numbers.

Execution kinds are recorded explicitly:
  hardware          - the backend ran on real supported GPU hardware
  translation_layer - Vulkan ran through MoltenVK on macOS (not native Vulkan)
  native_driver     - Vulkan ran through a native Vulkan loader/driver (Linux)
  unavailable       - backend hardware/runtime was not present; not benchmarked

Compiler-only validation (CUDA/HIP source generation, SPIR-V validation, clang
stub syntax checks) is covered by `tests/run.py`, not by this benchmark runner.
The full FLUX/Metal vs native Metal/C/C++/Rust suite is `benchmarks/gpu/run.py`.
"""
import argparse
import json
import os
import platform
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GPU_DIR = ROOT / "benchmarks" / "gpu"
FLUX_DIR = GPU_DIR / "flux"
FLUXC = Path(os.environ.get("FLUXC", str(ROOT / "target" / "release" / "fluxc")))

WORKLOADS = ["vec_add", "bandwidth", "matmul", "reduce", "image", "large_scale", "multi", "fused"]
BASE_KEYS = ["checksum", "setup_ns", "encode_ns", "wall_ns", "gpu_ns"]
MATMUL_KEYS = BASE_KEYS + ["shared_checksum", "shared_encode_ns", "shared_wall_ns", "shared_gpu_ns"]
MULTI_KEYS = BASE_KEYS + ["serial_encode_ns", "serial_wall_ns", "serial_gpu_ns"]
FUSED_KEYS = BASE_KEYS + ["unfused_encode_ns", "unfused_wall_ns", "unfused_gpu_ns", "unfused_checksum"]
SCHEMAS = {
    "vec_add": BASE_KEYS,
    "bandwidth": BASE_KEYS,
    "matmul": MATMUL_KEYS,
    "reduce": BASE_KEYS,
    "image": BASE_KEYS,
    "large_scale": BASE_KEYS,
    "multi": MULTI_KEYS,
    "fused": FUSED_KEYS,
}
EXPECTED = {
    "vec_add": 200,
    "bandwidth": 100,
    "matmul": 32182,
    "reduce": 805306320,
    "image": 268369887,
    "large_scale": 1330,
    "multi": 524,
    "fused": 195,
}
TRAFFIC = {
    "vec_add": 3 * 4 * 16777216 * 20,
    "bandwidth": 2 * 4 * 16777216 * 20,
    "reduce": 4 * 16777216 * 10,
    "image": 6 * 4 * 2048 * 2048 * 10,
    "large_scale": 2 * 4 * 67108864 * 4,
    "multi": 4 * 3 * 4 * 2097152 * 10,
    "fused": 2 * 4 * 8388608 * 20,
}
MATMUL_FLOPS = 2 * 512 * 512 * 512 * 5


def clean_env():
    env = dict(os.environ)
    for key in (
        "FLUX_GPU_BACKEND", "FLUX_DISABLE_GPU", "FLUX_VULKAN_LIB", "FLUX_VULKAN_PIPELINE_CACHE",
        "FLUX_CUDA_DRIVER_LIB", "FLUX_NVRTC_LIB", "FLUX_HIP_LIB", "FLUX_HIPRTC_LIB",
    ):
        env.pop(key, None)
    return env


def run(cmd, env, timeout=120):
    return subprocess.run(cmd, cwd=str(ROOT), capture_output=True, text=True, timeout=timeout, env=env)


def probe_backend(backend, tmp, env):
    exe = tmp / f"probe_{backend}"
    r = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "gpu_unavailable.flux"),
             "-o", str(exe), "--gpu-backend", backend], env, 120)
    if r.returncode != 0:
        return False, f"probe build failed: {r.stderr.strip()[:300]}"
    rr = run([str(exe)], env, 60)
    if rr.returncode == 0 and rr.stdout.strip() == "gpu":
        return True, ""
    detail = (rr.stderr.strip().splitlines() or ["GPU unavailable"])[0]
    return False, detail


def execution_kind(backend):
    if backend == "vulkan":
        return "translation_layer" if sys.platform == "darwin" else "native_driver"
    return "hardware"


def build_workloads(backend, tmp, env):
    builds = {}
    for w in WORKLOADS:
        exe = tmp / f"{backend}_{w}"
        t0 = time.perf_counter()
        r = run([str(FLUXC), "build", str(FLUX_DIR / f"{w}.flux"), "-o", str(exe),
                 "--gpu-backend", backend], env, 120)
        ms = (time.perf_counter() - t0) * 1000.0
        if r.returncode != 0:
            raise RuntimeError(f"{backend}/{w}: FLUX build failed:\n{r.stderr}")
        builds[w] = {"binary": exe, "build_ms": ms}
    return builds


def analyse(workload, values):
    keys = SCHEMAS[workload]
    if len(values) != len(keys):
        raise RuntimeError(f"{workload}: expected {len(keys)} output lines, got {len(values)}: {values}")
    data = dict(zip(keys, values))
    if data["checksum"] != EXPECTED[workload]:
        raise RuntimeError(f"{workload}: checksum {data['checksum']} != {EXPECTED[workload]}")
    if workload == "matmul" and data["shared_checksum"] != EXPECTED[workload]:
        raise RuntimeError(f"matmul: shared checksum {data['shared_checksum']} mismatch")
    if workload == "fused" and data["unfused_checksum"] != EXPECTED[workload]:
        raise RuntimeError(f"fused: unfused checksum {data['unfused_checksum']} mismatch")
    wall = data["wall_ns"]
    gpu = data["gpu_ns"]
    eff_ns = gpu if gpu > 0 else wall
    derived = {
        "setup_ms": data["setup_ns"] / 1e6,
        "encode_ms": data["encode_ns"] / 1e6,
        "wall_ms": wall / 1e6,
        "gpu_ms": gpu / 1e6,
        "gpu_utilization": (gpu / wall) if wall > 0 else None,
    }
    if workload in TRAFFIC:
        derived["gbps_gpu"] = TRAFFIC[workload] / gpu if gpu > 0 else None
        derived["gbps_wall"] = TRAFFIC[workload] / wall if wall > 0 else None
        derived["gbps_effective"] = TRAFFIC[workload] / eff_ns if eff_ns > 0 else None
    if workload == "matmul":
        derived["gflops_gpu"] = MATMUL_FLOPS / gpu if gpu > 0 else None
        derived["gflops_effective"] = MATMUL_FLOPS / eff_ns if eff_ns > 0 else None
        sw = data["shared_wall_ns"]
        sg = data["shared_gpu_ns"]
        derived["shared_wall_ms"] = sw / 1e6
        derived["shared_gpu_ms"] = sg / 1e6
        derived["shared_gflops_gpu"] = MATMUL_FLOPS / sg if sg > 0 else None
    if workload == "multi":
        derived["serial_wall_ms"] = data["serial_wall_ns"] / 1e6
        derived["serial_gpu_ms"] = data["serial_gpu_ns"] / 1e6
        derived["batched_speedup_wall"] = data["serial_wall_ns"] / wall if wall > 0 else None
    if workload == "fused":
        derived["unfused_wall_ms"] = data["unfused_wall_ns"] / 1e6
        derived["unfused_gpu_ms"] = data["unfused_gpu_ns"] / 1e6
        derived["fusion_speedup_wall"] = data["unfused_wall_ns"] / wall if wall > 0 else None
        derived["fusion_speedup_gpu"] = (data["unfused_gpu_ns"] / gpu) if gpu > 0 else None
    return data, derived


def median_fields(trials, keys):
    out = {}
    for k in keys:
        vals = [t[k] for t in trials if k in t and t[k] is not None]
        if vals:
            out[k] = statistics.median(vals)
    return out


def fmt(x, nd=2):
    if x is None:
        return "-"
    return f"{x:.{nd}f}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--backends", default="metal,vulkan,cuda,rocm")
    ap.add_argument("--trials", type=int, default=3)
    ap.add_argument("--out", default=str(ROOT / "benchmarks" / "results" / "gpu_part7.json"))
    args = ap.parse_args()
    backends = [b.strip().lower() for b in args.backends.split(",") if b.strip()]
    env = clean_env()

    results = {
        "meta": {
            "date": time.strftime("%Y-%m-%d"),
            "platform": platform.platform(),
            "machine": platform.machine(),
            "trials": args.trials,
            "workloads": WORKLOADS,
            "expected_checksums": EXPECTED,
            "notes": [
                "Only FLUX GPU workloads are run here; every checksum must match.",
                "Metal comparisons with native Objective-C/Metal, C, C++ and Rust are in gpu_part7_metal.json (benchmarks/gpu/run.py).",
                "CUDA and ROCm were not run on hardware if status is unavailable; compiler validation only is in tests/run.py.",
                "Vulkan on macOS/arm64 uses MoltenVK translation when available; results are not native Vulkan hardware measurements.",
            ],
        },
        "backends": {},
    }

    with tempfile.TemporaryDirectory() as td:
        tmp = Path(td)
        for backend in backends:
            entry = {
                "execution": execution_kind(backend),
                "status": "unavailable",
                "reason": "",
                "build_ms": {},
                "results": {},
            }
            available, reason = probe_backend(backend, tmp, env)
            if not available:
                entry["reason"] = reason
                results["backends"][backend] = entry
                print(f"{backend}: UNAVAILABLE ({reason})")
                continue
            try:
                builds = build_workloads(backend, tmp, env)
            except RuntimeError as e:
                entry["status"] = "error"
                entry["reason"] = str(e)[:800]
                results["backends"][backend] = entry
                print(f"{backend}: BUILD ERROR: {str(e)[:400]}")
                continue
            entry["status"] = "ok"
            entry["build_ms"] = {w: builds[w]["build_ms"] for w in WORKLOADS}
            entry["workload_parameters"] = {
                "vec_add": {"n": 16777216, "type": "f32", "iters": 20},
                "bandwidth": {"n": 16777216, "type": "f32", "iters": 20},
                "matmul": {"n": 512, "type": "f32", "iters": 5, "variants": "4x4 register + 16x16 shared"},
                "reduce": {"n": 16777216, "type": "i32", "p": 16384, "iters": 10},
                "image": {"w": 2048, "h": 2048, "type": "i32", "iters": 10},
                "large_scale": {"n": 67108864, "type": "i32", "iters": 4},
                "multi": {"n": 2097152, "type": "f32", "sets": 4, "iters": 10},
                "fused": {"n": 8388608, "type": "f32", "iters": 20},
            }
            for w in WORKLOADS:
                exe = builds[w]["binary"]
                trials = []
                for _ in range(args.trials):
                    t0 = time.perf_counter()
                    rr = run([str(exe)], env, 180)
                    process_ms = (time.perf_counter() - t0) * 1000.0
                    if rr.returncode != 0:
                        raise SystemExit(f"{backend}/{w}: run failed ({rr.returncode}): {rr.stderr[:800]}")
                    lines = [ln.strip() for ln in rr.stdout.splitlines() if ln.strip()]
                    try:
                        vals = [int(ln) for ln in lines]
                        data, derived = analyse(w, vals)
                    except ValueError as e:
                        raise SystemExit(f"{backend}/{w}: bad output: {e}; lines={lines[:4]}")
                    merged = dict(data)
                    merged.update(derived)
                    merged["process_ms"] = process_ms
                    merged["process_overhead_ms"] = max(0.0, process_ms - (data["setup_ns"] + data["wall_ns"]) / 1e6)
                    trials.append(merged)
                med = median_fields(trials, list(trials[0].keys()))
                entry["results"][w] = {"median": med, "trials": trials}
            results["backends"][backend] = entry
            print(f"{backend}: ok ({entry['execution']})")
            for w in WORKLOADS:
                m = entry["results"][w]["median"]
                print(f"  {w:12s} gpu={fmt(m.get('gpu_ms'), 3):>8s} ms wall={fmt(m.get('wall_ms'), 3):>8s} ms "
                      f"setup={fmt(m.get('setup_ms'), 2):>7s} ms checksum={m['checksum']}")

    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(results, indent=2) + "\n")
    print(f"wrote {out_path}")


if __name__ == "__main__":
    main()
