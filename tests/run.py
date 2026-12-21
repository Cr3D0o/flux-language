#!/usr/bin/env python3
"""Run FLUX example programs and compile-fail safety tests."""
import os
import stat
import subprocess
import sys
import tempfile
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
    "bce_loop.flux": "10\n13\n16\n19\n22\n10\n20\n30\n40",
    "bce_offsets.flux": "35\n65\n110\n245\n575",
    "vec_growth.flux": "135\n20\n2470",
    "string_growth.flux": "23\nababababababababababXYZ",
    "vec_nested_grow.flux": "20\n1980",
}

DIFF_EXAMPLES = [
    "basics.flux",
    "inline_loop.flux",
    "owned_array.flux",
    "vec_push_alias.flux",
    "nested_owned.flux",
    "generics.flux",
    "bce_loop.flux",
    "bce_offsets.flux",
    "vec_growth.flux",
    "string_growth.flux",
    "vec_nested_grow.flux",
]


def run(cmd, env=None):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=120, env=env)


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
    # Optimizer differential checks: --opt 0, --opt 1 and --opt 2 must agree exactly.
    for name in DIFF_EXAMPLES:
        outs = {}
        for opt in ("0", "1", "2"):
            r = run([str(FLUXC), "run", str(ROOT / "examples" / name), "--opt", opt])
            outs[opt] = (r.returncode, r.stdout.strip())
        ok = len(set(outs.values())) == 1 and outs["0"][0] == 0
        print(f"{'PASS' if ok else 'FAIL'} opt0-vs-opt1-vs-opt2 {name}")
        if not ok:
            failures += 1
            print("  ", outs)
    # CPU-only runtime checks.
    runtime_expected = (
        ("nested_spawn.flux", "42"),
        ("repeated_spawn.flux", "40000"),
        ("concurrency_features.flux", "799967\n799967\n8\n8\n10\n18\n111\n15\n19\n199990\n199990\n8\n295\n42\n83\n50"),
        ("concurrency_channels_matmul.flux", "17171200\n16770000\n203998000\n203998000\n100\n33"),
    )
    for name, expected in runtime_expected:
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name)])
        ok = r.returncode == 0 and r.stdout.strip() == expected
        print(f"{'PASS' if ok else 'FAIL'} runtime {name}")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:500])
    # Auto-parallel loops must also work through collection reference parameters.
    ref_file = ROOT / "tests" / "runtime" / "concurrency_ref_params.flux"
    r = run([str(FLUXC), "run", str(ref_file), "--stats"])
    ok = (
        r.returncode == 0
        and r.stdout.strip() == "799967\n8000\n0"
        and "auto-parallel loops: 3" in r.stderr
    )
    print(f"{'PASS' if ok else 'FAIL'} runtime concurrency_ref_params.flux auto-parallel references")
    if not ok:
        failures += 1
        print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    # Concurrency runtime safety harness: channels, parallel helpers, spawn/join,
    # cancellation, shutdown, worker-creation failure and completion events.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        harness = td / "concurrency_runtime_safety"
        rb = run([
            "clang", "-O2", "-std=c11", "-DFLUX_RUNTIME_TEST", "-pthread",
            str(ROOT / "runtime" / "flux_rt.c"),
            str(ROOT / "tests" / "runtime" / "concurrency_runtime_safety.c"),
            "-o", str(harness),
        ])
        modes = ("basic", "nested", "cancel", "cancel_running", "stress",
                 "event", "worker_fail", "channel", "par_ops", "matmul")
        if rb.returncode == 0:
            for mode in modes:
                rr = run([str(harness), mode])
                ok = rr.returncode == 0 and rr.stdout.strip() == f"concurrency-runtime-{mode}-ok"
                print(f"{'PASS' if ok else 'FAIL'} concurrency runtime {mode}")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
        else:
            print("FAIL concurrency runtime harness build")
            failures += 1
            print("  ", rb.stderr[:800])
        tsan = td / "concurrency_runtime_safety_tsan"
        rb = run([
            "clang", "-O1", "-g", "-std=c11", "-DFLUX_RUNTIME_TEST", "-fsanitize=thread", "-pthread",
            str(ROOT / "runtime" / "flux_rt.c"),
            str(ROOT / "tests" / "runtime" / "concurrency_runtime_safety.c"),
            "-o", str(tsan),
        ])
        if rb.returncode == 0:
            env = dict(os.environ)
            env["TSAN_OPTIONS"] = "halt_on_error=1 second_deadlock_stack=1"
            for mode in modes:
                rr = run([str(tsan), mode], env=env)
                ok = rr.returncode == 0 and rr.stdout.strip() == f"concurrency-runtime-{mode}-ok"
                print(f"{'PASS' if ok else 'FAIL'} concurrency runtime TSAN {mode}")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
        else:
            print("SKIP concurrency runtime TSAN (thread sanitizer unavailable)")
        asan = td / "concurrency_runtime_safety_asan"
        rb = run([
            "clang", "-O1", "-g", "-std=c11", "-DFLUX_RUNTIME_TEST",
            "-fsanitize=address,undefined", "-fno-omit-frame-pointer", "-pthread",
            str(ROOT / "runtime" / "flux_rt.c"),
            str(ROOT / "tests" / "runtime" / "concurrency_runtime_safety.c"),
            "-o", str(asan),
        ])
        if rb.returncode == 0:
            env = dict(os.environ)
            env["ASAN_OPTIONS"] = "detect_leaks=0"
            for mode in modes:
                rr = run([str(asan), mode], env=env)
                ok = rr.returncode == 0 and rr.stdout.strip() == f"concurrency-runtime-{mode}-ok"
                print(f"{'PASS' if ok else 'FAIL'} concurrency runtime ASAN/UBSAN {mode}")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
        else:
            print("SKIP concurrency runtime ASAN/UBSAN (sanitizer unavailable)")
    for name, msg in (
        ("par_bounds_fail.flux", "bounds check failed"),
        ("par_matmul_len_fail.flux", "parallel matrix length mismatch"),
        ("bad_channel_handle.flux", "invalid channel handle"),
        ("bad_channel_closed.flux", "invalid or closed channel handle"),
        ("bad_channel_closed_buffered.flux", "invalid or closed channel handle"),
    ):
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name)])
        ok = r.returncode != 0 and msg in r.stderr
        print(f"{'PASS' if ok else 'FAIL'} runtime-fail {name}: {r.stderr.strip().splitlines()[-1] if r.stderr.strip() else 'no diagnostic'}")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    # Bounds-check elimination must actually remove proven checks while keeping
    # the checked fallback when its guard can be false.
    for name, _expected in (("bce_loop.flux", "10\n13\n16\n19\n22\n10\n20\n30\n40"), ("bce_offsets.flux", "35\n65\n110\n245\n575")):
        r = run([str(FLUXC), "run", str(ROOT / "examples" / name), "--stats"])
        ok = (
            r.returncode == 0
            and r.stdout.strip() == _expected
            and "bounds checks removed in loop fast paths:" in r.stderr
        )
        print(f"{'PASS' if ok else 'FAIL'} optimiser {name} removes proven checks")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    # Loops whose length changes inside the loop, or whose values are live out
    # without a phi, must keep all checks (no fast-path line in --stats).
    for name, expected in (("bce_length_mutated.flux", "45"), ("bce_live_out.flux", "7")):
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name), "--stats"])
        ok = (
            r.returncode == 0
            and r.stdout.strip() == expected
            and "bounds checks removed" not in r.stderr
        )
        print(f"{'PASS' if ok else 'FAIL'} optimiser {name} keeps checks")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    for name in ("bce_guard_false.flux", "bce_offset_guard_false.flux", "bce_overflow_guard_false.flux"):
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name)])
        ok = r.returncode != 0 and "bounds check failed" in r.stderr and r.stdout.strip() == ""
        print(f"{'PASS' if ok else 'FAIL'} runtime-fail {name}: {r.stderr.strip().splitlines()[-1] if r.stderr.strip() else 'no diagnostic'}")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    # LLVM declarations must keep runtime attributes only for the matching ABI;
    # a user extern that reuses a runtime name gets a plain declaration.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        attr_src = td / "attrs.flux"
        attr_src.write_text(
            "fn main() -> i32 {\n"
            "    let mut v = vec_with_capacity::<i64>(4);\n"
            "    v.push(7);\n"
            "    println(v[0]);\n"
            "    return 0;\n"
            "}\n"
        )
        r = run([str(FLUXC), "build", str(attr_src), "--emit-llvm", "-o", str(td / "attrs_bin")])
        needed = [
            "declare noalias ptr @__flux_vec_alloc(i64, i64, i64) nounwind",
            "declare void @__flux_vec_push_grow(ptr nocapture, ptr nocapture, i64, i64, ptr nocapture, i64, i64) nounwind",
            "declare void @__flux_free(ptr nocapture) nounwind",
            "declare void @__flux_bounds_fail(i64, i64) noreturn cold nounwind",
        ]
        ok = r.returncode == 0 and all(decl in r.stdout for decl in needed)
        print(f"{'PASS' if ok else 'FAIL'} LLVM runtime declaration attributes")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stderr:", r.stderr[:500])
        coll_src = td / "collision.flux"
        coll_src.write_text(
            'extern "C" fn __flux_vec_alloc(a: i64) -> i64;\n'
            "fn main() -> i32 {\n"
            "    let x = unsafe { __flux_vec_alloc(4) };\n"
            "    println(x);\n"
            "    return 0;\n"
            "}\n"
        )
        r = run([str(FLUXC), "build", str(coll_src), "--emit-llvm", "-o", str(td / "coll_bin")])
        lines = [line.strip() for line in r.stdout.splitlines()]
        ok = (
            r.returncode == 0
            and "declare i64 @__flux_vec_alloc(i64)" in lines
            and not any("noalias" in line and "@__flux_vec_alloc" in line for line in lines)
            and not any(line.endswith("@__flux_vec_alloc(i64) nounwind") for line in lines)
        )
        print(f"{'PASS' if ok else 'FAIL'} LLVM extern signature collision keeps plain declaration")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stderr:", r.stderr[:500], "lines:", [l for l in lines if "__flux_vec_alloc" in l])
    # Allocator scribbling catches use-after-free in move/drop/push alias paths.
    if sys.platform == "darwin":
        with tempfile.TemporaryDirectory() as td:
            td = Path(td)
            for rel, expected in (
                ("examples/vec_push_alias.flux", "3\n1\n2"),
                ("examples/vec_growth.flux", "135\n20\n2470"),
                ("examples/owned_array.flux", "hello\nworld\n5\nbeta\n4"),
                ("examples/string_growth.flux", "23\nababababababababababXYZ"),
                ("examples/vec_nested_grow.flux", "20\n1980"),
                ("tests/runtime/repeated_spawn.flux", "40000"),
            ):
                name = Path(rel).name
                exe = td / (Path(name).stem + "_scribble")
                rb = run([str(FLUXC), "build", str(ROOT / rel), "-o", str(exe)])
                ok = False
                if rb.returncode == 0:
                    env = dict(os.environ)
                    env["MallocScribble"] = "1"
                    env["MallocPreScribble"] = "1"
                    rr = run([str(exe)], env=env)
                    ok = rr.returncode == 0 and rr.stdout.strip() == expected
                    err = rr.stderr[:500]
                else:
                    err = rb.stderr[:500]
                print(f"{'PASS' if ok else 'FAIL'} MallocScribble {name}")
                if not ok:
                    failures += 1
                    print("  ", err)
    else:
        print("SKIP MallocScribble tests (libmalloc is macOS-only)")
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
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "gpu_reuse.flux")])
        ok = r.returncode == 0 and r.stdout.strip() == "1560"
        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_reuse.flux")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "gpu_kernel_features.flux")])
        expected_features = "64\n164\n264\n364\n101\n20\n44\n3\n3\n3\n0\n0\n64\n5\n3\n1"
        ok = r.returncode == 0 and r.stdout.strip() == expected_features
        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_kernel_features.flux")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "gpu_div_guard_order.flux")])
        expected_div = "5\n7\n5\n7\n5\n7\n5\n7\n5\n7\n5\n5\n7\n7\n7"
        ok = r.returncode == 0 and r.stdout.strip() == expected_div
        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_div_guard_order.flux")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        with tempfile.TemporaryDirectory() as td:
            exe = Path(td) / "gpu_runtime_safety"
            rb = run([
                "clang", "-O2", "-fobjc-arc", "-Wno-deprecated-declarations",
                "-framework", "Foundation", "-framework", "Metal", "-lobjc",
                str(ROOT / "tests" / "runtime" / "gpu_runtime_safety.m"),
                str(ROOT / "runtime" / "flux_metal.m"), "-o", str(exe),
            ])
            ok = rb.returncode == 0 and exe.exists()
            if ok:
                rr = run([str(exe), "normal"])
                ok = rr.returncode == 0 and rr.stdout.strip() == "gpu-runtime-safety-ok"
                err = rr.stderr[:800]
            else:
                err = rb.stderr[:800]
            print(f"{'PASS' if ok else 'FAIL'} runtime gpu_runtime_safety cache/reuse")
            if not ok:
                failures += 1
                print("  ", err)
            if exe.exists():
                for mode in ("stale", "stale_after_reuse"):
                    rr = run([str(exe), mode])
                    ok = rr.returncode == 1 and "invalid GPU buffer handle in free" in rr.stderr
                    print(f"{'PASS' if ok else 'FAIL'} runtime gpu_runtime_safety {mode}")
                    if not ok:
                        failures += 1
                        print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
                for mode, msg in (
                    ("alloc_overflow", "GPU allocation size overflow"),
                    ("launch_invalid_handle", "invalid GPU buffer handle in launch"),
                    ("launch_bad_grid", "invalid GPU launch grid or threadgroup size"),
                    ("launch_bad_group", "GPU threadgroup size exceeds device limit"),
                    ("launch_stale", "invalid GPU buffer handle in launch"),
                ):
                    rr = run([str(exe), mode])
                    ok = rr.returncode == 1 and msg in rr.stderr
                    print(f"{'PASS' if ok else 'FAIL'} runtime gpu_runtime_safety {mode}")
                    if not ok:
                        failures += 1
                        print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
                rr = run([str(exe), "launch_valid"])
                ok = rr.returncode == 0 and rr.stdout.strip() == "gpu-launch-safety-ok"
                print(f"{'PASS' if ok else 'FAIL'} runtime gpu_runtime_safety launch_valid")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
                rr = run([str(exe), "churn"])
                ok = rr.returncode == 0 and rr.stdout.strip() == "gpu-churn-safety-ok"
                print(f"{'PASS' if ok else 'FAIL'} runtime gpu_runtime_safety churn")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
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
