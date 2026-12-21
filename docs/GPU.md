# FLUX GPU Support (Metal on Apple Silicon)

FLUX compiles `gpu fn` kernels to Metal Shading Language (MSL) and runs them on the real system GPU through Objective-C Metal bindings. There is no simulator, stub, or fake result path. The optional Metal command-line toolchain (`xcrun metal`) is missing on the test machine; the runtime instead compiles kernels at process start with `MTLDevice newLibraryWithSource:options:error:`, which is supported by the Metal framework and works with the full Xcode SDK.

Part 3 (December 2026) keeps the Part 2 handle/buffer-safety model and adds explicit grid/threadgroup launch, threadgroup shared memory, barriers, per-statement MSL guard optimisation, automatic threadgroup sizing aligned to the pipeline execution width, runtime-filled hidden lengths, command-encoder reuse across a batched command buffer, and `gpu.last_gpu_ns()`. The benchmark suite (`benchmarks/gpu/run.py`) compares FLUX with native Metal, C, C++ and Rust on the M3.

## Supported kernels

```flux
gpu fn add(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + b[i];
    }
}

gpu fn reduce_final(partials: &[i32], out: &mut [i32], p: usize) {
    let sh = gpu.threadgroup::<i32>(256);
    let lid = gpu.local_id();
    let mut sum: i32 = 0;
    let mut j = lid;
    while j < p {
        sum += partials[j];
        j += 256;
    }
    sh[lid] = sum;
    gpu.barrier();
    let mut stride: usize = 128;
    while stride > 0 {
        if lid < stride {
            sh[lid] += sh[lid + stride];
        }
        gpu.barrier();
        stride = stride / 2;
    }
    if lid == 0 {
        out[0] = sh[0];
    }
}
```

Allowed kernel parameter types:

- Slices: `&[f32]`, `&mut [f32]`, `&[i32]`, `&mut [i32]`. `&mut` slices allow assignments to `slice[i]`.
- Scalars: `bool`, `i32`, `i64`, `u64`, `usize`, `f32`. (`f64` is rejected: Metal on this Apple Silicon GPU does not support `double`.)

Allowed kernel body subset:

- `let` / `let mut` of scalar locals (bool, i32/i64/u64/usize, f32), assignment and compound assignment to mutable locals, `&mut` slice elements, and `out[i]` stores.
- Indexing slices (`a[i]`) and `.len()` on slices; `gpu.thread_id()` (a `usize` global thread index).
- Explicit launch/thread builtins: `gpu.local_id()` (thread index in the threadgroup), `gpu.group_id()` (threadgroup index in the grid), `gpu.group_size()` (threads per threadgroup), and `gpu.barrier()` (threadgroup memory barrier).
- Threadgroup storage: `let sh = gpu.threadgroup::<T>(len);` where `T` is `f32` or `i32` and `len` is a compile-time integer from 1 to 16384. The binding must be a direct `let`; it is declared once at the top of the MSL kernel as `threadgroup T v<bid>[len];`. Indexing uses the same bounds guards as slices: an out-of-range access returns that thread before touching memory. All threads in a group must reach `threadgroup_barrier` together; do not place a barrier after a guard that can return only some threads.
- Arithmetic, comparisons, boolean `&&`/`||`, unary `-`/`!`, bitwise ops, casts, `if`/`else` **statements** (branches must be unit/never), `while`, `for v in start..end`, `loop`, `break`, `continue`, and bare `return;`. Both `if` and `if/else` statements are accepted in kernels (Part 3 fixed the earlier `else`-block rejection).
- No function calls, no structs, `Vec`, `String`, `str`, arrays, references other than the slice parameters, nested block expressions, or value-producing `if` expressions. `out = ...` is rejected; kernels cannot return values.
- Integer division/remainder by zero in a kernel makes that thread return early. Shift counts and other integer overflow are not specially guarded in MSL.

Currently `f64` is not a GPU element or kernel scalar type. If Metal adds double support on a future OS/GPU, `is_gpu_elem`, `is_gpu_scalar`, and the MSL type table are the places to extend.

## Host-side API

| Call | Behavior |
|---|---|
| `gpu.available() -> bool` | `MTLCreateSystemDefaultDevice() != nil` |
| `gpu.alloc::<f32 or i32>(len, fill)` | Gets a shared-storage Metal buffer for `len` elements (reusing a cached buffer of the same byte size when available) and fills all `len` elements synchronously on the CPU. `len * element_size` overflow is detected in the runtime and is fatal. Returns a `GpuBuf<T>` handle; the runtime stores the element count with the buffer. |
| `gpu.read(buf, index)` | Synchronizes pending GPU work, checks `index < stored_count`, reads element at `index`, returns scalar. Out-of-range access is a fatal runtime error. |
| `gpu.write(buf, index, value)` | Synchronizes pending GPU work, checks `index < stored_count`, writes element. Requires the buffer binding to be `let mut`. Out-of-range access is fatal. |
| `gpu.launch(kernel, args...)` | Encodes one compute pass into the pending command buffer. Buffer arguments must be named `GpuBuf` variables matching kernel slice params; scalar arguments are encoded into 8-byte slots. Requires `let mut` for kernel `&mut [T]` arguments. Uses the automatic grid and threadgroup sizing below. |
| `gpu.launch_threads(kernel, grid, group, args...)` | Same as `gpu.launch`, with explicit `usize` thread count (`grid`) and threads per threadgroup (`group`). `0` for either keeps automatic sizing for that dimension. Invalid grid/threadgroup values are fatal at runtime; a group larger than `maxTotalThreadsPerThreadgroup` fails with `GPU threadgroup size exceeds device limit`. |
| `gpu.sync()` | Commits the pending command buffer (if any), waits for completion, and checks status. |
| `gpu.last_gpu_ns() -> i64` | Returns the GPU execution time in nanoseconds of the most recently completed command buffer from `MTLCommandBuffer.GPUStartTime`/`GPUEndTime`; `0` if unavailable or no command buffer has completed. Call after `gpu.sync()` or another synchronizing read/write/free. It measures GPU active time for the whole pending batch (all launches in that command buffer), not host encode or transfer time. |

`GpuBuf` is move-only and freed at scope exit by `__flux_gpu_free`. Freeing waits for pending work first, then clears the slot (invalidating its current generation) and returns the slot to a free list for reuse. The released `MTLBuffer` is kept in a bounded exact-byte-size cache (64 MB total, at most 4 buffers per size and 64 distinct sizes) so a later `gpu.alloc` of the same size reuses it; if a cache bound is reached the buffer is released immediately. The handle-slot arrays are therefore bounded by the maximum number of concurrently live buffers instead of growing forever under allocation churn. `gpu.available()` does not initialize the shader library; the program's `main` calls `__flux_gpu_init(msl_source, kernel_count)` at startup whenever at least one `gpu fn` is declared. Initialization compiles the single MSL source string for all kernels and builds one `MTLComputePipelineState` per `flux_kernel_<id>`; pipelines stay cached for the process lifetime.

`GpuBuf<T>` is represented in memory as an 8-byte signed handle `(generation << 32) | (slot + 1)`. The runtime keeps parallel `g_buffer_counts` and `g_buffer_gens` arrays; `gpu_decode_handle` (runtime-internal) validates the generation and that the slot is non-empty before any operation. A stale handle from a freed buffer (or a double free) fails as an invalid handle instead of addressing a newly allocated buffer. `__flux_gpu_alloc(count, elem_size)` checks `count * elem_size` overflow, uses a 1-byte Metal allocation for logical length 0, checks the exact-size cache, allocates a new buffer only on a miss, and records `count`; zero-length buffers reject every host index and give kernels a hidden length of 0. `gpu.alloc` always fills all `count` elements, so any old contents of a reused buffer are overwritten before it is exposed. The host read/write/fill paths validate the count and handle, then synchronize pending GPU work (`gpu_sync_locked`) before touching shared memory, because a pending command buffer may still reference the buffer. On Apple Silicon, `MTLResourceStorageModeShared` is unified memory, so no explicit host/device copy is required; the cache changes buffer allocation/release cost and retained pages, not the zero-copy mapping.

Device setup is lazy: a program with kernels calls `__flux_gpu_init` at the start of `main` (compiling MSL and building pipelines), while a program that only calls `gpu.alloc`/`gpu.read`/`gpu.write` creates the device, queue, and buffer tables on first allocation. A program with no kernels but a GPU allocation therefore works and links the Metal frameworks. Shader compilation/pipeline errors remain fatal before any kernel launch.

## Generated MSL

For a kernel with `nbuf` slice parameters, `nscalar` scalar parameters, and `nbuf` hidden slice lengths, FLUX emits parameters in this order:

1. For each slice parameter: `device const T* a{bid} [[buffer(buf_index)]]` or `device T* a{bid}` for mutable slices, indexed `0..nbuf-1`.
2. For each scalar parameter in source order: `constant ulong& s{bid} [[buffer(nbuf + scalar_index)]]`.
3. For each slice parameter in source order: `constant ulong& l{bid} [[buffer(nbuf + nscalar + slice_index)]]` (hidden length in elements).
4. `uint flux_gid_in [[thread_position_in_grid]]`. Only when used, FLUX also adds `[[thread_position_in_threadgroup]]`, `[[threadgroup_position_in_grid]]`, and `[[threads_per_threadgroup]]` parameters for local/group ID and group size.

At the top of the kernel body, FLUX emits:

- `const ulong flux_gid = (ulong)flux_gid_in;` and, when used, `flux_lid`, `flux_tgid`, and `flux_tpg` aliases.
- For each slice: a typed pointer alias `device [const] T* v{bid} = a{bid};` and `const ulong vlen_{bid} = l{bid};`.
- For each scalar: decoded local `const T v{bid} = ...;`:
  - `f32` via `flux_slot_f32(slot) = as_type<float>((uint)slot)`
  - `bool` via `(slot != 0UL)`
  - `i32` via `(int)(long)slot`
  - `i64` via `(long)slot`
  - `u64`/`usize` via `(ulong)slot`
- For each bound threadgroup array: `threadgroup T v{bid}[len];`.

### Bounds guards and Part 3 MSL optimisations

Every slice or threadgroup index still gets a guard before it can touch memory:

```metal
const ulong flux_t0 = (ulong)(index_expr);
if (flux_t0 >= vlen_7) { return; }
```

and then accesses `v7[flux_t0]`. Reads and writes both use this guard, so out-of-range slice accesses exit the thread instead of touching invalid memory. Part 3 improves the emitted code without removing checks:

- **Combined guards per statement.** For a statement such as `out[i] = a[i] + b[i]`, FLUX places all index temporaries in the statement prelude and combines their checks into one `if (t0 >= vlen_a || t1 >= vlen_b || t2 >= vlen_out) { return; }` instead of one branch per access. Shared-memory guards use `>= lenULL`.
- **Index temporary CSE.** Repeated identical index expressions inside one statement reuse the same temporary and guard condition; the access itself still happens only after the guard.
- **Sequential fallback for nested indices.** If any index expression itself contains an indexed load (for example `a[b[i]]`), guard batching is disabled for that statement and guards are emitted sequentially in evaluation order, preserving the original semantics.
- **Lexical bounds facts.** An immutable `if i < slice.len()` or `for k in 0..slice.len()` lets FLUX omit guards on accesses indexed by that immutable variable into the same slice within the guarded branch/loop. Mutable variables and other bounds are not eliminated. For shared arrays, explicit bounds facts are not inferred from runtime conditions.
- **Guard caveat.** Because index guards are placed in the statement prelude, an index expression on the right-hand side of `&&` or `||` is evaluated for guards before the condition, so an out-of-bounds RHS index can return the thread even when short-circuiting would have skipped it. Use separate guarded statements when short-circuiting matters.

`while` loops are emitted as `while (true) { <condition prelude> if (!(cond)) break; <body> }` so guard statements execute each iteration. `for` evaluates the end bound once into a temporary before the loop. Integer division/remainder inside kernels evaluate operands into temporaries, check the divisor against zero, and return if zero.

## Launch ABI and dispatch

Lowering of `gpu.launch(kernel, args...)` (and `gpu.launch_threads`) allocates two stack arrays:

- `handles[nbuf]`: one 8-byte GPU buffer handle per slice parameter.
- `slots[nscalar + nbuf]`: scalar arguments in source order, followed by reserved hidden-length slots. The host no longer loads buffer byte lengths or divides per slice per launch; `__flux_gpu_launch` validates each buffer handle and fills the trailing `nbuf` slots from the runtime's stored element counts.

Scalar encoding into 8-byte slots: `bool` zero-extended, `i32` sign-extended, `i64`/`u64`/`usize` unchanged, `f32` bitcast to `i32` then zero-extended (MSL decodes with `as_type<float>`). `f64` is not accepted.

It then calls:

```c
__flux_gpu_launch(kernel_id, handles, nbuf, slots, nslots, grid, group)
```

where `grid`/`group` are `0` for `gpu.launch` and the explicit values for `gpu.launch_threads`.

The Objective-C runtime:

- validates kernel id, argument counts, grid/threadgroup values, and every buffer handle (invalid, stale, or out-of-range handles are fatal);
- lazily creates a single `MTLCommandBuffer` and reuses one `MTLComputeCommandEncoder` for every launch in that pending command buffer (Part 2 created/ended an encoder per launch; Part 3 ends it only at sync);
- fills hidden slice lengths from `g_buffer_counts[idx]` while validating handles;
- binds buffers at indices `0..nbuf-1` with `setBuffer:offset:atIndex:`;
- binds each 8-byte slot at indices `nbuf..nbuf+nslots-1` with `setBytes:length:atIndex:`;
- chooses the threadgroup size: if `group == 0`, start from 256, clamp to `maxTotalThreadsPerThreadgroup`, align down to the pipeline `threadExecutionWidth` (fallback 32), and for a small grid shrink to the round-up multiple of the execution width; if `group > 0`, use it and fail if it exceeds `maxTotalThreadsPerThreadgroup`;
- chooses the grid: if `grid > 0`, use exactly that thread count; otherwise dispatch enough threads for the largest buffer at 4-byte elements (`(max_buffer_bytes + 3) / 4`), rounded up to a multiple of the group size (kernels without buffers dispatch one group);
- calls `dispatchThreads:threadsPerThreadgroup:` to handle non-uniform threadgroup sizes safely and returns without committing. Multiple launches are batched into the same command buffer until `gpu.sync()` or a synchronous host operation (read/write/fill/free) commits and waits;
- on completion records `gpu_last_gpu_ns = (cb.GPUEndTime - cb.GPUStartTime) * 1e9` when the timestamps are valid (`> 0` and end >= start), otherwise 0.

Every command-buffer failure, shader compilation error, pipeline creation error, or invalid handle/grid/group prints `FLUX GPU error: ...` to stderr and exits with status 1. It never silently zeros results.

## Verified on this machine

- Device: `Apple M3`, 8 GB unified memory, 8 CPU cores (4P + 4E), 10-core GPU, Metal 4 framework on macOS 27.2.0.
- `examples/gpu_add.flux` runs three kernels on real buffers and prints:
  `3`, `3` (vector add at index 0 and 1023), `10.5` (after `gpu.write` of 10.0 and 0.5 at index 3), `7` (SAXPY `2.0*3.0 + 1.0`), `42` (`i32` scale `7*6` at index 100).
- `tests/runtime/gpu_reuse.flux` performs 40 allocate/fill/read/drop cycles across five buffer sizes and prints `1560`.
- `tests/runtime/gpu_kernel_features.flux` (Part 3) verifies `gpu.launch_threads` explicit grid/group, `local_id`/`group_id`/`group_size` (`64 164 264 364`), kernel `if/else` classification (`101 20 44`), `out`-of-range slice read/write guards leaving memory unchanged (`0 0`), shared-memory out-of-range read guard (`0`), a 64-element threadgroup tree reduction (`64`), integer division-by-zero guard leaving output unchanged (`5`) then valid division (`3`), repeated explicit launches, and `gpu.last_gpu_ns() > 0` (`1`). Expected 16 lines: `64 164 264 364 101 20 44 3 3 3 0 0 64 5 3 1`.
- `tests/runtime/gpu_runtime_safety.m` (compiled directly against `runtime/flux_metal.m` by `tests/run.py`) checks multi-size cache reuse/overwrite, the 64-size and 4-per-size caps, zero-length buffers, double-free rejection, stale-handle rejection after slot reuse, `UINT64_MAX` allocation overflow rejection, invalid/stale handle rejection in `launch`, negative grid rejection, oversized threadgroup rejection, and a valid launch test with runtime-filled hidden lengths, 1,000 repeated launches, and `gpu.last_gpu_ns() > 0`.
- `tests/compile_fail/bad_gpu_threadgroup_zero.flux` and `bad_gpu_threadgroup_host.flux` verify threadgroup length bounds and host-only rejection; `bad_gpu_f64.flux` verifies `f64` rejection.
- `benchmarks/gpu/run.py` builds and runs eight workloads across FLUX, native Objective-C/Metal, C, C++, and Rust, verifies every checksum, and writes raw data to `benchmarks/results/gpu_part3.json`.

### Part 3 measured results (December 21, 2026)

Three trials per implementation/workload; median shown. Definitions: GPU time is `MTLCommandBuffer` GPUStartTime/GPUEndTime for the timed batch; wall time is around the timed launch loop and sync; setup is allocation/init/warm-up before the timed loop; utilization is `gpu_ms / wall_ms` (command-buffer active fraction, not an occupancy counter); GB/s and GFLOPS use modeled bytes/FLOPs over effective wall time for CPU and GPU GPU-time for GPU rows. Full tables and caveats are in [BENCHMARKS.md](BENCHMARKS.md).

| Workload | FLUX GPU ms | FLUX wall ms | Native Metal GPU / wall ms | C wall ms | C++ wall ms | Rust wall ms | FLUX effective GB/s or GFLOPS |
|---|---:|---:|---:|---:|---:|---:|---:|
| `vec_add` 16M f32 × 20 | 48.06 | 48.98 | 49.77 / 50.15 | 54.73 | 53.83 | 54.18 | 83.8 GB/s |
| `bandwidth` copy 16M f32 × 20 | 32.43 | 32.75 | 32.74 / 33.09 | 35.88 | 35.05 | 35.99 | 82.8 GB/s |
| `matmul` 512³ f32 × 5 | 4.32 | 4.83 | 1.68 / 2.19 | 46.38 | 46.28 | 46.33 | 310.4 GFLOPS |
| `reduce` 16M i32 × 10 | 9.69 | 10.56 | 9.55 / 9.84 | 11.07 | 10.79 | 11.53 | 69.3 GB/s |
| `image` 2048² stencil × 10 | 23.47 | 24.00 | 4.49 / 5.22 | 28.09 | 25.97 | 39.87 | 42.9 GB/s (modeled) |
| `large_scale` 64M i32 × 4 | 26.45 | 26.75 | 25.54 / 25.83 | 35.60 | 30.27 | 33.07 | 81.2 GB/s |
| `multi` 4×2M add batched | 12.82 | 15.79 | 13.04 / 16.01 | 12.68 | 12.95 | 13.62 | 78.5 GB/s |
| `fused` affine 8M × 20 | 17.75 | 18.02 | 16.62 / 16.96 | 17.86 | 18.64 | 18.72 | 75.6 GB/s |

Additional comparisons from the same run:

- **Matmul variants (FLUX):** 4×4 register-blocked explicit-grid kernel 4.32 ms GPU / 4.83 ms wall (310.4 GFLOPS) with checksum `32182`; 16×16 shared-memory tiled kernel 13.84 ms GPU / 14.34 ms wall (97.0 GFLOPS) with the same checksum. Native Metal: 1.68 ms / 2.19 ms (799.7 GFLOPS) for its primary kernel and 3.40 ms / 3.94 ms (394.3 GFLOPS) for its shared variant. The register-blocked kernel is 3.2× faster than FLUX's shared-memory variant; native is still 2.6× faster than FLUX on this workload.
- **Command batching (`multi`):** four independent 2M-element adds batched into one command buffer take 15.79 ms wall / 12.82 ms GPU (utilization 0.80) vs 24.26 ms wall / 12.50 ms GPU serialized with sync per kernel — **1.51× faster wall** (native 16.01 vs 25.83 ms, 1.61×; batching does not change the 12–13 ms total GPU work, it removes repeated wait/sync overhead).
- **Fusion (`fused`):** one fused affine kernel (`a*2+1`) takes 17.75 ms GPU / 18.02 ms wall vs the two-kernel unfused scale+bias sequence at 35.54 ms GPU / 36.09 ms wall — **2.01× faster** (native 16.62 vs 33.41 ms GPU, 1.99×), checksum `195` for both. This is an explicit fused FLUX kernel; FLUX has no automatic compiler fusion pass yet.
- **Part 3 vs Part 2 probes:** identical probes compiled with commit `9948388` and the current compiler (`benchmarks/results/gpu_part3_baseline_probes.json`): naive per-element 512³ matmul wall 37.16 → 20.33 ms (1.83×, checksum `32182` both) from MSL guard codegen; bandwidth-bound vec_add (49.88 → 50.25 ms), bandwidth (33.82 → 33.38 ms), and stencil (23.76 → 23.43 ms) are within noise; `large_scale` with `if/else` inside a kernel failed to compile before and now runs at 27.8 ms wall, checksum `1330`. The optimised explicit-grid 4×4 matmul is 4.83 ms wall vs 37.16 ms for the old naive probe (7.7×).

## Host error checking

Invalid or stale handles (including a double free and stale handles used in `launch`), out-of-range host read/write/fill indices, zero-length host access, allocation multiplication overflow, invalid launch argument counts, negative grid or group, oversized threadgroups, shader compile failures, and command-buffer failures all print `FLUX GPU error: <message>` to stderr and exit with status 1. Tests `tests/runtime/gpu_read_oob.flux` and `tests/runtime/gpu_zero_read.flux` verify that out-of-range reads fail instead of returning data or touching memory outside the buffer; `tests/runtime/gpu_reuse.flux` covers repeated reuse across sizes; `tests/runtime/gpu_runtime_safety.m` verifies double-free, stale-handle-after-reuse, overflow, and launch validation; `tests/runtime/gpu_kernel_features.flux` verifies guarded kernel slice/shared out-of-range accesses leave memory untouched; `examples/gpu_add.flux` verifies valid kernels after the bridge changes. Kernel indexing is guarded in MSL as described above.

## Limitations and next steps

- Only `f32` and `i32` GPU elements/scalars; no `f64` (Metal limitation on this hardware), `bool`, or 64-bit integer buffers.
- No atomics, simdgroup operations, textures, multiple command queues, or automatic kernel fusion. Threadgroup memory and barriers are supported, but shared layouts/cache hints are written by hand.
- No `gpu fn` calls to helper functions; shared code between CPU and GPU is not supported.
- Automatic grid sizing assumes 4-byte elements (true for current supported types); use `gpu.launch_threads` when a kernel needs a thread count unrelated to buffer size.
- MSL is compiled when the program starts, not at `fluxc` build time, because the Metal CLI toolchain is absent here. This adds startup cost for GPU programs.
- GPU kernels receive no per-kernel error reporting on the host beyond fatal runtime errors; there is no async error callback.
- The freed-buffer cache uses fixed bounds (64 MB total, 4 per size, 64 distinct sizes) and retains cached buffers until reuse or process exit; it is not tuned per workload or TTL-evicted. Allocation of an uncached size (or a size beyond the key cap) misses the cache and allocates through Metal. `gpu.alloc` always fills every element on the CPU, which costs setup time and peak RSS on large workloads (`large_scale` setup 88.5 ms / peak 550.8 MB for 2×256 MB buffers vs native 42.3 ms / 282.8 MB because native fills only the input and lets the GPU write the output).
- Remaining measured gaps: image stencil (FLUX 24.0 ms wall vs native Metal 5.2 ms) is limited by per-element slice bounds guards and 64-bit index math in MSL; matmul (4.8 vs 2.2 ms wall) is limited by guard/codegen quality and native hand-tuned kernel shape. Next work is broader GPU fact/range analysis, vector `float4` loads, and better tile/register scheduling, not removing safety checks.
