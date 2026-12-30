# Installing FLUX 0.3.0

FLUX is an experimental compiler. Version 0.3.0 has verified builds only on
Apple silicon macOS (tested on an Apple M3). Read the platform table before
installing on other systems.

## Requirements

- Rust toolchain (`cargo`, `rustc`; verified with rustc 1.100.1) to build
  `fluxc` itself.
- A C/Objective-C compiler driver available as `clang` and an archiver `ar` on
  `PATH`. `fluxc` invokes `clang` at program build time to optimize/link LLVM
  IR and to compile the FLUX C runtime static archive; `ar` builds the archive.
- No FLUX runtime library installation is needed: the C runtime is archived
  into each built program. macOS GPU programs link Foundation and Metal
  frameworks through `clang`.

Check the toolchain after installing:

```sh
fluxc doctor
fluxc version
```

`fluxc doctor` prints the host target, `clang` path/version, `ar` path, default
GPU backend and `status: ready` (exit 0). Missing `clang` or `ar` gives a
nonzero exit and a clear message.

## Option 1: install script (macOS and Linux)

From a checkout:

```sh
./scripts/install.sh                 # installs to ~/.local/bin/fluxc
./scripts/install.sh --prefix /opt/flux   # installs to /opt/flux/bin/fluxc
PREFIX=/usr/local ./scripts/install.sh    # prefix from environment
```

The script checks for `cargo`, `clang` and `ar`, runs
`cargo build --release --locked`, copies `target/release/fluxc` to
`<prefix>/bin/fluxc` with mode 0755 and prints a PATH hint. Add
`<prefix>/bin` to `PATH` if needed.

## Option 2: build and copy manually

```sh
cargo build --release --locked
./target/release/fluxc version
install -m 0755 target/release/fluxc "$HOME/.local/bin/fluxc"
```

`make build`, `make test`, `make install` and `make release-check` wrap the
common commands. `make test` runs the Rust unit tests and the full Python test
suite.

To uninstall, delete the `fluxc` binary. The optional build cache lives under
the system temporary directory (`fluxc-cache`), or under `FLUXC_CACHE_DIR` when
set; delete that directory to clear cached native builds. Set
`FLUXC_CACHE_DIR=""` to disable the cache.

## First program

```sh
cat > hello.flux <<'EOF'
fn main() -> i32 {
    println("Hello, FLUX!");
    return 0;
}
EOF
fluxc run hello.flux
fluxc build hello.flux -o hello
./hello
```

`fluxc build` needs `clang` and `ar`. GPU programs on macOS also need Metal
frameworks supplied by the OS; `fluxc build --emit-msl file.flux` prints
generated shading language without running it.

## Reproducible build instructions

The checkout pins crate versions in `Cargo.lock`, and `build.rs` compiles the
C/Objective-C runtime with the system `clang`.

1. Record the toolchain:

   ```sh
   rustc --version
   cargo --version
   clang --version
   ar --version 2>/dev/null || true
   uname -a
   git rev-parse HEAD
   ```

2. Build with the lock file and without mutable local changes:

   ```sh
   git status --short
   cargo build --release --locked --offline
   ```

   Remove `--offline` only if the Cargo registry cache on the machine is
   empty. `Cargo.toml` enables `opt-level = 2` and thin LTO for release.

3. Run the verification suites:

   ```sh
   cargo test --release --locked
   python3 -u tests/run.py
   ./target/release/fluxc doctor
   ```

4. Benchmark with the commands in
   [FINAL_BENCHMARKS.md](FINAL_BENCHMARKS.md). Benchmarks are timing-dependent
   and are not part of a reproducible build check.

Bit-for-bit identical executables are **not** claimed across different clang,
linker, SDK or OS versions. Generated programs embed a system-clang-compiled
runtime archive and Metal shader source where applicable. On identical
toolchains, compare `shasum -a 256 target/release/fluxc` between clean builds.
The build cache is keyed by exact optimized LLVM IR, runtime archive, host
triple, host CPU model, clang identity, optimization level and GPU mode, so a
cached build does not re-run code generation.

## Platform support status

| Platform | Compiler + CPU runtime | GPU | Verification status |
|---|---|---|---|
| macOS arm64 (Apple silicon) | Supported | Metal default; Vulkan only through MoltenVK translation | **Verified** on Apple M3 (8 CPU cores, 8 GB unified memory) on 2026-12-27 |
| macOS x86-64 | Generic clang/ObjC code paths present | Metal possible in code | Not tested in this release |
| Linux x86-64 | POSIX/pthread runtime and ELF paths present, including optional `FLUX_AFFINITY=1` | Vulkan path present (default backend on non-macOS) | **CI-verified** (build, Cargo tests and FLUX suite on GitHub `ubuntu-24.04`, 2026-12-30); Vulkan runtime skipped because the runner has no Vulkan loader/device |
| Linux arm64 | Generic Linux paths present | Vulkan path present | **CI-verified** (build, Cargo tests and FLUX suite on GitHub `ubuntu-24.04-arm`, 2026-12-30); Vulkan runtime skipped because the runner has no Vulkan loader/device |
| Windows | Not supported: POSIX threads, `fork`/`exec` style process handling, dlopen and Objective-C frameworks are not ported | Not supported | Not supported |

The GitHub Actions workflow [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) runs on macOS arm64 and Linux arm64/x86-64. Linux CI verifies the compiler, Cargo tests, FLUX test suite and SPIR-V validation on hosted runners; native Vulkan execution and performance still need hardware verification. See the workflow runs at <https://github.com/Cr3D0o/flux-language/actions>.

GPU backend status:

- **Metal**: real Apple M3 GPU; verified by the GPU, scheduler, profiler and
  game suites. Shaders are compiled by Metal at program startup because the
  Metal command-line toolchain is not installed on the test machine.
- **Vulkan**: tested only through MoltenVK on Apple M3. Native vendor Vulkan
  drivers and performance are unverified. Numbers from MoltenVK are
  translation-layer numbers.
- **CUDA** and **ROCm/HIP**: compiler/runtime code and diagnostics exist, but
  this machine has no NVIDIA or AMD GPU and no CUDA/ROCm installation. Hardware
  execution, kernel compilation through NVRTC/hipRTC and numerical results are
  **unverified**; these backends are not claimed to work on hardware until
  tested there.

## Known installation limits

- `fluxc` never bundles `clang` or `ar`; both must be installed.
- The compiler has no package manager and no module system. The install script
  installs only the `fluxc` binary.
- Built programs currently have no runtime `argv` API; command-line arguments
  after `--` are passed through by `fluxc run`, but FLUX programs cannot read
  them yet.
- macOS hardware performance counters and energy measurement are unavailable
  here (`powermetrics` requires administrator rights). Benchmark reports record
  energy as not measured.
- Programs that use GPU kernels depend on the vendor framework/runtime of the
  selected backend. Missing backends fail at the first launch with a diagnostic;
  compile-only validation is not proof of hardware execution.
