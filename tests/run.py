#!/usr/bin/env python3
"""Run FLUX example programs and compile-fail safety tests."""
import os
import stat
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_FLUXC = ROOT / "target" / "release" / "fluxc"
FLUXC = Path(os.environ.get("FLUXC", str(DEFAULT_FLUXC if DEFAULT_FLUXC.exists() else ROOT / "target" / "debug" / "fluxc")))

EXAMPLES = {
    "hello.flux": "Hello, FLUX!",
    "basics.flux": "45\n6765\n128\n7",
    "generics.flux": "42\n3.75\n7",
    "comptime.flux": "15\n120\n21\n7\n5",
    "structs.flux": "14\n14\n210",
    "vec_string.flux": "3\n60\n10\n81\nhello, flux\n5\nowned",
    "unsafe_ptr.flux": "42\n7",
    "extern_c.flux": "42\n1234567890123",
    "borrow_refs.flux": "3\n2\n30",
    "shift_guard.flux": "16\n4\n96",
    "nested_owned.flux": "2\n5\n7",
    "inline_loop.flux": "15\n10\n11",
    "owned_array.flux": "hello\nworld\n5\nbeta\n4",
    "vec_push_alias.flux": "3\n1\n2",
}

def run(cmd):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=120)

def main():
    if not FLUXC.exists():
        print(f"fluxc not found at {FLUXC}; run cargo build --release first", file=sys.stderr)
        return 2
    failures = 0
    for name, expected in EXAMPLES.items():
        r = run([str(FLUXC), "run", str(ROOT / "examples" / name)])
        ok = r.returncode == 0 and r.stdout.strip() == expected
        print(f"{'PASS' if ok else 'FAIL'} example {name}")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:500])
    # Optimizer differential checks: --opt 0 and --opt 2 must agree exactly.
    for name in ["basics.flux", "inline_loop.flux", "owned_array.flux", "vec_push_alias.flux", "nested_owned.flux", "generics.flux"]:
        outs = {}
        for opt in ("0", "2"):
            r = run([str(FLUXC), "run", str(ROOT / "examples" / name), "--opt", opt])
            outs[opt] = (r.returncode, r.stdout.strip())
        ok = outs["0"] == outs["2"] and outs["0"][0] == 0
        print(f"{'PASS' if ok else 'FAIL'} opt0-vs-opt2 {name}")
        if not ok:
            failures += 1
            print("  ", outs)
    # CPU-only runtime checks.
    r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "nested_spawn.flux")])
    ok = r.returncode == 0 and r.stdout.strip() == "42"
    print(f"{'PASS' if ok else 'FAIL'} runtime nested_spawn.flux")
    if not ok:
        failures += 1
        print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:500])
    # threads.flux: first line is worker count (machine dependent), rest fixed.
    r = run([str(FLUXC), "run", str(ROOT / "examples" / "threads.flux")])
    lines = r.stdout.strip().splitlines()
    ok = r.returncode == 0 and len(lines) >= 2 and lines[0].isdigit() and int(lines[0]) > 0 and lines[1:] == ["144", "7009", "1002", "499500", "clock-ok"]
    print(f"{'PASS' if ok else 'FAIL'} example threads.flux")
    if not ok:
        failures += 1
        print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:500])
    if sys.platform == "darwin":
        r = run([str(FLUXC), "run", str(ROOT / "examples" / "gpu_add.flux")])
        ok = r.returncode == 0 and r.stdout.strip() == "3\n3\n10.5\n7\n42"
        print(f"{'PASS' if ok else 'FAIL'} example gpu_add.flux")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "gpu_available_only.flux")])
        ok = r.returncode == 0 and r.stdout.strip() in ("gpu", "nogpu")
        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_available_only.flux")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        for name in ("gpu_read_oob.flux", "gpu_zero_read.flux"):
            r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name)])
            ok = r.returncode != 0 and "out of bounds" in r.stderr and "after" not in r.stdout and "no gpu" not in r.stdout
            print(f"{'PASS' if ok else 'FAIL'} runtime-fail {name}: {r.stderr.strip().splitlines()[-1] if r.stderr.strip() else 'no diagnostic'}")
            if not ok:
                failures += 1
                print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    else:
        print("SKIP example gpu_add.flux (Metal is macOS-only)")
    for path in sorted((ROOT / "tests" / "compile_fail").glob("*.flux")):
        r = run([str(FLUXC), "check", str(path)])
        ok = r.returncode != 0 and "error:" in r.stderr
        print(f"{'PASS' if ok else 'FAIL'} compile-fail {path.name}: {r.stderr.strip().splitlines()[0] if r.stderr.strip() else 'no diagnostic'}")
        if not ok:
            failures += 1
    print(f"{failures} failure(s)")
    return 1 if failures else 0

if __name__ == "__main__":
    sys.exit(main())
