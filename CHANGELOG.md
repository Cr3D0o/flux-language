# Changelog

All notable changes to FLUX are recorded here. Versions are pre-1.0 and may
change language or CLI behaviour without compatibility guarantees.

## Unreleased

### Added

- Owned standard collection elements and values:
  - `HashMap` keys now accept `String` in addition to `bool`, integers and `str`; `HashMap` values accept owned types (`String`, `Bytes`, `Vec<T>`, arrays, and structs/enums whose fields recursively use supported owned values). `Deque<T>` and `LinkedList<T>` accept owned elements (`String`, `Bytes`, `Vec<T>`, arrays, and supported structs/enums). `HashSet` and `Queue` remain `Copy` scalar/`str`-only, and nested collection handles/`GpuBuf`/`Task`/references/pointers/callables are rejected in owned collection slots.
  - The compiler generates reusable `__flux_type_drop_<mangle>` and `__flux_type_clone_<mangle>` helpers and passes their function pointers (null for `Copy`/no-drop types) to new `__flux_hashmap_new_ex`, `__flux_deque_new_ex` and `__flux_linked_list_new_ex` runtime constructors; old C runtime entry points remain as null-callback wrappers. `HashMap` stores arbitrary-size key/value slots with 8-byte alignment and hashes/compares `String` keys via their `{ptr,len}` prefix. `Deque` rings and dynamically sized `LinkedList` arena nodes store arbitrary element sizes.
  - Drop handling is recursive and exactly-once: map overwrite drops the old value and incoming key while keeping the stored key; map removal drops the stored key and moves the value out; `clear`/handle drop destroy all stored keys/values or elements; unused defaults are dropped and empty-`*_or` defaults move into the result. `get_or`/`front_or`/`back_or`/`get`/`to_vec`/`keys_to_vec`/`values_to_vec` deep-clone owned data so stored collections can be modified/dropped independently; `insert`/`push_*`/`remove_or`/`pop_*` move ownership once. Lowering clears non-`Copy` argument drop flags when arguments move into collection calls.
  - Tests: `tests/runtime/stdlib_owned_collections.flux` covers `HashMap<String, String>`, `HashMap<String, Vec<i64>>`, `HashMap<String, Entry>` (struct with `String`+`Vec`), `HashMap<String, Bytes>`, `Deque`/`LinkedList` with `String`, `Vec<i64>`, and struct elements, growth/wraparound/arena reuse, cloned accessors after original destruction, defaults, clear/drop and nested struct fields; `tests/run.py` adds its expected output, macOS `leaks` check and `MallocScribble` run. Compile-fail tests cover nested collection values, reference elements and zero-sized element/value types in these collections. Runtime C harness and existing collection/algorithm tests remain compatible.
  - Documentation updated in [docs/LANGUAGE.md](docs/LANGUAGE.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [README.md](README.md) and [docs/ROADMAP.md](docs/ROADMAP.md).
- Standard `Option<T>` and `Result<T, E>` and the `?` operator:
  - `Option<T> { None, Some(T) }` and `Result<T, E> { Ok(T), Err(E) }` are predeclared generic enums available everywhere without imports. Crate-root redefinition is rejected; module-local shadowing remains. Standard enums accept `()` unit payloads (`Option<()>`, `Result<(), E>`), with `()` expressions and unit payload patterns (binding a unit payload in a pattern and annotated unit variable bindings are rejected), while user-defined enums still reject unit payload fields.
  - Postfix `?` evaluates its operand once. On `Option<T>` in an enclosing `Option<U>` return context it yields `T` and early-returns `None`; on `Result<T, E>` in an enclosing `Result<U, E2>` context it yields `T` and early-returns `Err(e)`, requiring `E == E2` with no error conversion. The operand success type may differ from the enclosing success type. Direct unannotated `Option::None`/`Some`/`Result::Ok`/`Err` constructors use the enclosing return type to fill missing type information and type unsuffixed numeric literals, while a concrete payload type still determines the operand's success type. `?` is rejected in GPU kernels, across `Option`/`Result` kinds, in non-matching returns, and in closures without a known return type; it works in functions, methods, async functions and typed/expected closures.
  - Lowering moves the operand once into an unowned raw slot, branches on its tag, transfers the success payload into a drop-flagged temporary only on the success path, or copies the error into `sret`, runs outer scope cleanup and returns. Failure paths drop outer locals and never drop uninitialized success temporaries. Borrow checking consumes non-Copy operands and leaves Copy operands usable.
  - Tests: `tests/runtime/language_option_result.flux` covers construction, matching, unit payloads, `?` success/failure/cleanup, owned success/error drops, mismatched success payload types, explicit turbofish, `?` in if/loop/method/closure/async/module contexts, 1/2/4/8-worker determinism, `MallocScribble` and macOS `leaks` checks. Compile-fail tests cover redefinition, wrong enclosing return kinds/types, error-type mismatch without conversion (including a direct constructor operand), non-enum operands, use-after-move of a consumed operand, closure without a known return type, GPU `?`, and unit pattern/binding misuse. The optimizer's dominator pass now iterates blocks in reverse postorder so large functions with many `?` branches and matches compile quickly. Existing enum tests now use the predeclared `Option`.
  - Documentation updated in [docs/LANGUAGE.md](docs/LANGUAGE.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [README.md](README.md) and [docs/ROADMAP.md](docs/ROADMAP.md).
- Basic standard I/O and text builtins:
  - Whole-file I/O: `read_file(path) -> String` and `write_file(path, data)` accept `str` or `String`, read or write arbitrary bytes, create/truncate the output file, and abort with a clear runtime panic on open/read/write errors or NUL bytes in the path. `write_file` handles partial writes.
  - Process arguments: `args() -> Vec<String>` returns the program name at index 0 followed by the program arguments. Programs that call `args()` get an LLVM `main(argc, argv)` entry point that saves the arguments before user code runs; programs that do not call `args()` keep the existing no-argument `main` signature and IR.
  - Environment: `env_var(name) -> String` (empty string when unset), `env_or(name, default) -> String`, `env_has(name) -> bool`, and `set_env(name, value) -> bool` (false for invalid names). Text arguments accept `str` or `String`; embedded NUL bytes are rejected.
  - String formatting: `format(fmt, args...) -> String` substitutes `{}` placeholders left to right and supports `{{`/`}}` for literal braces. The format string may be `str` or `String` (including dynamic strings), and arguments may be any printable value: bool, integers, floats, `str`, `String`, and structs/enums whose fields are recursively printable. Placeholder count or brace errors are fatal runtime panics. Text arguments to `format`, file and environment builtins are evaluated left to right and copied before later arguments run, so a later side effect cannot change or invalidate an earlier argument.
  - Number parsing: strict `parse_i64(text) -> i64`, `parse_u64(text) -> u64`, and `parse_f64(text) -> f64` accept optional signs, decimal digits, and (for `f64`) a fraction/exponent; surrounding whitespace, suffixes, underscores, non-decimal syntax, overflow and out-of-range values abort with `invalid <type> value` diagnostics. Integer parsing handles the full signed/unsigned 64-bit ranges at the limits.
  - Struct and enum printing: `print`/`println` now print structs as `Name { field: value, ... }` (empty structs as `Name {}`) and enums as `Enum::Variant`, `Enum::Variant(v, ...)`, or `Enum::Variant { field: value, ... }` (nested values recurse, strings print unquoted, floats match existing `print` formatting). Names use source paths and nested type arguments, such as `geo::Rect`, `Box<geo::Rect>`, and `Wrap<geo::Rect>::One(...)`. Printing reads without moving or dropping the value, so owned structs/enums can be printed again or used afterwards. Non-printable types (for example `Vec`, references, closures, tasks) are rejected at compile time; formatting and printing reject structs/enums that contain them.
  - The new builtins are non-consuming for owned arguments, work in modules, reject type arguments and wrong arities at compile time, and are reserved names that user functions cannot define. Runtime helpers have explicit LLVM ABI declarations with `nounwind` (and `nocapture` only where pointers are not retained).
- Async memory completion:
  - `Task<T>` destructor: `Ty::Task` now participates in `needs_drop` and `emit_drop_value`, so unawaited handles are cleaned up at scope exit, on early returns/branches, on reassignment, and as struct/enum/array/`Vec` fields. `__flux_task_drop` cancels pending work (the entry is skipped and unevaluated arguments are destroyed) or joins running work, destroys any unclaimed result, and releases the job. `join`/`.await`/`cancel` clear the source handle's owner so the destructor cannot double-drop it. `cancel` now also drops any result it discards.
  - Owned task payloads/results: async functions and `spawn` targets accept recursively owned values (scalars, `String`, `Bytes`, `GpuBuf<T>`, `Vec<T>`/collections/arrays/structs/enums, nested `Task<T>`) and unit results. Borrowed payloads (`&T`/`&mut T`, `str`, raw pointers, slices, GPU shared handles, callables) are rejected with diagnostics; async methods require an owned `self` receiver. `Task<T>` annotations accept owned types or unit.
  - Async methods and generics: inherent `impl` methods and associated functions may be `async`; async generic free functions and generic methods/associated functions monomorphize normally. Owned method receivers (async and synchronous) are hard-reserved during argument checking so a later argument cannot mutate or move the receiver before it is captured; shared reads through the receiver remain allowed. Async trait methods, async trait impl methods, async blocks, async `main`, and `spawn` of an async function remain rejected.
  - Lowering/runtime ABI: task arguments are packed with natural size/alignment; scalar arguments/results are stored natively and aggregate arguments/results are moved through job storage (aggregate parameters are owned and dropped by the target; aggregate results use `sret`). Generated per-outline argument/result drop helpers are passed to new `__flux_task_spawn_ex(entry, args, args_size, result_size, args_drop, result_drop)`; `FluxJob` records callbacks and a `ran` flag, clears argument hooks before entry, clears result hooks on join, and runs remaining hooks in `job_release`. `__flux_task_drop` is declared for generated destructors; the historical `__flux_task_spawn` remains as a null-callback wrapper for ABI compatibility.
- Tests: `tests/runtime/language_async_owned.flux` covers owned `String`/`Vec`/struct/enum/nested-`Task` payloads and results, async inherent/associated methods, generic async functions with trait bounds, generic methods, owned `spawn` tasks (including a generic target), unawaited destruction in scopes/containers/reassignment, cancellation with aggregate results, and 100-iteration drop loops; it runs identically with `FLUX_THREADS=1/2/4/8`, under `MallocScribble`/`MallocPreScribble`, and has a macOS `leaks` check expecting zero leaks. The concurrency C harness adds a deterministic `task_drop` mode covering pending cancellation argument drops, completed-task result drops, join ownership transfer, and suppression of double drops. Compile-fail tests were replaced/added for borrowed async parameters, `str` async results, borrowed async `self`, borrowed generic async instantiations, borrowed `Task<T>` payloads, borrowed `spawn` targets, async trait impl methods, and mutation of an owned method receiver by a later argument (async and synchronous); existing double-await, non-task await, async main/trait/block/GPU/spawn checks remain. `language_async_owned.flux` also checks that a shared receiver read in an argument of an owned async method stays valid. `tests/run.py` adds the owned async determinism loop, leak check, C harness mode, MallocScribble coverage, and updated diagnostic expectations.
- Documentation: [docs/LANGUAGE.md](docs/LANGUAGE.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [README.md](README.md), [docs/ROADMAP.md](docs/ROADMAP.md), [docs/AUDIT.md](docs/AUDIT.md) and the post-release note in [docs/PART11_RELEASE.md](docs/PART11_RELEASE.md) describe `Task<T>` destruction, owned task payloads/results, async methods/generic async functions, the new runtime ABI and the remaining limits.
- Tests: `tests/runtime/language_io.flux` covers file contents/lengths, empty and binary/NUL files, overwrite/truncate behavior, CLI arguments including an empty argument, environment lookup/default/empty/absent/set behavior, formatting (escapes, dynamic format strings, mixed types, nested structs/enums), parsing at limits, and struct/enum printing with owned fields. `tests/runtime/io_arg_order.flux` covers text argument copies across later side effects; `tests/runtime/io_print_names.flux` covers module-qualified and generic type names. Added runtime-fail tests for missing files, bad write paths, NUL paths, format brace/count errors, and invalid/overflowing number parsing; added compile-fail tests for non-printable format/print values, wrong argument types/arity, invalid format text type, and reserved builtin names.
- Documentation: [docs/LANGUAGE.md](docs/LANGUAGE.md) describes the new built-ins, formatting rules, runtime failure behavior, and updated limits; [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [README.md](README.md) and [docs/ROADMAP.md](docs/ROADMAP.md) are updated.

### Benchmarks

- Re-ran the full FLUX-versus-Rust comparison on December 30, 2026 (`fluxc 0.3.0`, commit `cdfc231`, Apple M3, macOS 27.3.1, `rustc 1.100.1`) across the core CPU/memory suite, standard-library suite, Part 11 language-feature suite, concurrency suite, game suite and Metal GPU suite. Every language variant was checked for identical output. Raw snapshots are `benchmarks/results/{cpu,stdlib,concurrency,part11_language,game,gpu}_2026-12-30.json`; full tables, ranges and caveats are in [docs/BENCHMARKS.md](docs/BENCHMARKS.md#post-v030-full-comparison-with-rust-december-30-2026) and summarized in [README.md](README.md#latest-full-comparison-with-rust-december-30-2026). FLUX compiles faster and produces smaller binaries, wins `vec_grow`, `matmul`, `array_sum`, `mem_stream`, `poly` and worker-pool `matmul_f32`, and leads on task stealing and GPU compute; Rust remains faster on standard-library sort/hash map/deque/RLE/parallel reductions, `alloc_churn`, `str_build`, and array/reduce/memory concurrency loops. No overall FLUX win is claimed.

## 0.3.0 — 2026-12-27

Part 11 language-expansion release: native enums and pattern matching,
methods/impls/traits, modules and imports, closures and callable types,
non-lexical lifetimes, an eager `async fn`/`.await` foundation, FLUX-versus-Rust
language-feature benchmarks, and release/audit documentation. Still
experimental and not production-ready.

### Added

- Async/await foundation (Part 11): `async fn` free functions (including in modules), postfix `.await` on `Task<T>`, and eager lowering to task-pool outlines with `Task<T>` results. Parameters must be `Copy` scalar values and the return type must be a `Copy` scalar or unit; nested awaits, `spawn` interop, `join` equivalence, closures with `.await`, and deterministic execution across `FLUX_THREADS=1/2/4/8` are tested. `.await` consumes the task handle, so a second await is a use-after-move error. New runtime test `tests/runtime/language_async.flux`, worker-count and allocator-scribble checks, and compile-fail coverage for non-scalar payloads, double await, non-task await, async main/methods/trait methods/generics/blocks, `spawn` of an async function, and await inside GPU functions.
- Closures (Part 11): Rust-like closure literals `[move] |x, y| expr`, `[move] |x: T| -> R { ... }`, `|| ...`, callable type aliases `fn(T, ...) -> R` / `Fn(...)` / `FnMut(...)` / `FnOnce(...) -> R`, and `ExprKind::Closure`/`CallValue` support through parsing, modules, sema, layout, IR, optimization, lowering and LLVM codegen. Captures are inferred per binding as shared borrow, mutable borrow or move (explicit `move` forces move); mutation requires `let mut` on the captured binding and on the closure binding; consuming a non-`Copy` moved capture makes the closure once-only. Type inference fills parameter types from annotations, expected callable types, outer binding types/literals and call arguments, and return types from annotations, expected types, tail expressions and early `return`. Closures work as function arguments (erased `fn` and generic `<F>` monomorphization), return values (move closures), struct fields, arrays and `Vec` elements, immediate calls, captured callable calls and method arguments. Values are 16-byte `{code, env}` aggregates; the heap environment carries a generated drop helper and per-capture alive flags so moved captures are dropped exactly once, once-call returns transfer ownership, and closure destruction frees the environment with no leaks. Borrow checking attaches capture loans to closure bindings, transfers them on moves/collection insertion, enforces mutable-capture access and rejects borrowed-capture escape (return, callable/container-returning calls, block/`if`/`match` results, assignment, struct/enum/array storage) and nested closures/GPU closures. Audit hardening: closure arguments keep their capture loans active while later arguments run (`f(closure, discard(v))` is rejected for both `fn` and generic `<F>` calls), non-binding callable callees (`(h.f)(...)`, `(a[i])(...)`) reserve their root place during argument evaluation, mutating-capture closures cannot erase to plain `fn` values, and cleanup flags are zeroed at function entry so aggregate moves through `if` branches no longer double-drop. Added runtime test `tests/runtime/language_closures.flux` (including `if`-moved closures/Strings, with macOS `leaks` check), 22 `bad_closure_*.flux` compile-fail tests with message assertions, and documentation updates.
- Native enums: unit, tuple-payload, named-field, generic and nested enum declarations and construction; monomorphized `EnumInstance` types; 4-byte tag plus aligned payload layout; active-variant recursive destruction; `Copy` analysis and move checking.
- `match` expressions and patterns: enum (including nested) patterns, integer/negative-integer literals, booleans, wildcards, variable bindings, named-field shorthand and guards. Exhaustiveness checking uses a structural pattern matrix; unreachable arms are diagnosed. Lowering emits branch chains with single scrutinee evaluation, pattern-binding materialization and ownership-aware payload moves/drops.
- Runtime test `tests/runtime/language_enums_match.flux` and compile-fail coverage for non-exhaustive/unreachable matches, wrong payload types and use-after-move of matched enum values.

- Guard safety: non-Copy moves inside a match guard are rejected, guard temporaries drop cleanup on both true and false branches, and pattern reachability now uses a usefulness matrix (catching nested unreachable patterns). Added regression tests for these cases.
- User-defined methods and `impl` blocks: inherent impls, trait impls (`impl Trait for Type`), `self`/`&self`/`&mut self` receivers, associated functions (`Type::func(...)`, including inference of generic owner arguments from expected type or constructor arguments), generic impls and generic methods with turbofish or argument inference, and `Self` type resolution.
- Native traits: trait declarations with required and default methods, signature validation for trait impls, duplicate/missing/extra method diagnostics, static dispatch through monomorphized qualified method templates, and trait bounds on generic functions/methods/impls (`<T: Trait + ...>`) checked at instantiation.
- Borrowed pattern matching for `match self`/`match &value` on enums, integers and booleans: reads the borrowed value without moving or dropping it, allows guards, and rejects binding non-Copy payloads out of borrowed values.
- Runtime tests `tests/runtime/language_methods_traits.flux` and `tests/runtime/language_enum_methods.flux`; compile-fail tests for trait/impl diagnostics, method receiver errors, wrong impl targets, unused impl parameters, borrowed non-Copy pattern bindings and signature mismatches.

- Audit hardening: method-call borrow checking keeps argument loans active through the receiver check, rejecting self-aliasing calls (`s.m(&mut s)`, shared receiver + mutable argument, by-value receiver + mutable argument) that could previously cause double-frees. Constants can be receivers for `&self` methods via a temporary spill, while `&mut self` on a constant is rejected.
- Trait impls and method entries now match concrete target types structurally (`impl Has for Pair<i64>` no longer satisfies `Pair<String>`; generic impls cover all substitutions). Disjoint specialized impl targets may share method names and resolve by receiver type; overlapping impls (including nested generic overlaps such as `Pair<T>` vs `Pair<Vec<U>>`) are diagnosed via structural pattern unification. `Self` works in expression paths (`Self::func`, `Self::Variant`, `Self { ... }`) and trait signatures accept either `Self` or the concrete target type.
- Added `tests/runtime/language_method_specialization.flux` and compile-fail regressions for receiver/argument aliasing, specialized trait bound mismatches, overlapping trait impls, const mutable receivers and `Self` outside impls.

- Modules and imports: inline `mod name { ... }` and file `mod name;` modules (resolving `name.flux` or `name/mod.flux`, with parent-directory fallback), nested modules, private-by-default declarations with `pub` visibility, `use` paths/aliases/groups/globs/`crate`/`self`/`super`, public re-exports (`pub use`), and distinct type/value/module namespaces. Circular module-file dependencies and circular import dependencies are diagnosed with the module chain; conflicting imports and private access are compile errors. A flattening pass rewrites nested declarations and references to unique internal names so sema, monomorphization, SSA, optimization and codegen are unchanged.
- Multi-segment qualified expressions (`module::func(...)`, `module::CONST`, `module::Type::assoc(...)`, `module::Type::Variant(...)`, qualified struct literals and nested module paths such as `geo::inner::deep(...)`) resolve and check visibility directly; imports expose bare names and type aliases.
- Added `tests/runtime/language_modules/` (multi-file runtime project with traits, impls, enums, re-exports, glob imports, nested inline modules and visibility), compile-fail files `bad_module_*.flux`, and multi-file compile-fail cases for circular file imports, circular `use` dependencies, missing modules and private nested modules in `tests/compile_fail/modules_cases/`.
- Audit fixes: constant evaluation is now order-independent across modules and imports (pending constants are deferred across passes; cyclic/unresolved dependencies are diagnosed instead of depending on flattening order). Qualified enum patterns (`geo::Shape::Pair(a, b)`) now parse and resolve. Glob imports are resolved after all explicit imports regardless of source order, and skip names shadowed by local/explicit bindings rather than rejecting the glob. Qualified traversal and `use` paths follow public module re-exports, and crate-root items remain usable from modules imported by root. Added const-dependency, qualified-pattern, glob-precedence and re-exported-module runtime checks plus `bad_module_const_cycle.flux`.

- Struct field and method visibility: `pub` on struct fields and inherent impl methods is now enforced across modules using the same rule as items (private members are visible in the defining module and its descendants). Cross-module reads/writes, private field initialization in struct literals and literals that omit a required private field fail with diagnostics such as `field 'hidden' of struct 'geo::Point' is private`; private inherent methods and associated functions fail with `method 'secret' of type 'geo::Point' is private` and `associated function 'make' of type 'geo::Point' is private`. Trait impl methods (explicit, default and associated) follow the visibility of their trait: methods of a public trait remain accessible with the trait, while methods of a private trait are limited to the trait's defining module and descendants with diagnostics such as `method 'leak' of type 'geo::Point' is private because trait 'geo::Hidden' is private`. Diagnostics always show the type's own defining module even when the impl block lives in another module. Added runtime project `tests/runtime/language_module_visibility/`, compile-fail files `bad_struct_field_private.flux`, `bad_struct_field_private_assign.flux`, `bad_struct_field_private_literal.flux`, `bad_struct_field_private_missing.flux`, `bad_impl_private_field_access.flux`, `bad_method_private.flux`, `bad_associated_fn_private.flux`, `bad_method_private_cross_module_impl.flux`, `bad_private_trait_method.flux`, `bad_private_trait_default_method.flux`, `bad_private_trait_associated_fn.flux`, and multi-file cases `private_field_access`, `private_method_call`, `private_associated_call` with diagnostic message assertions.

- Non-lexical lifetimes (NLL): loans now track holder reference bindings (`&T` copies add a holder; `&mut T` aliases transfer it) and a backward liveness pass releases loans after the last live holder on every control-flow path. Handles `if`/`else`, `match` (including arm-entry pruning), short-circuit `&&`/`||`, blocks, fixed-point `while`/`for`/`loop` backedges, and real `break`/`continue`/`return` edges; follows lowering evaluation order (call arguments and aggregate fields left to right, index expressions before base storage loads, assignment RHS before LHS mutation, method receivers before arguments). Borrowed match scrutinees keep their loan live through patterns, guards and arms; method receiver roots are reserved while arguments run (soft protection for simple places, hard protection for complex places such as indexes; reference-receiver loans pinned), so `p.add(touch(r))`, `v.push(v.len())` and nested stable-receiver calls stay allowed while UAF/aliasing forms such as `take(p).method(touch(r))`, `make(&mut p).method(touch(r))`, borrowed-match guard/arm mutation and compound-assign base mutation are rejected. Index lowering evaluates the index before loading base storage, and compound assignment protects the LHS base during RHS evaluation. Added a defensive scope-exit dangling-reference check plus compile-fail coverage for returning references, borrows escaping returns/blocks, reference struct/enum fields, arrays, `Vec`, reference reassignment, mutation/move/aliasing while live, loop backedge borrows, borrow of a moved value, receiver-order UAFs, borrowed-match mutation, index-receiver argument mutation and compound-assignment aliasing. Added runtime test `tests/runtime/language_nll.flux` and new `bad_nll_*.flux` compile-fail tests with diagnostic message assertions.

- Part 11 FLUX-versus-Rust language-feature benchmarks in `benchmarks/part11/`: paired programs and a runner for enums/pattern matching, methods/traits, modules, closures, NLL, and async/tasks, with verified matching checksums, median wall/CPU times, compile-time medians (NLL stresses 120 borrow-heavy functions), binary size and peak RSS. Results are recorded in `docs/BENCHMARKS.md` and `benchmarks/results/part11_language.json`; run with `python3 -u benchmarks/part11/run.py`.

### Changed

- Version bumped to 0.3.0 for the Part 11 release, with updated release report, benchmark tables and documentation.
- `tests/runtime/sched_async.flux` auto-scheduler stencil check now accepts any valid target (CPU, GPU or hybrid) because the choice is calibration-dependent under shared-machine load; the output checks remain and matmul still must not pick CPU.

### Limits

- Async/await limits: the foundation uses eager tasks on the existing work-stealing pool, not a lazy `Future`/`poll` state machine. Async functions accept only `Copy` scalar parameters and `Copy` scalar or unit returns; async blocks, async methods and trait methods, generic async functions, async `main`, and `spawn` of an async function are rejected. Task handles have no destructor yet, so every handle must be awaited or joined, and `Task<T>` values cannot be moved out of struct fields or other aggregates in this milestone (the general move rule). This is not a full async runtime or scheduler; GPU async futures (`gpu.launch_async`, `sched.*_async`) remain separate.
- Closure limits: closures are move-only values with heap environments; nested closure literals are rejected, closures are not supported inside GPU kernels, closure types in aggregates must be spelled as callable `fn(...)` aliases, and once or mutating-capture closures cannot coerce to erased `fn` values. Closures that borrow captures are non-escaping (they cannot be returned, used as block/`if`/`match` results, assigned, stored in struct/enum/array literals, or passed to calls whose result may hold callables); storing them in a collection through a method is allowed and keeps the loan tied to the receiver. Mutating closures require a `let mut` closure binding, and borrowed captures require the target binding to outlive the closure. Generic functions taking a closure by value consume it, so pass separate closure values for separate calls.
- NLL limits: loans stay root-place granular (a field/element loan keeps the whole binding borrowed), raw pointers remain untracked after creation, and returning references or storing references in fields/enums/arrays/`Vec` is still rejected with diagnostics. Liveness merges are conservative at branches and loops, and receiver protection can reject some nested mutating calls on complex/index receivers.
- Tuple types/patterns, or-patterns, rest patterns and enum/`match` inside GPU kernels are not implemented yet. Match guards on owned non-Copy enum scrutinees are rejected; borrowed matches restrict bindings to `Copy` payloads. Enums use a 4-byte tag (not byte-packed).
- Traits use static dispatch only in this milestone: no trait objects/`dyn Trait`, generic trait declarations, associated types or supertraits. Generic bodies are checked per instantiation, so trait bounds constrain which concrete instantiations are accepted but do not hide inherent methods of the concrete type inside a generic body. Item/module visibility and struct field/method visibility are enforced; `pub` on named enum-variant fields is not enforced yet, and `use` inside function bodies is not supported. Qualified type names in type annotations need a `use` import. GPU kernels inside modules are not verified.

### Verified

- Apple M3, macOS arm64: `cargo build --release --locked` succeeds without
  warnings; `cargo test --release --locked` passes 5 unit tests; the Python
  suite reports **433 PASS, 0 failures, 0 skips**; the Part 11 benchmark rerun
  verified all six checksum pairs with `fluxc 0.3.0`.
- Release details, benchmark tables, limits and audit findings are in
  `docs/PART11_RELEASE.md`; CUDA/ROCm hardware and Linux/macOS x86-64 remain
  unverified as listed there and in `docs/INSTALL.md`.

## 0.2.0 — 2026-12-21

Final performance engineering release (Part 10): audit, measured optimisations,
game-engine benchmarks, release tooling and documentation. Still experimental
and not production-ready.

### Added

- Game-engine benchmark suite in `benchmarks/game/`: 2D particle physics and
  sprite transform/culling compared across FLUX, Rust, C and C++, plus a Metal
  soft-sprite render workload compared against hand-written native Metal.
- `fluxc doctor`: reports host target, `clang` path/version, `ar` path, default
  GPU backend and readiness with exit status 0 or 1.
- Installation script `scripts/install.sh` (installs to `$HOME/.local` or
  `--prefix DIR`), `Makefile` convenience targets, `docs/INSTALL.md`,
  `docs/AUDIT.md` and `docs/FINAL_BENCHMARKS.md`.
- CLI, diagnostics, installation smoke tests and game-benchmark sources.
- Stabilized the synthetic profiler pthread timing harness so `function_ns`
  cannot round to zero below timer granularity on a busy machine.
- `--out` option on the CPU, standard-library, profiling and game benchmark
  runners so release reruns write Part 10 snapshots without overwriting
  historical Part 1–9 raw result files; `make bench` runs the full chain and
  `make profile-bench` reruns only profiling/PGO.

### Changed

- `fluxc --help`, `fluxc -h` and `fluxc help` now print usage to stdout and exit
  0. Unknown commands still print usage to stderr and exit 2. `fluxc check` now
  prints input read errors (for example a missing file) instead of silently
  exiting with status 1. `fluxc doctor` requires executable `clang`/`ar` and a
  successful `clang --version` before reporting ready.
- Stable sort merges now copy the remaining tail of an exhausted run with
  `memcpy` instead of a scalar loop (median 43.08 → 42.02 ms for 1,000,000 i64
  values in an ad-hoc 7-run probe on Apple M3; full-suite numbers in
  `docs/FINAL_BENCHMARKS.md`).
- Removed 10 compiler warnings and dead helper code in the optimizer, borrow
  checker, lowering, semantics and SPIR-V backend. `cargo build --release` is
  warning-free.
- Corrected profiler comments to match the weak no-op hook design; no
  profiler code is linked into normal builds.
- `benchmarks/release_report.py` preserves full profiling workload data
  (runtime, overhead, PGO, memory, reporting, accuracy) and derives release
  version/machine metadata from the inputs instead of hardcoding it.
- Version bumped to 0.2.0 with complete release, install, platform-status,
  benchmark and known-limitation documentation.

### Verified

- Apple M3, macOS arm64: CPU suite, standard-library suite, concurrency suite,
  profiling/PGO suite, game suite, Metal GPU suite and Vulkan via MoltenVK.
- Full test suite and Rust unit tests: see `docs/AUDIT.md` for the exact final
  pass count and the list of platforms and GPU backends that remain untested.

## 0.1.0 — 2026-12-21

Initial working release covering Parts 1–9:

- Part 1: lexer, parser, type checker, ownership/move/drop, lexical borrow
  checker, SSA IR, LLVM IR backend via system `clang`, C runtime, Metal MSL
  backend, core types (`Vec`, `String`, structs, arrays, generics, `comptime`,
  `unsafe` pointers, `extern "C"`).
- Part 2: memory-safety guards and compile-fail/runtime-fail regression tests.
- Part 3: Metal GPU runtime optimisations (bounds-guard batching, threadgroup
  memory, pipeline/buffer caching, encoder reuse) and native Metal comparison.
- Part 4: work-stealing task pool, auto-parallel loops, explicit parallel
  builtins, bounded channels and concurrency benchmarks against C/C++/Rust.
- Part 5: optimizer passes (SCCP, GVN, DSE, CFG/branch threading, LICM, cast
  elimination, specialisation, dead-function removal), LLVM codegen hardening,
  native target tuning, dead stripping and incremental build cache.
- Part 6: GPU async futures, CPU/GPU/hybrid adaptive scheduler (`sched.*`) and
  scheduler benchmarks.
- Part 7: modular Metal/CUDA/Vulkan/ROCm backends, `--gpu-backend` and
  `--emit-*` flags, SPIR-V generation, runtime dispatch layer; Metal and
  Vulkan-via-MoltenVK benchmarked, CUDA/ROCm not executable on test hardware.
- Part 8: standard library collections, sorting/searching, hashing, RLE, CRC32,
  statistics, deterministic parallel reductions and matrix multiplication, plus
  the four-language stdlib benchmark suite.
- Part 9: opt-in CPU/GPU/memory/thread profiler, automated analysis and
  evidence-backed recommendations, PGO (`--profile-use`), JSON/text reports,
  before/after comparison and profiling benchmarks.
