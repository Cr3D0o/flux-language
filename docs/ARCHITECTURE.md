# FLUX Compiler Architecture

FLUX 0.1.0 is a single-pass-per-stage compiler written in Rust (standard library only) plus a small C/Objective-C runtime. This document describes the actual pipeline in `src/`, `runtime/`, and `build.rs`.

## Pipeline

```text
source .flux
   │
   ▼
lexer (src/lexer.rs) ──► tokens with spans
   │
   ▼
parser (src/parser.rs) ──► AST (src/ast.rs), every node has a NodeId
   │
   ▼
sema (src/sema.rs, src/sema_check.rs, src/consteval.rs)
   │  collect items, evaluate const/comptime, check kernels,
   │  instantiate generics, type check, run borrow checker (src/borrow.rs)
   ▼
CheckedProgram (monomorphized functions/structs, kernels, side tables)
   │
   ├──► Metal emitter (src/metal.rs) ──► MSL source for each kernel
   │
   ▼
lowering (src/lower.rs) ──► FLUX SSA IR (src/ir.rs) + MSL source global
   │
   ▼
FLUX optimizer (src/opt.rs) ──► optimized FLUX IR + opt_stats
   │
   ▼
IR verifier (src/opt.rs::check_module)
   │
   ▼
LLVM IR emitter (src/llvm.rs) ──► textual LLVM IR
   │
   ▼
driver (src/driver.rs) ──► writes embedded libfluxrt.a + .ll to a temp dir,
                           invokes clang (LLVM optimization, assembly, link)
   │
   ▼
native executable
```

The driver compiles the runtime archive once at `fluxc` build time. `build.rs` compiles `runtime/flux_rt.c` with `clang -O3 -std=c11` and, on macOS, `runtime/flux_metal.m` with `clang -O2 -fobjc-arc`, then archives both objects into `libfluxrt.a`. `src/driver.rs` embeds that archive with `include_bytes!` and writes it to a per-invocation temporary directory when linking. Cargo rebuilds the archive if runtime sources change. No compiler artifacts are installed globally.

## Frontend

- **Lexer/parser**: recursive-descent parser with precedence climbing. NodeIds are assigned sequentially during parsing. Strings become UTF-8 `str` literals stored as LLVM globals with a trailing NUL (length excludes the terminator).
- **Item collection**: names are checked for duplicates; reserved builtin names cannot be defined as functions. Functions, externs, structs, constants, comptime functions, and GPU kernels are recorded as templates.
- **Constants and comptime**: `consteval.rs` evaluates pure expressions over `ConstVal::{Int, Float, Bool, Unit}` with arithmetic, comparisons, boolean ops, variable lookup, and calls to `comptime fn` (recursion supported, step budget enforced). `const` declarations are evaluated before type checking functions and are usable in array lengths and repeat counts.
- **Kernel checking**: GPU kernels are checked separately: parameters must be slices (`&[f32]`, `&mut [f32]`, `&[i32]`, `&mut [i32]`) or scalar types (`bool`, `i32`, `i64`, `u64`, `usize`, `f32`). Kernel bodies use a restricted expression subset (see [GPU.md](GPU.md)), including Part 3 `gpu.threadgroup::<T>(len)` storage, `local_id`/`group_id`/`group_size`/`barrier`, and fixed `if`/`else` statement blocks. Host code uses `gpu.launch_threads(kernel, grid, group, args...)` for explicit launch configuration and `gpu.last_gpu_ns()` after sync.
- **Monomorphization**: generic functions and structs are instantiated per concrete type substitution. Each function body clone is **renumbered with fresh NodeIds** before type checking so side tables keyed by NodeId do not collide between instantiations. This was a real bug found when two instantiations of `add<T>` shared AST node ids.
- **Type checking**: `CheckedProgram` stores side tables keyed by NodeId: `expr_ty`, `var_res` (local binding or const), `call_info` (direct fn/extern/builtin/method/gpu), `field_index`, `struct_lit_ty`, `let_binding`, `for_binding`, `spawn_info`, `gpu_launch_info`. `bindings` records name, type, mutability, parameter flag, and span. Numeric literals coerce to an expected type; generic calls infer type parameters by structural matching of argument types against parameter type expressions.
- **Borrow checker** (`borrow.rs`): a flow-sensitive checker over each function's checked AST. It tracks moved bindings, loans (shared/mutable), and reports errors for use-after-move, double loans, mutating while borrowed, mutating through shared references, and moving out of borrowed/immutable places. Lifetimes are lexical. It runs after type checking on monomorphized instances.

## Layout and representation (`src/layout.rs`)

- Scalars: `bool` 1 byte/align 1; `i32`/`f32` 4/4; `i64`/`u64`/`usize`/`f64`/pointers/references 8/8.
- `str`, `String`, `Vec<T>`: 16 or 24 bytes (`{ptr, len, cap}` for owned types); aggregates are always passed/represented in memory.
- `Task<T>`, `GpuBuf<T>`: 8-byte handles.
- Struct fields are laid out in declaration order with natural alignment and tail padding; arrays store elements at `elem_size` stride.
- `needs_drop` is true for `String`, `Vec<T>`, `GpuBuf<T>`, and aggregates containing them (element destructors are generated recursively).

## FLUX IR (`src/ir.rs`)

- Types (`IrTy`): `Bool`, `I32`, `I64`, `F32`, `F64`, `Ptr`, `Unit`. `u64`/`usize` use `I64`; and/or/i32 use `I32`/`Bool`.
- Scalars are SSA values (`Val`). Aggregates (structs, arrays, `Vec`, `String`, `str`, `Task`, `GpuBuf`) live in memory and are addressed by pointer values.
- Aggregate-returning functions take a hidden first `sret` pointer parameter and return `void`.
- Instructions: `Alloca` (scalar typed or byte array), `Load`, `Store`, binary ops, unary ops, comparisons (signed/unsigned/float), casts, bitcasts, pointer arithmetic (`Addr` constant byte offset, `AddrIndex` base + index*stride), `Call`, `Memcpy`, `Phi`.
- Terminators: `Br`, `CondBr`, `Return(Option<Operand>)`, `Unreachable`.
- `IrModule` holds functions, extern declarations (name, parameter types, return type), string globals, optimizer stats, and the optional MSL source plus kernel count.
- Blocks are identified by numeric ids with entry block `0`; values are numbered per function.

## Lowering (`src/lower.rs`)

The lowerer is the largest stage. Key behaviors:

- Function prologue allocates scalar parameter slots (so scalar locals have stable addresses for `let mut`/borrows); aggregate parameters are pointers into caller-owned copied storage; owned aggregate parameters may get drop flags and cleanup entries.
- Every local aggregate/temp gets an `Alloca` in entry-block style; `allocas` are flushed to the entry block when the function finishes. Temps are lifetime-managed by lexical scopes (`cleanup_scopes`); moving from a place kills its cleanup entry and clears its live drop flag. Branches/returns/break/continue emit cleanup along the path; `mem2reg` later promotes simple scalar allocas to SSA and inserts phis.
- Control flow: `if` produces a value through a temporary; `while`, `for`, and `loop` build explicit condition/body/exit blocks; `for` stores the end bound once. `break`/`continue` jump through cleanup. Short-circuit `&&`/`||` use a bool temporary and explicit branches.
- Calls: direct FLUX calls pass aggregates by pointer (with a stack copy for by-value aggregate arguments), references as pointer scalars, scalars by value, and prepend `sret` for aggregate returns. Extern calls are declared in the module; the LLVM emitter also needs those signatures to print argument types correctly.
- Builtins map to runtime calls or inline IR. `Vec` uses a field-based ABI: `Vec::new` stores null/0/0 directly; `Vec::with_capacity` calls `__flux_vec_alloc(cap, elem_size, align)` and stores the returned pointer, capacity, and length 0; the scalar `Vec::push` fast path loads `len`/`cap`/`ptr`, and if `len < cap` stores the element at `ptr + len*elem_size` and stores `len+1` without a runtime call or a stack temp. The slow path calls `__flux_vec_push_grow(out, ptr, len, cap, elem, elem_size, align)`, which grows and copies and returns the new `{ptr,len,cap}` through `out`; lowering then stores those fields into the `Vec`. The struct alloca is therefore not passed to runtime calls and does not escape. Aggregate push arguments are always copied to a fresh temporary first, so pushing `v[i]` into the same full vector cannot copy from a buffer freed by reallocation; owned aggregate arguments are moved into the vector by clearing their original drop flag. `Vec` drop loads the data pointer and calls `__flux_free(ptr)`. The old runtime functions (`__flux_vec_new`, `__flux_vec_push`, `__flux_vec_free`, ...) remain in the runtime for compatibility.
- Safety guards: every array/`Vec` index loads its length and compares the unsigned index; failure calls `@__flux_bounds_fail(index, len)` then `unreachable`. Some proven checks are removed later by loop versioning (see Optimizer), but only under a preheader guard with the original checked loop kept as fallback, so trap behavior is unchanged. Integer division/remainder guard zero and `MIN / -1`. Shift operations guard count `>= bit width` using unsigned comparison (which also rejects negative signed counts). Float division is not guarded (IEEE semantics).
- `spawn f(args)` evaluates Copy scalar arguments into an 8-byte-per-arg stack buffer, calls `__flux_task_spawn(outline_fn, buffer, arg_bytes, 8)`, stores the returned pointer in a `Task<T>` temp, and queues a generated outline function. Outline functions are emitted after normal functions; they decode args from the slot buffer, call the target function, encode the result into an 8-byte slot, and return. Spawn targets must be non-generic FLUX functions with Copy scalar parameters/return. A spawned function may itself spawn and join tasks; `join` helps run queued jobs while waiting, and `tests/runtime/nested_spawn.flux` covers this.
- `gpu.alloc(fill)/fill/read/write/launch/launch_threads/sync/available/last_gpu_ns` lower to runtime calls (see [GPU.md](GPU.md)). `gpu.alloc` passes the element count and element size separately to `__flux_gpu_alloc(count, elem_size)`, which checks multiplication overflow and records the count for host bounds checks. `gpu.launch` and `gpu.launch_threads` allocate the handle array and scalar/hidden-length slot array on the stack: the host fills only scalar slots and passes `nslots = nscalar + nbuf`; `__flux_gpu_launch` validates handles, fills the trailing hidden slice lengths from the stored element counts, and receives `grid`/`group` (0 means automatic). This removes per-slice host `__flux_gpu_bytes` calls and division per launch. `gpu.last_gpu_ns` calls `__flux_gpu_last_gpu_ns()` for the last completed command buffer's GPU time. When the program defines any kernel, `main` starts with `__flux_gpu_init(msl_global_ptr, kernel_count)` so pipelines are built before any launch; programs without kernels may still allocate/read/write buffers because the runtime lazily creates its device/queue/buffer table.
- Type-directed scalar conversions encode/decode task and GPU scalar slots: `bool` zero-extends, `i32` sign-extends, `i64`/`u64`/`usize` pass through, `f32` bitcasts to i32 then zero-extends, `f64` bitcasts to i64. GPU rejects `f64` in kernels and buffers.

## Optimizer (`src/opt.rs`)

Optimization levels: `--opt 0` skips all FLUX passes (clang is also run at `-O0`); levels 1 and 2 run the FLUX pipeline; clang runs at `-O2` for levels > 0.

Passes:

1. **CFG cleanup** (`prune_unreachable`): reachability DFS from entry, drops unreachable blocks and invalid phi incoming edges, renumbers blocks/ids.
2. **Constant folding and algebraic simplification** (`simplify`): folds constant bin/un/cmp/cast/bitcast, identity operations (`x+0`, `x*1`, `x-0`, boolean identities), and updates uses. Folds avoid invalid transformations such as `0/0`, signed division overflow, or floating-point reassociation.
3. **Dead code elimination** (`dce`): iteratively removes side-effect-free instructions whose result is unused; allocas are removable when unused; side-effecting calls/stores/memcpy and terminators are never removed. It also runs `remove_dead_phis`, a backward liveness pass over phis that drops dead phi cycles left behind by `mem2reg` (for example, unreachable self-referencing loop-carried phis).
4. **mem2reg**: promotes scalar allocas in the entry block whose uses are only typed loads/stores to SSA values using dominator-tree phi insertion and renaming. Aggregate/byte-array allocas are untouched.
5. **CSE**: dominator-scoped common subexpression elimination over pure expressions; replaces dominated duplicate values.
6. **Inlining** (level >= 2, budget 512 instructions/calls): inlines small single-block non-recursive functions (up to 48 instructions) by cloning value ids, splitting the caller block around the call, wiring a continuation block, replacing the call result with the callee return operand, and applying `replace_uses`. When a block is split, every PHI incoming edge that named the split block as predecessor is rewritten to the continuation block (a bug here previously broke loops under `--opt 2`; `inline_loop.flux` and the opt0-vs-opt2 tests cover it). Blocks are visited through a worklist that includes continuation blocks and all original blocks. Allocas/phis in callees block inlining. `main` and self-recursive calls are not inlined.
7. **LICM** (level >= 2): hoists loop-invariant pure instructions from loop headers into preheaders for natural loops identified by backedges/dominance.
8. **Loop-versioning bounds-check elimination** (`bce_loops`, level >= 1): targets innermost natural loops with a unique unconditional preheader and a header condition `icmp ult iv, limit`, where `iv` is an `i64` header phi fed from the preheader. It looks for bounds checks (`idx < len` branching to an `ok` block inside the loop, otherwise to `__flux_bounds_fail`) where `idx` is `iv` or `invariant_offset + iv`. The length `len` must be a constant, an invariant SSA value dominating the preheader, or a load from a non-escaping stack `Alloca` that the loop does not write. The taint-based escape analysis rejects any use of the alloca address in a call, return, terminator, or stored pointer value; `Memcpy` is allowed only as byte copying because the Store rule keeps the alloca address out of memory, and a `Memcpy` into the alloca inside the loop still marks it as written. For each such check it clones the loop, replaces proven check branches in the clone with an unconditional branch to `ok`, and adds duplicated incoming edges to exit phis. It inserts a preheader guard before the original loop: `end = offset + limit`, `end >= offset` (no unsigned wrap), `end <= len` (or `limit <= len` for offset 0). The preheader then branches to the cloned fast header if the guard is true and to the original checked loop otherwise. Loops with escaping/live-out values beyond exit phis are skipped. The original checked loop is never modified, so an unproven or failed guard still traps exactly like before. `examples/bce_loop.flux` covers guard-true reads/writes and a constant-length array; `examples/bce_offsets.flux` covers nonzero offsets and two vectors in one loop; `tests/runtime/bce_guard_false.flux`, `bce_offset_guard_false.flux`, and `bce_overflow_guard_false.flux` verify guard-false and unsigned-wrap aborts; `bce_length_mutated.flux` and `bce_live_out.flux` verify loops that must stay checked. `--stats` reports `bounds checks removed in loop fast paths`.

`check_module` is a structural IR verifier. It checks that each function has blocks, block ids are consecutive from 0, phi nodes are only at the start of a block, phi incoming blocks exist, branch targets exist, and direct calls name a declared function or extern. Failures are reported as internal compiler errors instead of emitting invalid IR. It does **not** yet verify operand types, SSA use-def dominance, or per-edge operand types for phis; adding a full typed verifier and running it after every pass is on the roadmap.

The optimizer's stats (`constant folding`, `dead code elimination`, `mem2reg (allocas promoted)`, `CSE`, `inlined calls`, `LICM hoisted instructions`, `bounds checks removed in loop fast paths`) are shown with `--stats`. LLVM's own `-O2` pipeline then performs additional SSA optimization, instruction selection, and (where legal) vectorization.

## LLVM IR backend (`src/llvm.rs`)

- Emits textual LLVM IR with opaque pointers (`ptr`), a host target triple (`arm64-apple-macosx14.0.0` on the test machine; x86-64/Linux triples are compiled in under `cfg` but untested).
- Parseable types: `i1`, `i32`, `i64`, `float`, `double`, `ptr`, `void`. Aggregates are byte arrays/`ptr` plus GEP byte offsets; no LLVM named structs.
- Globals: string literals as private `constant [N x i8]` with escaped bytes and a trailing NUL. Every byte of string constants is emitted exactly.
- Extern declarations: emitted from `module.externs`. Known runtime entry points use explicit declarations from `runtime_decl`: allocators (`__flux_alloc`, `__flux_realloc`, `__flux_vec_alloc`) return `noalias`; pointer arguments of Vec/String/print/free functions are `nocapture`; all are `nounwind`. `__flux_bounds_fail` is declared `noreturn cold nounwind`, and `__flux_exit` is `noreturn nounwind`. `noalias` allocator returns and `nocapture` arguments let LLVM keep `Vec` metadata in registers and prove distinct heap buffers do not alias before vectorization. `llvm.memcpy.p0.p0.i64` is declared once.
- Functions: label `bN`, SSA values `%vN`, parameters `%vN`. Phis are printed first. `AddrIndex` with a constant index folds to a single GEP; non-constant indices emit a `mul` temp then GEP.
- Calls use signature information for the callee (module functions or externs), so constants print in the callee's expected type. Void calls print without a result assignment.
- `bitcast` handles float bit-level reinterpretation; `fneg`, `icmp`/`fcmp` predicates, integer/float conversions, and `zext`/`sext`/`trunc`/`fptrunc`/`fpext` cover FLUX casts. Floating equality uses ordered `oeq`; inequality uses unordered `une` so NaN `!=` is true.

## Driver and linking (`src/driver.rs`, `src/main.rs`)

- `fluxc check`: parse, type check, MSL generate/validate (syntax only in compiler), lower, optimize, verify. Prints `ok: <file> (N functions, K GPU kernels)`.
- `fluxc build`: same then emit LLVM IR and link with clang. `--emit-llvm` prints IR to stdout; `--emit-msl` prints MSL; `--stats` prints optimizer stats to stderr.
- `fluxc run`: builds in a temporary directory, runs the binary with arguments after `--` (the runtime exposes no args yet), forwards exit status, and removes the temp directory.
- Linking command: `clang -O2|-O0 -Wno-override-module program.ll libfluxrt.a -o out`. On macOS, if the program contains GPU kernels (`msl` present), it adds `-framework Foundation -framework Metal -lobjc`. CPU-only programs link only against libSystem, keeping binary startup and RSS small (this cut FLUX RSS from ~5.6 MB to ~1.7 MB on `fib`). On non-macOS it adds `-lm -lpthread`.
- The runtime archive is written to a unique temp directory per compile and removed after linking. Compilation is not incremental; there is no cache.

## Runtime (`runtime/flux_rt.c`)

- **Allocation/diagnostics**: `__flux_alloc` / `__flux_realloc` use `malloc`/`realloc` when the requested alignment is at most `_Alignof(max_align_t)` (all current FLUX scalar/aggregate alignments) and fall back to `posix_memalign`/allocate-copy-free for larger alignments. Using libc `realloc` lets buffers grow or shrink in place and copies only when the allocator moves them. Failure calls `__flux_panic`. `_Noreturn __flux_bounds_fail` prints to stderr and exits non-zero.
- **String/Vec**: `String` and `Vec` share the `{ptr,len,cap}` triple. New field-based helpers `__flux_vec_alloc(cap, elem_size, align)` (overflow checks, returns NULL for zero capacity) and `__flux_vec_push_grow(out, old_ptr, len, cap, elem, elem_size, align)` support direct field lowering in FLUX code; `__flux_vec_new`, `__flux_vec_with_capacity`, `__flux_vec_push` (fast path inlined in FLUX), `__flux_vec_free`, `__flux_vec_clear` remain available. `__flux_free(ptr)` frees a data pointer. Element drops are generated as FLUX IR loops that call each element's drop code before freeing the buffer. `__flux_string_new`, `__flux_string_from`, `__flux_string_push_str`, `__flux_string_free`. String reserve checks `len + extra + 1` for overflow and grows through `__flux_realloc` using live bytes (`len + 1`) so the larger-alignment fallback copies initialized data only; Vec/String growth doubles capacity (String minimum 8 bytes, Vec minimum 4 elements) with overflow checks. Owned elements in arrays are dropped by a generated index loop; `[value; N]` rejects non-`Copy` elements at type-check time.
- **Output**: `__flux_write` uses `fwrite`; `print_i64/u64/f64` (`%.15g`), `print_bool`; `__flux_print_newline` flushes stdout. `__flux_time_ns` uses `clock_gettime(CLOCK_MONOTONIC)`.
- **Task pool**: lazy pthread work-stealing pool with up to 16 workers (capped; machine has 8 CPUs). Each worker has a fixed 1024-entry deque and mutex; overflow goes to a global queue. Jobs (`FluxJob`) hold entry pointer, argument size, result size, state, mutex/condvar, and queue links. `__flux_task_spawn` makes one overflow-checked zeroed allocation holding the `FluxJob`, 8-byte-aligned argument slots, and the result slot, copies arguments into it, and returns a pointer handle; `__flux_task_join` waits, helps execute work if needed, copies the result into the caller's slot (8 bytes), and frees the single allocation; `__flux_threads` returns worker count (currently one worker per detected CPU, capped). This cut a spawned task from three heap allocations to one (`par_sum` process-wide allocation events 88 → 72 with 8 tasks).
- **Thread-safety**: Vec/String values are not shared across tasks because spawn only accepts Copy scalars; task payloads are copied, so no data races through spawn.
- **Limits**: unjoined task handles leak job memory; fixed worker count; no cancellation, priorities, or dynamic worker resizing.

## GPU bridge (`runtime/flux_metal.m`, `src/metal.rs`)

See [GPU.md](GPU.md). The runtime compiles the generated MSL source at process start via `MTLDevice newLibraryWithSource:options:error:`, builds one compute pipeline state per kernel (`flux_kernel_0..N-1`), and keeps buffers in `NSMutableArray` tables. Handles are generation-tagged `(generation << 32) | (slot + 1)`; freed slots are reused and stale handles fail validation. Freed `MTLBuffer`s enter a bounded exact-size cache (64 MB total, at most 4 per size and 64 distinct sizes; otherwise released immediately). Metal resources use `MTLResourceStorageModeShared` (unified memory on Apple Silicon), so host/device access is zero-copy. Part 3 adds one reused `MTLComputeCommandEncoder` per pending command buffer, runtime-filled hidden slice lengths, explicit grid/threadgroup validation for `gpu.launch_threads` (with `grid`/`group` lowered before kernel arguments to preserve source evaluation order), automatic threadgroup sizing aligned to `pso.threadExecutionWidth` (starting at 256 and shrinking for tiny grids), and GPU-time reporting from `MTLCommandBuffer.GPUStartTime/GPUEndTime` via `__flux_gpu_last_gpu_ns()`. Launch, sync and last-GPU-time state share the runtime `@synchronized` lock. Kernel checking caps total threadgroup storage at 32768 bytes per kernel (1–8192 elements per array). Errors are fatal (`exit(1)`) rather than silently producing zeroed results. The `gpu_alloc` benchmark measured 48 cycles of 4 MB alloc/fill/read/drop: 13.98 ms / 214.78 MB peak RSS before and 2.08 ms / 17.56 MB peak RSS after, with output preserved.

The MSL emitter (`src/metal.rs`) keeps bounds safety while reducing kernel instruction overhead: per-statement index temporaries are CSE'd and all guards are combined into one early-return branch; nested-index statements fall back to sequential guards to preserve order; immutable lexical facts from `if i < slice.len()` and `for k in 0..slice.len()` omit proven-redundant guards within the guarded scope; threadgroup arrays are declared at the top of the kernel and share the same guarded indexing model. The Part 3 benchmark suite is in `benchmarks/gpu/` and results are in `benchmarks/results/gpu_part3.json` and `gpu_part3_baseline_probes.json`.

## What is deliberately simple in v0.1

- LLVM IR strings are constructed with `format!`/`writeln!` rather than LLVM C API.
- The optimizer is not a full SSA construction framework. mem2reg handles entry-block scalar allocas only; bounds-check elimination has a targeted innermost-loop versioning pass with limited induction (`iv` or `iv + invariant`) and length analysis, not a general scalar-evolution or cross-object alias analysis. Loop vectorization is left to LLVM using `noalias` allocator attributes and `nocapture` runtime declarations.
- Borrow checking is lexical and flow-insensitive across control-flow joins in some places (conservative), not a full region/NLL system.
- No incremental compilation, package manager, cross-compilation, debug info, or runtime reflection.
