# FLUX Language Reference (v0.1.0)

This document describes what the current compiler actually accepts. Constructs listed under "Not supported yet" are rejected (usually with a diagnostic) or not parsed at all.

## Program structure

A program is a sequence of top-level items:

- `fn name<T, ...>(params) -> ReturnType { ... }` — function
- `comptime fn name(params) -> ReturnType { ... }` — compile-time function, usable in `const` expressions and array lengths
- `gpu fn name(params) { ... }` — GPU kernel (see [GPU.md](GPU.md))
- `struct Name<T, ...> { field: Type, ... }` — struct
- `const NAME: Type = expr;` — compile-time constant
- `extern "C" fn name(params) -> ReturnType;` — C ABI declaration

Every program must define `fn main() -> i32`. `return 0;` is the normal exit. There are no modules or imports yet; all items live in one file.

Comments: `// line comments`. Identifiers are ASCII letters, digits, and `_`, not starting with a digit.

## Types

| Type | Notes |
|---|---|
| `bool` | `true`, `false`; `!`, `&&`, `||` |
| `i32`, `i64` | Signed integers. `+`, `-`, `*` wrap in two's complement; division/remainder by zero and `MIN / -1` trap. Literals must fit in the target type. |
| `u64`, `usize` | Unsigned 64-bit integers; `usize` is the index/length type |
| `f32`, `f64` | IEEE-754 floats |
| `str` | Static string slice `{ptr, len}`; `Copy` |
| `String` | Owned growable UTF-8 byte string; runtime layout `{ptr, len, cap}`; movable, not `Copy`, freed at end of scope |
| `Vec<T>` | Owned growable vector; runtime layout `{ptr, len, cap}`; movable, not `Copy`, element destructors run on drop |
| `[T; N]` | Fixed-size array; `N` is a compile-time constant; `Copy` if `T` is `Copy`; movable/dropped by value |
| `struct` | Named product type with fields; generic structs are monomorphized; `Copy` iff all fields are `Copy`; no recursive structs |
| `&T`, `&mut T` | References; allowed as function parameters, local borrow bindings, call arguments, and cast to raw pointers. `&T` is `Copy`; `&mut T` is move-only. No reference fields, arrays, `Vec` elements, or return values. |
| `*T`, `*mut T` | Raw pointers; created with `&place as *T` / `&mut place as *mut T`; read/write only with `ptr_read`/`ptr_write` inside `unsafe` |
| `Task<T>` | Handle returned by `spawn`; move-only; consumed by `join` |
| `GpuBuf<T>` | Handle returned by `gpu.alloc`; move-only; `T` is `f32` or `i32` |
| `()` (`unit`) | Return type of functions without `->`; not storable in variables or fields |
| `!` (`never`) | Result of `exit`/`return`/`break`/`continue` in typing; not allowed in annotations |

Integer literals accept optional type suffixes written directly after the digits: `1i32`, `2i64`, `3u64`, `4usize`, `5f32`, `6f64`. Underscores are allowed in literals. Without a suffix, a literal takes the expected type when one exists, otherwise `i64` for integers and `f64` for floats. Literal range is checked against the chosen type.

## Declarations and statements

```flux
let x = 10;              // immutable
let mut total: i64 = 0;  // mutable, explicit type
let v = vec_new::<i64>();
```

`let` requires an initializer. A `let` without a type annotation infers it from the initializer; some initializers need a type annotation or turbofish (for example `vec_new::<T>()`). Immutable variables and immutable parameters cannot be assigned.

Statements are `let`, expression statements ending with `;`, and block-like expressions (`if`, `while`, `for`, `loop`, `unsafe`, blocks) which do not need a trailing `;`. The last expression of a block without `;` is the block's value.

## Expressions and operators

Precedence low to high: assignment (`=`, `+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=`), `||`, `&&`, `|`, `^`, `&`, `==`/`!=`, `<`/`<=`/`>`/`>=`, `<<`/`>>`, `+`/`-`, `*`/`/`/`%`, unary `-`/`!`/`&`/`&mut`, `as` casts, postfix calls/indexing/field access.

- Arithmetic `+ - * / %` requires both operands to have the same numeric type; an unsuffixed literal on the right is coerced to the left type.
- Integer `/`, `%`, and compound `/=`/`%=` guard against zero divisor and `MIN / -1` signed overflow; failures print a bounds-check message and exit.
- Shift counts are checked: counts `< 0` or `>= bit width` abort with a diagnostic message.
- Integer `+`, `-`, `*` use two's-complement wrapping; FLUX does not trap on signed overflow. Only division/remainder and shifts are guarded.
- Comparisons require matching operand types; results are `bool`.
- `as` casts between scalars, bool, and raw pointers. Reference-to-raw-pointer cast is allowed only directly on a borrow expression inside `as` (`&x as *T`). Float-to-integer and integer-to-float casts follow LLVM truncation/conversion rules.
- Field access `p.x` peels references automatically for reading. Indexing `v[i]` works on arrays, `Vec<T>`, and GPU slices. The index may be any integer type; arrays and `Vec` bounds-check and abort on out-of-range (negative signed indices become huge unsigned and fail). These checks are part of the language semantics: the optimizer may version a loop with a runtime guard to skip redundant checks in a fast path, but the original checked loop remains as the fallback, so an out-of-range access still aborts.
- No tuple expressions, no string formatting macros, no operator overloading, no `impl` methods.

## Control flow

```flux
if cond { ... } else if other { ... } else { ... }
let y = if cond { 1 } else { 2 }; // both branches must match
while cond { ... }
for i in 0..n { ... }            // i is immutable; bounds must be integer, matching types
loop { if done { break; } }
return expr;
break;
continue;
```

`if` without `else` has unit type and requires unit branches. `if` with both branches can produce a value. `break`/`continue` are only valid in loops. `for` evaluates the end bound once before the loop. A literal start bound (`0`) takes the end bound's integer type; otherwise both bounds must have the same integer type. The loop variable is not mutable.

## Functions, generics, and comptime

- Functions are checked and compiled per concrete instantiation. Generic functions `fn add<T>(a: T, b: T) -> T` are monomorphized for each type used. Type arguments are given with turbofish `add::<i64>(1, 2)` or inferred from argument types. There are no trait bounds: a generic body is checked against each concrete instantiation, so `+` works for types that support `+`.
- Generic structs `struct Pair<T> { a: T, b: T }` are monomorphized: `Pair::<i64> { a: 1, b: 2 }` or by expected type from a `let` annotation/function parameter.
- `comptime fn` calls and pure constant expressions are evaluated by FLUX's own constant evaluator for `const` declarations, array lengths, and repeat counts `[value; N]`. Comptime functions support parameters, arithmetic, comparisons, `if`/`else`, and recursion. The evaluator has a step budget to stop runaway evaluation.
- Functions without an explicit return type return `()`; falling off the end is allowed only for unit functions. Missing a return value in a non-unit function is a compile error.
- No closures, function pointers as values, variadics, default arguments, or overloading.

## Structs

```flux
struct Point { x: i64, y: i64 }
let mut p = Point { x: 3, y: 4 };
p.x = 10;
let Line { ... } // no destructuring
```

All fields must be initialized exactly once in a struct literal; field order does not matter; missing/unknown/duplicate fields are errors. Struct values are aggregates in memory; passing by value copies `Copy` structs, moves non-`Copy` structs, and callee parameters are immutable. Fields are read/written with `.field`; nested field access works.

## Generics restrictions

- Generic instantiations share no runtime code; each instantiation is a separate function/struct.
- Type parameters can appear in parameter types, return types, local type annotations, struct fields, `Vec<T>`, arrays, and references.
- Only `E` in `Vec`, `GpuBuf`, `Task`, struct, array, reference and pointer types are supported; no higher-kinded types, associated types, or const generics beyond array length expressions.

## Ownership and moves

- `Copy` types: scalars, `bool`, `str`, raw pointers, shared references `&T`, arrays of `Copy`, structs whose fields are all `Copy`.
- Move-only types: `String`, `Vec<T>`, `Task<T>`, `GpuBuf<T>`, `&mut T`, slices, arrays/structs containing any move-only type.
- Assigning a move-only value to a new binding, passing it by value, returning it, or storing it in an aggregate moves it. Using a moved binding afterwards is a compile error. Reinitializing a moved mutable binding is allowed when the borrow checker can track it locally.
- `Vec`, `String`, and `GpuBuf` free their resources at end of scope, on early `return`, and along drop-flag-aware branches. Element destructors for `Vec<T>`, arrays, and structs run on drop. `join` consumes a `Task<T>` and retrieves its result.
- Arrays of owned values are built with array literals (`[a, b]`) and drop each element. The repeat form `[value; N]` requires a `Copy` element type in v0.1; repeating a non-`Copy` value such as `String` or `Vec` is a compile error because it would share one owned buffer between elements.
- Raw pointers are not tracked by the borrow checker after creation; dereferencing them is `unsafe` and the programmer is responsible for validity.

## Borrow checker

The checker is deliberately simple and conservative: loans last until the end of the lexical scope (no non-lexical lifetimes yet).

- A borrow `&place` / `&mut place` can only be used directly as a `let` initializer, a call argument, or on the left of a cast to a raw pointer.
- While a place has an active shared loan, mutating it is an error. While it has an active mutable loan, both mutating it and creating another loan are errors.
- Borrowing a moved value or mutating through a shared reference is an error.
- References cannot escape a function, be stored in fields/arrays/`Vec`, or be borrowed again.
- `&mut` handles are move-only to prevent duplicating unique access.
- Reference parameters are immutable bindings; mutating through `&mut T` is allowed for fields/indexed places of the pointee, and kernel `&mut [T]` slices can be assigned.
- To let a kernel or `gpu.write` mutate a `GpuBuf`, its binding must be declared `let mut`.

Compile-fail tests in [tests/compile_fail](../tests/compile_fail) demonstrate use-after-move, double mutable borrow, mutation while borrowed, `unsafe` requirements, and GPU `f64` rejection.

## `unsafe` and FFI

```flux
unsafe {
    ptr_write(p, 42);
    println(ptr_read(p));
}
```

- `ptr_read(ptr)` and `ptr_write(ptr, value)` require `unsafe` and operate only on primitive scalar pointees (`bool`, integers, floats).
- `ptr_read` needs `*T` or `*mut T`; `ptr_write` needs `*mut T`; optional type arguments are checked against the pointee type.
- `extern "C" fn name(params) -> Ret;` may only use scalar, raw pointer, and unit ABI types. Calling an `extern "C"` function requires an `unsafe` block. `abs`/`llabs` from libc are used in examples.
- `unsafe` does not disable the type checker; `unsafe` blocks cannot return references.

## Built-in functions and methods

Builtins (not user-definable; reserved names):

| Call | Effect |
|---|---|
| `vec_new::<T>()` | New empty `Vec<T>` |
| `vec_with_capacity::<T>(n)` | New `Vec<T>` with capacity `n` (`usize`-like integer) |
| `string_new()` | Empty `String` |
| `string_from(s)` | `String` copied from `str` |
| `print(x)`, `println(x)` | Write one value (`bool`, integers, floats, `str`, `String`) to stdout; `println` adds `\n`. No varargs/formatting. |
| `ptr_read(p)`, `ptr_write(p, v)` | Raw pointer access; `unsafe` only |
| `exit(code: i32)` | Flush and exit process; type `!` |
| `join(task)` | Wait for a spawned task and return `T`; consumes `Task<T>` |
| `cancel(task)` | Request cancellation, wait for completion and consume `Task<T>`; a pending task is skipped, a running task finishes, its result is discarded |
| `time_ns()` | Monotonic-ish wall clock nanoseconds (`i64`) |
| `threads()` | Current worker count (`usize`); creates the pool if needed |
| `shutdown_threads()` | Join and stop all idle pool workers; a later spawn creates a fresh pool. Panics if called from a worker |
| `par_sum(&v)` | Parallel sum of integer elements in a `Vec` or array (`i32`, `i64`, `u64`, `usize`); returns the element type |
| `par_scale(&mut v, k)` | In-place `v[i] *= k` for numeric `Vec`/array elements |
| `par_fill(&mut v, x)` | In-place `v[i] = x` for numeric `Vec`/array elements |
| `par_add(&mut dst, &a, &b)` | `dst[i] = a[i] + b[i]` for equal-length numeric collections; borrows reject aliasing |
| `par_matmul(&mut c, &a, &b, n)` | `c = a * b` for three non-aliasing `Vec`/array collections of `f64` with exact length `n * n`; `n = 0` is a no-op |
| `channel_new(cap) -> usize` | Create a bounded MPMC channel of `i64` values (`cap >= 1`) and return a generation-tagged handle |
| `channel_send(ch, v)` | Blocking send of one `i64`; panics on a closed/invalid handle |
| `channel_recv(ch) -> i64` | Blocking receive; panics on an invalid handle or a closed channel (buffered values are not returned after close) |
| `channel_close(ch)` | Close a channel, wake blocked waiters (they panic) and immediately invalidate the handle; the slot is released after in-flight operations finish |

Methods (built-in only):

- `.len()` on `Vec<T>`, `String`, `str`, arrays, and GPU slices (in kernels)
- `.push(x)` on `Vec<T>`; mutable receiver required
- `.push_str(s)` on `String`; mutable receiver required
- `.to_string()` on `str` (also through `&str`)

`println` supports a single argument. There is no `print` formatting syntax, no string concatenation operator, no `.pop()`, `.clear()`, `.get()`, iteration protocol, or indexing of strings.

## Concurrency

```flux
fn square(x: i64) -> i64 { return x * x; }
let t = spawn square(12);
let r = join(t);
```

- `spawn f(args...)` calls a non-generic FLUX function with `Copy` scalar arguments and a `Copy` scalar return type. Arguments are copied once into the task block (inline for payloads up to 64 argument bytes plus an 8-byte result); no owned `Vec`/`String` data is shared or moved by `spawn`.
- `join(t)` waits and returns the result and consumes the handle. Workers help run queued work while joining. A non-worker host thread helps only when at most one job is globally queued, so sequential spawn/join stays fast without pulling a whole parallel tree onto the host thread. `cancel(t)` consumes the handle, requests cancellation (pending tasks are skipped, running tasks finish) and frees it; its result must not be used. Unjoined task handles leak because `Task<T>` has no destructor yet.
- The pool is created lazily by `spawn`, `threads()`, parallel loops or parallel builtins. It uses `FLUX_THREADS` workers (1–32, default logical CPU count) with pthreads, 512 KB worker stacks, fixed-capacity lock-free local work-stealing deques, a global overflow queue, and a bounded thread-local job cache. `shutdown_threads()` stops and joins the workers; a later spawn restarts the pool. Worker creation failure is reported and falls back to the workers that did start (or inline execution if none).
- **Automatic parallel loops.** The compiler recognises canonical innermost loops over arrays or `Vec`s (including `&Vec`, `&mut Vec` and array reference parameters) with a numeric index and lowers eligible loops to the parallel runtime; `--stats` prints `auto-parallel loops`. Recognised forms are: `acc += a[i]` with an integer accumulator (integer sum); `c[i] = <numeric scalar>` (fill); `c[i] +=/-=/*=/&=/|=/^= <numeric scalar>` (scalar map; bitwise ops require integer elements); `c[i] = a[i] <op> b[i]` (map2); and `c[i] = a[i] <op> <scalar>` (map with scalar), with `+ - *` for floats/integers and `& | ^` for integers only. Loop bounds are evaluated as signed 64-bit values and range-checked; an invalid range aborts. Loops run in parallel only when there are at least 32,768 elements and more than one worker; otherwise they run sequentially with identical results. Chunks are claimed dynamically in 16,384-element units and per-task integer sums are combined; integer addition is independent of task-order rounding.
- **Explicit parallel builtins** operate on numeric `Vec<T>`/arrays (`i32`, `i64`, `u64`, `usize`, `f32`, `f64`, with bitwise forms integer-only). `par_sum` requires integer elements and returns the same integer type; `par_scale`/`par_fill` mutate through `&mut`; `par_add` uses `&mut dst` plus shared `&a`/`&b`; `par_matmul` requires `f64`, exact `n*n` lengths and distinct non-aliasing collections (the borrow checker rejects conflicting loans). Runtime checks abort on bad lengths or ranges.
- **Channels** carry only `i64` values through `usize` handles. The runtime has a fixed 64-slot table with generation tags; send/receive validate the handle with an atomic slot reference and block on bounded capacity or empty state. Closing wakes blocked waiters (which panic) and immediately invalidates the handle, so later sends and receives panic and buffered values cannot be received through the closed handle. Channel slots are reclaimed and reused after close, tested across multi-live-channel and 200/100 create/close cycles. Channels do not own or transfer `Vec`/`String`/struct values.
- **Not yet available:** atomics, mutex/rwlock/barrier builtins, `async`/`await`, typed channels or ownership transfer through channels, task error propagation, and `Drop` for `Task`. Shared mutable data remains possible only through raw pointers in `unsafe`, where data races are the programmer's responsibility.

## GPU subset

See [GPU.md](GPU.md) for the full description. In short:

- Kernel: `gpu fn name(slice params..., scalar params...) { ... }`, slice types `&[f32]`, `&mut [f32]`, `&[i32]`, `&mut [i32]`.
- Inside kernels only scalars, slice indexing/length, threadgroup storage (`let sh = gpu.threadgroup::<f32|i32>(len);` with compile-time `len` 1–8192 and at most 32768 bytes of threadgroup arrays per kernel), arithmetic, casts, `let`, assignment, `if`/`else` statements, `while`, `for`, `loop`, `break`/`continue`, `return`, `gpu.thread_id()`, `gpu.local_id()`, `gpu.group_id()`, `gpu.group_size()`, `gpu.barrier()`, Part 7 subgroup calls `gpu.subgroup_size()`/`gpu.lane_id()`/`gpu.shuffle_i32(value, lane)`/`gpu.shuffle_f32(value, lane)`, and the statement `gpu.directive("name", int_literal)` are supported. Calls to normal functions, structs, `Vec`, `String`, nested blocks as expressions, and non-unit `if` expressions are rejected. Threadgroup indexing is bounds-guarded like slice indexing; all threads in a group must reach a barrier together. Directive names/values/duplicates are checked at compile time; backend tuning directives are listed in [GPU.md](GPU.md) (`cuda.max_threads_per_block`, `cuda.min_blocks_per_sm`, `rocm.max_threads_per_block`, `rocm.min_warps_per_eu`, `vulkan.local_size_x/y/z`, `metal.max_total_threads_per_threadgroup`); other backends ignore them.
- Host-side only: `gpu.alloc::<f32|i32>(len, fill)`, `gpu.launch(kernel, args...)`, `gpu.launch_threads(kernel, grid, group, args...)`, `gpu.launch_async(kernel, args...) -> i64`, `gpu.launch_async_threads(kernel, grid, group, args...) -> i64`, `gpu.submit() -> i64`, `gpu.wait(future) -> bool`, `gpu.done(future) -> bool`, `gpu.future_gpu_ns(future) -> i64`, `gpu.read(buf, i)`, `gpu.write(buf, i, v)`, `gpu.sync()`, `gpu.available()`, and `gpu.last_gpu_ns()`. Part 7 portable device/capability calls: `gpu.backend() -> i32` (`1` metal, `2` cuda, `3` vulkan, `4` rocm), `gpu.device_count() -> i64`, `gpu.device_index() -> i64`, `gpu.select_device(index) -> bool` (before context initialization; rejects invalid indices and changing device afterwards), `gpu.cap_unified_memory() -> bool`, `gpu.cap_max_threads() -> i64`, `gpu.cap_shared_bytes() -> i64`, `gpu.cap_subgroup_size() -> i64`, `gpu.cap_global_bytes() -> i64`, and `gpu.cleanup()` (drain pending work and discard transient caches/batches; live buffers and initialized kernels remain usable). `gpu.alloc` checks `len * element_size` overflow, stores the element count with the buffer, and host `gpu.read`/`gpu.write`/fill check indices against that stored count; out-of-range host access is a fatal runtime error, not memory access beyond the buffer. `gpu.launch_threads` uses explicit `usize` grid/group counts (`0` keeps automatic sizing for that dimension) and validates them at runtime; `gpu.last_gpu_ns()` reports the last completed batch's GPU time after synchronization. Async launches return a generation-tagged `i64` future token; invalid or stale tokens return `false`/`0` from `wait`/`done`/`future_gpu_ns` instead of terminating, and host reads/writes/free wait for pending futures that reference the buffer. GPU backend selection is a compile-time choice (`--gpu-backend auto|metal|cuda|vulkan|rocm`, `FLUX_GPU_BACKEND` fallback; `auto` is Metal on macOS, Vulkan elsewhere) with `--emit-msl`/`--emit-cuda`/`--emit-hip`/`--emit-spirv <path>` inspection outputs; programs select one backend per binary, and unavailable backends report clear errors instead of faking results.
- Scheduler host-side API (`sched.*`, Metal-only in Part 7): `add_f32(out, a, b)`, `scale_f32(out, a, alpha)`, `stencil_i32(out, input, w, h)`, `matmul_f32(out, a, b, n)`, `reduce_i32(a) -> i64`, and `_async` variants of the first four returning `i64` task tokens. Mode calls `mode_auto()/mode_cpu()/mode_gpu()/mode_hybrid()`, `set_mode(mode)`, `get_mode()`, `available()`, `calibrate()`, `set_memory_budget(bytes)`, `memory_pressure()`, `set_latency_mode(on)`, `latency_mode()`. Telemetry: `last_target()`, `last_cpu_elems()`, `last_gpu_elems()`, `last_cpu_ns()`, `last_gpu_ns()`, `last_sync_ns()`, `last_transfer_bytes()`, `stats_reset()`, `stats_cpu_jobs()`, `stats_gpu_jobs()`, `stats_hybrid_jobs()`, `stats_skipped_gpu()`, `stats_copies_bytes()`, `stats_syncs()`, `stats_sync_ns()`, `cpu_bandwidth_mbps()`, `gpu_bandwidth_mbps()`, `gpu_launch_ns()`. Async task queries: `wait(task) -> bool`, `done(task) -> bool`, `task_target(task) -> i32`, `task_gpu_ns(task) -> i64`. Scheduler buffers must be named `GpuBuf` variables of the matching element type; `add_f32`, `stencil_i32` and `matmul_f32` reject output/input aliasing, while `scale_f32` supports in-place scaling.
- Element type `f64` is rejected because Metal on Apple Silicon does not support `double`; Part 7 keeps the same portable GPU type subset across backends.

## Not supported yet

Enums and `match`; traits, interfaces, and generic bounds; closures and function values; user-defined `impl` methods; modules, imports, visibility; `for` over iterators or ranges as values; tuple types; enums with payloads; pattern matching/destructuring; `u8`/`u32`/`i8`/`i16`/`u16` integer types; checked overflow or wrapping operators; string interpolation/formatting; standard library file/network/time APIs (only `time_ns`); command-line arguments in FLUX (driver accepts `-- <args>` but there is no builtin to read them yet); runtime reflection/macros beyond `comptime fn`; debug info; package manager or per-item dependency incremental compilation (the driver has a whole-program native-build cache keyed by exact LLVM IR; set `FLUXC_CACHE_DIR`, or an empty value to disable); atomics, mutexes/rwlocks, barriers, typed channels, `async`/`await` and owned-value transfer across tasks (current concurrency is `spawn`/`join`/`cancel` with Copy scalar arguments/results, parallel loops/builtins, `i64` channels and pool shutdown).
