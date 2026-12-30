#!/usr/bin/env python3
"""Run FLUX example programs and compile-fail safety tests."""
import json
import os
import platform
import re
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_FLUXC = ROOT / "target" / "release" / "fluxc"
FLUXC = Path(os.environ.get("FLUXC", str(DEFAULT_FLUXC if DEFAULT_FLUXC.exists() else ROOT / "target" / "debug" / "fluxc")))
ASYNC_EXPECTED = "42\n40\n91\n720\ntrue\n5\n10\n99\n3\n7\n42\n45\n10100\n21\n16\n101\n5"
ASYNC_OWNED_EXPECTED = "owned\nkeep\nitem\n5\n9\n5\n110\nmsg\n18\n16\n7\n51\nnested\nspawned\n11\nspawngen\n123\nsecond"
OPTION_RESULT_EXPECTED = "7\n0\n2\n5\n3\n1\n3\n7\n6\n3\n10\n6\n-1\n0\n14\n13\n11\n6\n8\n9\n-1\n6\n-3\n5\n0\n1\n0\n3\n9\n10\n10\n3\n105\n3\n12\n3\n12\n9\n5\n3\n7\n0\n0\n6\n0\n6\n0\n6\n0\n6\n19\n11\n19\n11\n19\n11\n19\n11\n6\n0\n5\n6\n9\n7\n6"
OWNED_COLLECTIONS_EXPECTED = "200\nnew-0\nval-2\nval-398\nfallback\ntrue\nnew-42\ngone\n199\n199\n0\n1284\n80\n80\n160\n34760\n3\n1\n99\n2\n2\n2\n7\n2\n2\n2\nmap-scope-dropped\nalpha2\n32\nbeta\n3\n1\nalpha2\n30\n3\n98\n60\n125\n35\nf19\ns59\nf19\nf0\ns45\ns59\nf18-clone\nf18\n35\n45\n0\n35\ns59\n80\nf39\nb39\n220\n30\n3\n99\n2\n5\n10\n30\n29\n58\n1\n77\n0\n2\ntwo\n12\none\n1\n2\ntwo\n2\none\n3\nfront\ntwo\nempty\n3\n0\n10\n100\nl99\nl98\n180\nl39-copy\nl39\n40\n0\n3\n70\nr0\n90\n3\n55\n2\n90\n89\n189\n0\n1\n2\nl-two\n12\n2\nl-one\nl-one\n3\n0\n10\n1\n1\nscope-dropped"
IO_EXPECTED = """Point { x: 3, y: -4 }!
Point { x: 3, y: -4 }
Point { x: 1, y: 2 }
Empty {}
Profile { name: Ada, score: 7, active: true }
Profile { name: Ada, score: 8, active: true }
Shape::Empty
Shape::Circle(5)
Shape::Rect { w: 3, h: 4 }
Shape::Line(Point { x: 1, y: 1 }, Point { x: 2, y: 2 })
Shape::Note { text: hi, weight: 1.5 }
Shape::Note { text: keep, weight: -2 }
Shape::Note { text: keep, weight: -2 }
Color::Green
FLUX: 2+3=5, {x}, true
1 -2 3 2.5 0.25
Point { x: 3, y: -4 }
Shape::Rect { w: 1, h: 2 }
plain
{}
dyn: ok / 9
dyn: {} / {}
0
4
true
alpha
two words
0
[alpha][two words]
hello file
second	line
22
overwritten
0
3
true
hello env
hello env
fallback
false
0
true
0
true
created
true
false
false
42
-9223372036854775808
17
18446744073709551615
0
-2.5
125
1.5
123
123"""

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

DIFF_EXAMPLES = list(EXAMPLES.keys()) + [
    "optim_sccp.flux",
    "optim_dse.flux",
    "optim_gvn.flux",
    "optim_licm_strength.flux",
    "optim_specialize.flux",
    "optim_loop_param.flux",
    "optim_nested_generics_borrow.flux",
    "optim_cfg_casts.flux",
    "optim_vector.flux",
    "optim_float_signed_zero.flux",
    "optim_branch_thread.flux",
    "optim_comptime_memo.flux",
]


def run(cmd, env=None):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=120, env=env)


def msl_braced_block(text, open_brace):
    """Return the body inside the brace at open_brace, tracking nested braces."""
    if open_brace < 0 or open_brace >= len(text) or text[open_brace] != "{":
        raise ValueError("opening brace not found")
    depth = 0
    for i in range(open_brace, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[open_brace + 1:i]
    raise ValueError("unbalanced braces")


def msl_kernel(msl, index):
    """Extract the body of kernel flux_kernel_<index> regardless of spacing."""
    m = re.search(rf"\bkernel\s+void\s+flux_kernel_{index}\s*\(", msl)
    if not m:
        raise ValueError(f"kernel {index} not found")
    return msl_braced_block(msl, msl.find("{", m.end()))


def clean_gpu_env():
    env = dict(os.environ)
    for key in (
        "FLUX_GPU_BACKEND", "FLUX_DISABLE_GPU", "FLUX_VULKAN_LIB", "FLUX_VULKAN_PIPELINE_CACHE",
        "FLUX_CUDA_DRIVER_LIB", "FLUX_NVRTC_LIB", "FLUX_HIP_LIB", "FLUX_HIPRTC_LIB",
    ):
        env.pop(key, None)
    return env


def overhead_heavy_gpu_profile(profile, td, filename):
    """Copy a profile and ensure GPU sync/submission overhead dominates kernel time."""
    tuned = json.loads(json.dumps(profile))
    gpu = tuned.setdefault("gpu", {})
    kernel = gpu.get("kernel_gpu_ns", 0)
    if kernel <= 0:
        kernel = 1000
        gpu["kernel_gpu_ns"] = kernel
    other = sum(gpu.get(k, 0) for k in ("encode_ns", "submit_ns", "upload_ns", "download_ns"))
    required_sync = max(kernel // 2 + 1, kernel + 1 - other)
    if gpu.get("sync_delay_ns", 0) < required_sync:
        gpu["sync_delay_ns"] = required_sync
    path = td / filename
    path.write_text(json.dumps(tuned))
    return path


def run_backend_program(td, rel, backend, expected, env, expect_fail_msg=None):
    exe = td / (backend + "_" + Path(rel).stem)
    rb = run([str(FLUXC), "build", str(ROOT / rel), "-o", str(exe), "--gpu-backend", backend], env=env)
    if rb.returncode != 0:
        return False, f"build failed: {rb.stderr[:500]}"
    rr = run([str(exe)], env=env)
    if expect_fail_msg is not None:
        ok = (
            rr.returncode != 0
            and expect_fail_msg in rr.stderr
            and "after" not in rr.stdout
            and "no gpu" not in rr.stdout
        )
    else:
        ok = rr.returncode == 0 and rr.stdout.strip() == expected
    return ok, f"rc={rr.returncode} stdout={rr.stdout[:300]!r} stderr={rr.stderr[:500]!r}"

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
    # Optimizer differential checks: every optimization level (debug -O0
    # through aggressive -O3) must produce the same result.
    for name in DIFF_EXAMPLES:
        path = (ROOT / "examples" / name) if (ROOT / "examples" / name).exists() else (ROOT / "tests" / "runtime" / name)
        outs = {}
        for opt in ("0", "1", "2", "3"):
            r = run([str(FLUXC), "run", str(path), "--opt", opt])
            outs[opt] = (r.returncode, r.stdout.strip())
        ok = len(set(outs.values())) == 1 and outs["0"][0] == 0
        print(f"{'PASS' if ok else 'FAIL'} opt0-vs-opt1-vs-opt2-vs-opt3 {name}")
        if not ok:
            failures += 1
            print("  ", outs)
    # Optimizer regression checks: each pass must run, keep exact results, and
    # report its work through --stats.
    optimizer_cases = (
        ("optim_sccp.flux", "12", ("SCCP constants propagated:",)),
        ("optim_dse.flux", "63", ("dead stores removed:", "GVN/CSE:")),
        ("optim_gvn.flux", "81\n29", ("GVN/CSE:",)),
        ("optim_licm_strength.flux", "37131", ("LICM hoisted instructions:", "strength reduction:")),
        ("optim_specialize.flux", "395", ("functions specialised:", "unused functions removed:", "specialised call sites:")),
        ("optim_loop_param.flux", "511388\n627243\n0", ()),
        ("optim_nested_generics_borrow.flux", "32\n0\n-2\n2", ("CFG simplifications:", "GVN/CSE:", "inlined calls:")),
        ("optim_cfg_casts.flux", "33", ("CFG simplifications:", "redundant casts removed:", "functions specialised:")),
        ("optim_float_signed_zero.flux", "-1\n1", ()),
        ("optim_branch_thread.flux", "8\n13", ("redundant branches removed:",)),
        ("optim_comptime_memo.flux", "9227465", ()),
    )
    for name, expected, needed_stats in optimizer_cases:
        path = ROOT / "tests" / "runtime" / name
        r = run([str(FLUXC), "run", str(path), "--opt", "2", "--stats"])
        ok = r.returncode == 0 and r.stdout.strip() == expected and all(k in r.stderr for k in needed_stats)
        print(f"{'PASS' if ok else 'FAIL'} optimizer regression {name}")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    # Release codegen must vectorise a simple numeric reduction loop on hosts
    # with SIMD support, while keeping the same result as -O0.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        exe = td / "vector_bin"
        r = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "optim_vector.flux"), "--opt", "2", "-o", str(exe)])
        rr = run([str(exe)]) if r.returncode == 0 else None
        dis = None
        if exe.exists():
            if sys.platform == "darwin":
                dis = run(["otool", "-tV", str(exe)])
            else:
                dis = run(["objdump", "-d", str(exe)])
        vec_count = 0
        if dis is not None and dis.returncode == 0:
            pat = re.compile(r"\b(v\d+|q\d+|z\d+|add\.2d|fadd\.2d|xmm\d+|ymm\d+|zmm\d+|vpadd|paddq)\b")
            vec_count = sum(1 for line in dis.stdout.splitlines() if pat.search(line))
        arch = platform.machine().lower()
        simd_host = arch in ("arm64", "aarch64", "x86_64", "amd64")
        have_disasm = dis is not None and dis.returncode == 0
        ok = (
            r.returncode == 0 and rr is not None and rr.returncode == 0
            and rr.stdout.strip() == "98176"
            and (not simd_host or not have_disasm or vec_count > 0)
        )
        print(f"{'PASS' if ok else 'FAIL'} SIMD vector codegen (vector instructions: {vec_count})")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", getattr(rr, 'stdout', None), "stderr:", r.stderr[:500])
            if dis is not None:
                print("  disasm rc:", dis.returncode, "stderr:", dis.stderr[:300])
                print("  disasm head:", " | ".join(dis.stdout.splitlines()[:25])[:1000])
    # Incremental build cache: identical builds reuse the cached binary, and a
    # source change must miss the cache and produce the new result.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        cache_src = td / "cached.flux"
        cache_env = dict(os.environ)
        cache_env["FLUXC_CACHE_DIR"] = str(td / "cache")
        cache_src.write_text("fn main() -> i32 { println(41); return 0; }\n")
        b1 = run([str(FLUXC), "build", str(cache_src), "-o", str(td / "one")], env=cache_env)
        b2 = run([str(FLUXC), "build", str(cache_src), "-o", str(td / "two")], env=cache_env)
        r1 = run([str(td / "one")]) if b1.returncode == 0 else None
        r2 = run([str(td / "two")]) if b2.returncode == 0 else None
        entries = list((td / "cache").glob("*.bin")) if (td / "cache").exists() else []
        cache_src.write_text("fn main() -> i32 { println(42); return 0; }\n")
        b3 = run([str(FLUXC), "build", str(cache_src), "-o", str(td / "three")], env=cache_env)
        r3 = run([str(td / "three")]) if b3.returncode == 0 else None
        entries3 = list((td / "cache").glob("*.bin")) if (td / "cache").exists() else []
        ir1 = run([str(FLUXC), "build", str(cache_src), "--emit-llvm", "-o", str(td / "ir_a")], env=cache_env)
        ir2 = run([str(FLUXC), "build", str(cache_src), "--emit-llvm", "-o", str(td / "ir_b")], env=cache_env)
        ok = (
            b1.returncode == 0 and b2.returncode == 0 and b3.returncode == 0
            and r1 is not None and r1.stdout.strip() == "41"
            and r2 is not None and r2.stdout.strip() == "41"
            and r3 is not None and r3.stdout.strip() == "42"
            and len(entries) == 1 and len(entries3) == 2
            and ir1.returncode == 0 and ir2.returncode == 0 and ir1.stdout == ir2.stdout
        )
        print(f"{'PASS' if ok else 'FAIL'} incremental build cache, invalidation and deterministic IR")
        if not ok:
            failures += 1
            print("  builds:", [b1.returncode, b2.returncode, b3.returncode], "outputs:", [getattr(r, 'stdout', None) for r in (r1, r2, r3)], "cache:", len(entries), len(entries3), "\n  stderr:", b1.stderr[:400], b2.stderr[:400], b3.stderr[:400])
    # CPU-only runtime checks.
    runtime_expected = (
        ("language_enums_match.flux", "2\n12\n12\n0\n14\n3\n10\n30\n12\n12\n4\n8\n0\n-1\n4\n2\n10\n20"),
        ("language_option_result.flux", OPTION_RESULT_EXPECTED),
        ("language_methods_traits.flux", "10\n20\n4\n7\n1\n8\n16\n8\n42\n9\n4\n4\n22"),
        ("language_enum_methods.flux", "12\n12\n0\n-1\nfalse\n105\n10"),
        ("language_method_specialization.flux", "3\n3\n9\n0\n3\n7\n2\n3"),
        ("language_modules/main.flux", "12\n36\n7\n42\n36\n2\n15\n2\n22\n1\n5\n4\n6"),
        ("language_module_visibility/main.flux", "3\n9\n7\n107\n12\n1019\n18\n36\n2"),
        ("language_nll.flux", "2\n20\n5\n8\n13\n12\n13\n6\n6\n0\n8\n6\n5\n9\n4\n3\n5\n5\n2\n6\n2\n2\n2\n3\n42\n2\n2\n7"),
        ("language_closures.flux", "25\n5\n11\n11\n27\n5\n12\n-1\n21\n22\n9\n123\n8\n10\n47\n30\n3\n2\n16\n5\n30\n6\n2"),
        ("language_async.flux", ASYNC_EXPECTED),
        ("nested_spawn.flux", "42"),
        ("repeated_spawn.flux", "40000"),
        ("concurrency_features.flux", "799967\n799967\n8\n8\n10\n18\n111\n15\n19\n199990\n199990\n8\n295\n42\n83\n50"),
        ("par_repeat_loops.flux", "true\ntrue\ntrue\ntrue\ntrue\n1499975\n7\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue"),
        ("concurrency_channels_matmul.flux", "17171200\n16770000\n203998000\n203998000\n100\n33"),
        ("stdlib_collections.flux", "251\ntrue\n84\n167\ntrue\n0\ntrue\n137\n9316\n102476\n137\n137\n0\ntrue\n38\n-1\n2\n2\n4\n4\n3\n98\n2\nscope-dropped\n3\n3\n-1\ntrue\n2\n0\n2\n2\nuno\ntwo\nnone\ntwo\nnone\n1\n2\n30\n20\ntrue\n20\nfalse\n2\ntrue\ntrue\ntrue\nfalse\n1\n181\n16290\n90\ntrue\ntrue\ntrue\n50\n119\n49\n100\n20\n190\n50\n119\n100\n20\n49\n925\n25\ntrue\n42\n43\n44\n45\n9\n9\n27\n20\n190\n27\n20\n109\n1521\n777\n8\n-50\ntrue\n73\n123\n124\n-1.25\n-1.25\n0\n3.5\n1\n9223372036854775808\n18446744073709551615\n150\n149\n148\n8760\n70\n69\n68\n5\n6\n0\n79\n80\ntrue\na\nc\nb\n!\n0\n300\n0\n7\n249\n45\n257\n0\n257\ntrue"),
        ("stdlib_owned_collections.flux", OWNED_COLLECTIONS_EXPECTED),
        ("stdlib_algorithms.flux", "true\n-8\n-2\n17\n7\n1\n2\n3\n9\n1\n2\n9\n0\n1\n42\n18446744073709551615\n-100\n-1\n7\n2\n2\n9\n-2\n-0\n3.5\n-1\n0\n-0\n2\n4\nNaN\ntrue\n-3\ntrue\n-2.5\n1.5\ntrue\n-48\n48\n0\n5\n3\n-1\n-1\n-1\n-1\ntrue\n2\n-1\ntrue\n5\n5\n1\n2\n3\n1\n5\n0\n1\n4\n4\ntrue\ntrue\ntrue\n10\n90\n80\n8\n999\n9\n888\n999\n0\n10\n10\n7\n3\n30\n3\ntrue\ntrue\n-7\n5\ntrue\ntrue\ntrue\ntrue\n11\nhello world\n0\ntrue\ntrue\n1\ntrue\nx\n9\n49\n57\n3421780262\n0\n0\n0\n10\n3\n97\n4\n98\n20\ntrue\n6\n255\n255\n90\n600\ntrue\n2840928002\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue"),
        ("stdlib_numeric.flux", "36\n4.5\n5.25\n2.29128784747792\n1\n8\n120\n7.5\n6\n42.5\n42.5\n0\n0\n42.5\n42.5\n2.75\n0.6875\n-2.5\n4\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n24994.75\n62497.375\ntrue\n68744.53125\n-1.5\n2.5\n175000\n175000\ntrue\n175000\n175000\ntrue\n875000\n36\n120\n1\n8\ntrue\n5.25\n7\n5.5\n-10\ntrue\n2.28125\n1.6875\ntrue\n5.25\n7"),
        ("stdlib_par_determinism.flux", "24994.75\n68744.53125\n-1.5\n2.5\n12498.625\n16014.20703125"),
        ("stdlib_numeric_accuracy.flux", "1e+308\n0\n-1e+308\n1\n1\ntrue\ninf"),
        ("io_print_names.flux", "geo::Rect { w: 2, h: 3 }\ngeo::Rect { w: 2, h: 3 }\ngeo::Shape::Pair(1, 4)\ngeo::Shape::Pair(1, 4)\nBox<geo::Rect> { value: geo::Rect { w: 2, h: 3 } }\nBox<geo::Rect> { value: geo::Rect { w: 2, h: 3 } }\nBox<i64> { value: 9 }\nWrap<geo::Rect>::One(geo::Rect { w: 2, h: 3 })\nWrap<Box<i64>>::One(Box<i64> { value: 9 })\nBox<Wrap<geo::Rect>> { value: Wrap<geo::Rect>::One(geo::Rect { w: 2, h: 3 }) }\nBox<Wrap<geo::Rect>> { value: Wrap<geo::Rect>::One(geo::Rect { w: 2, h: 3 }) }"),
    )
    for name, expected in runtime_expected:
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name)])
        ok = r.returncode == 0 and r.stdout.strip() == expected
        print(f"{'PASS' if ok else 'FAIL'} runtime {name}")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:500])
    # File I/O, CLI arguments, environment variables, formatting, parsing and
    # struct/enum printing run with a temporary directory and controlled args.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        env = dict(os.environ)
        env["FLUX_TEST_DIR"] = str(td)
        env["FLUX_TEST_GREETING"] = "hello env"
        env["FLUX_TEST_EMPTY"] = ""
        env.pop("FLUX_TEST_MISSING", None)
        env.pop("FLUX_TEST_MADE", None)
        r = run(
            [str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "language_io.flux"),
             "--", "alpha", "two words", ""],
            env=env,
        )
        sample = (td / "sample.txt").read_bytes() if (td / "sample.txt").exists() else b""
        empty_ok = (td / "empty.txt").exists() and (td / "empty.txt").read_bytes() == b""
        binary_ok = (td / "bin.dat").exists() and (td / "bin.dat").read_bytes() == b"a\0b"
        ok = (
            r.returncode == 0
            and r.stdout.strip() == IO_EXPECTED
            and sample == b"overwritten"
            and empty_ok
            and binary_ok
        )
        print(f"{'PASS' if ok else 'FAIL'} runtime language_io.flux (files, args, env, format, parse, printing)")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800],
                  "sample:", sample, "empty_ok:", empty_ok, "binary_ok:", binary_ok)
        no_args = td / "no_args.flux"
        no_args.write_text("fn main() -> i32 { let all = args(); println(all.len()); return 0; }\n")
        env.pop("FLUX_IO_ARG_ORDER_SHOULD_NOT_EXIST-CHANGED-LONG-NAME", None)
        env.pop("FLUX_IO_ARG_ORDER_SET", None)
        env.pop("FLUX_IO_ARG_ORDER_SET-CHANGED", None)
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "io_arg_order.flux")], env=env)
        ok = r.returncode == 0 and r.stdout.strip() == "first-second\n[42]\nfallback\ntrue\nvalue\nfalse\npayload"
        print(f"{'PASS' if ok else 'FAIL'} runtime file/env/format text arguments stay valid across later side effects")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        r = run([str(FLUXC), "run", str(no_args)])
        ok = r.returncode == 0 and r.stdout.strip() == "1"
        print(f"{'PASS' if ok else 'FAIL'} runtime args() includes the program name when no arguments are passed")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
    # Parallel reductions must be identical for every worker count, including
    # the sequential fallback path used with one worker.
    par_file = ROOT / "tests" / "runtime" / "stdlib_par_determinism.flux"
    par_expected = "24994.75\n68744.53125\n-1.5\n2.5\n12498.625\n16014.20703125"
    par_ok = True
    par_details = []
    for workers in ("1", "2", "4", "8"):
        env = dict(os.environ)
        env["FLUX_THREADS"] = workers
        r = run([str(FLUXC), "run", str(par_file)], env=env)
        if r.returncode != 0 or r.stdout.strip() != par_expected:
            par_ok = False
            par_details.append((workers, r.returncode, r.stdout[:200], r.stderr[:300]))
    print(f"{'PASS' if par_ok else 'FAIL'} runtime stdlib parallel reductions deterministic across worker counts")
    if not par_ok:
        failures += 1
        print("  ", par_details)
    # Async/await tasks, including nested awaits, must give identical results
    # with one worker (inline helping) and with several workers.
    async_file = ROOT / "tests" / "runtime" / "language_async.flux"
    async_ok = True
    async_details = []
    for workers in ("1", "2", "4", "8"):
        env = dict(os.environ)
        env["FLUX_THREADS"] = workers
        r = run([str(FLUXC), "run", str(async_file)], env=env)
        if r.returncode != 0 or r.stdout.strip() != ASYNC_EXPECTED:
            async_ok = False
            async_details.append((workers, r.returncode, r.stdout[:200], r.stderr[:300]))
    print(f"{'PASS' if async_ok else 'FAIL'} runtime async/await deterministic across worker counts")
    if not async_ok:
        failures += 1
        print("  ", async_details)
    # Owned task payloads/results, async methods, generic async functions and
    # Task destructors must also be identical across worker counts.
    async_owned_file = ROOT / "tests" / "runtime" / "language_async_owned.flux"
    async_owned_ok = True
    async_owned_details = []
    for workers in ("1", "2", "4", "8"):
        env = dict(os.environ)
        env["FLUX_THREADS"] = workers
        r = run([str(FLUXC), "run", str(async_owned_file)], env=env)
        if r.returncode != 0 or r.stdout.strip() != ASYNC_OWNED_EXPECTED:
            async_owned_ok = False
            async_owned_details.append((workers, r.returncode, r.stdout[:300], r.stderr[:300]))
    print(f"{'PASS' if async_owned_ok else 'FAIL'} runtime async owned payloads/methods/generics deterministic across worker counts")
    if not async_owned_ok:
        failures += 1
        print("  ", async_owned_details)
    # Standard Option/Result, ? and async ? results must be deterministic across
    # worker counts.
    option_result_file = ROOT / "tests" / "runtime" / "language_option_result.flux"
    option_result_ok = True
    option_result_details = []
    for workers in ("1", "2", "4", "8"):
        env = dict(os.environ)
        env["FLUX_THREADS"] = workers
        r = run([str(FLUXC), "run", str(option_result_file)], env=env)
        if r.returncode != 0 or r.stdout.strip() != OPTION_RESULT_EXPECTED:
            option_result_ok = False
            option_result_details.append((workers, r.returncode, r.stdout[:300], r.stderr[:300]))
    print(f"{'PASS' if option_result_ok else 'FAIL'} runtime Option/Result and '?' deterministic across worker counts")
    if not option_result_ok:
        failures += 1
        print("  ", option_result_details)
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
    # Repeated parallel-loop fusion must emit the repeat runtime calls only for
    # recognised shapes; non-matching outer loops must keep normal lowering.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        fused = td / "repeat_fused.flux"
        fused.write_text(
            "fn main() -> i32 {\n"
            "    let n: usize = 128;\n"
            "    let mut a = vec_with_capacity::<i64>(n);\n"
            "    let mut i: usize = 0;\n"
            "    while i < n { a.push(1); i += 1; }\n"
            "    for pass in 0..3 {\n"
            "        let _ = pass;\n"
            "        for j in 0..n { a[j] += 1; }\n"
            "    }\n"
            "    let mut total: i64 = 0;\n"
            "    for rep in 0..2 {\n"
            "        let _ = rep;\n"
            "        let mut s: i64 = 0;\n"
            "        for j in 0..n { s += a[j]; }\n"
            "        total += s;\n"
            "    }\n"
            "    println(total);\n"
            "    return 0;\n"
            "}\n"
        )
        r = run([str(FLUXC), "build", str(fused), "--emit-llvm", "-o", str(td / "fused_bin")])
        lines = r.stdout.splitlines()
        fused_ok = (
            r.returncode == 0
            and any("call " in line and "@__flux_par_map_repeat(" in line for line in lines)
            and any("call " in line and "@__flux_par_sum_range_repeat(" in line for line in lines)
        )
        fallback = td / "repeat_fallback.flux"
        fallback.write_text(
            "fn main() -> i32 {\n"
            "    let n: usize = 128;\n"
            "    let mut a = vec_with_capacity::<i64>(n);\n"
            "    let mut w = vec_with_capacity::<usize>(n);\n"
            "    let mut i: usize = 0;\n"
            "    while i < n { a.push(1); w.push(1); i += 1; }\n"
            "    let mut side: i64 = 0;\n"
            "    for pass in 0..2 {\n"
            "        let _ = pass;\n"
            "        side += 1;\n"
            "        for j in 0..n { a[j] += 1; }\n"
            "    }\n"
            "    let mut dyn_total: usize = 5;\n"
            "    for rep in 0..3 {\n"
            "        let _ = rep;\n"
            "        let mut s: usize = 0;\n"
            "        for j in 0..dyn_total { s += w[j]; }\n"
            "        dyn_total += s;\n"
            "    }\n"
            "    println(side);\n"
            "    println(dyn_total);\n"
            "    return 0;\n"
            "}\n"
        )
        rf = run([str(FLUXC), "build", str(fallback), "--emit-llvm", "-o", str(td / "fallback_bin")])
        fallback_ok = (
            rf.returncode == 0
            and "@__flux_par_map_repeat" not in rf.stdout
            and "@__flux_par_sum_range_repeat" not in rf.stdout
        )
        ok = fused_ok and fallback_ok
        print(f"{'PASS' if ok else 'FAIL'} LLVM repeated parallel-loop fusion emission and fallback")
        if not ok:
            failures += 1
            print("  fused_rc:", r.returncode, "fallback_rc:", rf.returncode,
                  "fused_calls:", [line.strip() for line in lines if "_repeat" in line],
                  "fallback_errors:", rf.stderr[:400])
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
        modes = ("basic", "nested", "cancel", "cancel_running", "task_drop", "stress",
                 "event", "worker_fail", "channel", "par_ops", "par_fallback", "matmul")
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
    # Part 8 standard library runtime harness: model-checked randomised
    # operations, ownership/leak checks, allocation-failure injection,
    # allocator sanitizers and concurrent independent collections/reductions.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        harness = td / "stdlib_runtime_safety"
        common = [
            "clang", "-O2", "-std=c11", "-DFLUX_RUNTIME_TEST", "-pthread",
            str(ROOT / "runtime" / "flux_rt.c"),
            str(ROOT / "runtime" / "flux_std.c"),
            str(ROOT / "tests" / "runtime" / "stdlib_runtime_safety.c"),
            "-o", str(harness), "-lm",
        ]
        rb = run(common)
        modes = ("basic", "alloc", "threads")
        if rb.returncode == 0:
            for mode in modes:
                rr = run([str(harness), mode])
                ok = rr.returncode == 0 and rr.stdout.strip() == f"stdlib-runtime-{mode}-ok"
                print(f"{'PASS' if ok else 'FAIL'} stdlib runtime {mode}")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
        else:
            print("FAIL stdlib runtime harness build")
            failures += 1
            print("  ", rb.stderr[:800])
        asan = td / "stdlib_runtime_safety_asan"
        rb = run([
            "clang", "-O1", "-g", "-std=c11", "-DFLUX_RUNTIME_TEST",
            "-fsanitize=address,undefined", "-fno-omit-frame-pointer", "-pthread",
            str(ROOT / "runtime" / "flux_rt.c"),
            str(ROOT / "runtime" / "flux_std.c"),
            str(ROOT / "tests" / "runtime" / "stdlib_runtime_safety.c"),
            "-o", str(asan), "-lm",
        ])
        if rb.returncode == 0:
            env = dict(os.environ)
            env["ASAN_OPTIONS"] = "detect_leaks=0"
            for mode in modes:
                rr = run([str(asan), mode], env=env)
                ok = rr.returncode == 0 and rr.stdout.strip() == f"stdlib-runtime-{mode}-ok"
                print(f"{'PASS' if ok else 'FAIL'} stdlib runtime ASAN/UBSAN {mode}")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
        else:
            print("SKIP stdlib runtime ASAN/UBSAN (sanitizer unavailable)")
        tsan = td / "stdlib_runtime_safety_tsan"
        rb = run([
            "clang", "-O1", "-g", "-std=c11", "-DFLUX_RUNTIME_TEST",
            "-fsanitize=thread", "-pthread",
            str(ROOT / "runtime" / "flux_rt.c"),
            str(ROOT / "runtime" / "flux_std.c"),
            str(ROOT / "tests" / "runtime" / "stdlib_runtime_safety.c"),
            "-o", str(tsan), "-lm",
        ])
        if rb.returncode == 0:
            env = dict(os.environ)
            env["TSAN_OPTIONS"] = "halt_on_error=1 second_deadlock_stack=1"
            for mode in modes:
                rr = run([str(tsan), mode], env=env)
                ok = rr.returncode == 0 and rr.stdout.strip() == f"stdlib-runtime-{mode}-ok"
                print(f"{'PASS' if ok else 'FAIL'} stdlib runtime TSAN {mode}")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
        else:
            print("SKIP stdlib runtime TSAN (thread sanitizer unavailable)")
        if sys.platform == "darwin" and shutil.which("leaks"):
            leak_cases = (
                ("stdlib runtime ownership leak check (leaks)", "stdlib_collections.flux", "stdlib_collections"),
                ("closure runtime ownership leak check (leaks)", "language_closures.flux", "language_closures"),
                ("async ownership leak check (leaks)", "language_async_owned.flux", "language_async_owned"),
                ("stdlib owned collections leak check (leaks)", "stdlib_owned_collections.flux", "stdlib_owned_collections"),
                ("Option/Result runtime ownership leak check (leaks)", "language_option_result.flux", "language_option_result"),
            )
            for label, src_name, exe_name in leak_cases:
                exe = td / exe_name
                bb = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / src_name), "-o", str(exe)])
                if bb.returncode != 0 or not exe.exists():
                    print(f"SKIP {label} (build failed)")
                    continue
                proc = subprocess.Popen(
                    ["leaks", "--atExit", "--", str(exe)],
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True,
                )
                try:
                    out, err = proc.communicate(timeout=30)
                except subprocess.TimeoutExpired:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    proc.communicate()
                    print(f"FAIL {label} (leaks tool timed out)")
                    failures += 1
                    continue
                text = out + err
                ok = "0 leaks for 0 total leaked bytes" in text
                print(f"{'PASS' if ok else 'FAIL'} {label}")
                if not ok:
                    failures += 1
                    print("  rc:", proc.returncode, text[-800:])
    for name, msg in (
        ("par_bounds_fail.flux", "bounds check failed"),
        ("par_matmul_len_fail.flux", "parallel matrix length mismatch"),
        ("bad_channel_handle.flux", "invalid channel handle"),
        ("bad_channel_closed.flux", "invalid or closed channel handle"),
        ("bad_channel_closed_buffered.flux", "invalid or closed channel handle"),
        ("stdlib_deque_get_oob.flux", "bounds check failed"),
        ("stdlib_bytes_get_oob.flux", "bounds check failed"),
        ("stdlib_vec_insert_oob.flux", "bounds check failed"),
        ("stdlib_vec_remove_oob.flux", "bounds check failed"),
        ("stdlib_vec_swap_remove_oob.flux", "bounds check failed"),
        ("stdlib_rle_odd.flux", "invalid RLE data: truncated block"),
        ("stdlib_rle_zero.flux", "invalid RLE data: zero run length"),
        ("stdlib_map_reserve_overflow.flux", "hash map capacity overflow"),
        ("stdlib_vec_reserve_overflow.flux", "vector capacity overflow"),
        ("stdlib_deque_capacity_overflow.flux", "deque capacity overflow"),
        ("stdlib_dot_len_mismatch.flux", "dot product length mismatch"),
        ("stdlib_par_dot_len_mismatch.flux", "dot product length mismatch"),
        ("stdlib_mean_empty.flux", "mean of empty collection"),
        ("stdlib_min_empty.flux", "min of empty collection"),
        ("stdlib_par_min_empty.flux", "min of empty collection"),
        ("stdlib_matmul_len_fail.flux", "matrix length mismatch"),
        ("io_read_missing.flux", "cannot read file"),
        ("io_write_bad_path.flux", "cannot write file"),
        ("io_nul_path.flux", "contains a NUL byte"),
        ("format_placeholder_count.flux", "more '{}' placeholders than arguments"),
        ("format_extra_arg.flux", "fewer '{}' placeholders than arguments"),
        ("format_invalid_brace.flux", "invalid format string"),
        ("format_unmatched_close.flux", "invalid format string"),
        ("parse_bad_i64.flux", "invalid i64 value"),
        ("parse_overflow_i64.flux", "invalid i64 value"),
        ("parse_underflow_i64.flux", "invalid i64 value"),
        ("parse_bad_u64.flux", "invalid u64 value"),
        ("parse_overflow_u64.flux", "invalid u64 value"),
        ("parse_bad_f64.flux", "invalid f64 value"),
        ("parse_overflow_f64.flux", "invalid f64 value"),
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
                ("tests/runtime/language_async.flux", ASYNC_EXPECTED),
                ("tests/runtime/language_async_owned.flux", ASYNC_OWNED_EXPECTED),
                ("tests/runtime/language_option_result.flux", OPTION_RESULT_EXPECTED),
                ("tests/runtime/stdlib_owned_collections.flux", OWNED_COLLECTIONS_EXPECTED),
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
    # Part 7: GPU backend compiler validation. These tests check kernel source
    # generation, directives, SPIR-V validation and failure diagnostics. They do
    # not execute kernels on GPU hardware.
    clean = clean_gpu_env()
    gpu_portable_src = ROOT / "tests" / "runtime" / "gpu_portable.flux"
    gpu_features_src = ROOT / "tests" / "runtime" / "gpu_kernel_features.flux"
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        cuda_src = ""
        r = run([str(FLUXC), "build", str(gpu_portable_src), "-o", str(td / "emit_cuda"), "--emit-cuda"], env=clean)
        cuda_src = r.stdout
        ok = (
            r.returncode == 0
            and "NVIDIA CUDA backend" in r.stdout
            and "__launch_bounds__(256, 2)" in r.stdout
            and "__shfl_sync(0xffffffffu" in r.stdout
            and "extern \"C\" __global__ void" in r.stdout
        )
        print(f"{'PASS' if ok else 'FAIL'} compiler cuda kernel generation/directives")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", r.stdout[:300], "stderr:", r.stderr[:500])
        cuda_features = run([str(FLUXC), "build", str(gpu_features_src), "-o", str(td / "emit_cuda_features"), "--emit-cuda"], env=clean)
        ok = cuda_features.returncode == 0 and "__shared__" in cuda_features.stdout and "__syncthreads()" in cuda_features.stdout
        print(f"{'PASS' if ok else 'FAIL'} compiler cuda shared memory/barrier generation")
        if not ok:
            failures += 1
            print("  rc:", cuda_features.returncode, "stderr:", cuda_features.stderr[:500])
        env_rocm = dict(clean)
        env_rocm["FLUX_GPU_BACKEND"] = "rocm"
        r_hip = run([str(FLUXC), "build", str(gpu_portable_src), "-o", str(td / "emit_hip"), "--emit-hip"], env=env_rocm)
        hip_src = r_hip.stdout
        ok = (
            r_hip.returncode == 0
            and "AMD ROCm/HIP backend" in r_hip.stdout
            and "__launch_bounds__(128, 4)" in r_hip.stdout
            and "__shfl_sync(0xffffffffffffffffULL" in r_hip.stdout
            and "extern \"C\" __global__ void" in r_hip.stdout
        )
        print(f"{'PASS' if ok else 'FAIL'} compiler hip kernel generation/directives")
        if not ok:
            failures += 1
            print("  rc:", r_hip.returncode, "stdout:", r_hip.stdout[:300], "stderr:", r_hip.stderr[:500])
        hip_features = run([str(FLUXC), "build", str(gpu_features_src), "-o", str(td / "emit_hip_features"), "--emit-hip"], env=env_rocm)
        ok = hip_features.returncode == 0 and "__shared__" in hip_features.stdout and "__syncthreads()" in hip_features.stdout
        print(f"{'PASS' if ok else 'FAIL'} compiler hip shared memory/barrier generation")
        if not ok:
            failures += 1
            print("  rc:", hip_features.returncode, "stderr:", hip_features.stderr[:500])
        if shutil.which("clang++"):
            stub = td / "gpu_syntax_stub.h"
            stub.write_text(
                "#define __global__\n#define __device__\n#define __host__\n"
                "#define __forceinline__ inline\n#define __shared__ static\n"
                "#define __restrict__\n#define __launch_bounds__(...)\n"
                "struct flux_dim3 { unsigned x, y, z; };\n"
                "extern flux_dim3 blockIdx, blockDim, threadIdx;\n"
                "extern int warpSize;\n"
                "inline float __uint_as_float(unsigned int v) { return *(float*)&v; }\n"
                "inline double __longlong_as_double(long long v) { return *(double*)&v; }\n"
                "template <typename M, typename T> inline T __shfl_sync(M, T v, int, int = 32) { return v; }\n"
                "inline void __syncthreads() {}\n"
            )
            for label, text in (("cuda", cuda_src), ("cuda_features", cuda_features.stdout), ("hip", hip_src), ("hip_features", hip_features.stdout)):
                src_path = td / f"stub_{label}.cpp"
                src_path.write_text(text)
                rs = run(["clang++", "-std=c++17", "-fsyntax-only", "-include", str(stub), "-x", "c++", str(src_path)])
                ok = rs.returncode == 0
                print(f"{'PASS' if ok else 'FAIL'} compiler {label} emitted source clang syntax check")
                if not ok:
                    failures += 1
                    print("  stderr:", rs.stderr[:500])
        else:
            print("SKIP compiler cuda/hip source syntax checks (clang++ not found)")
        if sys.platform == "darwin":
            r_msl = run([str(FLUXC), "build", str(gpu_portable_src), "-o", str(td / "emit_msl"), "--gpu-backend", "metal", "--emit-msl"], env=clean)
            ok = (
                r_msl.returncode == 0
                and "[[max_total_threads_per_threadgroup(128)]]" in r_msl.stdout
                and "simd_shuffle" in r_msl.stdout
                and "kernel void flux_kernel_0" in r_msl.stdout
            )
            print(f"{'PASS' if ok else 'FAIL'} compiler metal kernel generation/directives")
            if not ok:
                failures += 1
                print("  rc:", r_msl.returncode, "stdout:", r_msl.stdout[:300], "stderr:", r_msl.stderr[:500])
            guard_src = ROOT / "tests" / "runtime" / "gpu_guard_hoist.flux"
            r_guard = run([str(FLUXC), "build", str(guard_src), "-o", str(td / "emit_guard"), "--gpu-backend", "metal", "--emit-msl"], env=clean)
            gmsl = r_guard.stdout
            ok = r_guard.returncode == 0
            if ok:
                try:
                    k0 = msl_kernel(gmsl, 0)
                    loop = re.search(r"\bfor\s*\(", k0)
                    if not loop:
                        raise ValueError("hoisted for loop not found")
                    body = msl_braced_block(k0, k0.find("{", loop.end()))
                    prefix = k0[:loop.start()]
                    pre_guard = re.search(
                        r"\bif\s*\([^{}]*\b(?:vlen_\d+|l\d+)\b[^{}]*\)\s*(?:\{\s*)?return\b",
                        prefix,
                    )
                    ok = (re.search(r"\breturn\b", body) is None
                          and re.search(r"\b(?:vlen_\d+|l\d+)\b", body) is None
                          and pre_guard is not None)
                    k2 = msl_kernel(gmsl, 2)
                    wm = re.search(r"\bwhile\s*\(", k2)
                    if not wm:
                        raise ValueError("while loop not found")
                    wbody = msl_braced_block(k2, k2.find("{", wm.end()))
                    ok = (ok
                          and re.search(r"\bcontinue\b", wbody) is not None
                          and re.search(r"\breturn\b", wbody) is not None)
                    k6 = msl_kernel(gmsl, 6)
                    zero_guards = re.findall(
                        r"\bif\s*\([^{};]*==\s*0\s*\)\s*(?:\{\s*)?return\b",
                        k6,
                    )
                    ok = ok and len(zero_guards) >= 2
                except (ValueError, IndexError):
                    ok = False
            print(f"{'PASS' if ok else 'FAIL'} compiler metal loop guard hoisting")
            if not ok:
                failures += 1
                print("  rc:", r_guard.returncode, "stderr:", r_guard.stderr[:500])
            narrow_ok = True
            for name in ("image.flux", "matmul.flux"):
                src = ROOT / "benchmarks" / "gpu" / "flux" / name
                r_narrow = run([str(FLUXC), "build", str(src), "-o", str(td / ("narrow_" + Path(name).stem)), "--gpu-backend", "metal", "--emit-msl"], env=clean)
                text = r_narrow.stdout
                if (r_narrow.returncode != 0
                        or "if (" not in text
                        or "const uint vlen_" not in text
                        or "const ulong vlen_" not in text
                        or "flux_udiv64" not in text):
                    narrow_ok = False
            r_mat = run([str(FLUXC), "build", str(ROOT / "benchmarks" / "gpu" / "flux" / "matmul.flux"), "-o", str(td / "narrow_matmul_check"), "--gpu-backend", "metal", "--emit-msl"], env=clean)
            narrow_ok = narrow_ok and "for (uint " in r_mat.stdout
            print(f"{'PASS' if narrow_ok else 'FAIL'} compiler metal guarded 32-bit index fast path")
            if not narrow_ok:
                failures += 1
                print("  matmul rc:", r_mat.returncode, "stderr:", r_mat.stderr[:500])
        else:
            print("SKIP compiler metal kernel emission (Metal is macOS-only)")
        spirv_cases = (
            ("gpu_portable.flux", gpu_portable_src),
            ("gpu_kernel_features.flux", gpu_features_src),
            ("gpu_async_futures.flux", ROOT / "tests" / "runtime" / "gpu_async_futures.flux"),
            ("gpu_div_guard_order.flux", ROOT / "tests" / "runtime" / "gpu_div_guard_order.flux"),
        )
        spv_paths = {}
        header_ok = True
        build_errs = []
        for name, path in spirv_cases:
            spv = td / (Path(name).stem + ".spv")
            r = run([str(FLUXC), "build", str(path), "-o", str(td / ("spv_" + Path(name).stem)), "--gpu-backend", "vulkan", "--emit-spirv", str(spv)], env=clean)
            if r.returncode != 0 or not spv.exists():
                header_ok = False
                build_errs.append(f"{name}: build rc={r.returncode} {r.stderr[:300]}")
                continue
            data = spv.read_bytes()
            if len(data) < 20 or len(data) % 4 != 0:
                header_ok = False
                build_errs.append(f"{name}: invalid SPIR-V byte length {len(data)}")
                continue
            magic, version, _generator, bound, schema = struct.unpack("<5I", data[:20])
            if magic != 0x07230203 or version != 0x00010300 or bound == 0 or schema != 0:
                header_ok = False
                build_errs.append(f"{name}: bad header magic={magic:#x} version={version:#x} bound={bound} schema={schema}")
            spv_paths[name] = spv
        ok = header_ok and len(spv_paths) == len(spirv_cases)
        print(f"{'PASS' if ok else 'FAIL'} compiler vulkan SPIR-V emission (4 modules, SPIR-V 1.3 headers)")
        if not ok:
            failures += 1
            print("  ", build_errs)
        if shutil.which("spirv-val") and ok:
            all_valid = True
            val_errs = []
            for name, spv in spv_paths.items():
                rv = run(["spirv-val", "--target-env", "vulkan1.3", str(spv)])
                if rv.returncode != 0:
                    all_valid = False
                    val_errs.append(f"{name}: {rv.stderr[:300]}")
            print(f"{'PASS' if all_valid else 'FAIL'} compiler vulkan SPIR-V validation (spirv-val)")
            if not all_valid:
                failures += 1
                print("  ", val_errs)
        elif shutil.which("spirv-val"):
            print("SKIP compiler vulkan SPIR-V validation (SPIR-V emission failed)")
        else:
            print("SKIP compiler vulkan SPIR-V validation (spirv-val not installed)")
        if shutil.which("spirv-dis") and "gpu_portable.flux" in spv_paths:
            rd = run(["spirv-dis", str(spv_paths["gpu_portable.flux"])])
            dis = rd.stdout
            ok = (
                rd.returncode == 0
                and "OpEntryPoint GLCompute" in dis
                and '"flux_kernel_0"' in dis
                and "LocalSizeId" in dis
                and "SpecId 0" in dis
                and "GroupNonUniformShuffle" in dis
            )
            print(f"{'PASS' if ok else 'FAIL'} compiler vulkan SPIR-V directives/subgroup disassembly")
            if not ok:
                failures += 1
                print("  stderr:", rd.stderr[:500])
        else:
            print("SKIP compiler vulkan SPIR-V disassembly checks (spirv-dis not installed or module missing)")
        r_conf = run([str(FLUXC), "build", str(gpu_portable_src), "-o", str(td / "conflict"), "--emit-cuda", "--emit-hip"], env=clean)
        ok = r_conf.returncode != 0 and "conflicting --emit-* options" in r_conf.stderr
        print(f"{'PASS' if ok else 'FAIL'} compiler emit option conflict rejected")
        if not ok:
            failures += 1
            print("  rc:", r_conf.returncode, "stderr:", r_conf.stderr[:300])
        r_wrong = run([str(FLUXC), "build", str(gpu_portable_src), "-o", str(td / "wrong_emit"), "--gpu-backend", "cuda", "--emit-msl"], env=clean)
        ok = r_wrong.returncode != 0 and "--emit-msl requires the metal backend" in r_wrong.stderr
        print(f"{'PASS' if ok else 'FAIL'} compiler mismatched emit flag rejected")
        if not ok:
            failures += 1
            print("  rc:", r_wrong.returncode, "stderr:", r_wrong.stderr[:300])
        r_unknown = run([str(FLUXC), "build", str(gpu_portable_src), "-o", str(td / "unknown"), "--gpu-backend", "bogus"], env=clean)
        ok = r_unknown.returncode != 0 and "unknown GPU backend" in r_unknown.stderr
        print(f"{'PASS' if ok else 'FAIL'} compiler unknown GPU backend rejected")
        if not ok:
            failures += 1
            print("  rc:", r_unknown.returncode, "stderr:", r_unknown.stderr[:300])
        env_rocm = dict(clean)
        env_rocm["FLUX_GPU_BACKEND"] = "rocm"
        r_env_build = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "gpu_unavailable.flux"), "-o", str(td / "env_rocm")], env=env_rocm)
        ok = r_env_build.returncode == 0
        env_detail = ""
        if ok:
            rr = run([str(td / "env_rocm")], env=clean)
            ok = (rr.returncode == 0 and rr.stdout.strip() == "gpu") or (
                rr.returncode == 1
                and rr.stdout.startswith("nogpu\n0\n-1\nfalse\n0")
                and "ROCm backend unavailable" in rr.stderr
            )
            env_detail = f"rc={rr.returncode} stdout={rr.stdout[:100]!r} stderr={rr.stderr[:200]!r}"
        else:
            env_detail = r_env_build.stderr[:400]
        print(f"{'PASS' if ok else 'FAIL'} compiler FLUX_GPU_BACKEND fallback selection")
        if not ok:
            failures += 1
            print("  ", env_detail)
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
        expected_portable = (
            "true\ntrue\n0\ntrue\nfalse\nfalse\n0\ntrue\ntrue\ntrue\ntrue\ntrue\n"
            "10\n199\n1\n1\n1\n1.5\n1.5\ntrue\ntrue\nfalse\n199\ntrue\n199"
        )
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "gpu_portable.flux")])
        ok = r.returncode == 0 and r.stdout.strip() == expected_portable
        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_portable.flux (Metal)")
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
        r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "gpu_guard_hoist.flux")])
        expected_guard = "0\n0\n28\n28\n28\n21\n0\n21\n0\n7\n0\n0\n32767\n40000\n0\n7"
        ok = r.returncode == 0 and r.stdout.strip() == expected_guard
        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_guard_hoist.flux")
        if not ok:
            failures += 1
            print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        with tempfile.TemporaryDirectory() as td:
            exe = Path(td) / "gpu_runtime_safety"
            rb = run([
                "clang", "-O2", "-fobjc-arc", "-Wno-deprecated-declarations",
                "-framework", "Foundation", "-framework", "Metal", "-lobjc", "-pthread",
                str(ROOT / "tests" / "runtime" / "gpu_runtime_safety.m"),
                str(ROOT / "runtime" / "flux_rt.c"),
                str(ROOT / "runtime" / "gpu_dispatch.c"),
                str(ROOT / "runtime" / "flux_cuda.c"),
                str(ROOT / "runtime" / "flux_vulkan.c"),
                str(ROOT / "runtime" / "flux_rocm.c"),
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
                for mode, expected_out in (("sched_async_free", "sched-async-free-ok"),
                                           ("future_safety", "gpu-future-safety-ok")):
                    rr = run([str(exe), mode])
                    ok = rr.returncode == 0 and rr.stdout.strip() == expected_out
                    print(f"{'PASS' if ok else 'FAIL'} runtime gpu_runtime_safety {mode}")
                    if not ok:
                        failures += 1
                        print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:800])
        gpu_tests = (
            ("tests/runtime/gpu_async_futures.flux", None,
             "true\ntrue\ntrue\ntrue\n5\n5\ntrue\ntrue\n10\ntrue\ntrue\n35\ntrue\n9\nfalse\nfalse\n0\ntrue\ntrue\ntrue\ntrue\nfalse\n1\n299\ntrue"),
            ("tests/runtime/sched_ops.flux", None,
             "0\n1\n2\n3\n3\ntrue\ntrue\ntrue\ntrue\n5\n0\n262144\n5\n1\n262144\n5\n2\n262144\n4\n0\n262144\n4\n1\n262144\n4\n2\n262144\n6\n7\n0\n65536\n6\n7\n1\n65536\n6\n7\n2\n65536\n64\n64\n0\n4096\n64\n64\n1\n4096\n64\n64\n2\n4096\n262144\n0\n262144\n262144\n1\n262144\n262144\n2\n262144\n5\n0\ntrue\ntrue\n0\n0\n512\nfalse\ntrue\ntrue\nfalse\nfalse\ntrue\n5\n0\ntrue\nfalse\n0"),
            ("tests/runtime/sched_async.flux", None,
             "true\ntrue\ntrue\ntrue\ntrue\n0\n5\n8\ntrue\ntrue\n1\ntrue\n10\ntrue\n2\ntrue\n5\n262144\ntrue\n6\n65536\ntrue\n64\n4096\ntrue\ntrue\ntrue\ntrue\n6\n512\nfalse\nfalse\n-1\ntrue\n1\nfalse\n3\ntrue\n0\n5\ntrue\ntrue\n10\ntrue\ntrue\n10\ntrue\ntrue\ntrue\n0"),
            ("tests/runtime/sched_cpu_only.flux", {"FLUX_DISABLE_GPU": "1"},
             "nogpu\nfalse\ntrue\ntrue\n5\n0\n5\n0\n4\n0\n6\n0\n32\n0\n131072\n0\ntrue\n0\n5\n0\n0\n0\ntrue\n0"),
            ("tests/runtime/gpu_float_div.flux", None, "true\ntrue\ntrue"),
            ("tests/runtime/gpu_upload.flux", None, "true\n2.5\n3.5\n4.5\ntrue\n4\n5\n9\n-6\n100\n200"),
        )
        for rel, extra_env, expected in gpu_tests:
            env = None
            if extra_env is not None:
                env = dict(os.environ)
                env.update(extra_env)
            r = run([str(FLUXC), "run", str(ROOT / rel)], env=env)
            ok = r.returncode == 0 and r.stdout.strip() == expected
            print(f"{'PASS' if ok else 'FAIL'} runtime {Path(rel).name}")
            if not ok:
                failures += 1
                print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        for name, msg in (
            ("sched_bad_mode.flux", "sched.set_mode expects"),
            ("sched_bad_len.flux", "sched.add_f32 buffer length mismatch"),
        ):
            r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name)])
            ok = r.returncode != 0 and msg in r.stderr
            print(f"{'PASS' if ok else 'FAIL'} runtime-fail {name}")
            if not ok:
                failures += 1
                print("  rc:", r.returncode, "stdout:", repr(r.stdout), "stderr:", r.stderr[:800])
        for name, msg in (
            ("gpu_upload_mismatch.flux", "GPU upload length"),
            ("gpu_download_mismatch.flux", "GPU download length"),
        ):
            r = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / name)])
            ok = r.returncode != 0 and msg in r.stderr
            print(f"{'PASS' if ok else 'FAIL'} runtime-fail {name}: {r.stderr.strip().splitlines()[-1] if r.stderr.strip() else 'no diagnostic'}")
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
    # Part 7: modular GPU backend runtime tests.
    # On macOS the Vulkan tests run through MoltenVK when installed; that is a
    # translation layer, not native Vulkan hardware. On Linux they use the
    # native Vulkan driver when present. CUDA/ROCm tests run the full suite
    # when hardware is present and otherwise check the graceful unavailable path.
    expected_portable = (
        "true\ntrue\n0\ntrue\nfalse\nfalse\n0\ntrue\ntrue\ntrue\ntrue\ntrue\n"
        "10\n199\n1\n1\n1\n1.5\n1.5\ntrue\ntrue\nfalse\n199\ntrue\n199"
    )
    expected_features = "64\n164\n264\n364\n101\n20\n44\n3\n3\n3\n0\n0\n64\n5\n3\n1"
    expected_div = "5\n7\n5\n7\n5\n7\n5\n7\n5\n7\n5\n5\n7\n7\n7"
    expected_async = "true\ntrue\ntrue\ntrue\n5\n5\ntrue\ntrue\n10\ntrue\ntrue\n35\ntrue\n9\nfalse\nfalse\n0\ntrue\ntrue\ntrue\ntrue\nfalse\n1\n299\ntrue"
    backend_cases = (
        ("tests/runtime/gpu_portable.flux", expected_portable),
        ("tests/runtime/gpu_kernel_features.flux", expected_features),
        ("tests/runtime/gpu_async_futures.flux", expected_async),
        ("tests/runtime/gpu_div_guard_order.flux", expected_div),
        ("tests/runtime/gpu_float_div.flux", "true\ntrue\ntrue"),
        ("tests/runtime/gpu_reuse.flux", "1560"),
        ("tests/runtime/gpu_upload.flux", "true\n2.5\n3.5\n4.5\ntrue\n4\n5\n9\n-6\n100\n200"),
    )
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)
        vk_probe = td / "vk_probe"
        rb = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "gpu_unavailable.flux"), "-o", str(vk_probe), "--gpu-backend", "vulkan"], env=clean)
        vk_avail = False
        vk_detail = ""
        if rb.returncode == 0 and vk_probe.exists():
            rr = run([str(vk_probe)], env=clean)
            vk_avail = rr.returncode == 0 and rr.stdout.strip() == "gpu"
            vk_detail = f"rc={rr.returncode} stdout={rr.stdout[:120]!r} stderr={rr.stderr[:200]!r}"
            env_missing = dict(clean)
            env_missing["FLUX_VULKAN_LIB"] = "/nonexistent/libvulkan-missing.dylib"
            rm = run([str(vk_probe)], env=env_missing)
            ok = (
                rm.returncode == 1
                and rm.stdout.strip() == "nogpu\n0\n-1\nfalse\n0"
                and "Vulkan backend unavailable" in rm.stderr
            )
            print(f"{'PASS' if ok else 'FAIL'} runtime vulkan missing loader graceful unavailable")
            if not ok:
                failures += 1
                print("  rc:", rm.returncode, "stdout:", repr(rm.stdout), "stderr:", rm.stderr[:500])
        else:
            vk_detail = f"build rc={rb.returncode} {rb.stderr[:300]}"
            print("FAIL runtime vulkan probe build")
            failures += 1
            print("  ", vk_detail)
        if vk_avail:
            for rel, expected in backend_cases:
                ok, detail = run_backend_program(td, rel, "vulkan", expected, clean)
                print(f"{'PASS' if ok else 'FAIL'} runtime {Path(rel).name} (Vulkan backend)")
                if not ok:
                    failures += 1
                    print("  ", detail)
            for rel in ("tests/runtime/gpu_read_oob.flux", "tests/runtime/gpu_zero_read.flux"):
                ok, detail = run_backend_program(td, rel, "vulkan", "", clean, expect_fail_msg="out of bounds")
                print(f"{'PASS' if ok else 'FAIL'} runtime-fail {Path(rel).name} (Vulkan backend)")
                if not ok:
                    failures += 1
                    print("  ", detail)
            for rel, msg in (("tests/runtime/gpu_upload_mismatch.flux", "GPU upload length"),
                             ("tests/runtime/gpu_download_mismatch.flux", "GPU download length")):
                ok, detail = run_backend_program(td, rel, "vulkan", "", clean, expect_fail_msg=msg)
                print(f"{'PASS' if ok else 'FAIL'} runtime-fail {Path(rel).name} (Vulkan backend)")
                if not ok:
                    failures += 1
                    print("  ", detail)
            vk_safety = td / "gpu_backend_safety"
            common = [
                str(ROOT / "tests" / "runtime" / "gpu_backend_safety.c"),
                str(ROOT / "runtime" / "flux_rt.c"),
                str(ROOT / "runtime" / "gpu_dispatch.c"),
                str(ROOT / "runtime" / "flux_cuda.c"),
                str(ROOT / "runtime" / "flux_vulkan.c"),
                str(ROOT / "runtime" / "flux_rocm.c"),
            ]
            if sys.platform == "darwin":
                cc = [
                    "clang", "-O2", "-fobjc-arc", "-Wno-deprecated-declarations",
                    "-framework", "Foundation", "-framework", "Metal", "-lobjc", "-pthread",
                ] + common + [str(ROOT / "runtime" / "flux_metal.m"), "-o", str(vk_safety)]
            else:
                cc = ["clang", "-O2", "-pthread"] + common + ["-ldl", "-lpthread", "-lm", "-o", str(vk_safety)]
            rc2 = run(cc)
            if rc2.returncode == 0 and vk_safety.exists():
                spv = td / "safety.spv"
                rsp = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "gpu_safety_kernel.flux"), "-o", str(td / "safety_exe"), "--gpu-backend", "vulkan", "--emit-spirv", str(spv)], env=clean)
                ok = rsp.returncode == 0 and spv.exists()
                print(f"{'PASS' if ok else 'FAIL'} runtime vulkan safety harness build/SPIR-V")
                if not ok:
                    failures += 1
                    print("  ", rsp.stderr[:500])
                else:
                    for mode, expected_out in (
                        ("vk_backend_queries", "gpu-vulkan-caps-ok"),
                        ("vk_select_after_init", "gpu-vulkan-select-after-init-ok"),
                        ("vk_launch_valid", "gpu-vulkan-launch-safety-ok"),
                        ("vk_future_safety", "gpu-vulkan-future-safety-ok"),
                        ("cuda_deferred_unavailable", "gpu-cuda-deferred-init-ok"),
                        ("rocm_deferred_unavailable", "gpu-rocm-deferred-init-ok"),
                    ):
                        rr = run([str(vk_safety), mode, str(spv)], env=clean)
                        ok = rr.returncode == 0 and rr.stdout.strip() == expected_out
                        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_backend_safety {mode}")
                        if not ok:
                            failures += 1
                            print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:500])
                    for mode, msg in (
                        ("vk_invalid_free", "invalid GPU buffer handle in free"),
                        ("vk_stale_after_reuse", "invalid GPU buffer handle in free"),
                        ("vk_alloc_overflow", "GPU allocation size overflow"),
                        ("vk_launch_invalid_handle", "invalid GPU buffer handle in launch"),
                        ("vk_launch_bad_grid", "invalid GPU launch grid or threadgroup size"),
                        ("vk_launch_bad_group", "GPU threadgroup size exceeds device limit"),
                        ("vk_launch_stale", "invalid GPU buffer handle in launch"),
                        ("vk_read_oob", "GPU buffer index out of bounds"),
                        ("vk_fill_oob", "GPU fill out of bounds"),
                        ("vk_init_text", "Vulkan backend expects SPIR-V binary kernels"),
                        ("vk_invalid_binary", "Vulkan SPIR-V validation failed"),
                    ):
                        rr = run([str(vk_safety), mode, str(spv)], env=clean)
                        ok = rr.returncode == 1 and msg in rr.stderr
                        print(f"{'PASS' if ok else 'FAIL'} runtime gpu_backend_safety {mode}")
                        if not ok:
                            failures += 1
                            print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:500])
            else:
                failures += 1
                print("FAIL runtime gpu_backend_safety harness compile")
                print("  ", rc2.stderr[:500])
        else:
            print(f"SKIP Vulkan runtime tests (Vulkan loader/device not available: {vk_detail})")
        for backend, label in (("cuda", "CUDA"), ("rocm", "ROCm")):
            probe = td / f"{backend}_probe"
            rb = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "gpu_unavailable.flux"), "-o", str(probe), "--gpu-backend", backend], env=clean)
            if rb.returncode != 0 or not probe.exists():
                failures += 1
                print(f"FAIL runtime {label} probe build")
                print("  ", rb.stderr[:500])
                continue
            rr = run([str(probe)], env=clean)
            if rr.returncode == 0 and rr.stdout.strip() == "gpu":
                print(f"NOTE {label} hardware is available; running {label} runtime cases")
                for rel, expected in backend_cases:
                    ok, detail = run_backend_program(td, rel, backend, expected, clean)
                    print(f"{'PASS' if ok else 'FAIL'} runtime {Path(rel).name} ({label} backend)")
                    if not ok:
                        failures += 1
                        print("  ", detail)
                for rel in ("tests/runtime/gpu_read_oob.flux", "tests/runtime/gpu_zero_read.flux"):
                    ok, detail = run_backend_program(td, rel, backend, "", clean, expect_fail_msg="out of bounds")
                    print(f"{'PASS' if ok else 'FAIL'} runtime-fail {Path(rel).name} ({label} backend)")
                    if not ok:
                        failures += 1
                        print("  ", detail)
                for rel, msg in (("tests/runtime/gpu_upload_mismatch.flux", "GPU upload length"),
                                 ("tests/runtime/gpu_download_mismatch.flux", "GPU download length")):
                    ok, detail = run_backend_program(td, rel, backend, "", clean, expect_fail_msg=msg)
                    print(f"{'PASS' if ok else 'FAIL'} runtime-fail {Path(rel).name} ({label} backend)")
                    if not ok:
                        failures += 1
                        print("  ", detail)
            else:
                ok = (
                    rr.returncode == 1
                    and rr.stdout.strip() == "nogpu\n0\n-1\nfalse\n0"
                    and f"{label} backend unavailable" in rr.stderr
                )
                print(f"{'PASS' if ok else 'FAIL'} runtime {backend} unavailable graceful diagnostics")
                if not ok:
                    failures += 1
                    print("  rc:", rr.returncode, "stdout:", repr(rr.stdout), "stderr:", rr.stderr[:500])
    # Part 9: automated profiling, PGO, analysis, reporting and overhead gates.
    with tempfile.TemporaryDirectory() as td:
        td = Path(td)

        def p9(name, ok, detail=""):
            nonlocal failures
            print(f"{'PASS' if ok else 'FAIL'} profile {name}")
            if not ok:
                failures += 1
                if detail:
                    print("  ", str(detail)[:900])

        # Normal release builds must stay free of profiler instrumentation, and
        # an instrumented binary must honour the runtime disable switch.
        rb = run([str(FLUXC), "build", str(ROOT / "examples" / "hello.flux"), "--emit-llvm", "-o", str(td / "hello_norm")])
        p9("normal build IR has no profiler hooks", rb.returncode == 0 and "__flux_prof" not in rb.stdout, rb.stderr)
        norm_prof = td / "normal_profile.json"
        env_norm = dict(os.environ)
        env_norm["FLUX_PROF_OUT"] = str(norm_prof)
        env_norm.pop("FLUX_PROF_DISABLE", None)
        rr = run([str(td / "hello_norm")], env=env_norm)
        nm = shutil.which("nm")
        nm_r = run([nm, str(td / "hello_norm")]) if nm else None
        clean_syms = nm_r is None or nm_r.returncode != 0 or not any(
            s in nm_r.stdout for s in ("__flux_prof_init", "__flux_prof_enter", "__flux_prof_branch", "__flux_prof_alloc_hook"))
        p9("normal build runs unchanged without profiler object or output",
           rr.returncode == 0 and rr.stdout.strip() == "Hello, FLUX!" and not norm_prof.exists() and clean_syms,
           (rr.stderr, norm_prof.exists(), nm_r.stdout[:300] if nm_r else ""))
        rb = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "profile_cpu.flux"), "--profile", "-o", str(td / "prof_dis")])
        dis = td / "disabled.json"
        env_dis = dict(os.environ)
        env_dis["FLUX_PROF_DISABLE"] = "1"
        env_dis["FLUX_PROF_OUT"] = str(dis)
        rr = run([str(td / "prof_dis")], env=env_dis)
        p9("FLUX_PROF_DISABLE=1 disables the profiler", rb.returncode == 0 and rr.returncode == 0 and not dis.exists() and rr.stdout.strip() == "3297085578", (rb.stderr, rr.stderr))

        # CPU + memory + analysis + reports on a deterministic workload.
        cpu_prof = td / "cpu.json"
        cpu_report = td / "cpu_report.json"
        rr = run([str(FLUXC), "profile", str(ROOT / "tests" / "runtime" / "profile_cpu.flux"), "--out", str(cpu_prof), "--format", "json", "--report-out", str(cpu_report)])
        ok = rr.returncode == 0 and cpu_prof.exists() and cpu_report.exists()
        raw = json.loads(cpu_prof.read_text()) if ok else {}
        rep = json.loads(cpu_report.read_text()) if ok else {}
        p9("cpu profile captures functions, branches, allocations and copies",
           ok and raw.get("schema") == "flux-profile-v1" and rep.get("schema") == "flux-analysis-v1"
           and len(raw["functions"]) >= 4 and sum(f["calls"] for f in raw["functions"]) >= 4
           and len(raw["branches"]) >= 4 and raw["memory"]["alloc_calls"] >= 80
           and raw["memory"]["realloc_calls"] >= 100 and raw["memory"]["peak_live_bytes"] > 0
           and raw["memory"]["leaks"]["blocks"] == 0 and raw["memory"]["lifetime"]["freed_blocks"] >= 80
           and raw["memory"]["fragmentation"]["measurable"] is True
           and raw["copies"]["memcpy_calls"] >= 500 and raw["process"]["peak_rss_bytes"] > 0,
           rr.stderr)
        cats = {r["category"] for r in rep.get("recommendations", [])}
        p9("cpu recommendations cover cpu/loops/allocation/copies with evidence",
           {"cpu", "loops", "allocation", "copies"} <= cats
           and all(r.get("id") and r.get("evidence") and all(v not in ("", None) for v in r["evidence"].values())
                   for r in rep.get("recommendations", [])), cats)
        hw = raw.get("hardware_counters", {})
        hw_ok = (
            hw.get("available") is False and bool(hw.get("reason"))
            and all(hw.get(k) is None for k in ("cycles", "instructions", "branches", "branch_misses", "cache_references", "cache_misses"))
        ) or (hw.get("available") is True and hw.get("cycles") is not None)
        p9("unavailable hardware counters are explicit and never fabricated", hw_ok, hw)
        g = raw.get("gpu", {})
        p9("cpu-only profile reports GPU unused without fake metrics",
           g.get("used") is False and g.get("kernel_gpu_ns") == 0 and g.get("kernel_utilization") is None, g)
        rr = run([str(FLUXC), "report", str(cpu_prof), "--format", "text"])
        text = rr.stdout
        p9("text report includes function, branch, hardware, thread, memory, GPU and recommendation sections",
           rr.returncode == 0 and all(s in text for s in (
               "CPU function report", "Branch behaviour", "Hardware counters", "Threads and scheduling",
               "Memory and allocation report", "GPU profiling report", "Optimization recommendations")), text[:300])

        # C runtime harness: allocation/lifetime/leak/fragmentation, branch
        # counters, pthread worker, tasks and GPU hook counters.
        harness = td / "profile_runtime"
        rb = run(["clang", "-O2", "-std=c11", "-I", str(ROOT / "runtime"),
                  str(ROOT / "runtime" / "flux_prof.c"), str(ROOT / "tests" / "runtime" / "profile_runtime.c"),
                  "-pthread", "-o", str(harness)])
        ph_json = td / "harness.json"
        env_h = dict(os.environ)
        env_h.pop("FLUX_PROF_DISABLE", None)
        env_h["FLUX_PROF_OUT"] = str(ph_json)
        rr = run([str(harness)], env=env_h)
        ph = json.loads(ph_json.read_text()) if ph_json.exists() else {}
        p9("runtime harness builds and records hooks",
           rb.returncode == 0 and rr.returncode == 0 and rr.stdout.strip() == "profile harness ok 1", (rb.stderr, rr.stderr))
        funcs = {f["name"]: f for f in ph.get("functions", [])}
        p9("CPU hooks record call counts and timing",
           funcs.get("harness_main", {}).get("calls") == 200 and funcs.get("worker_fn", {}).get("calls") == 50
           and funcs.get("harness_main", {}).get("total_ns", 0) >= funcs.get("harness_main", {}).get("self_ns", 0) >= 0, funcs)
        branches = {b["function"]: b for b in ph.get("branches", [])}
        p9("branch hooks record taken/not-taken outcomes per thread",
           branches.get("harness_main", {}).get("taken") == 80 and branches.get("harness_main", {}).get("not_taken") == 20
           and branches.get("worker_fn", {}).get("taken") == 25 and branches.get("worker_fn", {}).get("not_taken") == 25, branches)
        mem = ph.get("memory", {})
        frag = mem.get("fragmentation", {})
        p9("memory tracking records allocations, realloc moves, lifetime, peak, leak and fragmentation",
           mem.get("alloc_calls") == 5 and mem.get("alloc_bytes") == 901 and mem.get("realloc_calls") == 2
           and mem.get("realloc_moved") == 2 and mem.get("free_calls") == 4 and mem.get("live_bytes") == 77
           and mem.get("peak_live_bytes") == 300 and mem.get("live_blocks") == 1
           and mem.get("leaks", {}).get("blocks") == 1 and mem.get("leaks", {}).get("bytes") == 77
           and mem.get("lifetime", {}).get("freed_blocks") == 6 and mem.get("lifetime", {}).get("mean_ns", 0) > 0
           and frag.get("measurable") is (sys.platform in ("darwin", "linux"))
           and sum(b.get("count", 0) for b in mem.get("size_histogram", [])) == 7
           and len(mem.get("size_histogram", [])) >= 2 and mem.get("alloc_rate_per_sec", 0) > 0, mem)
        cp = ph.get("copies", {})
        p9("copy tracking records memcpy and GPU upload/download bytes",
           cp.get("memcpy_calls") == 2 and cp.get("memcpy_bytes") == 4352
           and cp.get("upload_calls") == 1 and cp.get("upload_bytes") == 4096
           and cp.get("download_calls") == 1 and cp.get("download_bytes") == 2048
           and cp.get("total_calls") == 4 and cp.get("total_bytes") == 10496, cp)
        th = ph.get("threads", {})
        tlist = {t["name"]: t for t in th.get("list", [])}
        p9("pthread worker thread registration and utilisation are recorded",
           th.get("worker_threads") == 1 and th.get("count") == 2
           and tlist.get("worker-0", {}).get("role") == "worker" and tlist.get("worker-0", {}).get("top_calls") == 50
           and tlist.get("worker-0", {}).get("function_ns", 0) > 0 and tlist.get("worker-0", {}).get("busy_ns") == 1000
           and tlist.get("worker-0", {}).get("utilization", 0) > 0 and tlist.get("main", {}).get("utilization", 0) > 0, th)
        tk = ph.get("tasks", {})
        p9("task spawn/execute/join/idle/steal hooks are recorded",
           tk.get("spawned") == 4 and tk.get("executed") == 1 and tk.get("exec_ns") == 1000
           and tk.get("join_calls") == 1 and tk.get("join_wall_ns") == 2000 and tk.get("join_wait_ns") == 500
           and tk.get("join_sleeps") == 1 and tk.get("idle_ns") == 300 and tk.get("steals") == 2, tk)
        hg = ph.get("gpu", {})
        p9("GPU hook counters record launch, submit, kernel, sync, transfer, memory and dependency waits",
           hg.get("kernel_launches") == 2 and hg.get("kernel_gpu_ns") == 8000 and hg.get("submit_calls") == 1
           and hg.get("sync_calls") == 1 and hg.get("sync_wall_ns") == 4000 and hg.get("sync_delay_ns") == 2000
           and hg.get("future_waits") == 1 and hg.get("dependency_waits") == 1 and hg.get("alloc_bytes") == 4096
           and hg.get("free_calls") == 1 and hg.get("peak_live_bytes") == 4096 and hg.get("kernel_utilization", 0) > 0, hg)
        p9("hook GPU hardware utilisation/bandwidth stay unavailable with reasons",
           hg.get("hardware_utilization", {}).get("available") is False and bool(hg.get("hardware_utilization", {}).get("reason"))
           and hg.get("memory_bandwidth", {}).get("available") is False and bool(hg.get("memory_bandwidth", {}).get("reason")), hg)
        rr = run([str(FLUXC), "report", str(ph_json), "--format", "json"])
        hrep = json.loads(rr.stdout) if rr.returncode == 0 else {}
        p9("memory leak analysis recommends fixing the leaked allocation with evidence",
           rr.returncode == 0 and any(r["id"] == "memory-leak" and r.get("evidence", {}).get("leak_bytes") == "77"
                                      for r in hrep.get("recommendations", [])), rr.stderr)
        dis2 = td / "harness_disabled.json"
        env_hd = dict(os.environ)
        env_hd["FLUX_PROF_DISABLE"] = "1"
        env_hd["FLUX_PROF_OUT"] = str(dis2)
        rr = run([str(harness)], env=env_hd)
        p9("runtime profiler disable switch suppresses output", rr.returncode == 0 and not dis2.exists(), rr.stderr)

        # Multithreaded FLUX workload.
        thr_json = td / "threads.json"
        rr = run([str(FLUXC), "profile", str(ROOT / "examples" / "threads.flux"), "--out", str(thr_json), "--format", "json"])
        thp = json.loads(thr_json.read_text()) if thr_json.exists() else {}
        workers = [t for t in thp.get("threads", {}).get("list", []) if t.get("role") == "worker"]
        p9("multithreaded FLUX profile records worker threads and executed tasks",
           rr.returncode == 0 and thp.get("tasks", {}).get("spawned", 0) >= 3 and thp.get("tasks", {}).get("executed", 0) >= 3
           and thp.get("threads", {}).get("worker_threads", 0) >= 1 and len(workers) >= 1
           and thp.get("threads", {}).get("count", 0) >= 2, rr.stderr)

        # Real Metal GPU profiling on macOS hardware.
        if sys.platform == "darwin":
            gpu_json = td / "gpu.json"
            gpu_rep = td / "gpu_report.json"
            clean = clean_gpu_env()
            rr = run([str(FLUXC), "profile", str(ROOT / "tests" / "runtime" / "profile_gpu.flux"),
                      "--gpu-backend", "metal", "--out", str(gpu_json), "--format", "json",
                      "--report-out", str(gpu_rep)], env=clean)
            gp = json.loads(gpu_json.read_text()) if gpu_json.exists() else {}
            grew = json.loads(gpu_rep.read_text()) if gpu_rep.exists() else {}
            gg = gp.get("gpu", {})
            p9("Metal GPU profile captures real kernel timestamps, memory, transfers and sync delays",
               rr.returncode == 0 and gg.get("backend") == "metal" and gg.get("available") is True
               and gg.get("used") is True and bool(gg.get("device")) and gg.get("kernel_launches", 0) >= 3
               and gg.get("kernel_gpu_ns", 0) > 0 and gg.get("peak_live_bytes", 0) >= 65536
               and gg.get("upload_bytes", 0) >= 131072 and gg.get("download_bytes", 0) >= 131072
               and gg.get("sync_calls", 0) >= 3 and gg.get("sync_delay_ns", 0) > 0
               and gg.get("alloc_calls", 0) >= 1 and gg.get("free_calls", 0) >= 1, (rr.stderr, gg))
            p9("Metal profile reports unavailable hardware utilisation/bandwidth honestly",
               gg.get("hardware_utilization", {}).get("available") is False and bool(gg.get("hardware_utilization", {}).get("reason"))
               and gg.get("memory_bandwidth", {}).get("available") is False and bool(gg.get("memory_bandwidth", {}).get("reason"))
               and isinstance(gg.get("kernel_utilization"), (int, float)) and gg.get("kernel_utilization", 0) > 0, gg)
            ids = {r["id"] for r in grew.get("recommendations", [])}
            p9("GPU analysis recommends GPU buffer round trips with evidence",
               "copy-gpu-roundtrip" in ids
               and all(r.get("evidence") for r in grew.get("recommendations", [])), ids)
            gpu_heavy = overhead_heavy_gpu_profile(gp, td, "gpu_overhead.json")
            rh = run([str(FLUXC), "report", str(gpu_heavy), "--format", "json"], env=clean)
            hrep = json.loads(rh.stdout) if rh.returncode == 0 else {}
            hids = {r["id"] for r in hrep.get("recommendations", [])}
            p9("GPU analysis recommends fewer synchronisations for overhead-heavy profiles with evidence",
               rh.returncode == 0 and {"gpu-sync-overhead", "copy-gpu-roundtrip"} <= hids
               and all(r.get("evidence") for r in hrep.get("recommendations", [])),
               (rh.stderr, hids))
        else:
            print("SKIP profile Metal GPU hardware tests (not macOS)")

        # Profile-guided optimisation: output equivalence, metadata, layout,
        # workload specialisation and scheduler hint.
        pgo_exe = td / "pgo_cpu"
        rr = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "profile_cpu.flux"),
                  "-o", str(pgo_exe), "--profile-use", str(cpu_prof), "--stats", "--emit-llvm"])
        normal = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "profile_cpu.flux")])
        pgo_run = run([str(pgo_exe)]) if pgo_exe.exists() else None
        p9("PGO preserves program output and reports hot/branch/layout/specialisation work",
           rr.returncode == 0 and pgo_run is not None and pgo_run.returncode == 0 and normal.returncode == 0
           and pgo_run.stdout == normal.stdout and "PGO profile loaded" in rr.stderr
           and "PGO branch weights emitted" in rr.stderr and "PGO code layout hints" in rr.stderr
           and "PGO hot-loop passes" in rr.stderr and "PGO workload specialisation clones" in rr.stderr,
           (rr.stderr, pgo_run.stderr if pgo_run else ""))
        p9("PGO IR contains hot function attributes and branch_weights metadata",
           rr.returncode == 0 and "define internal i64 @__flux_spec_0_flux_hot_work() nounwind hot" in rr.stdout
           and "!\"branch_weights\"" in rr.stdout, "missing PGO IR metadata")
        bad = td / "bad.json"
        bad.write_text("{not json")
        empty = td / "empty.json"
        empty.write_text('{"schema":"flux-profile-v1","functions":[]}')
        rb1 = run([str(FLUXC), "run", str(ROOT / "examples" / "hello.flux"), "--profile-use", str(bad)])
        rb2 = run([str(FLUXC), "run", str(ROOT / "examples" / "hello.flux"), "--profile-use", str(empty)])
        rb3 = run([str(FLUXC), "run", str(ROOT / "examples" / "hello.flux"), "--profile-use", str(td / "missing.json")])
        p9("malformed, empty and missing PGO profiles are rejected",
           rb1.returncode != 0 and "profile" in rb1.stderr.lower() and rb2.returncode != 0
           and "no function records" in rb2.stderr and rb3.returncode != 0, (rb1.stderr, rb2.stderr, rb3.stderr))
        if sys.platform == "darwin":
            small = td / "sched_small.flux"
            small.write_text("""fn main() -> i32 {
    if !gpu.available() { println("nogpu"); return 0; }
    let n: usize = 4096;
    let mut a = gpu.alloc::<f32>(n, 1.0);
    let mut b = gpu.alloc::<f32>(n, 2.0);
    let mut out = gpu.alloc::<f32>(n, 0.0);
    sched.set_mode(sched.mode_gpu());
    sched.add_f32(out, a, b);
    gpu.sync();
    sched.add_f32(out, a, b);
    gpu.sync();
    println(gpu.read(out, 0));
    return 0;
}
""")
            sp = td / "sched_small.json"
            clean = clean_gpu_env()
            r1 = run([str(FLUXC), "profile", str(small), "--gpu-backend", "metal", "--out", str(sp), "--format", "json"], env=clean)
            sp_data = json.loads(sp.read_text()) if sp.exists() else {}
            # A hosted Metal device can finish a small kernel before gpu.sync(),
            # so build the PGO hint check from a controlled overhead-heavy copy
            # of the measured profile instead of depending on runner timing.
            pgo_profile = overhead_heavy_gpu_profile(sp_data, td, "sched_overhead.json") if sp_data else sp
            sched_bin = td / "pgo_sched"
            r2 = run([str(FLUXC), "build", str(ROOT / "tests" / "runtime" / "sched_ops.flux"),
                      "-o", str(sched_bin), "--profile-use", str(pgo_profile), "--gpu-backend", "metal", "--emit-llvm"], env=clean)
            r3 = run([str(sched_bin)], env=clean) if sched_bin.exists() else None
            r4 = run([str(FLUXC), "run", str(ROOT / "tests" / "runtime" / "sched_ops.flux"), "--gpu-backend", "metal"], env=clean)
            p9("PGO emits CPU scheduler hint for overhead-heavy GPU scheduling profile",
               r1.returncode == 0 and sp_data.get("gpu", {}).get("scheduler", {}).get("gpu_jobs", 0) > 0
               and r2.returncode == 0 and "call void @__flux_sched_apply_profile_hint(i32 1)" in r2.stdout,
               (r1.stderr, r2.stderr))
            p9("PGO scheduler hint preserves scheduler program output",
               r3 is not None and r3.returncode == 0 and r4.returncode == 0 and r3.stdout == r4.stdout,
               (r3.stderr if r3 else "", r4.stderr))

        # Report comparison, machine-readable output and report file output.
        cmp_out = td / "compare.json"
        rr = run([str(FLUXC), "report", str(thr_json), "--format", "json", "--compare", str(cpu_prof), "--out", str(cmp_out)])
        rep2 = json.loads(cmp_out.read_text()) if cmp_out.exists() else {}
        comp = rep2.get("comparison", {})
        names = {m["name"] for m in comp.get("metrics", [])}
        p9("machine-readable before/after comparison includes metric deltas",
           rr.returncode == 0 and {"wall_ns", "alloc_calls", "copy_bytes", "task_join_wait_ns", "gpu_kernel_gpu_ns"} <= names
           and all("delta" in m and "delta_pct" in m and "lower_is_better" in m for m in comp["metrics"]), rr.stderr)
        rr = run([str(FLUXC), "report", str(cpu_prof), "--format", "text", "--compare", str(thr_json)])
        p9("text before/after comparison section is rendered", rr.returncode == 0 and "Before/after comparison:" in rr.stdout, rr.stderr)

    # Part 10: CLI usability, diagnostics and installation smoke tests.
    def p10(name, ok, detail=""):
        nonlocal failures
        print(f"{'PASS' if ok else 'FAIL'} part10 {name}")
        if not ok:
            failures += 1
            if detail:
                print("  ", str(detail)[:800])

    cargo_version = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M).group(1)
    rr = run([str(FLUXC), "--version"])
    p10("--version prints the cargo package version", rr.returncode == 0 and rr.stdout.strip() == f"fluxc {cargo_version}", (rr.stdout, rr.stderr))
    rr_short = run([str(FLUXC), "-h"])
    rr_help = run([str(FLUXC), "--help"])
    rr_help_cmd = run([str(FLUXC), "help"])
    p10("help goes to stdout and exits 0",
        all(r.returncode == 0 and "USAGE:" in r.stdout and "fluxc doctor" in r.stdout and r.stderr == ""
            for r in (rr_short, rr_help, rr_help_cmd)),
        (rr_help.returncode, rr_help.stderr[:200]))
    rr_bad = run([str(FLUXC), "not-a-command"])
    p10("unknown command exits 2 with usage on stderr", rr_bad.returncode == 2 and "USAGE:" in rr_bad.stderr and rr_bad.stdout == "", rr_bad.stderr[:200])
    rr_missing = run([str(FLUXC), "check", str(ROOT / "does_not_exist_flux.flux")])
    p10("missing input file gives a clear error and nonzero exit", rr_missing.returncode != 0 and "cannot read" in rr_missing.stderr, rr_missing.stderr[:200])
    rr = run([str(FLUXC), "doctor"])
    p10("doctor reports toolchain, target and GPU backend",
        rr.returncode == 0 and f"fluxc {cargo_version} doctor" in rr.stdout and "host target:" in rr.stdout
        and "clang:" in rr.stdout and "ar:" in rr.stdout and "default GPU backend:" in rr.stdout and "status: ready" in rr.stdout,
        (rr.stdout, rr.stderr))
    part10_td = Path(tempfile.mkdtemp(prefix="flux_part10_"))
    fake_bin = part10_td / "fake_bin"
    fake_bin.mkdir()
    for tool in ("clang", "ar"):
        p = fake_bin / tool
        p.write_text("#!/bin/sh\nexit 1\n")
        os.chmod(p, 0o644)
    env_fake = dict(os.environ)
    env_fake["PATH"] = str(fake_bin)
    rr_nonx = run([str(FLUXC), "doctor"], env=env_fake)
    failing_bin = part10_td / "failing_bin"
    failing_bin.mkdir()
    for tool in ("clang", "ar"):
        p = failing_bin / tool
        p.write_text("#!/bin/sh\nexit 1\n")
        os.chmod(p, 0o755)
    env_fail = dict(os.environ)
    env_fail["PATH"] = str(failing_bin)
    rr_fail = run([str(FLUXC), "doctor"], env=env_fail)
    p10("doctor rejects missing, non-executable and failing tools",
        rr_nonx.returncode == 1 and "MISSING" in rr_nonx.stderr and "status: missing required build tools" in rr_nonx.stderr
        and rr_fail.returncode == 1 and "failed to run --version" in rr_fail.stderr
        and "status: missing required build tools" in rr_fail.stderr,
        (rr_nonx.stderr, rr_fail.stderr))
    install_dir = part10_td / "installed-prefix"
    env_install = dict(os.environ)
    env_install["PREFIX"] = str(install_dir)
    rr_install = run(["/bin/sh", str(ROOT / "scripts" / "install.sh")], env=env_install)
    installed = install_dir / "bin" / "fluxc"
    ok_install = rr_install.returncode == 0 and installed.exists() and os.access(installed, os.X_OK)
    if ok_install:
        rr_v = run([str(installed), "version"])
        hello_exe = part10_td / "installed_hello"
        rr_b = run([str(installed), "build", str(ROOT / "examples" / "hello.flux"), "-o", str(hello_exe)])
        rr_r = run([str(hello_exe)]) if hello_exe.exists() else None
        ok_install = (rr_v.returncode == 0 and rr_v.stdout.strip() == f"fluxc {cargo_version}"
                      and rr_b.returncode == 0 and rr_r is not None and rr_r.returncode == 0
                      and rr_r.stdout.strip() == "Hello, FLUX!")
    p10("install script installs a working fluxc into a prefix", ok_install, (rr_install.stdout, rr_install.stderr))
    shutil.rmtree(part10_td, ignore_errors=True)
    # Field and method visibility diagnostics must name the private member
    # and the module-qualified type, not an internal flattened symbol.
    visibility_messages = {
        "bad_struct_field_private.flux": "field 'hidden' of struct 'geo::Point' is private",
        "bad_struct_field_private_assign.flux": "field 'hidden' of struct 'geo::Point' is private",
        "bad_struct_field_private_literal.flux": "field 'hidden' of struct 'geo::Point' is private",
        "bad_struct_field_private_missing.flux": "field 'hidden' of struct 'geo::Point' is private",
        "bad_method_private.flux": "method 'secret' of type 'geo::Point' is private",
        "bad_associated_fn_private.flux": "associated function 'make' of type 'geo::Point' is private",
        "bad_impl_private_field_access.flux": "field 'hidden' of struct 'geo::Point' is private",
        "bad_method_private_cross_module_impl.flux": "method 'secret' of type 'geo::Point' is private",
        "bad_private_trait_method.flux": "method 'leak' of type 'geo::Point' is private because trait 'geo::Hidden' is private",
        "bad_private_trait_default_method.flux": "method 'leak' of type 'geo::Point' is private because trait 'geo::Hidden' is private",
        "bad_private_trait_associated_fn.flux": "associated function 'make' of type 'geo::Point' is private because trait 'geo::Hidden' is private",
        "private_field_access": "field 'hidden' of struct 'shapes::Rect' is private",
        "private_method_call": "method 'secret' of type 'shapes::Rect' is private",
        "private_associated_call": "associated function 'origin' of type 'shapes::Rect' is private",
    }
    nll_messages = {
        "bad_nll_branch_mutate_live.flux": "cannot mutate 'x' while it is borrowed",
        "bad_nll_loop_borrow_live.flux": "cannot mutate 'x' while it is borrowed",
        "bad_nll_shared_alias_live.flux": "cannot mutate 'x' while it is borrowed",
        "bad_nll_move_borrowed_live.flux": "cannot move 's' because it is borrowed",
        "bad_nll_call_alias.flux": "cannot mutate 'x' while it is borrowed",
        "bad_nll_shared_then_mut_live.flux": "cannot mutate 'x' while it is borrowed",
        "bad_nll_return_local_ref.flux": "functions cannot return references in this version of FLUX; return an owned value or use unsafe raw pointers",
        "bad_nll_return_borrow.flux": "a borrow can only be used directly in a let initializer, a call argument, or a cast to a raw pointer",
        "bad_nll_block_escape.flux": "a borrow can only be used directly in a let initializer, a call argument, or a cast to a raw pointer",
        "bad_nll_reference_field.flux": "struct fields cannot contain references in this version of FLUX",
        "bad_nll_reference_enum.flux": "enum variant fields cannot contain references in this version of FLUX",
        "bad_nll_reference_array.flux": "arrays cannot store references in this version of FLUX",
        "bad_nll_reference_vec.flux": "Vec cannot store references in this version of FLUX",
        "bad_nll_reassign_reference.flux": "cannot assign to a reference or slice binding",
        "bad_nll_borrow_of_moved.flux": "use of moved value 's'",
        "bad_nll_method_receiver_move.flux": "cannot move 'p' because it is borrowed",
        "bad_nll_method_receiver_mut.flux": "cannot mutate 'p' while it is borrowed",
        "bad_nll_method_arg_receiver_move.flux": "cannot move 'p' because it is borrowed",
        "bad_nll_borrowed_match_guard_mut.flux": "cannot mutate 'e' while it is borrowed",
        "bad_nll_borrowed_match_arm_mut.flux": "cannot mutate 'e' while it is borrowed",
        "bad_nll_compound_assign_alias.flux": "cannot mutate 'v' while it is borrowed",
        "bad_nll_index_receiver_arg_mut.flux": "cannot mutate 'v' while it is borrowed",
        "bad_nll_continue_borrow_live.flux": "cannot mutate 'x' while it is borrowed",
    }
    closure_messages = {
        "bad_closure_call_once_twice.flux": "use of moved value 'f'",
        "bad_closure_use_after_move_capture.flux": "use of moved value 's'",
        "bad_closure_mut_immutable.flux": "closure mutates captured variable 'x', but 'x' is not declared mutable",
        "bad_closure_mut_call_immutable_binding.flux": "cannot call closure 'f' because it mutates captured variables",
        "bad_closure_escape_borrow.flux": "cannot return a closure that borrows local variables",
        "bad_closure_escape_through_call.flux": "cannot use a closure that borrows local variables in a call that returns a value which may hold callables",
        "bad_closure_erased_once.flux": "cannot use a closure that moves a captured value as a plain function value",
        "bad_closure_borrow_conflict.flux": "cannot mutate 'x' while it is borrowed",
        "bad_closure_nested.flux": "nested closures are not supported yet",
        "bad_closure_gpu.flux": "this expression is not supported inside a gpu function yet",
        "bad_closure_store_borrow_vec.flux": "reference would outlive the value it borrows",
        "bad_closure_param_infer.flux": "cannot infer the type of closure parameter 'x'",
        "bad_closure_wrong_arg_type.flux": "expected i64 but found expression of type bool",
        "bad_closure_wrong_arity.flux": "closure takes 1 argument(s) but 2 were supplied",
        "bad_closure_arg_order.flux": "cannot move 'v' because it is borrowed",
        "bad_closure_arg_order_generic.flux": "cannot move 'v' because it is borrowed",
        "bad_closure_callee_field_arg.flux": "cannot move 'h' because it is borrowed",
        "bad_closure_callee_index_arg.flux": "cannot move 'calls' because it is borrowed",
        "bad_closure_escape_block.flux": "cannot let a closure that borrows local variables escape a block",
        "bad_closure_escape_match.flux": "cannot let a closure that borrows local variables escape a block",
        "bad_closure_escape_if.flux": "cannot let a closure that borrows local variables escape a block",
        "bad_closure_erase_mut.flux": "cannot use a closure that mutates captured variables as a plain function value",
    }
    io_messages = {
        "bad_format_non_printable.flux": "format does not support values of type Vec<i64>",
        "bad_print_non_printable_struct.flux": "println does not support values of type Bad",
        "bad_parse_i64_type.flux": "parse_i64 argument 1 must be str or String, found i64",
        "bad_env_or_type.flux": "env_or argument 2 must be str or String, found i64",
        "bad_set_env_arity.flux": "set_env expects a variable name and a value",
        "bad_read_file_arity.flux": "read_file expects 1 text argument(s)",
        "bad_write_file_type.flux": "write_file argument 2 must be str or String, found i64",
        "bad_builtin_format_name.flux": "reserved builtin name",
        "bad_format_fmt_type.flux": "format argument 1 must be str or String, found i64",
    }
    async_messages = {
        "bad_async_double_await.flux": "use of moved value 't'",
        "bad_async_await_non_task.flux": "join and .await expect a Task<T>, found i64",
        "bad_async_param_borrowed.flux": "async function 'f' parameter 's' must be an owned value (got &String)",
        "bad_async_return_str.flux": "async function 'f' must return an owned value or unit (got str)",
        "bad_async_method_borrowed_self.flux": "parameter 'self' must be an owned value",
        "bad_async_receiver_mutated_by_arg.flux": "cannot mutate 'h' while it is borrowed",
        "bad_method_receiver_mutated_by_arg.flux": "cannot mutate 'h' while it is borrowed",
        "bad_async_trait_method.flux": "async trait methods are not supported yet; use async free functions",
        "bad_async_trait_impl_method.flux": "async trait methods are not supported yet; use async free functions",
        "bad_async_generic_borrowed.flux": "async function 'first' parameter 'x' must be an owned value (got &String)",
        "bad_task_payload_borrowed.flux": "Task payload must be an owned value or unit (got &String)",
        "bad_spawn_borrowed.flux": "spawn target 'f' parameter 'x' must be an owned value (got &i64)",
        "bad_async_main.flux": "'main' must be a normal, non-generic function",
        "bad_async_spawn.flux": "spawn cannot target an async function; call it directly and await the returned Task",
        "bad_async_block.flux": "async blocks are not supported yet; define an async fn instead",
        "bad_async_await_in_gpu.flux": "calls are not supported inside gpu functions yet",
    }
    option_messages = {
        "bad_redefine_option.flux": "standard enum 'Option' is predeclared and cannot be redefined",
        "bad_redefine_result.flux": "standard enum 'Result' is predeclared and cannot be redefined",
        "bad_try_option_in_result.flux": "the enclosing return type must be Option<i64>",
        "bad_try_result_in_option.flux": "the enclosing return type must be Result<i64, i64>",
        "bad_try_in_non_result_fn.flux": "the enclosing return type must be Result<i64, i64>",
        "bad_try_wrong_error_type.flux": "error conversion is not supported",
        "bad_try_non_enum.flux": "'?' can only be applied to Option<T> or Result<T, E>, found i64",
        "bad_try_use_after_move.flux": "use of moved value 'r'",
        "bad_try_ctor_wrong_error.flux": "error conversion is not supported",
        "bad_bind_unit_let.flux": "cannot bind unit value to 'u'",
        "bad_try_in_closure_unknown.flux": "cannot use '?' in a closure without a known return type",
        "bad_try_in_gpu.flux": "this expression is not supported inside a gpu function yet",
        "bad_bind_unit_pattern.flux": "cannot bind unit value to 'v' in a pattern; use '()' or '_'",
        "bad_unit_pattern_nonunit.flux": "unit pattern '()' cannot match value of type i64",
    }
    for path in sorted((ROOT / "tests" / "compile_fail").glob("*.flux")):
        r = run([str(FLUXC), "check", str(path)])
        expected_msg = visibility_messages.get(path.name) or nll_messages.get(path.name) or closure_messages.get(path.name) or io_messages.get(path.name) or async_messages.get(path.name) or option_messages.get(path.name)
        ok = r.returncode != 0 and "error:" in r.stderr and (expected_msg is None or expected_msg in r.stderr)
        print(f"{'PASS' if ok else 'FAIL'} compile-fail {path.name}: {r.stderr.strip().splitlines()[0] if r.stderr.strip() else 'no diagnostic'}")
        if not ok:
            failures += 1
    for path in sorted((ROOT / "tests" / "compile_fail" / "modules_cases").glob("*/main.flux")):
        r = run([str(FLUXC), "check", str(path)])
        expected_msg = visibility_messages.get(path.parent.name)
        ok = r.returncode != 0 and "error:" in r.stderr and (expected_msg is None or expected_msg in r.stderr)
        print(f"{'PASS' if ok else 'FAIL'} compile-fail module {path.parent.name}: {r.stderr.strip().splitlines()[0] if r.stderr.strip() else 'no diagnostic'}")
        if not ok:
            failures += 1
    print(f"{failures} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
