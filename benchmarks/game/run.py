#!/usr/bin/env python3
"""Game-engine workloads: 2D particle simulation and sprite transform/culling.

Equivalent FLUX, Rust, C and C++ programs live in this folder. Every variant
must print the same checksum before measurements are recorded. Results go to
benchmarks/results/part10_game.json.
"""
import argparse
import importlib.util
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
BENCH_DIR = HERE.parent
ROOT = BENCH_DIR.parent
BUILD = HERE / "build"
RESULTS = BENCH_DIR / "results"
FLUXC = ROOT / "target/release/fluxc"

spec = importlib.util.spec_from_file_location("flux_bench_common", BENCH_DIR / "run.py")
common = importlib.util.module_from_spec(spec)
spec.loader.exec_module(common)

LANGS = ("flux", "rust", "c", "cpp")
EXT = {"flux": "flux", "rust": "rs", "c": "c", "cpp": "cpp"}

WORKLOADS = {
    "particles": {
        "description": "2D game particle physics: gravity, drag, integration and boundary bounce",
        "tokens": {"@N@": "1200000", "@STEPS@": "60"},
        "n": 1200000,
        "steps": 60,
        "iters": 7,
        "warmup": 1,
        "unit": "particle-steps",
    },
    "sprites": {
        "description": "2D sprite world-to-screen transform, culling and visible-quad accumulation",
        "tokens": {"@N@": "1200000", "@FRAMES@": "50"},
        "n": 1200000,
        "frames": 50,
        "iters": 7,
        "warmup": 1,
        "unit": "sprite-frames",
    },
}


def run(cmd, cwd=None, env=None):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, check=False, env=env)


def compile_variant(lang, bench, cfg, fluxc):
    cfg_dir = BUILD / bench / lang
    if cfg_dir.exists():
        shutil.rmtree(cfg_dir)
    cfg_dir.mkdir(parents=True)
    src = HERE / f"{bench}.{EXT[lang]}"
    text = src.read_text()
    for key, value in cfg["tokens"].items():
        text = text.replace(key, value)
    src_out = cfg_dir / src.name
    src_out.write_text(text)
    exe = cfg_dir / bench
    env = dict(os.environ)
    if lang == "flux":
        env["FLUXC_CACHE_DIR"] = str(cfg_dir / "flux-cache")
        cmd = [str(fluxc), "build", str(src_out), "-o", str(exe)]
    elif lang == "rust":
        cmd = ["rustc", "-O", str(src_out), "-o", str(exe)]
    elif lang == "c":
        cmd = ["clang", "-O2", str(src_out), "-o", str(exe)]
    else:
        cmd = ["clang++", "-O2", "-std=c++17", str(src_out), "-o", str(exe)]
    t0 = time.perf_counter()
    r = run(cmd, env=env)
    compile_s = time.perf_counter() - t0
    if r.returncode != 0:
        raise RuntimeError(f"compile failed for {lang}/{bench}: {' '.join(cmd)}\n{r.stdout}\n{r.stderr}")
    return exe, compile_s, cmd


def run_gpu_sprite(results):
    """Render 64 soft sprites over a 1920x1080 framebuffer; FLUX Metal vs native Metal."""
    gpu_dir = BUILD / "gpu"
    gpu_dir.mkdir(parents=True, exist_ok=True)
    flux_exe = gpu_dir / "sprite_flux"
    native_exe = gpu_dir / "sprite_native"
    env = dict(os.environ)
    cache_dir = gpu_dir / "flux-cache"
    if cache_dir.exists():
        shutil.rmtree(cache_dir)
    env["FLUXC_CACHE_DIR"] = str(cache_dir)
    t0 = time.perf_counter()
    r = run([str(FLUXC), "build", str(HERE / "sprite_gpu.flux"), "-o", str(flux_exe)], env=env)
    flux_build_s = time.perf_counter() - t0
    if r.returncode != 0:
        raise RuntimeError(f"FLUX GPU sprite build failed:\n{r.stdout}\n{r.stderr}")
    t0 = time.perf_counter()
    r = run(["clang", "-O2", "-fobjc-arc", "-framework", "Foundation", "-framework", "Metal",
             str(HERE / "native_sprite.m"), "-o", str(native_exe)])
    native_build_s = time.perf_counter() - t0
    if r.returncode != 0:
        raise RuntimeError(f"native Metal sprite build failed:\n{r.stdout}\n{r.stderr}")

    def trials(exe):
        rows = []
        for _ in range(3):
            rr = run([str(exe)])
            if rr.returncode != 0:
                raise RuntimeError(f"{exe.name} failed ({rr.returncode}): {rr.stderr[:500]}")
            vals = [int(x) for x in rr.stdout.split()]
            if len(vals) != 5:
                raise RuntimeError(f"{exe.name}: bad output {rr.stdout!r}")
            rows.append(dict(zip(("checksum", "setup_ns", "encode_ns", "wall_ns", "gpu_ns"), vals)))
        return rows

    try:
        flux_rows = trials(flux_exe)
        native_rows = trials(native_exe)
    except RuntimeError as exc:
        results["gpu_sprite"] = {"available": False, "reason": str(exc)}
        print(f"== game/sprite_gpu unavailable: {exc} ==")
        return
    if any(r["checksum"] != flux_rows[0]["checksum"] for r in flux_rows + native_rows):
        raise RuntimeError(f"GPU sprite checksum mismatch: flux={flux_rows} native={native_rows}")

    def summarize(rows, build_s, exe):
        med = {k: statistics.median([r[k] for r in rows]) for k in ("setup_ns", "encode_ns", "wall_ns", "gpu_ns")}
        return {
            "checksum": rows[0]["checksum"],
            "build_s": round(build_s, 4),
            "binary_bytes": exe.stat().st_size if exe.exists() else None,
            "setup_ms": round(med["setup_ns"] / 1e6, 4),
            "encode_ms": round(med["encode_ns"] / 1e6, 4),
            "wall_ms": round(med["wall_ns"] / 1e6, 4),
            "gpu_ms": round(med["gpu_ns"] / 1e6, 4),
            "gpu_utilization": round(med["gpu_ns"] / med["wall_ns"], 4) if med["wall_ns"] else None,
            "trials": [dict(r) for r in rows],
        }

    flux_sum = summarize(flux_rows, flux_build_s, flux_exe)
    native_sum = summarize(native_rows, native_build_s, native_exe)
    flux_sum["speedup_vs_native_gpu"] = round(native_sum["gpu_ms"] / flux_sum["gpu_ms"], 4) if flux_sum["gpu_ms"] else None
    flux_sum["speedup_vs_native_wall"] = round(native_sum["wall_ms"] / flux_sum["wall_ms"], 4) if flux_sum["wall_ms"] else None
    results["gpu_sprite"] = {
        "description": "64 soft sprites rasterized into 1920x1080 f32 framebuffer; 10 renders per trial; FLUX Metal vs hand-written native Metal",
        "width": 1920,
        "height": 1080,
        "sprites": 64,
        "iters": 10,
        "available": True,
        "flux": flux_sum,
        "native_metal": native_sum,
    }
    print("== game/sprite_gpu (FLUX Metal vs native Metal) ==")
    for key in ("flux", "native_metal"):
        e = results["gpu_sprite"][key]
        print(
            f"  {key:12s} gpu {e['gpu_ms']:7.3f} ms  wall {e['wall_ms']:7.3f} ms  "
            f"encode {e['encode_ms']:6.3f} ms  setup {e['setup_ms']:6.2f} ms  "
            f"build {e['build_s']:.3f} s  checksum {e['checksum']}"
        )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(RESULTS / "part10_game.json"))
    args = ap.parse_args()
    if not FLUXC.exists():
        raise SystemExit(f"fluxc not found at {FLUXC}; run cargo build --release first")
    RESULTS.mkdir(parents=True, exist_ok=True)
    results = {
        "suite": "Part 10 game-engine workloads (CPU)",
        "system": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "cpu_count": os.cpu_count(),
            "fluxc": str(FLUXC),
        },
        "notes": {
            "timing": "median of process wall-clock runs after one warmup; shared machine, ms-scale variance 10-30%",
            "particles": "deterministic LCG-seeded particles; power-of-two forces make results identical across compilers",
            "sprites": "1200000 sprites x 50 frames; integer checksum of visible sprites and transformed coordinates",
        },
        "benchmarks": {},
    }
    for tool in ("clang", "clang++", "rustc"):
        p = shutil.which(tool)
        if p:
            rr = run([p, "--version"])
            results["system"][tool] = rr.stdout.splitlines()[0] if rr.stdout else p
    for bench, cfg in WORKLOADS.items():
        outputs = {}
        per_lang = {}
        for lang in LANGS:
            exe, compile_s, _ = compile_variant(lang, bench, cfg, FLUXC)
            times, cpu_times, cpu_percents, output = common.measure_time(exe, cfg["iters"], cfg["warmup"])
            rss = common.measure_rss(exe)
            codegen = common.codegen_stats(exe)
            median_ms = statistics.median(times)
            if bench == "particles":
                work = cfg["n"] * cfg["steps"]
            else:
                work = cfg["n"] * cfg["frames"]
            outputs[lang] = output
            per_lang[lang] = {
                "output": output,
                "median_ms": round(median_ms, 4),
                "min_ms": round(min(times), 4),
                "max_ms": round(max(times), 4),
                "runs_ms": [round(t, 4) for t in times],
                "median_cpu_ms": round(statistics.median(cpu_times), 4),
                "cpu_percent": round(statistics.median(cpu_percents), 1),
                "peak_rss_bytes": rss,
                "compile_s": round(compile_s, 4),
                "binary_bytes": exe.stat().st_size if exe.exists() else None,
                "codegen": codegen,
                "work_units": work,
                "throughput_per_s": round(work / (median_ms / 1000.0), 2) if median_ms > 0 else 0.0,
            }
        if len(set(outputs.values())) != 1:
            raise RuntimeError(f"{bench}: output mismatch across languages: {outputs}")
        results["benchmarks"][bench] = {
            "description": cfg["description"],
            "unit": cfg["unit"],
            "n": cfg.get("n"),
            "steps": cfg.get("steps", cfg.get("frames")),
            "expected_output": outputs["flux"],
            "languages": per_lang,
        }
        print(f"== game/{bench} output={outputs['flux']!r} ==")
        for lang in LANGS:
            e = per_lang[lang]
            print(
                f"  {lang:5s} {e['median_ms']:8.3f} ms  min {e['min_ms']:8.3f} ms  "
                f"cpu {e['cpu_percent']:5.1f}%  rss {e['peak_rss_bytes']} B  "
                f"compile {e['compile_s']:.3f} s  bin {e['binary_bytes']} B"
            )
    run_gpu_sprite(results)
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(results, indent=2) + "\n")
    print(f"\nwrote {out}")


if __name__ == "__main__":
    main()
