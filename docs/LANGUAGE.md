# FLUX Language Reference (v0.3.0)

This document describes what the current compiler actually accepts. Constructs listed under "Not supported yet" are rejected (usually with a diagnostic) or not parsed at all. The current release is v0.3.0 (Part 11: enums, pattern matching, methods and traits, modules/imports, non-lexical lifetimes, closures, and the async/await foundation); the current tree also adds basic file I/O, process arguments, environment variables, string formatting, number parsing, struct/enum printing, the async memory completion (`Task<T>` destructor, owned payloads/results, async methods and generic async functions), and standard `Option<T>`/`Result<T, E>` enums with the `?` operator (see [CHANGELOG.md](../CHANGELOG.md)). Installation and platform status are in [INSTALL.md](INSTALL.md).

## Program structure

A program is a sequence of top-level items:

- `fn name<T, ...>(params) -> ReturnType { ... }` — function
- `comptime fn name(params) -> ReturnType { ... }` — compile-time function, usable in `const` expressions and array lengths
- `gpu fn name(params) { ... }` — GPU kernel (see [GPU.md](GPU.md))
- `struct Name<T, ...> { field: Type, ... }` — struct
- `enum Name<T, ...> { Unit, Tuple(Type, ...), Named { field: Type, ... } }` — tagged union / algebraic data type
- `impl [<T, ...>] Type { fn ... }` — inherent methods and associated functions; `impl Trait for Type { fn ... }` implements a trait
- `trait Name { fn required(&self, ...) -> T; fn default(&self, ...) -> T { ... } }` — trait declaration with required and default methods
- `const NAME: Type = expr;` — compile-time constant
- `extern "C" fn name(params) -> ReturnType;` — C ABI declaration (crate root only)
- `mod name { ... }` or `mod name;` — inline or file module; `pub mod` exports the module
- `use path::{item, ...};` — module import (see Modules and imports)

Every program must define `fn main() -> i32` at the crate root. `return 0;` is the normal exit. Items can be grouped into modules and imported; see [Modules and imports](#modules-and-imports).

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
| `HashMap<K, V>`, `HashSet<K>` | Owned hash-table handles (8-byte runtime pointer); move-only and dropped at scope end. `HashMap` keys are `bool`, an integer, `str`, or `String`; `HashMap` values are non-zero-sized `Copy` scalars/`str`, `String`, `Bytes`, `Vec<T>`, arrays, or structs/enums whose fields recursively use supported owned values (except zero-sized types, collection handles, `GpuBuf`, `Task`, references, pointers, functions/closures, unit and never). `HashSet` keys remain `bool`, an integer, or `str`. Entry-interleaved open addressing with linear probing, load at most 75%, backward-shift deletion, and one allocation for the entry table. |
| `Deque<T>`, `Queue<T>` | Owned power-of-two ring buffers. `Deque<T>` elements may be non-zero-sized `Copy` scalars/`str`, `String`, `Bytes`, `Vec<U>`, arrays, or supported structs/enums (the same recursive owned-value set as `HashMap` values); `Queue<T>` elements remain `Copy` scalars or `str` (up to 16 bytes). Amortised O(1) ends; capacity doubles and old storage is freed. |
| `PriorityQueue<T>` | Owned binary min-heap over numeric `T` (`i32`, `i64`, `u64`, `usize`, `f32`, `f64`); floats use the total order defined below. |
| `LinkedList<T>` | Owned doubly linked list backed by node arena blocks with a node free list; elements support the same non-zero-sized owned-value set as `Deque<T>` (including `String`, `Vec<U>` and supported structs/enums). O(1) ends and node reuse, O(n) traversal (not cache-friendly). |
| `Bytes` | Owned byte buffer with inline `{ptr, len, cap}` layout (24 bytes); `get` returns an `i64` in `0..=255`, `push_byte` stores the low 8 bits. |
| `[T; N]` | Fixed-size array; `N` is a compile-time constant; `Copy` if `T` is `Copy`; movable/dropped by value |
| `struct` | Named product type with fields; generic structs are monomorphized; `Copy` iff all fields are `Copy`; no recursive structs |
| `enum` | Native tagged union with unit, tuple-payload and named-field variants; generic enums are monomorphized; `Copy` iff every variant field is `Copy`; 4-byte tag plus aligned payload; no direct recursive enums |
| `Option<T>` | Predeclared standard enum `Option<T> { None, Some(T) }`; available without imports; accepts a unit payload (`Option<()>`) |
| `Result<T, E>` | Predeclared standard enum `Result<T, E> { Ok(T), Err(E) }`; available without imports; accepts unit payloads (`Result<(), E>`); no error conversion or helper methods yet |
| `&T`, `&mut T` | References; allowed as function parameters, local borrow bindings, call arguments, and cast to raw pointers. `&T` is `Copy`; `&mut T` is move-only. No reference fields, arrays, `Vec` elements, or return values. |
| `fn(T, ...) -> R`, `Fn(T, ...)`, `FnMut(T, ...)`, `FnOnce(T, ...) -> R` | Callable value types. Function values and closures are move-only 16-byte aggregates; `fn(...) -> R` erases a closure to its code and environment pointers. `Fn`/`FnMut`/`FnOnce` are accepted as aliases for `fn` in type annotations. |
| `Self` | In an `impl` or trait default method, the impl target type; usable in type annotations, struct literals (`Self { ... }`), enum variants (`Self::Variant(...)`), and associated paths (`Self::function(...)`). |
| `*T`, `*mut T` | Raw pointers; created with `&place as *T` / `&mut place as *mut T`; read/write only with `ptr_read`/`ptr_write` inside `unsafe` |
| `Task<T>` | Handle returned by `spawn` or an `async fn` call; move-only; consumed by `join`/`cancel`/`.await`, and dropped (cancelling pending work or joining running work) when unawaited |
| `GpuBuf<T>` | Handle returned by `gpu.alloc`; move-only; `T` is `f32` or `i32` |
| `()` (`unit`) | Return type of functions without `->`; written as `()` expression or pattern. Usable as a payload only in standard `Option`/`Result`; not storable in user fields or arrays, and unit values cannot be bound in patterns |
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

Precedence low to high: assignment (`=`, `+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=`), `||`, `&&`, `|`, `^`, `&`, `==`/`!=`, `<`/`<=`/`>`/`>=`, `<<`/`>>`, `+`/`-`, `*`/`/`/`%`, unary `-`/`!`/`&`/`&mut`, `as` casts, postfix calls/indexing/field access/`.await`/`?`.

- Arithmetic `+ - * / %` requires both operands to have the same numeric type; an unsuffixed literal on the right is coerced to the left type.
- Integer `/`, `%`, and compound `/=`/`%=` guard against zero divisor and `MIN / -1` signed overflow; failures print a bounds-check message and exit.
- Shift counts are checked: counts `< 0` or `>= bit width` abort with a diagnostic message.
- Integer `+`, `-`, `*` use two's-complement wrapping; FLUX does not trap on signed overflow. Only division/remainder and shifts are guarded.
- Comparisons require matching operand types; results are `bool`.
- `as` casts between scalars, bool, and raw pointers. Reference-to-raw-pointer cast is allowed only directly on a borrow expression inside `as` (`&x as *T`). Float-to-integer and integer-to-float casts follow LLVM truncation/conversion rules.
- Field access `p.x` peels references automatically for reading. Indexing `v[i]` works on arrays, `Vec<T>`, and GPU slices. The index may be any integer type; arrays and `Vec` bounds-check and abort on out-of-range (negative signed indices become huge unsigned and fail). These checks are part of the language semantics: the optimizer may version a loop with a runtime guard to skip redundant checks in a fast path, but the original checked loop remains as the fallback, so an out-of-range access still aborts.
- Postfix `?` unwraps a standard `Option<T>` or `Result<T, E>` and returns early on `None`/`Err`; see Standard `Option<T>`, `Result<T, E>` and `?`.
- No tuple expressions, no string interpolation macros, and no operator overloading. String formatting is provided by the `format` builtin (see Built-in functions).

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

## Enums and pattern matching

```flux
// Option<T> and Result<T, E> are predeclared standard enums.
enum Shape { Circle(i64), Rect { w: i64, h: i64 }, Empty }

let x = Option::Some(7);          // type inferred as Option<i64>
let y: Option<i64> = Option::None;
let a = match x {
    Option::None => 0,
    Option::Some(v) => v * 2,
};
let b = match Shape::Rect { w: 3, h: 4 } {
    Shape::Circle(r) => 3 * r * r,
    Shape::Rect { w, h } => w * h,
    Shape::Empty if false => -1,
    Shape::Empty => 0,
};
```

- Enum values are constructed as `Enum::Variant`, `Enum::Variant(args...)` or `Enum::Variant { field: value, ... }`. Generic enums take a turbofish `Option::<i64>::Some(1)` or infer type arguments from an expected type or a tuple-variant argument (`Option::Some(7)` infers `Option<i64>`).
- `match scrutinee { pattern (if guard)? => body, ... }` supports enum patterns (including nested enum patterns and shorthand field bindings), integer patterns (including negative literals), `bool` patterns, wildcard `_`, and variable bindings. Bindings are immutable in the arm.
- Exhaustiveness and arm reachability are checked with a structural pattern matrix over bools, enums and integer wildcards; missing cases and unreachable nested arm patterns are compile errors. Guards do not count toward exhaustiveness.
- Matching consumes a non-Copy owned scrutinee, moves non-Copy payload fields into bindings, and drops unmatched payload fields of the selected variant exactly once. Guards on owned scrutinees require a `Copy` scrutinee, and moving a non-Copy binding inside a guard is rejected so failed guards cannot leave later arms with moved values; temporaries created by a guard are dropped on both the true and false edges.
- Borrowed matching is supported for `&Enum`, `&i64` and `&bool` scrutinees (for example `match self { ... }` inside `&self` methods). A borrowed match never moves or drops the scrutinee or its payloads, so payload bindings must be `Copy`; binding a non-Copy payload from a borrowed match is a compile error (use `_` to ignore it). Guards are allowed on borrowed matches.
- Tuple types/patterns, or-patterns (`A | B`), `..` rest patterns, and enum/`match` inside `gpu fn` are not implemented yet.

### Standard `Option<T>`, `Result<T, E>` and `?`

`Option<T>` and `Result<T, E>` are predeclared generic enums and need no import or declaration:

```flux
// Predeclared: enum Option<T> { None, Some(T) }
//             enum Result<T, E> { Ok(T), Err(E) }
let a: Option<i64> = Option::None;
let b: Result<i64, String> = Result::Ok(5);
let c: Result<(), String> = Result::Ok(());
```

- `Option` and `Result` cannot be redefined at the crate root (`standard enum 'Option' is predeclared and cannot be redefined`). A module can still declare its own type named `Option` or `Result`; normal module-local shadowing applies.
- Unit payloads are allowed in standard `Option`/`Result` (`Option<()>`, `Result<(), E>`). `()` is an expression and a unit payload pattern; a unit pattern matches only a unit payload, and binding a unit payload to a variable name (for example `Result::Ok(x)`) is a compile error (use `()` or `_`). Unit values are not storable in variables (`let u: () = ();` is rejected), and matching directly on a bare unit value is not supported. User-defined enums still reject unit and never payload fields.
- Postfix `?` evaluates its operand once and chains with other postfix operations (for example `task.await?` and `f()?.field`). It requires a function, method, async function or closure with a known return type.
- In an enclosing `Option<U>` return context, `?` on `Option<T>` yields `T` on `Some` and early-returns `None` on `None`. In an enclosing `Result<U, E2>` return context, `?` on `Result<T, E>` yields `T` on `Ok` and early-returns `Err(e)` on `Err`, requiring `E` and `E2` to be the same type; there is no error conversion. The operand success type `T` does not have to match the enclosing success type `U` (useful for `Result<(), E>` checks or discarding a value).
- A direct, unannotated standard constructor operand (`Option::None?`, `Option::Some(x)?`, `Result::Ok(x)?`, `Result::Err(e)?`) uses the enclosing return type to fill type information the payload cannot supply (such as the success type for `None`/`Err` or the error type for `Ok`) and to type unsuffixed numeric literals. Otherwise the payload determines the operand's success type, so it may still differ from the enclosing success type. Operands of other kinds must already have a concrete type.
- Cross-kind use (`Result` `?` in an `Option` function or the reverse), non-matching return types, non-enum operands, `?` inside `gpu fn`, and `?` in a closure without a known return type (no return annotation or expected callable type) are compile errors.
- Early returns from `?` drop local and temporary values in scope through normal cleanup and move owned error/success payloads exactly once. `?` consumes non-`Copy` operands; `Copy` operands remain usable. Standard enums currently have no helper methods (`unwrap`, `map`, etc.) and no `From`/error conversion.

## Methods and traits

```flux
struct Point { x: i64, y: i64 }

impl Point {
    fn new(x: i64, y: i64) -> Point { Point { x: x, y: y } }
    fn sum(&self) -> i64 { self.x + self.y }
    fn translate(&mut self, dx: i64) { self.x = self.x + dx; }
}

trait Scored {
    fn score(&self) -> i64;
    fn doubled(&self) -> i64 { self.score() * 2 }  // default method
}

impl Scored for Point {
    fn score(&self) -> i64 { self.sum() }
}

fn print_score<T: Scored>(value: &T) -> i64 { value.doubled() }

let mut p = Point::new(3, 4);
p.translate(2);
let s = p.sum();              // method call: 9
let d = print_score(&p);      // static dispatch: 18
```

- An `impl` block adds methods and associated functions to a named struct, enum or primitive type. Generic impls are written `impl<T> Pair<T> { ... }`; every impl type parameter must appear in the target type. Impl targets are matched structurally against concrete receiver types: `impl Has for Pair<i64>` implements the trait only for `Pair<i64>`, while `impl<T> Has for Pair<T>` covers every `Pair<T>`. Disjoint impl targets may define methods with the same name (for example `impl Pair<i64> { fn first(&self) -> i64 }` and `impl Pair<String> { fn first(&self) -> usize }`); calls resolve by the concrete receiver type. Overlapping impl targets for the same trait or method name are rejected as conflicts.
- `Self` means the impl target type in type annotations and expressions: `Self::origin()`, `Self::Some(x)`, `Self { ... }`, and `Self::Variant { ... }` work inside impls and trait defaults. In a trait impl, a method signature may spell `Self` or the concrete target type; both are accepted as matching the trait declaration. Using `Self` outside an impl/trait context is a compile error.
- Receivers are `self` (by value), `&self` (shared borrow) or `&mut self` (mutable borrow), and must be the first parameter. Without a `self` parameter the function is an associated function called as `Type::name(...)` (for example `Point::new(3, 4)`). Calling an associated function with `.` or an instance method with `Type::` is a compile error.
- Method calls resolve at compile time by receiver type and method name and compile to direct calls under the method's qualified symbol. Generic impl arguments are inferred from the receiver type; generic associated-function arguments are inferred from the expected type, a turbofish (`Pair::<i64>::new(1, 2)`), or constructor arguments (`Pair::new(1, 2)` infers `T = i64`). Generic methods accept a turbofish on the method call (`value.convert::<U>(...)`) or infer type parameters from their arguments.
- A trait declares required methods ending in `;` and optional default methods with a body. A trait impl must implement every required method with a matching signature (parameter types, receiver, return type, generic parameter count and bounds); extra methods, missing methods, duplicate trait impls, duplicate method names on one type, and conflicting signatures are diagnosed. Default methods are instantiated for each implementing type and may be overridden.
- Trait bounds are supported on generic functions, methods and impls: `fn f<T: Scored + Label>(x: &T)`, `impl<T: Scored> Wrapper<T>`. Bounds are checked against the full concrete instantiation when a generic function or method is created, so `impl Has for Pair<i64>` satisfies the bound for `Pair<i64>` but not for `Pair<String>`; missing impls produce `type X does not implement trait 'Y'` diagnostics at call sites. `Copy` is not a trait, so use `T: Trait` for traits and rely on monomorphization for operator/field requirements. Because generic bodies are still type-checked per concrete instantiation, inherent methods available on the concrete type remain callable inside a generic body even if they are not part of the declared bound; the bound controls which instantiations are accepted.
- Dispatch is static and monomorphized; there is no vtable or trait-object representation. Generic trait declarations (`trait Foo<T>`), associated types, trait objects (`dyn Trait`), supertraits and negative impls are rejected or not implemented yet. A type cannot implement two traits that define the same method name because method lookup by `(type, name)` must be unambiguous.
- Methods are checked by the borrow checker: `&mut self` cannot be called through `&T`, through a shared reference to the receiver, or on a constant; variables need `let mut`. Calling `&mut self` on a temporary value is allowed and mutates only that temporary. `self` moves a non-`Copy` receiver and cannot be called on a reference; arguments follow the same borrow rules as functions. Argument borrows stay active during the receiver check, so calls that alias the receiver with their own arguments (such as `s.m(&mut s)`, `s.m(&s)`, or by-value `s.m(&mut s)`) are rejected. Primitive-type methods with `&self`/`&mut self` cannot dereference `self` in expressions (FLUX has no dereference operator), and `mut self` receivers are not supported. Methods are not available inside `gpu fn` kernels.
- Item, module and member visibility follows the module system below. Struct fields and inherent methods are private by default and exported with `pub`; a private field or method is accessible only in its defining module and that module's descendants. Trait impl methods (explicit, default and associated) follow the visibility of their trait: methods of a public trait are accessible wherever the trait is accessible, while methods of a private trait are accessible only in the trait's defining module and its descendants. Cross-module access, private field writes and struct literals that initialize private fields are compile errors such as `field 'hidden' of struct 'geo::Point' is private`, `method 'secret' of type 'geo::Point' is private`, `associated function 'make' of type 'geo::Point' is private` and `method 'leak' of type 'geo::Point' is private because trait 'geo::Hidden' is private`. Named enum-variant fields accept `pub` but do not enforce field visibility yet.

## Modules and imports

```flux
// main.flux
mod math;
use math::{add, BASE};

fn main() -> i32 {
    println(add(BASE, 5));
    0
}
```

```flux
// math.flux
pub const BASE: i64 = 10;
fn hidden() -> i64 { 1 }
pub fn add(a: i64, b: i64) -> i64 { a + b + hidden() - hidden() }
```

- `mod name { items }` declares an inline module. `mod name;` loads a separate file: the compiler looks for `name.flux` or `name/mod.flux` next to the current module file (and, as a fallback, in parent module directories). Modules can be nested. Missing files and duplicate module declarations are diagnosed.
- Every module has its own namespace. Declarations are rewritten to unique internal names during compilation; imports and qualified paths resolve to them with no runtime overhead.
- `use path::item;` imports an item into the current module. Forms: `use path::item;`, `use path::item as alias;`, `use path::{a, b as c};`, and `use path::*;` (glob of accessible public items). Paths may start with `crate::` (crate root), `self::` (current module) or `super::` (parent module; repeatable, e.g. `super::super::item`). Ordinary paths resolve a child module of the current module, an imported module alias, or a crate-root child module.
- `pub use ...;` re-exports the referenced public item or module under the current module (re-exported modules can be traversed in qualified paths and `use` paths); private items/modules cannot be re-exported. Imports are module-scope declarations only; `use` inside a function body is a syntax error.
- Visibility: functions, structs, enums, traits, constants, modules, struct fields and inherent methods are private by default and exported with `pub`. A private item or member is accessible in its defining module and that module's descendants; other modules must use a public item/module (directly or through `pub use`). Trait impl methods (explicit and default) follow their trait's visibility: a public trait exposes its methods, while a private trait restricts them to the trait's defining module and descendants. Attempts to import or call private items, read or write private fields or traverse private modules produce diagnostics such as `item 'hidden' in module 'util' is private`, `module 'outer::inner' is private` and `field 'hidden' of struct 'geo::Point' is private`. Struct literals outside the defining module cannot initialize private fields; omitting a required private field from another module reports that field as private.
- Qualified expressions work without imports: module functions (`math::add(1, 2)`), module constants (`util::ANSWER`), module types and associated calls (`shapes::Rect::new(1, 2)`), qualified struct literals (`geo::Point { x: 1 }`), and qualified enum variants (`geo::Shape::Pair(1, 2)`) are supported, including nested module paths such as `geo::inner::deep(7)`. Qualified enum patterns also work (`match s { geo::Shape::Dot => ..., geo::Shape::Pair(a, b) => ... }`). Type annotations and trait bounds still require a `use` import (qualified type names in type position are not parsed).
- Constants are evaluated order-independently across modules: a constant may reference imported or nested-module constants declared later or in earlier/later modules. Cyclic or unresolved constant dependencies are diagnosed.
- Explicit imports are resolved before glob imports regardless of source order, so local declarations and explicit imports win over glob names. When two glob imports provide the same name, the first glob wins; re-exports reject conflicting public names.
- Circular module file dependencies and circular import dependencies are rejected with paths such as `circular module dependency: a -> b -> a` and `circular import dependency: a -> b -> a`.
- Imports are resolved before type checking; conflicting imports for the same name in the same namespace (types vs values vs modules) and imports colliding with local declarations are diagnosed. All modules are compiled into one program with monomorphization, optimization and code generation unchanged.
- Limitations: no package manifest/module-path configuration, no `use` inside functions, no aliasing of modules beyond `use path::module as alias`, no `pub` enforcement on named enum-variant fields yet, `extern "C"` declarations only at the crate root, and diagnostics from external module files report line/column without the file name. GPU kernels inside modules are not verified.

## Functions, generics, and comptime

- Functions are checked and compiled per concrete instantiation. Generic functions `fn add<T>(a: T, b: T) -> T` are monomorphized for each type used. Type arguments are given with turbofish `add::<i64>(1, 2)` or inferred from argument types. Generic functions, methods and impls accept trait bounds such as `fn f<T: Scored>(x: &T)`; because bodies are checked per concrete instantiation, other requirements (operators, fields) are also checked on the instantiated types.
- Generic structs `struct Pair<T> { a: T, b: T }` are monomorphized: `Pair::<i64> { a: 1, b: 2 }` or by expected type from a `let` annotation/function parameter.
- `comptime fn` calls and pure constant expressions are evaluated by FLUX's own constant evaluator for `const` declarations, array lengths, and repeat counts `[value; N]`. Comptime functions support parameters, arithmetic, comparisons, `if`/`else`, and recursion. The evaluator has a step budget to stop runaway evaluation.
- Functions without an explicit return type return `()`; falling off the end is allowed only for unit functions. Missing a return value in a non-unit function is a compile error.
- No function-pointer literals for named functions, variadics, default arguments, or function/method overloading.

## Async/await

```flux
async fn add(x: i64, y: i64) -> i64 {
    return x + y;
}

async fn outer(x: i64) -> i64 {
    let a = add(x, 10);
    let b = add(x, 20);
    return a.await + b.await;
}

async fn label(s: String) -> String { return s; }
async fn identity<T>(x: T) -> T { return x; }

struct Counter { n: i64 }
impl Counter {
    async fn bumped(self, by: i64) -> i64 { return self.n + by; }
}

fn main() -> i32 {
    let t = outer(5);
    println(t.await);
    println(label(string_from("owned")).await);
    println(Counter { n: 10 }.bumped(5).await);
    return 0;
}
```

- `async fn name(params) -> R { ... }` declares an eager async task. Async functions may be free functions (including inside modules), inherent `impl` methods (including associated functions with no `self`), and generic functions/methods; each concrete instantiation is monomorphized. A call evaluates its arguments, schedules the function body on the existing worker pool, and returns a `Task<R>` handle without waiting for completion. Async trait methods and async `main` are rejected.
- Task arguments and results must be owned, self-contained values: scalars, `String`, `Bytes`, `GpuBuf<T>`, `Vec<T>`/standard collections/arrays/structs/enums whose fields are recursively owned, and nested `Task<T>` values. A result may also be unit. References (`&T`/`&mut T`), `str` slices, raw pointers, GPU shared handles, slices, and `fn`/closure values are rejected in async payloads, results, and `Task<T>` annotations with diagnostics. Async methods take an owned `self`; `&self`/`&mut self` receivers are rejected because a task must not outlive borrowed storage.
- `.await` is a postfix operator on a `Task<T>` value, including a local variable, an `async fn` call, a `spawn` call, or a function call that returns `Task<T>`. It waits for the task, returns `T`, and consumes the handle, so awaiting, joining, or cancelling the same variable twice is a use-after-move error. `join(task)` is equivalent. Workers help run queued work while waiting, so nested awaits complete even with `FLUX_THREADS=1`.
- An `async fn` body may call other async functions and await them, call `spawn` and await its `Task`, run loops and branches, and use normal language features. `.await` also works in normal functions, closures, and module functions that have a `Task<T>` value. Async methods and generic async functions support owned receivers/arguments, `String`/`Vec`/aggregate results, trait bounds on generic instantiations, and nested async calls.
- `Task<T>` has a destructor. Every handle not consumed by `.await`, `join`, or `cancel` is dropped at end of scope, on early `return`/branch cleanup, when reassigned, or when its containing struct/enum/array/`Vec` is dropped. Dropping a task cancels pending work (the entry is skipped and its unevaluated arguments are destroyed) or waits for running work to finish, destroys any unclaimed result, and frees the task block. `await`/`join`/`cancel` clear the handle's owner so the destructor cannot run again. This makes unawaited tasks leak-free; a dropped task that already started may still finish before its destructor returns.
- Limits: tasks are eager, not lazy `Future`/`poll` state machines, and have no suspension points other than nested `.await`/`join` calls that block the worker while helping other queued work. `async` blocks, async trait methods, async `main`, and `spawn` of an async function are rejected. Scoped/borrowed task payloads (references, `str`, raw pointers, callables) are not supported. `Task<T>` values cannot be moved out of struct fields or other aggregates (the general move rule); keep them in local variables or pass them directly to `.await`/`join`, while dropping a whole aggregate drops its task fields. GPU async futures (`gpu.launch_async`, `sched.*_async`) remain separate features. See [CHANGELOG.md](../CHANGELOG.md) and [ARCHITECTURE.md](ARCHITECTURE.md) for runtime and lowering details.

## Closures

```flux
let base = 10;
let add_base = |x| x + base;            // inferred parameter type from outer variable
let sum = |x: i64, y: i64| -> i64 { x + y };
let mut total = 0;
let mut add = |x: i64| { total += x; total };
let take = move || base + 1;           // move closure (Copy capture)
let add_fn: fn(i64) -> i64 = |x| x + 1;
println(add_base(5) + sum(1, 2) + add(3) + add_fn(4));
```

- Syntax: `[move] |params| expr` or `[move] || expr`; a block body is written `[move] |params| { ... }`, with an optional `-> Type` before the block (`|x: i64| -> i64 { ... }`). Parameter types are optional and can be annotated individually. Closures capture outer local variables used by the body.
- Capture modes are chosen per captured variable: a read-only use captures by shared borrow, a mutation captures by mutable borrow (the outer binding must be `let mut`, and the closure binding must be `let mut` to call it), and a non-`Copy` value moved into the closure, or any capture in an explicit `move` closure, is captured by move. A moved non-`Copy` capture consumed by the body makes the closure a once closure: it can be called only once, and moving the same value afterward is a compile error.
- Captures are stored in a heap environment (16-byte closure value `{code, env}`). Dropping a closure frees its environment and drops every moved capture that is still alive once; moving a value out of a closure clears its alive flag so it is dropped exactly once. Moved captures inside closures that are returned or stored in aggregates are owned by the closure and destroyed with it.
- Type inference: parameter types come from annotations, an expected callable type (`fn(...) -> R`), or use context (outer variable types, literals, operators); call arguments finalize still-unknown parameter types. If a parameter type cannot be inferred, the compiler reports an error that asks for an annotation or a typed argument. Return type comes from an annotation, expected callable type, body tail, or `return` expressions inside the closure.
- Callable values: `fn(T, ...) -> R` (and aliases `Fn(T, ...)`, `FnMut(T, ...)`, `FnOnce(T, ...) -> R`) are move-only types. Closures coerce to `fn(...) -> R` when their signature matches, except once closures and closures that mutate captured variables (erasing them would lose the once/mutable call contract; call them directly through a `let mut` closure binding). Any local value of closure or `fn` type can be called with `value(args...)`, and closures can be passed as arguments, returned from functions as `move` closures, stored in struct fields/arrays/`Vec` (move closures), and used as generic type arguments (`fn apply<F>(f: F, x: i64) -> i64 { f(x) }`). Calling a closure does not move a non-once closure; calling a once closure consumes it.
- Borrow safety: a closure that borrows captures (`&`/`&mut`) is non-escaping. Returning it, returning a value that may contain it, passing it to a call that returns a callable/container, assigning it, using it as a block/`if`/`match` result, or storing it in a struct/enum/array literal is rejected. Storing a borrowed closure into a collection through a method transfers the loan to the receiver, so the borrowed target cannot be mutated, moved or dropped while the receiver is alive. Calling a function with a closure argument keeps the closure's capture loans active while later arguments run, and calling a non-binding callee place such as `(h.f)(...)` or `(a[i])(...)` reserves the callee's root place during argument evaluation, so earlier arguments can neither free nor mutate a value the call still needs. Mutating through a captured `&mut T` is allowed; mutating through `&T` is rejected.
- Limitations: no nested closure literals; no closures inside `gpu fn` kernels; no closure types in `struct` fields other than callable `fn(...)` aliases; closures cannot return references; a closure cannot capture a reference and return it; once and mutating-capture closures cannot be erased to `fn(...)`.

## Structs

```flux
struct Point { x: i64, y: i64 }
let mut p = Point { x: 3, y: 4 };
p.x = 10;
let Line { ... } // no destructuring
```

All fields must be initialized exactly once in a struct literal; field order does not matter; missing/unknown/duplicate fields are errors. Fields are private to their defining module and its descendants unless declared `pub`; see Modules and imports for member visibility and diagnostics. Struct values are aggregates in memory; passing by value copies `Copy` structs, moves non-`Copy` structs, and callee parameters are immutable. Fields are read/written with `.field`; nested field access works.

## Generics restrictions

- Generic instantiations share no runtime code; each instantiation is a separate function/struct.
- Type parameters can appear in parameter types, return types, local type annotations, struct fields, `Vec<T>`, arrays, and references.
- Only `E` in `Vec`, `GpuBuf`, `Task`, struct, array, reference and pointer types are supported; no higher-kinded types, associated types, or const generics beyond array length expressions.

## Ownership and moves

- `Copy` types: scalars, `bool`, `str`, raw pointers, shared references `&T`, arrays of `Copy`, structs whose fields are all `Copy`.
- Move-only types: `String`, `Vec<T>`, `Task<T>`, `GpuBuf<T>`, `&mut T`, slices, `fn(...)`/closure values, arrays/structs containing any move-only type.
- Assigning a move-only value to a new binding, passing it by value, returning it, or storing it in an aggregate moves it. Using a moved binding afterwards is a compile error. Reinitializing a moved mutable binding is allowed when the borrow checker can track it locally. Moving a borrowed value is rejected while any reference holder is live.
- `Vec`, `String`, `Bytes`, `HashMap`, `HashSet`, `Deque`, `Queue`, `PriorityQueue`, `LinkedList`, `GpuBuf`, and `Task<T>` free their resources at end of scope, on early `return`, on reassignment, and along drop-flag-aware branches. Element destructors for `Vec<T>`, arrays, structs, enums, and `Task<T>` fields run on drop. `HashMap` destroys every stored key and value on overwrite, removal, `clear` and handle drop; `Deque` and `LinkedList` destroy every stored element on `clear` and handle drop. Owned collection elements and values are moved into `insert`/`push_*`, and `pop_*`/`remove_or` move a value out; accessors that return a copy while keeping the stored value (`get_or`, `front_or`, `back_or`, `get`, `to_vec`, `keys_to_vec`, `values_to_vec`) deep-clone owned data (strings, `Bytes` buffers and nested `Vec`/struct/enum fields). Keys, defaults and elements passed to collection methods follow normal move semantics: map operations consume the lookup key and default (the key is dropped after lookup, and an unused default is dropped when a stored value wins), and queue/list `*_or(d)` defaults are consumed and dropped when a stored element wins or moved out when empty. `join` and `.await` consume a `Task<T>` and retrieve its result; an unconsumed `Task<T>` is cancelled/joined by its destructor, drops its payload/result, and frees the task block. Standard collections are move-only: passing or returning one transfers ownership, and using it after a move is a compile error. Closures drop their heap environments and moved captures at scope end, when a once closure returns, and when they are stored in dropped aggregates.
- Arrays of owned values are built with array literals (`[a, b]`) and drop each element. The repeat form `[value; N]` requires a `Copy` element type in v0.2; repeating a non-`Copy` value such as `String` or `Vec` is a compile error because it would share one owned buffer between elements.
- Raw pointers are not tracked by the borrow checker after creation; dereferencing them is `unsafe` and the programmer is responsible for validity.

## Borrow checker

The checker uses non-lexical lifetimes (NLL): a loan ends after the last use of every reference binding that holds it on each control-flow path, not at the end of the lexical scope.

- A borrow `&place` / `&mut place` can only be used directly as a `let` initializer, a call argument, or on the left of a cast to a raw pointer.
- Every loan records the reference bindings that hold it. A direct `let r = &place` / `let r = &mut place` creates the holder `r`; copying a shared `&T` (`let q = r`) adds `q` as a holder; moving an `&mut T` (`let q = r`) transfers the holder from `r` to `q`. A loan stays active while at least one holder can still be used.
- A backward liveness pass computes last uses across `if`/`else`, `match` (with arm-entry pruning), short-circuit `&&`/`||`, blocks and `while`/`for`/`loop` fixed points. `break`, `continue` and `return` follow their actual exit/header/function edges, so code before a `break` or `return` does not keep a backedge loan alive. Loans are pruned after statements and expressions and at branch joins once no holder is live; loop headers keep a loan active while a reference is used on the next iteration or backedge. A reference that is never used (or is dead before a loop) holds no loan.
- Evaluation order follows lowering: call arguments and aggregate fields run left to right, an index expression runs before the base storage is loaded, assignment RHS runs before LHS mutation (compound assignment loads the LHS first and blocks LHS base mutation while the RHS runs), and a method receiver place/pointer is evaluated before its arguments. For function calls, a non-reference argument releases a last-used reference before later arguments (so `f(h(r), &mut x)` is allowed); passing the reference itself keeps its loan active for the whole call (so `f(r, &mut x)` is rejected). A closure argument that borrows locals keeps its capture loans active while later arguments run, so a later argument cannot move, mutate or drop the borrowed target before the call. A non-binding callable callee place (field, index or other place such as `(h.f)(...)` or `(a[i])(...)`) is protected like a method receiver while its arguments run. For method calls, the receiver root is reserved while arguments run: simple receiver places allow a last-used reference argument to end before the receiver access (so `p.add(touch(r))`, `v.push(v.len())` and nested stable-receiver calls work), while complex receiver expressions such as indexes reserve the base and withhold argument pruning. Side-effecting receivers that would invalidate earlier arguments (for example `take(p).method(touch(r))` or `make(&mut p).method(touch(r))`) are rejected while the reference is live.
- While a place has an active shared loan, mutating it is an error. While it has an active mutable loan, mutating it, moving it, and creating another loan (shared or mutable) are errors. Moving a borrowed value is an error while a holder is live.
- Borrowing a moved value or mutating through a shared reference is an error.
- Closure creation creates a loan for each borrowed or mutably borrowed capture, attached to the closure binding; moving a closure transfers its loans, and moving a closure into a collection receiver keeps the loan alive with the receiver. Calling a mutating closure needs a mutable closure binding and exclusive access to its mutable captures; calling a once closure moves the closure binding. Borrowed captures are non-escaping: returning a closure/value that borrows locals, escaping as a block/`if`/`match` result, passing it to a call that returns a callable or container, assigning it, or storing it in a struct/enum/array literal is rejected.
- References cannot escape a function or block, be stored in struct/enum fields, arrays or `Vec`, or be reassigned. Returning a reference, returning a borrow, a borrow as a block/`if`/`match` result, reference fields/variants/elements and reference reassignment are compile errors. A borrowed match scrutinee keeps its loan live through pattern tests, guards and arm bodies, so mutating or moving the matched place inside the match is rejected. A defensive scope-exit check also rejects any loan that would still have a live holder when its declaring scope ends (a dangling reference); current type rules already reject known escape routes, so this is a backstop.
- `&mut` handles are move-only to prevent duplicating unique access.
- Reference parameters are immutable bindings; mutating through `&mut T` is allowed for fields/indexed places of the pointee, and kernel `&mut [T]` slices can be assigned.
- To let a kernel or `gpu.write` mutate a `GpuBuf`, its binding must be declared `let mut`.
- Limits: loans are tracked per root place binding (a loan on a field or element keeps the whole variable borrowed), raw pointers are not tracked by the borrow checker after creation, and receiver protection is conservative for complex/index receivers and nested mutating calls.

Compile-fail tests in [tests/compile_fail](../tests/compile_fail) demonstrate use-after-move, double mutable borrow, mutation while borrowed, live-alias/loop-backedge borrow conflicts, dangling-reference rejections, `unsafe` requirements, and GPU `f64` rejection.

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

Builtins (not user-definable; reserved names). All collection operations borrow existing storage through `&`/`&mut` references: read-only algorithms and reductions never copy the input, mutating ones write through `&mut`, and the NLL borrow checker rejects mutation while borrowed and conflicting loans. There is no separate CPU slice type; functions accept `&Vec<T>` or `&[T; N]` and owned handles move when passed by value.

### Core, collections, and strings

| Call | Effect |
|---|---|
| `vec_new::<T>()`, `vec_with_capacity::<T>(n)` | New `Vec<T>`, empty or with capacity `n` (`usize`) |
| `string_new()`, `string_from(s)` | Empty `String`, or `String` copied from `str` |
| `bytes_new()`, `bytes_with_capacity(n)`, `bytes_from_str(s)` | New `Bytes` buffer |
| `hash_map_new::<K, V>()`, `hash_map_with_capacity::<K, V>(n)` | New `HashMap<K, V>` with a capacity hint |
| `hash_set_new::<K>()`, `hash_set_with_capacity::<K>(n)` | New `HashSet<K>` with a capacity hint |
| `deque_new::<T>()`, `deque_with_capacity::<T>(n)` | New ring `Deque<T>` |
| `queue_new::<T>()`, `queue_with_capacity::<T>(n)` | New ring `Queue<T>` |
| `priority_queue_new::<T>()` | New min-heap `PriorityQueue<T>` |
| `linked_list_new::<T>()` | New `LinkedList<T>` |
| `print(x)`, `println(x)` | Write one value (`bool`, integers, floats, `str`, `String`, or a printable struct/enum) to stdout; `println` adds `\n`. Structs print as `Name { field: value, ... }` (empty: `Name {}`); enums print as `Enum::Variant`, `Enum::Variant(v, ...)`, or `Enum::Variant { field: value, ... }`; nested values recurse and strings print unquoted. Names use source paths and type arguments, for example `geo::Rect`, `Box<geo::Rect>`, and `Wrap<geo::Rect>::One(...)`. Printing reads without moving or dropping the value. |
| `ptr_read(p)`, `ptr_write(p, v)` | Raw pointer access; `unsafe` only |
| `exit(code: i32)` | Flush and exit process; type `!` |
| `join(task)`, `cancel(task)` | Wait for/cancel a `Task<T>` and consume the handle; `task.await` is equivalent to `join(task)`. `cancel` skips pending work or waits for running work and destroys any result (the same cleanup as the `Task<T>` destructor); see Concurrency and Async/await |
| `time_ns()`, `threads()`, `shutdown_threads()` | Clock and worker-pool controls |
| `format(fmt, args...) -> String` | Format text: `{}` placeholders take arguments left to right, `{{` and `}}` produce literal braces; no width/precision specifiers. `fmt` may be `str` or `String`. Arguments must be printable values (bool, integers, floats, `str`, `String`, or structs/enums whose fields are recursively printable). Placeholder count and brace errors abort at runtime. |
| `read_file(path) -> String`, `write_file(path, data)` | Read a whole file as bytes, or create/truncate and write a file. `path` and `data` accept `str` or `String`; NUL bytes in a path are rejected. Open/read/write failures abort with a runtime panic that names the file. `write_file` returns unit. |
| `args() -> Vec<String>` | Process arguments in order; index 0 is the program/executable name and the remaining elements are the arguments after `--`. A program that uses `args()` is emitted with a standard `main(argc, argv)` entry; programs that do not use it keep the no-argument entry. |
| `env_var(name) -> String`, `env_or(name, default) -> String`, `env_has(name) -> bool`, `set_env(name, value) -> bool` | Read or set environment variables. `env_var` returns an empty `String` when the variable is unset; `env_or` returns `default`; `env_has` distinguishes unset from empty; `set_env` replaces/creates a variable and returns `false` for an invalid name (empty or containing `=`). Names and values accept `str` or `String`; embedded NUL bytes abort. |
| `parse_i64(text) -> i64`, `parse_u64(text) -> u64`, `parse_f64(text) -> f64` | Strict number parsing from `str` or `String`. Integers allow an optional sign and ASCII decimal digits only; `parse_u64` rejects `-`. `parse_f64` allows an optional sign and decimal fraction/exponent (for example `1.25e2`, `.5`, `1.`). Whitespace, underscores, suffixes, non-decimal forms, invalid syntax, and out-of-range values abort with `invalid i64/u64/f64 value`. |

Text arguments for `format`, file and environment builtins accept either `str` or `String`, and these builtins only read their arguments (they never move or drop an owned `String`). Arguments evaluate left to right; each text argument is copied before later arguments run, so a later side effect cannot change or invalidate an earlier argument's value. Printing and formatting recurse through struct fields and enum payloads; a struct or enum containing a non-printable field type (such as `Vec`, a reference, closure or task) is a compile error.

### Algorithms, hashing, and compression

| Call | Effect |
|---|---|
| `sort(&mut v)` | Stable sort of a `Vec<T>` or array of numeric elements (`i32`, `i64`, `u64`, `usize`, `f32`, `f64`) in place. Uses insertion-sorted 16-element blocks and bottom-up ping-pong merge sort with one temporary buffer. |
| `sort_unstable(&mut v)` | Unstable in-place introsort with heapsort fallback; same element types and float total order. |
| `binary_search(&v, value) -> i64` | Binary search a sorted `Vec`/array; returns an index of an equal element or `-1`. Uses the same total order as sort. |
| `dedup(&mut v) -> usize` | Remove adjacent equal elements from a `Vec<T>` in place using IEEE equality (`-0.0 == 0.0`, NaN != NaN); returns the new length. Only `&mut Vec<T>` is accepted, not arrays. |
| `hash_i64(v: i64) -> u64`, `hash_str(s: str) -> u64` | Deterministic 64-bit mixed hashes; the same hashing is used by `HashMap`/`HashSet`. |
| `rle_encode(&bytes) -> Bytes`, `rle_decode(&bytes) -> Bytes` | Byte run-length codec with `[count, value]` blocks, `count` in `1..=255`; runs longer than 255 split into multiple blocks. Decode panics on odd length or a zero count. |
| `crc32(&bytes) -> i64` | Standard IEEE CRC-32 (polynomial `0xEDB88320`, initial/final xor `0xFFFFFFFF`); `crc32(bytes_from_str("123456789")) == 3421780262`. |

### Numerical and data processing

All functions take `&Vec<T>` or `&[T; N]` and do not copy the collection. Results are IEEE-754 floating point. Sequential `sum_f64`/`sum_f32` and `dot_f64`/`dot_f32` accumulate left to right from zero; an empty sum or dot product is `0.0`, and a dot-product length mismatch panics. `mean_f64` uses a scaled sum so finite values near overflow do not overflow just from summation and NaN propagates; `variance_f64` (population variance, divided by `n`) centers deviations on the first element to reduce cancellation for large offsets, and `stddev_f64` is its square root. `min_f64` and `max_f64` panic on an empty collection. Results still follow IEEE-754; extreme deviations can overflow. `min_f64`/`max_f64` and their parallel forms propagate NaN: if any element is NaN the result is NaN. `matmul_f64` and `matmul_f32` compute row-major `c = a * b` for three non-aliasing `n x n` collections, panic unless all lengths are exactly `n*n`, and treat `n = 0` as a no-op; `f32` results follow `f32` rounding (including allowed fused multiply-add contraction), so compare with a tolerance.

| Call | Effect |
|---|---|
| `sum_f64(&a)`, `sum_f32(&a)` | Left-to-right floating sum |
| `dot_f64(&a, &b)`, `dot_f32(&a, &b)` | Left-to-right dot product; equal lengths required |
| `mean_f64(&a)`, `variance_f64(&a)`, `stddev_f64(&a)` | Mean, population variance, and standard deviation |
| `min_f64(&a)`, `max_f64(&a)` | Minimum/maximum with NaN propagation |
| `par_sum_f64(&a)`, `par_sum_f32(&a)` | Deterministic parallel sum on the worker pool |
| `par_dot_f64(&a, &b)`, `par_dot_f32(&a, &b)` | Deterministic parallel dot product |
| `par_min_f64(&a)`, `par_max_f64(&a)` | Deterministic parallel minimum/maximum with NaN propagation |
| `matmul_f64(&mut c, &a, &b, n)`, `matmul_f32(&mut c, &a, &b, n)` | Flat `n*n` matrix multiply; runtime length and overflow checks |

Parallel reductions split input into fixed 16,384-element chunks. Each chunk computes its partial sequentially, then the main thread combines partials in chunk order, so results are identical across runs and worker schedules. Grouping chunks means a parallel floating sum can differ in the last bits from a non-chunked sequential `sum_f64`; integer-valued test inputs agree exactly. Small inputs take the sequential path. GPU acceleration is never selected implicitly by these functions: matrix and vector operations above run on the CPU, and GPU use requires an explicit `gpu.*` call.

### Methods

- `.len()`, `.is_empty()` on `Vec<T>`, `String`, `str`, arrays, `Bytes`, and every collection handle.
- `Vec<T>`: `.push(x)`; `.pop_or(default)`; `.capacity()`, `.reserve(extra)`, `.shrink_to_fit()`, `.clear()`, `.truncate(n)`; `.insert(index, value)` (allows `index == len`), `.remove(index) -> T`, `.swap_remove(index) -> T`. The Part 8 helpers require a copyable element type and bounds-check removals.
- `String`: `.push_str(s)`; `str`: `.to_string()`; `Bytes`: `.to_string()`. `String` has `.capacity()`, `.reserve(extra)`, `.shrink_to_fit()`, `.clear()`.
- `Bytes`: `.push_byte(i64)`, `.push_str(str)`, `.get(index) -> i64` (bounds-checked), `.to_string()`; `.capacity()`, `.reserve(extra)`, `.shrink_to_fit()`, `.truncate(n)`, `.clear()`.
- `HashMap<K, V>`: `.insert(k, v) -> bool` (`true` if a new key; overwriting drops the old value and the incoming key while keeping the stored key), `.get_or(k, default)` (clones a stored owned value; otherwise moves `default`), `.remove_or(k, default)` (moves the stored value out if present and drops its stored key; otherwise moves `default`), `.contains(k)`, `.keys_to_vec()`, `.values_to_vec()` (clone keys/values, including owned data), `.reserve(extra)`, `.clear()`. All operations consume the key argument and drop it after lookup or overwrite.
- `HashSet<K>`: `.insert(k) -> bool`, `.contains(k)`, `.remove(k) -> bool`, `.to_vec()`, `.reserve(extra)`, `.clear()`.
- `Deque<T>`: `.push_back(x)`, `.push_front(x)`, `.pop_front_or(d)`, `.pop_back_or(d)` (move the stored element out, or move `d` when empty and drop unused `d` otherwise), `.front_or(d)`, `.back_or(d)`, `.get(index)` (bounds-checked; clones an owned element), `.clear()`, `.to_vec()` (clones owned elements).
- `Queue<T>`: `.enqueue(x)` (same as push-back), `.dequeue_or(d)`, `.front_or(d)`, `.clear()`, `.to_vec()`.
- `PriorityQueue<T>`: `.push(x)`, `.pop_or(d)` (removes minimum), `.peek_or(d)` (minimum without removal), `.clear()`, `.to_vec()` (heap order, not sorted).
- `LinkedList<T>`: `.push_back(x)`, `.push_front(x)`, `.pop_front_or(d)`, `.pop_back_or(d)` (move the stored element out, or move `d` when empty and drop unused `d` otherwise), `.front_or(d)`, `.back_or(d)` (clone an owned element when nonempty), `.clear()`, `.to_vec()` (clones owned elements).

Mutating methods need a `let mut` binding (or `&mut` reference). Runtime checks abort with a diagnostic on out-of-range removal/index, empty `get`, length mismatch, or capacity overflow; allocation failure also aborts rather than returning a partial result. Ownership and borrow rules apply to handles exactly as to `Vec`/`String`: storing a handle in a struct moves it, and two conflicting mutable borrows are rejected.

### Floating-point behaviour

- `sort`, `sort_unstable`, `binary_search`, and `PriorityQueue` use a total order: `-0.0` and `+0.0` compare equal, every non-NaN value is less than NaN, and all NaNs compare equal. Stable sort preserves the input order of elements that compare equal (including distinct NaN payloads).
- `dedup` uses IEEE equality, not the sort total order: adjacent `-0.0`/`0.0` are duplicates, but adjacent NaNs are not (NaN != NaN).
- Reductions follow normal IEEE arithmetic and propagate NaN. `min_f64`/`max_f64` return NaN as soon as any element is NaN. Parallel reductions preserve the same NaN rules and deterministic chunk-order combination described above.
- `matmul_f32` may contract multiply-add operations; exact bitwise agreement with an unfused reference is not guaranteed. `matmul_f64` uses the runtime's fixed loop order.

## Concurrency

```flux
fn square(x: i64) -> i64 { return x * x; }
let t = spawn square(12);
let r = join(t);
async fn cube(x: i64) -> i64 { return x * x * x; }
let c = cube(3).await;
```

- `spawn f(args...)` calls a non-async FLUX function (generic functions are allowed) whose parameters are owned task values and whose return type is owned or unit. Owned arguments (`String`, `Vec<T>`, structs, enums, nested `Task<T>`, scalars) are moved once into packed task storage; the outline calls the target with those owned parameters and writes an owned or scalar result into the task's result storage. Borrowed arguments (references, `str`, raw pointers, callables) and spawning an `async fn` are rejected.
- `join(t)` waits and returns the result and consumes the handle. Workers help run queued work while joining. A non-worker host thread helps only when at most one job is globally queued, so sequential spawn/join stays fast without pulling a whole parallel tree onto the host thread. `cancel(t)` consumes the handle, requests cancellation (pending tasks are skipped and their arguments dropped, running tasks finish and their results are dropped) and frees it; its result must not be used. Unawaited `Task<T>` handles are cleaned up by their destructor at scope exit (pending work is cancelled, running work is joined, unevaluated arguments and unclaimed results are dropped), so they do not leak.
- The pool is created lazily by `spawn`, `threads()`, parallel loops or parallel builtins. It uses `FLUX_THREADS` workers (1–32, default logical CPU count) with pthreads, 512 KB worker stacks, fixed-capacity lock-free local work-stealing deques, a global overflow queue, and a bounded thread-local job cache. `shutdown_threads()` stops and joins the workers; a later spawn restarts the pool. Worker creation failure is reported and falls back to the workers that did start (or inline execution if none).
- **Automatic parallel loops.** The compiler recognises canonical innermost loops over arrays or `Vec`s (including `&Vec`, `&mut Vec` and array reference parameters) with a numeric index and lowers eligible loops to the parallel runtime; `--stats` prints `auto-parallel loops`. Recognised forms are: `acc += a[i]` with an integer accumulator (integer sum); `c[i] = <numeric scalar>` (fill); `c[i] +=/-=/*=/&=/|=/^= <numeric scalar>` (scalar map; bitwise ops require integer elements); `c[i] = a[i] <op> b[i]` (map2); and `c[i] = a[i] <op> <scalar>` (map with scalar), with `+ - *` for floats/integers and `& | ^` for integers only. Loop bounds are evaluated as signed 64-bit values and range-checked; an invalid range aborts. Loops run in parallel only when there are at least 32,768 elements and more than one worker; otherwise they run sequentially with identical results. Chunks are claimed dynamically in 16,384-element units and per-task integer sums are combined; integer addition is independent of task-order rounding.
- **Explicit parallel builtins** operate on numeric `Vec<T>`/arrays (`i32`, `i64`, `u64`, `usize`, `f32`, `f64`, with bitwise forms integer-only). `par_sum` requires integer elements and returns the same integer type; `par_scale`/`par_fill` mutate through `&mut`; `par_add` uses `&mut dst` plus shared `&a`/`&b`; `par_matmul` requires `f64`, exact `n*n` lengths and distinct non-aliasing collections (the borrow checker rejects conflicting loans). Runtime checks abort on bad lengths or ranges.
- **Channels** carry only `i64` values through `usize` handles. The runtime has a fixed 64-slot table with generation tags; send/receive validate the handle with an atomic slot reference and block on bounded capacity or empty state. Closing wakes blocked waiters (which panic) and immediately invalidates the handle, so later sends and receives panic and buffered values cannot be received through the closed handle. Channel slots are reclaimed and reused after close, tested across multi-live-channel and 200/100 create/close cycles. Channels do not own or transfer `Vec`/`String`/struct values.
- **Async/await and `Task<T>` ownership:** `async fn` (free functions, inherent/associated methods, generic functions/methods) and postfix `.await` are eager worker-pool tasks with owned payloads/results, generated argument/result destructors, and a `Task<T>` destructor for unawaited handles; see the Async/await section for syntax and limits (no lazy futures, async trait methods/blocks, or borrowed/scoped payloads).
- **Not yet available:** atomics, mutex/rwlock/barrier builtins, typed channels or ownership transfer through channels, task error propagation, and borrowed/scoped async payloads. Shared mutable data remains possible only through raw pointers in `unsafe`, where data races are the programmer's responsibility.

## Profiling and profile-guided optimisation

Profiling is opt-in and is not part of normal FLUX syntax or normal release builds. Use the compiler CLI:

- `fluxc profile <file> [--out raw.json] [--format text|json] [--report-out report.json] [--compare baseline.json] [--opt N] [--gpu-backend name]` runs an instrumented program and writes a `flux-profile-v1` raw profile plus an analysis report. `fluxc report <raw.json>` re-renders or compares an existing profile.
- `fluxc build|run ... --profile [--profile-out raw.json]` keeps profiling enabled; `FLUX_PROF_OUT=<path>` selects the raw output path and `FLUX_PROF_DISABLE=1` disables an instrumented binary.
- `fluxc build|run ... --profile-use <raw.json>` applies profile-guided optimisation: hot/cold function attributes and layout order, hot-first inlining and constant-argument specialisation, LLVM `branch_weights` metadata from recorded branch outcomes, extra hot-loop LICM/BCE/strength-reduction passes, and a CPU-preferred scheduler hint when measured GPU overhead exceeds real kernel time. Malformed, missing, unsupported or empty profiles are compile errors. PGO preserves semantics and all safety checks.

Raw profiles contain process CPU/wall/RSS, function timing/call counts, branch outcomes, allocation/reallocation/free/lifetime/leak/fragmentation and copy statistics, thread/task scheduling, and GPU kernel/transfer/submit/sync/dependency/memory metrics. Hardware performance counters are reported only when the platform exposes them; otherwise values are `null` with a reason. Analysis recommendations are evidence-backed and rendered in text or JSON (see [PROFILING.md](PROFILING.md)). Profiling FLUX programs adds no new language builtins.

## GPU subset

See [GPU.md](GPU.md) for the full description. In short:

- Kernel: `gpu fn name(slice params..., scalar params...) { ... }`, slice types `&[f32]`, `&mut [f32]`, `&[i32]`, `&mut [i32]`.
- Inside kernels only scalars, slice indexing/length, threadgroup storage (`let sh = gpu.threadgroup::<f32|i32>(len);` with compile-time `len` 1–8192 and at most 32768 bytes of threadgroup arrays per kernel), arithmetic, casts, `let`, assignment, `if`/`else` statements, `while`, `for`, `break`/`continue`, `return`, `gpu.thread_id()`, `gpu.local_id()`, `gpu.group_id()`, `gpu.group_size()`, `gpu.barrier()`, Part 7 subgroup calls `gpu.subgroup_size()`/`gpu.lane_id()`/`gpu.shuffle_i32(value, lane)`/`gpu.shuffle_f32(value, lane)`, and the statement `gpu.directive("name", int_literal)` are supported. Calls to normal functions, closures and callable values, structs, `Vec`, `String`, nested blocks as expressions, and non-unit `if` expressions are rejected. Threadgroup indexing is bounds-guarded like slice indexing; all threads in a group must reach a barrier together. Directive names/values/duplicates are checked at compile time; backend tuning directives are listed in [GPU.md](GPU.md) (`cuda.max_threads_per_block`, `cuda.min_blocks_per_sm`, `rocm.max_threads_per_block`, `rocm.min_warps_per_eu`, `vulkan.local_size_x/y/z`, `metal.max_total_threads_per_threadgroup`); other backends ignore them.
- Host-side only: `gpu.alloc::<f32|i32>(len, fill)`, `gpu.launch(kernel, args...)`, `gpu.launch_threads(kernel, grid, group, args...)`, `gpu.launch_async(kernel, args...) -> i64`, `gpu.launch_async_threads(kernel, grid, group, args...) -> i64`, `gpu.submit() -> i64`, `gpu.wait(future) -> bool`, `gpu.done(future) -> bool`, `gpu.future_gpu_ns(future) -> i64`, `gpu.read(buf, i)`, `gpu.write(buf, i, v)`, `gpu.upload(buf, &src)`, `gpu.download(buf, &mut dst)`, `gpu.sync()`, `gpu.available()`, and `gpu.last_gpu_ns()`. Part 7 portable device/capability calls: `gpu.backend() -> i32` (`1` metal, `2` cuda, `3` vulkan, `4` rocm), `gpu.device_count() -> i64`, `gpu.device_index() -> i64`, `gpu.select_device(index) -> bool` (before context initialization; rejects invalid indices and changing device afterwards), `gpu.cap_unified_memory() -> bool`, `gpu.cap_max_threads() -> i64`, `gpu.cap_shared_bytes() -> i64`, `gpu.cap_subgroup_size() -> i64`, `gpu.cap_global_bytes() -> i64`, and `gpu.cleanup()` (drain pending work and discard transient caches/batches; live buffers and initialized kernels remain usable). `gpu.alloc` checks `len * element_size` overflow, stores the element count with the buffer, and host `gpu.read`/`gpu.write`/fill check indices against that stored count; out-of-range host access is a fatal runtime error, not memory access beyond the buffer. `gpu.launch_threads` uses explicit `usize` grid/group counts (`0` keeps automatic sizing for that dimension) and validates them at runtime; `gpu.last_gpu_ns()` reports the last completed batch's GPU time after synchronization. Async launches return a generation-tagged `i64` future token; invalid or stale tokens return `false`/`0` from `wait`/`done`/`future_gpu_ns` instead of terminating, and host reads/writes/free wait for pending futures that reference the buffer. GPU backend selection is a compile-time choice (`--gpu-backend auto|metal|cuda|vulkan|rocm`, `FLUX_GPU_BACKEND` fallback; `auto` is Metal on macOS, Vulkan elsewhere) with `--emit-msl`/`--emit-cuda`/`--emit-hip`/`--emit-spirv <path>` inspection outputs; programs select one backend per binary, and unavailable backends report clear errors instead of faking results.
- Bulk CPU/GPU interop is explicit and works only for `f32`/`i32` buffers: `gpu.upload(buf, &src)` copies a whole CPU `Vec<T>` or `[T; N]` into an existing `GpuBuf<T>`; `gpu.download(buf, &mut dst)` copies the whole buffer into a pre-sized mutable CPU `Vec<T>` or `[T; N]` of the same element type. Upload requires the buffer binding to be `let mut` and the source shared `&`; download accepts a shared buffer binding (`let buf`) but requires the destination `&mut`. The source/destination length must equal the buffer's stored element count exactly (a mismatch is a fatal `GPU upload/download length mismatch` error, and a download never resizes a `Vec`). Transfers wait for pending GPU work that references the buffer, including work submitted asynchronously; zero-length transfers still validate the buffer handle. The CPU collection remains owned by FLUX and is not aliased after the call. No stdlib function uploads or downloads implicitly.
- Scheduler host-side API (`sched.*`, Metal-only in Part 7): `add_f32(out, a, b)`, `scale_f32(out, a, alpha)`, `stencil_i32(out, input, w, h)`, `matmul_f32(out, a, b, n)`, `reduce_i32(a) -> i64`, and `_async` variants of the first four returning `i64` task tokens. Mode calls `mode_auto()/mode_cpu()/mode_gpu()/mode_hybrid()`, `set_mode(mode)`, `get_mode()`, `available()`, `calibrate()`, `set_memory_budget(bytes)`, `memory_pressure()`, `set_latency_mode(on)`, `latency_mode()`. Telemetry: `last_target()`, `last_cpu_elems()`, `last_gpu_elems()`, `last_cpu_ns()`, `last_gpu_ns()`, `last_sync_ns()`, `last_transfer_bytes()`, `stats_reset()`, `stats_cpu_jobs()`, `stats_gpu_jobs()`, `stats_hybrid_jobs()`, `stats_skipped_gpu()`, `stats_copies_bytes()`, `stats_syncs()`, `stats_sync_ns()`, `cpu_bandwidth_mbps()`, `gpu_bandwidth_mbps()`, `gpu_launch_ns()`. Async task queries: `wait(task) -> bool`, `done(task) -> bool`, `task_target(task) -> i32`, `task_gpu_ns(task) -> i64`. Scheduler buffers must be named `GpuBuf` variables of the matching element type; `add_f32`, `stencil_i32` and `matmul_f32` reject output/input aliasing, while `scale_f32` supports in-place scaling.
- Element type `f64` is rejected because Metal on Apple Silicon does not support `double`; Part 7 keeps the same portable GPU type subset across backends.

## Not supported yet

Trait objects/interfaces and generic trait declarations (traits and generic bounds are implemented); nested closures and closures inside GPU kernels (top-level closures are implemented); function-pointer literals for named functions; `for` over iterators or ranges as values; tuple types/patterns; or-patterns and rest patterns; `u8`/`u32`/`i8`/`i16`/`u16` integer types; checked overflow or wrapping operators; string interpolation and format specifiers (`format` supports only `{}` substitution and `{{`/`}}` escapes); network I/O, streaming/directory file APIs, and structured error results for I/O/parsing (only whole-file `read_file`/`write_file` exist and failures abort at runtime); runtime reflection/macros beyond `comptime fn`; debug info; package manager or per-item dependency incremental compilation (the driver has a whole-program native-build cache keyed by exact LLVM IR; set `FLUXC_CACHE_DIR`, or an empty value to disable); atomics, mutexes/rwlocks, barriers, typed channels, lazy futures, borrowed/scoped task payloads and async trait methods (current concurrency is eager `async fn`/`.await` and `spawn` tasks with owned payloads/results and a `Task<T>` destructor — see the Async/await section — plus parallel loops/builtins, `i64` channels and pool shutdown).
