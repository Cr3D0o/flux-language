#!/usr/bin/env python3
"""Interleaved A/B comparison of pre-Part-5 and Part 5 FLUX code generation.

The nine pre-Part-5 LLVM IR files are preserved in
benchmarks/results/part5_baseline_ir/ (emitted before commit 7f0d272). The
script emits current LLVM IR with fluxc, builds the baseline/new IR with the
old/new clang flags, checks identical program output and times the variants in
randomized order. It writes benchmarks/results/part5_ab.json.
"""
import argparse
import json
import os
import platform
import random
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH = ROOT / "benchmarks"
BASELINE_IR = BENCH / "results" / "part5_baseline_ir"
RESULTS = BENCH / "results" / "part5_ab.json"
FLUXC = ROOT / "target" / "release" / "fluxc"


def run(cmd, env=None, check=True):
    return subprocess.run(cmd, capture_output=True, text=True, env=env, check=check)


def find_runtime():
    archive = sorted((ROOT / "target" / "release" / "build").glob("fluxc/*/out/libfluxrt.a"))
    if not archive:
        run(["cargo", "build", "--release"], cwd=ROOT)
        archive = sorted((ROOT / "target" / "release" / "build").glob("fluxc/*/out/libfluxrt.a"))
    if not archive:
        raise RuntimeError("libfluxrt.a not found; run cargo build --release first")
    return max(archive, key=lambda p: p.stat().st_mtime)


def clang_cmd(ir_path, runtime, out, new_flags):
    cmd = ["clang", "-O2", "-Wno-override-module", str(ir_path), str(runtime), "-o", str(out)]
    if new_flags:
        arch = platform.machine().lower()
        if arch in ("arm64", "aarch64"):
            cmd.append("-mcpu=native")
        elif arch in ("x86_64", "amd64"):
            cmd.append("-march=native")
        if sys.platform == "darwin":
            cmd.append("-Wl,-dead_strip")
        else:
            cmd.append("-Wl,--gc-sections")
            cmd.extend(["-lm", "-lpthread"])
    return cmd


def compile_variant(ir_path, runtime, out, new_flags):
    r = run(clang_cmd(ir_path, runtime, out, new_flags), check=False)
    if r.returncode != 0:
        raise RuntimeError(f"clang failed for {out.name}:\n{r.stderr}")
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=15, help="timing rounds per workload (7 for fib)")
    ap.add_argument("--out", default=str(RESULTS))
    args = ap.parse_args()

    if not FLUXC.exists():
        run(["cargo", "build", "--release"], cwd=ROOT)
    runtime = find_runtime()
    workloads = []
    for src in sorted((BENCH / "flux").glob("*.flux")):
        name = src.stem
        baseline = BASELINE_IR / f"{name}.ll"
        if name == "poly" or baseline.exists():
            workloads.append(name)
    if not workloads:
        raise RuntimeError("no benchmark workloads found")

    env = dict(os.environ)
    env["FLUXC_CACHE_DIR"] = ""
    rng = random.Random(1)
    result = {
        "method": (
            "Interleaved process-wall medians (ms); saved pre-Part-5 IR compiled with old flags vs "
            "new IR/flags; 15 rounds (7 for fib), randomized order, outputs verified identical"
        ),
        "rounds": args.rounds,
        "workloads": {},
    }
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        for w in workloads:
            src = BENCH / "flux" / f"{w}.flux"
            new_ir = td / f"{w}_new.ll"
            new_bin = td / f"{w}_new_build"
            r = run([str(FLUXC), "build", str(src), "--emit-llvm", "-o", str(new_bin)], env=env)
            new_ir.write_text(r.stdout)
            paths = {}
            baseline_ir = BASELINE_IR / f"{w}.ll"
            if baseline_ir.exists():
                paths["base"] = compile_variant(baseline_ir, runtime, td / f"{w}_base", False)
                paths["oldir_newflags"] = compile_variant(
                    baseline_ir, runtime, td / f"{w}_oldir_newflags", True
                )
            paths["newir_oldflags"] = compile_variant(new_ir, runtime, td / f"{w}_newir_oldflags", False)
            paths["new"] = compile_variant(new_ir, runtime, td / f"{w}_new", True)

            outputs = {}
            expected = None
            for name, exe in paths.items():
                out = run([str(exe)])
                outputs[name] = out.stdout.strip()
                if expected is None:
                    expected = out.stdout.strip()
                elif out.stdout.strip() != expected:
                    raise RuntimeError(f"{w}: output mismatch for {name}: {outputs}")
                # Warm up twice.
                run([str(exe)])
                run([str(exe)])

            times = {name: [] for name in paths}
            rounds = 7 if w == "fib" else args.rounds
            for _ in range(rounds):
                order = list(paths)
                rng.shuffle(order)
                for name in order:
                    t0 = time.perf_counter()
                    run([str(paths[name])])
                    times[name].append((time.perf_counter() - t0) * 1000.0)
            row = {name: round(statistics.median(vals), 2) for name, vals in times.items()}
            if "base" in row and "new" in row:
                row["new_vs_base_percent"] = round((row["new"] / row["base"] - 1.0) * 100.0, 1)
            result["workloads"][w] = row
            print(f"{w:12s} {row}")

    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, indent=2) + "\n")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
