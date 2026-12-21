#!/usr/bin/env python3
"""Build, run, verify and record the FLUX / native Metal / C / C++ / Rust GPU suite."""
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
GPU_DIR = ROOT / "benchmarks" / "gpu"
FLUX_DIR = GPU_DIR / "flux"
CPU_DIR = GPU_DIR / "cpu"
FLUXC = Path(os.environ.get("FLUXC", str(ROOT / "target" / "release" / "fluxc")))

WORKLOADS = ["vec_add", "bandwidth", "matmul", "reduce", "image", "large_scale", "multi", "fused"]
IMPLS = ["flux", "native_metal", "c", "cpp", "rust"]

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

# Workload sizes/traffic constants (bytes and FLOPs for one timed run).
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


def run(cmd, cwd=ROOT, timeout=180):
    return subprocess.run(cmd, cwd=str(cwd), capture_output=True, text=True, timeout=timeout)


def build_all(tmp: Path, flux_backend=None):
    builds = {}
    if not FLUXC.exists():
        raise SystemExit(f"fluxc not found at {FLUXC}; run cargo build --release first")
    for w in WORKLOADS:
        exe = tmp / f"flux_{w}"
        t0 = time.perf_counter()
        extra = ["--gpu-backend", flux_backend] if flux_backend else []
        r = run([str(FLUXC), "build", str(FLUX_DIR / f"{w}.flux"), "-o", str(exe)] + extra)
        ms = (time.perf_counter() - t0) * 1000.0
        if r.returncode != 0:
            raise SystemExit(f"FLUX build failed for {w}:\n{r.stderr}")
        builds[("flux", w)] = {"binary": exe, "build_ms": ms}
    t0 = time.perf_counter()
    native = tmp / "native_metal"
    r = run(["clang", "-O2", "-fobjc-arc", "-framework", "Foundation", "-framework", "Metal",
             str(GPU_DIR / "native_metal.m"), "-o", str(native)])
    ms = (time.perf_counter() - t0) * 1000.0
    if r.returncode != 0:
        raise SystemExit(f"native Metal build failed:\n{r.stderr}")
    builds["native_metal"] = {"binary": native, "build_ms": ms}
    for key, cmd, src in (
        ("c", ["clang", "-O3", "-std=c11", str(CPU_DIR / "bench.c"), "-o", str(tmp / "bench_c")], "bench_c"),
        ("cpp", ["clang++", "-O3", "-std=c++17", str(CPU_DIR / "bench.cpp"), "-o", str(tmp / "bench_cpp")], "bench_cpp"),
        ("rust", ["rustc", "-O", str(CPU_DIR / "bench.rs"), "-o", str(tmp / "bench_rs")], "bench_rs"),
    ):
        t0 = time.perf_counter()
        r = run(cmd)
        ms = (time.perf_counter() - t0) * 1000.0
        if r.returncode != 0:
            raise SystemExit(f"{key} build failed:\n{r.stderr}")
        builds[key] = {"binary": tmp / src, "build_ms": ms}
    return builds


def parse_time_l(stderr: str):
    m = re.search(r"(\d+)\s+maximum resident set size", stderr)
    return int(m.group(1)) if m else None


def run_trial(cmd):
    t0 = time.perf_counter()
    r = subprocess.run(["/usr/bin/time", "-l"] + cmd, cwd=str(ROOT), capture_output=True, text=True, timeout=180)
    process_ms = (time.perf_counter() - t0) * 1000.0
    if r.returncode != 0:
        raise RuntimeError(f"command failed ({r.returncode}): {' '.join(cmd)}\nstdout: {r.stdout[:500]}\nstderr: {r.stderr[:1500]}")
    peak_rss = parse_time_l(r.stderr)
    # Program stderr should be empty apart from /usr/bin/time output.
    lines = [ln.strip() for ln in r.stdout.splitlines() if ln.strip()]
    return lines, process_ms, peak_rss


def analyse(workload, impl, values, process_ms, peak_rss, extra):
    keys = SCHEMAS[workload]
    data = {k: v for k, v in zip(keys, values)}
    ck = data["checksum"]
    if ck != EXPECTED[workload]:
        raise RuntimeError(f"{impl}/{workload}: checksum {ck} != {EXPECTED[workload]}")
    if workload == "matmul" and impl in ("flux", "native_metal"):
        if data["shared_checksum"] != EXPECTED[workload]:
            raise RuntimeError(f"{impl}/matmul: shared checksum {data['shared_checksum']} mismatch")
    if workload == "fused":
        if data["unfused_checksum"] != EXPECTED[workload]:
            raise RuntimeError(f"{impl}/fused: unfused checksum {data['unfused_checksum']} mismatch")
    wall = data["wall_ns"]
    gpu = data["gpu_ns"]
    eff_ns = gpu if (impl in ("flux", "native_metal") and gpu > 0) else wall
    derived = {
        "setup_ms": data["setup_ns"] / 1e6,
        "encode_ms": data["encode_ns"] / 1e6,
        "wall_ms": wall / 1e6,
        "gpu_ms": gpu / 1e6,
        "process_ms": process_ms,
        "peak_rss_bytes": peak_rss,
        "process_overhead_ms": max(0.0, process_ms - (data["setup_ns"] + wall) / 1e6),
    }
    if impl in ("flux", "native_metal") and wall > 0:
        derived["gpu_utilization"] = gpu / wall
        derived["cpu_plus_sync_ms"] = max(0.0, (wall - gpu) / 1e6)
    if workload in TRAFFIC:
        derived["gbps_gpu"] = TRAFFIC[workload] / gpu if (impl in ("flux", "native_metal") and gpu > 0) else None
        derived["gbps_wall"] = TRAFFIC[workload] / wall if wall > 0 else 0.0
        derived["gbps_effective"] = TRAFFIC[workload] / eff_ns if eff_ns > 0 else 0.0
    if workload == "matmul":
        derived["gflops_gpu"] = MATMUL_FLOPS / gpu if (impl in ("flux", "native_metal") and gpu > 0) else None
        derived["gflops_wall"] = MATMUL_FLOPS / wall if wall > 0 else 0.0
        derived["gflops_effective"] = MATMUL_FLOPS / eff_ns if eff_ns > 0 else 0.0
        if impl in ("flux", "native_metal"):
            sw = data["shared_wall_ns"]
            sg = data["shared_gpu_ns"]
            derived["shared_wall_ms"] = sw / 1e6
            derived["shared_gpu_ms"] = sg / 1e6
            derived["shared_gflops_gpu"] = MATMUL_FLOPS / sg if sg > 0 else None
            derived["shared_gflops_wall"] = MATMUL_FLOPS / sw if sw > 0 else 0.0
    if workload == "multi":
        derived["serial_wall_ms"] = data["serial_wall_ns"] / 1e6
        derived["serial_gpu_ms"] = data["serial_gpu_ns"] / 1e6
        derived["batched_speedup_wall"] = data["serial_wall_ns"] / wall if wall > 0 else 0.0
        if gpu > 0:
            derived["serial_gpu_utilization"] = data["serial_gpu_ns"] / data["serial_wall_ns"] if data["serial_wall_ns"] else 0.0
    if workload == "fused":
        uw = data["unfused_wall_ns"]
        ug = data["unfused_gpu_ns"]
        derived["unfused_wall_ms"] = uw / 1e6
        derived["unfused_gpu_ms"] = ug / 1e6
        derived["fusion_speedup_wall"] = uw / wall if wall > 0 else 0.0
        derived["fusion_speedup_gpu"] = ug / gpu if gpu > 0 else None
    if "runtime_compile_ns" in extra:
        derived["runtime_compile_ms"] = extra["runtime_compile_ns"] / 1e6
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
    ap.add_argument("--trials", type=int, default=3)
    ap.add_argument("--out", default=str(ROOT / "benchmarks" / "results" / "gpu_part3.json"))
    ap.add_argument("--json-only", action="store_true")
    ap.add_argument("--flux-backend", default=None,
                    help="GPU backend for FLUX builds (default: compiler default, Metal on macOS); "
                         "native Metal comparisons only apply to the metal backend")
    args = ap.parse_args()

    results = {
        "meta": {
            "date": time.strftime("%Y-%m-%d"),
            "platform": platform.platform(),
            "machine": platform.machine(),
            "processor": subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip(),
            "fluxc": str(FLUXC),
            "flux_backend": args.flux_backend or "auto",
            "trials": args.trials,
            "metric_definitions": {
                "gpu_ms": "MTLCommandBuffer GPUEndTime - GPUStartTime for the timed batch (FLUX gpu.last_gpu_ns()).",
                "wall_ms": "Monotonic wall time around the timed launch/compute loop including sync for GPU implementations.",
                "encode_ms": "CPU time spent issuing/encoding launches before sync (GPU implementations); 0 for CPU implementations.",
                "setup_ms": "Buffer allocation, input fill/init and warm-up before the timed loop; data-transfer/setup overhead.",
                "gpu_utilization": "gpu_ms / wall_ms (fraction of timed wall window the GPU command buffer was active; not a hardware occupancy counter).",
                "process_overhead_ms": "External process wall time minus setup_ms and wall_ms: OS launch, FLUX runtime Metal shader compile/pipeline init, and I/O.",
                "gbps": "Decimal GB/s (10^9 bytes/s) = modeled bytes / time. GPU uses gpu_ms for gbps_gpu and wall_ms for gbps_wall; CPU uses wall_ms.",
                "peak_rss_bytes": "/usr/bin/time -l maximum resident set size for the process (includes unified GPU buffers on Apple silicon).",
            },
            "workload_parameters": {
                "vec_add": {"n": 16777216, "type": "f32", "iters": 20, "bytes_3_1": "read a,b + write out"},
                "bandwidth": {"n": 16777216, "type": "f32", "iters": 20, "bytes_2_1": "copy read a + write out"},
                "matmul": {"n": 512, "type": "f32", "iters": 5, "variant": "4x4 register block; extra shared-memory 16x16 tiled variant"},
                "reduce": {"n": 16777216, "type": "i32", "p": 16384, "iters": 10, "variant": "strided partial + 256-thread shared-memory tree"},
                "image": {"w": 2048, "h": 2048, "type": "i32", "iters": 10, "variant": "5-point stencil + shared-memory checksum reduction (outside timing)"},
                "large_scale": {"n": 67108864, "type": "i32", "iters": 4, "variant": "branching transform, 256 MB buffers"},
                "multi": {"n": 2097152, "type": "f32", "sets": 4, "iters": 10, "variant": "4 independent kernels batched vs serialized sync-per-kernel"},
                "fused": {"n": 8388608, "type": "f32", "iters": 20, "variant": "fused affine (1 launch, 2 passes) vs scale+bias (2 launches, 4 passes, temp buffer)"},
            },
        },
        "builds": {},
        "results": {},
    }

    with tempfile.TemporaryDirectory() as td:
        tmp = Path(td)
        builds = build_all(tmp, args.flux_backend)
        for impl in IMPLS:
            if impl == "flux":
                results["builds"][impl] = {w: builds[("flux", w)]["build_ms"] for w in WORKLOADS}
            else:
                results["builds"][impl] = builds[impl]["build_ms"]

        for w in WORKLOADS:
            results["results"][w] = {}
            keys = SCHEMAS[w]
            for impl in IMPLS:
                builds_impl = builds[("flux", w)]["binary"] if impl == "flux" else builds[impl]["binary"]
                cmd = [str(builds_impl)] + ([] if impl == "flux" else [w])
                trials = []
                for trial in range(args.trials):
                    lines, process_ms, peak_rss = run_trial(cmd)
                    vals = []
                    for ln in lines:
                        vals.append(int(ln))
                    if len(vals) < len(keys) or (impl != "native_metal" and len(vals) != len(keys)):
                        raise RuntimeError(f"{impl}/{w}: expected {len(keys)} output lines, got {len(lines)}: {lines}")
                    extra = {}
                    if impl == "native_metal" and len(vals) > len(keys):
                        extra["runtime_compile_ns"] = vals[len(keys)]
                    data, derived = analyse(w, impl, vals[:len(keys)], process_ms, peak_rss, extra)
                    merged = dict(data)
                    merged.update(derived)
                    merged.update(extra)
                    # Keep serialized/fused extra timings and checksums.
                    trials.append(merged)
                med = median_fields(trials, list(trials[0].keys()))
                results["results"][w][impl] = {"median": med, "trials": trials}

    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(results, indent=2) + "\n")
    if args.json_only:
        print(f"wrote {out_path}")
        return
    print(f"wrote {out_path}")
    print(f"{'workload':12s} {'impl':13s} {'gpu_ms':>9s} {'wall_ms':>9s} {'enc_ms':>8s} {'setup_ms':>9s} {'util':>6s} {'GB/s':>7s} {'GF/s':>7s} {'peakMB':>7s}")
    for w in WORKLOADS:
        for impl in IMPLS:
            m = results["results"][w][impl]["median"]
            rss = m.get("peak_rss_bytes")
            rss_mb = rss / 1_000_000 if rss else None
            gbps = m.get("gbps_effective")
            gflops = m.get("gflops_effective")
            print(f"{w:12s} {impl:13s} {fmt(m.get('gpu_ms'),3):>9s} {fmt(m.get('wall_ms'),3):>9s} "
                  f"{fmt(m.get('encode_ms'),3):>8s} {fmt(m.get('setup_ms'),2):>9s} "
                  f"{fmt(m.get('gpu_utilization'),2):>6s} {fmt(gbps,1):>7s} {fmt(gflops,1):>7s} {fmt(rss_mb,1):>7s}")
    print("\nSpecial comparisons (medians):")
    for impl in ("flux", "native_metal", "c", "cpp", "rust"):
        mm = results["results"]["matmul"][impl]["median"]
        line = f"matmul {impl}: wall={fmt(mm.get('wall_ms'),3)} ms effective={fmt(mm.get('gflops_effective'),1)} GF/s"
        if impl in ("flux", "native_metal"):
            line += f" shared_wall={fmt(mm.get('shared_wall_ms'),3)} ms shared_gpu={fmt(mm.get('shared_gpu_ms'),3)} ms shared={fmt(mm.get('shared_gflops_wall'),1)} GF/s"
        print(line)
        mu = results["results"]["multi"][impl]["median"]
        print(f"multi  {impl}: batched_wall={fmt(mu.get('wall_ms'),3)} ms serial_wall={fmt(mu.get('serial_wall_ms'),3)} ms speedup={fmt(mu.get('batched_speedup_wall'),2)}x")
        fu = results["results"]["fused"][impl]["median"]
        print(f"fused  {impl}: fused_wall={fmt(fu.get('wall_ms'),3)} ms unfused_wall={fmt(fu.get('unfused_wall_ms'),3)} ms speedup={fmt(fu.get('fusion_speedup_wall'),2)}x")
    print("\nBuild/runtime compile (ms):")
    for impl in IMPLS:
        b = results["builds"][impl]
        if impl == "flux":
            print(f"  flux build per workload: " + ", ".join(f"{k}={b[k]:.1f}" for k in WORKLOADS))
        else:
            print(f"  {impl} build: {b:.1f}")
    print("  native runtime shader compile median: " +
          fmt(statistics.median([results["results"][w]["native_metal"]["median"].get("runtime_compile_ms", 0) for w in WORKLOADS]), 3) + " ms")
    print("  flux process_overhead_ms (OS + MSL compile/init) by workload: " +
          ", ".join(f"{w}={fmt(results['results'][w]['flux']['median'].get('process_overhead_ms'),1)}" for w in WORKLOADS))


if __name__ == "__main__":
    main()
