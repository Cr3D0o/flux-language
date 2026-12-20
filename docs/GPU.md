# FLUX GPU Support (Metal on Apple Silicon)

FLUX compiles `gpu fn` kernels to Metal Shading Language (MSL) and runs them on the real system GPU through Objective-C Metal bindings. There is no simulator, stub, or fake result path. The optional Metal command-line toolchain (`xcrun metal`) is missing on the test machine; the runtime instead compiles kernels at process start with `MTLDevice newLibraryWithSource:options:error:`, which is supported by the Metal framework and works with the full Xcode SDK.

## Supported kernels

```flux
gpu fn add(a: &[f32], b: &[f32], out: &mut [f32]) {
    let i = gpu.thread_id();
    if i < a.len() {
        out[i] = a[i] + b[i];
    }
}

gpu fn saxpy(a: &[f32], x: &[f32], y: &mut [f32], alpha: f32) {
    let i = gpu.thread_id();
    if i < x.len() {
        y[i] = alpha * x[i] + y[i];
    }
}
```

Allowed kernel parameter types:

- Slices: `&[f32]`, `&mut [f32]`, `&[i32]`, `&mut [i32]`. `&mut` slices allow assignments to `slice[i]`.
- Scalars: `bool`, `i32`, `i64`, `u64`, `usize`, `f32`. (`f64` is rejected: Metal on this Apple Silicon GPU does not support `double`.)

Allowed kernel body subset:

- `let` / `let mut` of scalar locals (bool, i32/i64/u64/usize, f32), assignment and compound assignment to mutable locals, `&mut` slice elements, and `out[i]` stores.
- Indexing slices (`a[i]`) and `.len()` on slices; `gpu.thread_id()` (a `usize` global thread index).
- Arithmetic, comparisons, boolean `&&`/`||`, unary `-`/`!`, bitwise ops, casts, `if`/`else` **statements** (branches must be unit/never), `while`, `for v in start..end`, `loop`, `break`, `continue`, and bare `return;`.
- No function calls, no structs, `Vec`, `String`, `str`, arrays, references other than the slice parameters, nested block expressions, or value-producing `if` expressions. `out = ...` is rejected; kernels cannot return values.
- Integer division/remainder by zero in a kernel makes that thread return early. Shift counts and other integer overflow are not specially guarded in MSL.

Currently `f64` is not a GPU element or kernel scalar type. If Metal adds double support on a future OS/GPU, `is_gpu_elem`, `is_gpu_scalar`, and the MSL type table are the places to extend.

## Host-side API

| Call | Behavior |
|---|---|
| `gpu.available() -> bool` | `MTLCreateSystemDefaultDevice() != nil` |
| `gpu.alloc::<f32 or i32>(len, fill)` | Allocates a shared-storage Metal buffer for `len` elements and fills it synchronously on the CPU. `len * element_size` overflow is detected in the runtime and is fatal. Returns a `GpuBuf<T>` handle; the runtime stores the element count with the buffer. |
| `gpu.read(buf, index)` | Synchronizes pending GPU work, checks `index < stored_count`, reads element at `index`, returns scalar. Out-of-range access is a fatal runtime error. |
| `gpu.write(buf, index, value)` | Synchronizes pending GPU work, checks `index < stored_count`, writes element. Requires the buffer binding to be `let mut`. Out-of-range access is fatal. |
| `gpu.launch(kernel, args...)` | Encodes one compute pass into the pending command buffer. Buffer arguments must be named `GpuBuf` variables matching kernel slice params; scalar arguments are encoded into 8-byte slots. Requires `let mut` for kernel `&mut [T]` arguments. |
| `gpu.sync()` | Commits the pending command buffer (if any), waits for completion, and checks status. |

`GpuBuf` is move-only and freed at scope exit by `__flux_gpu_free`. Freeing waits for pending work first, then replaces the buffer in the handle table with `NSNull` (handles are never shifted). `gpu.available()` does not initialize the shader library; the program's `main` calls `__flux_gpu_init(msl_source, kernel_count)` at startup whenever at least one `gpu fn` is declared. Initialization compiles the single MSL source string for all kernels and builds one `MTLComputePipelineState` per `flux_kernel_<id>`.

`GpuBuf<T>` is represented in memory as an 8-byte signed handle (1-based index into the runtime buffer table). The runtime keeps a parallel `g_buffer_counts` table with the element count for each handle; freed handles are replaced with `NSNull`/0. `__flux_gpu_alloc(count, elem_size)` checks `count * elem_size` overflow, uses a 1-byte Metal allocation for logical length 0, and records `count`; zero-length buffers reject every host index and give kernels a hidden length of 0. The host read/write/fill paths check the stored count and then synchronize pending GPU work (`gpu_sync_locked`) before touching shared memory, because a pending command buffer may still reference the buffer. On Apple Silicon, `MTLResourceStorageModeShared` is unified memory, so no explicit copy is required.

Device setup is lazy: a program with kernels calls `__flux_gpu_init` at the start of `main` (compiling MSL and building pipelines), while a program that only calls `gpu.alloc`/`gpu.read`/`gpu.write` creates the device, queue, and buffer tables on first allocation. A program with no kernels but a GPU allocation therefore works and links the Metal frameworks. Shader compilation/pipeline errors remain fatal before any kernel launch.

## Generated MSL

For a kernel with `nbuf` slice parameters, `nscalar` scalar parameters, and `nbuf` hidden slice lengths, FLUX emits parameters in this order:

1. For each slice parameter: `device const T* a{bid} [[buffer(buf_index)]]` or `device T* a{bid}` for mutable slices, indexed `0..nbuf-1`.
2. For each scalar parameter in source order: `constant ulong& s{bid} [[buffer(nbuf + scalar_index)]]`.
3. For each slice parameter in source order: `constant ulong& l{bid} [[buffer(nbuf + nscalar + slice_index)]]` (hidden length in elements).
4. `uint flux_gid_in [[thread_position_in_grid]]`.

At the top of the kernel body, FLUX emits:

- `const ulong flux_gid = (ulong)flux_gid_in;`
- For each slice: a typed pointer alias `device [const] T* v{bid} = a{bid};` and `const ulong vlen_{bid} = l{bid};`.
- For each scalar: decoded local `const T v{bid} = ...;`:
  - `f32` via `flux_slot_f32(slot) = as_type<float>((uint)slot)`
  - `bool` via `(slot != 0UL)`
  - `i32` via `(int)(long)slot`
  - `i64` via `(long)slot`
  - `u64`/`usize` via `(ulong)slot`

Every slice index emits a guard in the prelude of the current statement:

```metal
const ulong flux_t0 = (ulong)(index_expr);
if (flux_t0 >= vlen_7) { return; }
```

and then accesses `v7[flux_t0]`. Reads and writes both use this guard, so out-of-range slice accesses exit the thread instead of touching invalid memory. Each statement flushes its accumulated guards before the statement. A subtle consequence: if an index expression appears inside the right-hand side of `&&` or `||`, its guard executes before evaluating the condition, so an out-of-bounds RHS index can return the thread even when short-circuiting would have skipped it. Use separate guarded statements when short-circuiting matters.

`while` loops are emitted as `while (true) { <condition prelude> if (!(cond)) break; <body> }` so guard statements execute each iteration. `for` evaluates the end bound once into a temporary before the loop. Integer division/remainder inside kernels evaluate operands into temporaries, check the divisor against zero, and return if zero.

## Launch ABI and dispatch

Lowering of `gpu.launch(kernel, args...)` allocates two stack arrays:

- `handles[nbuf]`: one 8-byte GPU buffer handle per slice parameter.
- `slots[nscalar + nbuf]`: scalar arguments in source order, then hidden slice lengths (`gpu_buffer_bytes / element_size`) in slice-parameter order.

Scalar encoding into 8-byte slots: `bool` zero-extended, `i32` sign-extended, `i64`/`u64`/`usize` unchanged, `f32` bitcast to `i32` then zero-extended (MSL decodes with `as_type<float>`). `f64` is not accepted.

It then calls:

```c
__flux_gpu_launch(kernel_id, handles, nbuf, slots, nslots, grid=0, group=0)
```

The Objective-C runtime:

- validates kernel id and every buffer handle (invalid handles are fatal);
- lazily creates a single `MTLCommandBuffer` and a compute command encoder;
- binds buffers at indices `0..nbuf-1` with `setBuffer:offset:atIndex:`;
- binds each 8-byte slot at indices `nbuf..nbuf+nslots-1` with `setBytes:length:atIndex:`;
- chooses a threadgroup size of 256 (clamped to `maxTotalThreadsPerThreadgroup`, minimum 1);
- computes an automatic grid: `want = (max_buffer_bytes + 3) / 4` threads, rounded up to a multiple of the group size. Since supported elements are 4 bytes (`f32`, `i32`), this is one element per thread for the largest buffer; hidden lengths are computed as `buffer_bytes / element_size`, so a zero-length `f32`/`i32` buffer yields length 0. Kernels without buffers dispatch one group.
- calls `dispatchThreads:threadsPerThreadgroup:` to handle non-uniform threadgroup sizes safely, ends encoding, and returns without committing. Multiple launches are batched into the same command buffer until `gpu.sync()` or a synchronous host operation (read/write/fill/free) commits and waits.

Every command-buffer failure, shader compilation error, pipeline creation error, or invalid handle prints `FLUX GPU error: ...` to stderr and exits with status 1. It never silently zeros results.

## Verified on this machine

- Device: `Apple M3`, unified memory, Metal 4 framework on macOS 27.2.0. `MTLCreateSystemDefaultDevice()` succeeds on the real GPU.
- `examples/gpu_add.flux` runs three kernels on real buffers and prints:
  `3`, `3` (vector add at index 0 and 1023), `10.5` (after `gpu.write` of 10.0 and 0.5 at index 3), `7` (SAXPY `2.0*3.0 + 1.0`), `42` (`i32` scale `7*6` at index 100).
- `benchmarks/gpu_bandwidth.flux`: 16,777,216 `f32` elements per buffer (64 MB each; 192 MB total), vector add `out[i]=a[i]+b[i]`, 20 launches with `gpu.sync()` each. Three runs took 57.581 ms, 57.181 ms, and 60.093 ms; outputs at index 0 and last index were both `3`. That is 4.0265 GB of traffic (3 × 4 bytes × 16,777,216 × 20) in ~57–60 ms, about 67–70 GB/s effective including launch/sync overhead. This is a single kernel/bandwidth observation, not a peak-hardware claim.

## Host error checking

Invalid handles, out-of-range host read/write/fill indices, zero-length host access, allocation multiplication overflow, shader compile failures, and command-buffer failures all print `FLUX GPU error: <message>` to stderr and exit with status 1. Tests `tests/runtime/gpu_read_oob.flux` and `tests/runtime/gpu_zero_read.flux` verify that out-of-range reads fail instead of returning data or touching memory outside the buffer. Kernel indexing is guarded in MSL as described above.

## Limitations and next steps

- Only `f32` and `i32` GPU elements/scalars; no `f64` (Metal limitation on this hardware), `bool`, or 64-bit integer buffers.
- No explicit grid/threadgroup size, threadgroup memory, atomics, simdgroups, texture support, or multiple command queues.
- No `gpu fn` calls to helper functions; no shared code between CPU and GPU.
- Automatic grid sizing assumes 4-byte elements (true for current supported types). A future ABI should pass explicit grid sizes or element-size metadata.
- MSL is compiled when the program starts, not at `fluxc` build time, because the Metal CLI toolchain is absent here. This adds startup cost for GPU programs.
- GPU kernels receive no per-kernel error reporting on the host beyond fatal runtime errors; there is no async error callback.
