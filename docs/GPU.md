# FLUX GPU Support (Metal on Apple Silicon)

FLUX compiles `gpu fn` kernels to Metal Shading Language (MSL) and runs them on the real system GPU through Objective-C Metal bindings. There is no simulator, stub, or fake result path. The optional Metal command-line toolchain (`xcrun metal`) is missing on the test machine; the runtime instead compiles kernels at process start with `MTLDevice newLibraryWithSource:options:error:`, which is supported by the Metal framework and works with the full Xcode SDK.

Part 3 (December 2026) keeps the Part 2 handle/buffer-safety model and adds explicit grid/threadgroup launch, threadgroup shared memory, barriers, per-statement MSL guard optimisation, automatic threadgroup sizing aligned to the pipeline execution width, runtime-filled hidden lengths, command-encoder reuse across a batched command buffer, and `gpu.last_gpu_ns()`. The benchmark suite (`benchmarks/gpu/run.py`) compares FLUX with native Metal, C, C++ and Rust on the M3.

Part 4 (concurrency) did not change the Metal backend. It adds CPU runtime task-state/completion primitives (lock-free job states, join wait-stripes and one-shot completion events `__flux_completion_new/signal/wait/free`), which are C-runtime ABI only (not FLUX syntax).

Part 6 (CPU/GPU execution and scheduling, December 2026) adds non-blocking GPU futures (`gpu.launch_async`, `gpu.launch_async_threads`, `gpu.submit`, `gpu.wait`, `gpu.done`, `gpu.future_gpu_ns`) and an adaptive `sched.*` API that runs `add_f32`, `scale_f32`, `stencil_i32`, `matmul_f32` and `reduce_i32` on the CPU, the GPU, or both (hybrid), with synchronous and `_async` forms. The scheduler works directly on shared-storage `GpuBuf` handles (zero host/device copies on Apple unified memory) and uses measured CPU/GPU rates, per-op hybrid contention, memory-pressure checks, buffer dependency waits and bounded async task slots. Earlier synchronous launches still work unchanged; `gpu.sync()` now also waits for any scheduler tasks that reference its buffers.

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
- Threadgroup storage: `let sh = gpu.threadgroup::<T>(len);` where `T` is `f32` or `i32` and `len` is a compile-time integer from 1 to 8192. The binding must be a direct `let`; it is declared once at the top of the MSL kernel as `threadgroup T v<bid>[len];`. Both each array and the sum of all threadgroup arrays in one kernel are compile-time checked: the total must not exceed 32768 bytes (32 KB, the M3 device's `maxThreadgroupMemoryLength`). Indexing uses the same bounds guards as slices: an out-of-range access returns that thread before touching memory. All threads in a group must reach `threadgroup_barrier` together; do not place a barrier after a guard that can return only some threads.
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

### Async GPU futures (Part 6)

| Call | Behavior |
|---|---|
| `gpu.launch_async(kernel, args...) -> i64` | Encodes the kernel, commits the pending command buffer and returns a future token immediately. Does not wait. |
| `gpu.launch_async_threads(kernel, grid, group, args...) -> i64` | Same with explicit grid and threadgroup size. |
| `gpu.submit() -> i64` | Commits the currently batched pending command buffer and returns a future token. The token is `<= 0` if there is no pending work or the GPU is unavailable/disabled. |
| `gpu.wait(future) -> bool` | Waits for the command buffer that owns the future and returns `true`; invalid or stale tokens return `false` without terminating. |
| `gpu.done(future) -> bool` | Non-blocking poll for completion; returns `false` for invalid, stale, or still-running tokens. |
| `gpu.future_gpu_ns(future) -> i64` | GPU active time of the completed future's command buffer, or `0` if the token is invalid, not done, or timing is unavailable. |

Futures use a bounded 256-slot table with generation-tagged tokens stored in the same 64-bit style as buffer handles. A slot becomes reusable after `gpu.wait` completes (or when a completed slot is recycled), and its old token becomes stale (`wait` returns `false`). If all 256 slots are filled with in-flight work, the next submit waits for slot 0 and recycles it. Multiple command buffers can be in flight on one `MTLCommandQueue` and complete in submission order. Before host access to a buffer (`gpu.read`, `gpu.write`, `gpu.alloc` reuse, `gpu.alloc` fill, `gpu.free` or synchronous `gpu.launch` validation/sync), the runtime waits for in-flight futures that reference that buffer. If a buffer goes out of scope while a future is still running, the runtime still holds the Metal buffer until the future finishes. A valid future whose command buffer failed is fatal through `gpu.wait` (`FLUX GPU error`, exit 1); invalid or stale tokens are non-fatal `false`/`0`. Completed futures drop their command-buffer and handle references after recording GPU time.

### Adaptive CPU/GPU scheduler API (Part 6)

The scheduler exposes fixed CPU and Metal kernels for five operations on `GpuBuf` handles:

| Synchronous call | Async call (returns `i64` task token) | Result |
|---|---|---|
| `sched.add_f32(out, a, b)` | `sched.add_f32_async(out, a, b)` | `out[i] = a[i] + b[i]` (`f32`) |
| `sched.scale_f32(out, a, alpha)` | `sched.scale_f32_async(out, a, alpha)` | `out[i] = a[i] * alpha` (`f32`) |
| `sched.stencil_i32(out, input, w, h)` | `sched.stencil_i32_async(out, input, w, h)` | 5-point stencil on a `w * h` `i32` image (weights 4,1,1,1,1, wrapping 32-bit sum) |
| `sched.matmul_f32(out, a, b, n)` | `sched.matmul_f32_async(out, a, b, n)` | `n x n` `f32` matrix multiply |
| `sched.reduce_i32(a) -> i64` | (not async) | 32-bit wrapping sum over all elements, sign-extended to `i64` |

All buffer arguments must be named `GpuBuf` variables with matching element types. `add_f32`, `stencil_i32` and `matmul_f32` reject an output that aliases an input; `scale_f32` supports in-place `out == a` because every element is independent and hybrid ranges are disjoint. Sizes are validated at runtime (for example `buffer length mismatch`); zero-length buffers are no-ops and `reduce_i32` returns `0`.

Control, selection and telemetry calls:

| Call | Behavior |
|---|---|
| `sched.mode_auto()`, `mode_cpu()`, `mode_gpu()`, `mode_hybrid()` | Mode constants `0, 1, 2, 3`. `auto` is the default; it picks the cheapest of CPU, GPU and hybrid from the calibrated cost model. `cpu`/`gpu` force that device; `hybrid` splits each operation between CPU and GPU. |
| `sched.set_mode(mode)` / `sched.get_mode()` | Set or read the mode; an invalid mode is a runtime error. Forced CPU/GPU modes do not run calibration. |
| `sched.available() -> bool` | True when a Metal device exists and `FLUX_DISABLE_GPU` is not set. Memory pressure is reported separately by `sched.memory_pressure()` and forces auto plans to CPU. |
| `sched.calibrate()` | Measures sustained CPU/GPU bandwidth and matmul rates, dispatch/encode/roundtrip overheads, and per-op hybrid contention factors. Runs automatically on the first hybrid/auto plan. |
| `sched.set_memory_budget(bytes)` / `sched.memory_pressure() -> bool` | `bytes <= 0` restores automatic memory-pressure probing; a positive budget forces pressure when the system is short of memory. Under pressure, auto falls back to CPU and counts skipped GPU jobs. |
| `sched.set_latency_mode(on)` / `sched.latency_mode() -> bool` | Latency preference hook (currently stored and reported; the cost model uses the measured hybrid contention factor directly). |
| `sched.last_target() -> i32` | Last operation target: `0` CPU, `1` GPU, `2` hybrid (synchronous ops only). |
| `sched.last_cpu_elems()`, `sched.last_gpu_elems()` | Element split of the last operation (`i64`). |
| `sched.last_cpu_ns()`, `sched.last_gpu_ns()`, `sched.last_sync_ns()`, `sched.last_transfer_bytes()` | Last operation timing/transfer counters; transfer bytes are zero on unified memory |
| `sched.stats_reset()` | Zero job, skipped, copy, sync and sync-time counters. |
| `sched.stats_cpu_jobs()`, `stats_gpu_jobs()`, `stats_hybrid_jobs()`, `stats_skipped_gpu()` | Cumulative job counts (`i64`). Skipped GPU counts auto jobs that ran on CPU while a GPU was present/enabled, including memory-pressure fallbacks. |
| `sched.stats_copies_bytes()`, `stats_syncs()`, `stats_sync_ns()` | Cumulative host/device copy bytes (zero on unified memory), explicit sync count and sync time. |
| `sched.cpu_bandwidth_mbps()`, `gpu_bandwidth_mbps()`, `gpu_launch_ns()` | Calibrated CPU/GPU bandwidth (MB/s) and measured GPU launch/roundtrip latency (ns). |
| `sched.wait(task) -> bool`, `sched.done(task) -> bool` | Wait for or poll an async task token; invalid or stale tokens return `false` without terminating. |
| `sched.task_target(task) -> i32` | Target chosen for the task (`0` CPU, `1` GPU, `2` hybrid), or `-1` for an invalid/stale token. |
| `sched.task_gpu_ns(task) -> i64` | GPU time of a completed task, or `0` if invalid/not done/CPU-only. |

Async tasks are real `NSThread` workers (not blocking wrappers around a queue). Each task runs its plan immediately: CPU work uses `__flux_rt_parallel_for`, GPU work encodes and commits its own command buffer, and hybrid work runs the CPU side concurrently with the GPU side. Task tokens use a separate bounded 256-slot generation table; after 256 slots, finished slots are recycled and old tokens become stale. When an async task is created, the runtime records the buffers it uses and waits only for earlier tasks that touch those buffers (per-buffer dependency waits, including CPU and hybrid dependencies). Buffers are pinned until all tasks that reference them finish, so a buffer may leave scope while its task is still in flight. Synchronous queued GPU scheduler operations also wait for earlier scheduler tasks touching their buffers before encoding, without flushing unrelated pending GPU batches; `sched.wait` waits on the task, and `gpu.sync()`, host access and `gpu.launch` wait for tasks touching their handles. Task workers never take the global runtime `@synchronized` lock; stats are collected by the caller under that lock.

`GpuBuf` is move-only and freed at scope exit by `__flux_gpu_free`. Freeing waits for pending work first, then clears the slot (invalidating its current generation) and returns the slot to a free list for reuse. The released `MTLBuffer` is kept in a bounded exact-byte-size cache (64 MB total, at most 4 buffers per size and 64 distinct sizes) so a later `gpu.alloc` of the same size reuses it; if a cache bound is reached the buffer is released immediately. The handle-slot arrays are therefore bounded by the maximum number of concurrently live buffers instead of growing forever under allocation churn. `gpu.available()` does not initialize the shader library; the program's `main` calls `__flux_gpu_init(msl_source, kernel_count)` at startup whenever at least one `gpu fn` is declared. Initialization compiles the single MSL source string for all kernels and builds one `MTLComputePipelineState` per `flux_kernel_<id>`; pipelines stay cached for the process lifetime.

The runtime's pending command buffer/encoder and last GPU-time state are protected by `@synchronized` across `__flux_gpu_launch`, `__flux_gpu_sync` and `__flux_gpu_last_gpu_ns`, so concurrent host launch calls are serialized rather than corrupting shared state (launch order between concurrent host tasks is not deterministic). `GpuBuf` remains move-only and cannot be passed to `spawn` tasks.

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
- **Guard ordering before loads and division.** All pending combined guards are flushed into the statement prelude before integer division/remainder materialises its operand loads, so `a[i] / b[i]` (with unequal slice lengths) never reads `b[i]` before `b`'s bounds check. Compound `/=` and `%=` on integer places evaluate the divisor into a temporary, return the thread if the divisor is zero, and only then modify the place. `tests/runtime/gpu_div_guard_order.flux` covers let/assign/if/while/for expressions and compound division/remainder with unequal lengths and zero divisors.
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
- `tests/runtime/gpu_div_guard_order.flux` checks guard-before-load order with `a` length 4 and `b` length 2 across let, assignment, `if`, `while`, `for`, compound `/=` and compound `%=`: `a[i]/b[i]` is 5 for in-range indices, out-of-range threads must return without writing their sentinel `7`, and zero compound divisors leave outputs untouched. Expected 15 lines: `5 7 5 7 5 7 5 7 5 7 5 5 7 7 7`.
- `tests/runtime/gpu_runtime_safety.m` (compiled directly against `runtime/flux_metal.m` by `tests/run.py`) checks multi-size cache reuse/overwrite, the 64-size and 4-per-size caps, zero-length buffers, double-free rejection, stale-handle rejection after slot reuse, `UINT64_MAX` allocation overflow rejection, invalid/stale handle rejection in `launch`, negative grid rejection, oversized threadgroup rejection, a valid launch test with runtime-filled hidden lengths, 1,000 repeated launches, and `gpu.last_gpu_ns() > 0`, and a 2,000-cycle allocate/launch/sync/read/free churn test.
- `tests/compile_fail/bad_gpu_threadgroup_zero.flux`, `bad_gpu_threadgroup_too_large.flux`, `bad_gpu_threadgroup_total.flux`, and `bad_gpu_threadgroup_host.flux` verify threadgroup length bounds, the 32 KB per-kernel total limit, and host-only rejection; `bad_gpu_f64.flux` verifies `f64` rejection. A launch-order test confirms `gpu.launch_threads` evaluates `grid`, `group`, then kernel arguments in source order.
- `benchmarks/gpu/run.py` builds and runs eight workloads across FLUX, native Objective-C/Metal, C, C++, and Rust, verifies every checksum, and writes raw data to `benchmarks/results/gpu_part3.json`.

### Part 3 measured results (December 21, 2026)

Three trials per implementation/workload; median shown. Definitions: GPU time is `MTLCommandBuffer` GPUStartTime/GPUEndTime for the timed batch; wall time is around the timed launch loop and sync; setup is allocation/init/warm-up before the timed loop; utilization is `gpu_ms / wall_ms` (command-buffer active fraction, not an occupancy counter); GB/s and GFLOPS use modeled bytes/FLOPs over effective wall time for CPU and GPU GPU-time for GPU rows. Full tables and caveats are in [BENCHMARKS.md](BENCHMARKS.md).

| Workload | FLUX GPU ms | FLUX wall ms | Native Metal GPU / wall ms | C wall ms | C++ wall ms | Rust wall ms | FLUX effective GB/s or GFLOPS |
|---|---:|---:|---:|---:|---:|---:|---:|
| `vec_add` 16M f32 × 20 | 47.93 | 48.33 | 48.70 / 49.04 | 53.53 | 52.78 | 53.53 | 84.0 GB/s |
| `bandwidth` copy 16M f32 × 20 | 31.72 | 32.39 | 32.49 / 33.03 | 35.88 | 34.91 | 35.68 | 84.6 GB/s |
| `matmul` 512³ f32 × 5 | 4.07 | 4.77 | 2.19 / 2.52 | 46.30 | 46.27 | 46.36 | 329.7 GFLOPS |
| `reduce` 16M i32 × 10 | 10.65 | 11.22 | 11.89 / 12.38 | 13.44 | 12.34 | 11.15 | 63.0 GB/s |
| `image` 2048² stencil × 10 | 21.85 | 22.21 | 4.19 / 4.49 | 27.84 | 25.94 | 39.42 | 46.1 GB/s (modeled) |
| `large_scale` 64M i32 × 4 | 25.82 | 26.18 | 25.16 / 25.71 | 34.99 | 30.04 | 33.34 | 83.2 GB/s |
| `multi` 4×2M add batched | 12.81 | 16.00 | 14.04 / 17.43 | 12.97 | 12.75 | 13.46 | 78.6 GB/s |
| `fused` affine 8M × 20 | 16.02 | 16.36 | 16.16 / 16.50 | 17.58 | 16.97 | 17.38 | 83.8 GB/s |

Additional comparisons from the same run:

- **Matmul variants (FLUX):** 4×4 register-blocked explicit-grid kernel 4.07 ms GPU / 4.77 ms wall (329.7 GFLOPS) with checksum `32182`; 16×16 shared-memory tiled kernel 13.91 ms GPU / 14.42 ms wall (96.5 GFLOPS) with the same checksum. Native Metal: 2.19 ms / 2.52 ms (612.5 GFLOPS) for its primary kernel and 3.77 ms / 4.26 ms (355.9 GFLOPS) for its shared variant. The register-blocked kernel is 3.4× faster in GPU time than FLUX's shared-memory variant; native is still about 1.9× faster in wall time (1.86× GPU) than FLUX on this workload.
- **Command batching (`multi`):** four independent 2M-element adds per batch in one command buffer (10 batches, one sync each) take 16.00 ms wall / 12.81 ms GPU (utilization 0.80) vs 28.01 ms wall / 13.63 ms GPU serialized with sync per kernel — **1.75× faster wall by medians** (runner's median per-trial ratio 1.82×; native 17.43 vs 25.93 ms, 1.49×). Batching does not change the ~13–14 ms total GPU work; it removes repeated commit/wait gaps.
- **Fusion (`fused`):** one fused affine kernel (`a*2+1`) takes 16.02 ms GPU / 16.36 ms wall vs the two-kernel unfused scale+bias sequence at 32.31 ms GPU / 32.79 ms wall — **2.01× faster** (native 16.16 vs 32.69 ms GPU, 2.00×), with both fused and unfused checksums verified as `195` (including the FLUX and native unfused output buffers). This is an explicit fused FLUX kernel; FLUX has no automatic compiler fusion pass yet.
- **Part 3 vs Part 2 probes:** identical probes compiled with commit `9948388` and the current compiler (`benchmarks/results/gpu_part3_baseline_probes.json`): naive per-element 512³ matmul wall 37.16 → 20.33 ms (1.83×, checksum `32182` both) from MSL guard codegen; bandwidth-bound vec_add (49.88 → 50.25 ms), bandwidth (33.82 → 33.38 ms), and stencil (23.76 → 23.43 ms) are within noise; `large_scale` with `if/else` inside a kernel failed to compile before and now runs at 27.8 ms wall, checksum `1330`. The optimised explicit-grid 4×4 matmul is 4.77 ms wall vs 37.16 ms for the old naive probe (7.8×).

## Host error checking

Invalid or stale handles (including a double free and stale handles used in `launch`), out-of-range host read/write/fill indices, zero-length host access, allocation multiplication overflow, invalid launch argument counts, negative grid or group, oversized threadgroups, shader compile failures, and command-buffer failures all print `FLUX GPU error: <message>` to stderr and exit with status 1. Tests `tests/runtime/gpu_read_oob.flux` and `tests/runtime/gpu_zero_read.flux` verify that out-of-range reads fail instead of returning data or touching memory outside the buffer; `tests/runtime/gpu_reuse.flux` covers repeated reuse across sizes; `tests/runtime/gpu_runtime_safety.m` verifies double-free, stale-handle-after-reuse, overflow, launch validation and 2,000-cycle launch/free churn; `tests/runtime/gpu_kernel_features.flux` and `gpu_div_guard_order.flux` verify guarded kernel slice/shared/division accesses leave memory untouched and load only after guards; `examples/gpu_add.flux` verifies valid kernels after the bridge changes. Kernel indexing is guarded in MSL as described above.

## GPU compiler investigation outcomes

| Requested investigation | Part 3 outcome |
|---|---|
| Better GPU intermediate representation | Retained the checked-AST to MSL emitter (`src/metal.rs`) rather than introducing a new GPU IR; added structured index-temp/guard state and known-bounds facts in that emitter. A separate SSA GPU IR with typed passes is still future work. |
| Compile-time kernel specialisation | Kernels are emitted with statically known name/id, parameter buffer indices, element types, scalar decoding, and optional builtins (local/group parameters are omitted when unused). Scalar argument values are not specialised at compile time; they stay runtime slots. Each kernel gets one cached `MTLComputePipelineState`. |
| Constant propagation | FLUX emits `const` aliases for immutable kernel locals and evaluates `const` declarations at compile time; Metal's compiler performs additional constant folding. No standalone FLUX MSL constant-propagation pass yet. |
| Dead-code elimination | FLUX eliminates proven-redundant slice bounds guards via lexical facts, deduplicates identical index temporaries/guard conditions per statement, and omits unused builtin parameters; Metal's compiler removes dead MSL code. No standalone FLUX MSL DCE pass yet. |
| GPU-specific vectorisation | Not implemented in FLUX (one thread per output element, scalar MSL); `float4` loads and multi-element per-thread work are future work. This is the main `image`/`matmul` gap against native Metal. |
| Automatic threadgroup configuration | Implemented at runtime: start from 256, clamp to `maxTotalThreadsPerThreadgroup`, align to `threadExecutionWidth`, shrink for tiny grids; `gpu.launch_threads` overrides and validates group size against the device limit. |
| Kernel optimisation based on workload characteristics | Implemented automatic grid sizing from the largest buffer (4-byte elements), encoder reuse across batched launches, runtime-filled hidden lengths, and per-kernel pipeline caching. Workload-specific algorithms (4×4 register blocking, shared-memory tiling, tree reductions, explicit fusion) are written in the benchmark kernels; there is no automatic autotuner or fusion pass yet. |

## Limitations and next steps

- Only `f32` and `i32` GPU elements/scalars; no `f64` (Metal limitation on this hardware), `bool`, or 64-bit integer buffers.
- No atomics, simdgroup operations, textures, multiple command queues, or automatic kernel fusion. Threadgroup memory and barriers are supported, but shared layouts/cache hints are written by hand.
- No `gpu fn` calls to helper functions; shared code between CPU and GPU is not supported.
- Automatic grid sizing assumes 4-byte elements (true for current supported types); use `gpu.launch_threads` when a kernel needs a thread count unrelated to buffer size.
- MSL is compiled when the program starts, not at `fluxc` build time, because the Metal CLI toolchain is absent here. This adds startup cost for GPU programs.
- GPU kernels receive no per-kernel error reporting on the host beyond fatal runtime errors; there is no async error callback.
- The freed-buffer cache uses fixed bounds (64 MB total, 4 per size, 64 distinct sizes) and retains cached buffers until reuse or process exit; it is not tuned per workload or TTL-evicted. Allocation of an uncached size (or a size beyond the key cap) misses the cache and allocates through Metal. `gpu.alloc` always fills every element on the CPU, which costs setup time and peak RSS on large workloads (`large_scale` setup 82.8 ms / peak 551.0 MB for 2×256 MB buffers vs native 41.4 ms / 282.9 MB because native fills only the input and lets the GPU write the output).
- Remaining measured gaps: image stencil (FLUX 22.2 ms wall vs native Metal 4.5 ms in the Part 3 suite) is limited by per-element slice bounds guards and 64-bit index math in MSL; matmul (4.8 vs 2.5 ms wall in Part 3) is limited by guard/codegen quality and native hand-tuned kernel shape. Next work is broader GPU fact/range analysis, vector `float4` loads, and better tile/register scheduling, not removing safety checks.

### Part 6 scheduler results and limits

Three-trial medians from `python3 benchmarks/sched/run.py --trials 3 --out benchmarks/results/part6.json` (full tables, resources and caveats in [BENCHMARKS.md](BENCHMARKS.md)):

- 512³ matmul: CPU 13.400 ms, GPU 4.993 ms (2.68× faster), hybrid 6.629 ms, auto 5.768 ms (GPU selected in all trials), native Metal 4.210 ms.
- 2048² stencil: CPU 11.071 ms, GPU 22.082 ms (GPU is 2× slower), hybrid 8.919 ms, auto 11.294 ms (CPU in two trials, hybrid in one), native Metal equivalent 31.925 ms. 16M reduction: CPU 6.885 ms, GPU 12.083 ms, hybrid 9.419 ms, auto CPU 7.753 ms, native 9.259 ms. Auto keeps both off pure GPU and counts skipped GPU jobs.
- 16M add: auto GPU 25.032 ms, CPU 27.405 ms, GPU 27.255 ms, hybrid 27.712 ms, native 24.500 ms (memory-bound near tie). Mixed async stencil+matmul: hybrid 9.815 ms, auto 13.948 ms (trial 0 hybrid stencil+GPU matmul 9.30 ms; trials 1–2 CPU stencil+GPU matmul 15.65/13.95 ms), CPU 18.601 ms, GPU 17.282 ms, native 19.357 ms. Multi 20 async 4M adds: forced CPU 14.445 ms, GPU 14.386 ms, auto mixed 15.253 ms, native 14.945 ms (auto mixing was slower).
- Unified-memory scheduler staging copies/transfers are 0 in every mode; peak RSS for auto/hybrid is 582 MB vs 268–306 MB forced because calibration temporarily allocates 16M CPU buffers plus Metal calibration buffers (released before timed work). Process CPU cores averaged 2.19 (auto), 4.17 (CPU), 3.29 (hybrid), 0.26 (GPU), 0.23 (native) over whole processes including calibration/startup. Energy was not measured (`powermetrics` needs administrator rights here).

Part 6 limitations: only the five listed scheduler operations and `f32`/`i32` elements are supported; static reduction is not async and auto does not split reductions; calibration adds startup time and peak RSS; auto selection thresholds (25% predicted hybrid gain, 12% for stencil) leave near-ties to CPU and can vary with load/GPU clock; each async task uses its own `NSThread` rather than a worker pool; dependency tracking is per-buffer waits, not a general DAG; all futures share one Metal queue and complete in order; command-buffer failures remain fatal; no energy telemetry. Sync queued GPU scheduler operations wait for earlier async tasks on their buffers before encoding (tested in `sched_async.flux` for CPU-task and GPU-task chains followed by `gpu.submit()`). Tests: `tests/runtime/gpu_async_futures.flux`, `sched_ops.flux`, `sched_async.flux`, `sched_cpu_only.flux` (`FLUX_DISABLE_GPU=1`), runtime-fail `sched_bad_mode.flux`/`sched_bad_len.flux`, and `gpu_runtime_safety.m` modes `sched_async_free` and `future_safety` (compiled with `runtime/flux_rt.c` and `-pthread`).
