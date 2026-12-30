use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::consteval::{eval_const_expr, ConstVal};
use crate::diag::{CompileError, Span};

fn unresolved_const_name(message: &str) -> Option<String> {
    message
        .strip_prefix("unknown compile-time name '")
        .and_then(|s| s.strip_suffix('\''))
        .map(str::to_string)
}

/// Formats a flattened declaration name with its source module path for
/// user-facing diagnostics (for example `shapes__Rect` -> `shapes::Rect`).
fn module_qualified_name(flat_name: &str, module_path: &[String]) -> String {
    if module_path.is_empty() {
        return flat_name.to_string();
    }
    let prefix = format!("{}__", module_path.join("__"));
    let base = flat_name.strip_prefix(&prefix).unwrap_or(flat_name);
    format!("{}::{}", module_path.join("::"), base)
}

pub type BindingId = u32;

/// Template indices of the predeclared standard generic enums. User enums are
/// collected after them, so these indices stay stable.
pub const STD_OPTION_TEMPLATE: usize = 0;
pub const STD_RESULT_TEMPLATE: usize = 1;

fn std_type_var(name: &str) -> TypeExpr {
    TypeExpr { kind: TypeExprKind::Named(name.to_string(), Vec::new()), span: Span::default() }
}

fn std_enum_decl(name: &str, type_params: Vec<&str>, variants: Vec<(&str, Option<&str>)>) -> EnumDecl {
    EnumDecl {
        name: name.to_string(),
        is_pub: true,
        module_path: Vec::new(),
        type_params: type_params.into_iter().map(str::to_string).collect(),
        variants: variants
            .into_iter()
            .map(|(vname, payload)| EnumVariantDecl {
                name: vname.to_string(),
                payload: match payload {
                    None => VariantPayloadDecl::Unit,
                    Some(t) => VariantPayloadDecl::Tuple(vec![std_type_var(t)]),
                },
                span: Span::default(),
            })
            .collect(),
        span: Span::default(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Unit,
    Never,
    Bool,
    I32,
    I64,
    U64,
    Usize,
    F32,
    F64,
    Str,
    String,
    Vec(Box<Ty>),
    Array(Box<Ty>, usize),
    Ref(Box<Ty>, bool),
    /// Callable value: parameter types and return type. The runtime value is
    /// a two-word aggregate holding a code pointer and a heap environment.
    Fn(Vec<Ty>, Box<Ty>),
    /// Concrete closure value produced by one closure expression.
    Closure(u32),
    Ptr(Box<Ty>, bool),
    Slice(Box<Ty>, bool),
    Struct(u32),
    Enum(u32),
    GpuBuf(Box<Ty>),
    GpuShared(Box<Ty>),
    Task(Box<Ty>),
    HashMap(Box<Ty>, Box<Ty>),
    HashSet(Box<Ty>),
    Deque(Box<Ty>),
    Queue(Box<Ty>),
    PriorityQueue(Box<Ty>),
    LinkedList(Box<Ty>),
    Bytes,
}

impl Ty {
    pub fn is_int(&self) -> bool {
        matches!(self, Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize)
    }
    pub fn is_float(&self) -> bool {
        matches!(self, Ty::F32 | Ty::F64)
    }
    pub fn is_numeric(&self) -> bool {
        self.is_int() || self.is_float()
    }
    pub fn is_signed_int(&self) -> bool {
        matches!(self, Ty::I32 | Ty::I64)
    }
    // Runtime value-kind code shared with runtime/flux_std.c for copyable
    // scalar and str values stored inline in standard collections.
    pub fn std_kind(&self) -> Option<i32> {
        match self {
            Ty::I32 => Some(0),
            Ty::I64 => Some(1),
            Ty::U64 => Some(2),
            Ty::Usize => Some(3),
            Ty::F32 => Some(4),
            Ty::F64 => Some(5),
            Ty::Bool => Some(6),
            Ty::Str => Some(7),
            _ => None,
        }
    }
    pub fn is_std_value(&self) -> bool {
        self.std_kind().is_some()
    }
    pub fn is_hash_key(&self) -> bool {
        matches!(self, Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::Bool | Ty::Str)
    }
    pub fn is_hash_map_key(&self) -> bool {
        self.is_hash_key() || matches!(self, Ty::String)
    }
    pub fn is_collection_handle(&self) -> bool {
        matches!(self, Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Deque(_) | Ty::Queue(_) | Ty::PriorityQueue(_) | Ty::LinkedList(_))
    }
}

pub fn is_gpu_elem(ty: &Ty) -> bool {
    // Metal on Apple Silicon does not support double precision. GPU buffers
    // support 32-bit float and 32-bit signed integer elements.
    matches!(ty, Ty::F32 | Ty::I32)
}

pub fn is_int_ty(ty: &Ty) -> bool {
    ty.is_int()
}

pub fn is_copy_ty(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> bool {
    match ty {
        Ty::Unit | Ty::Never | Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64 => true,
        Ty::Str | Ty::Ptr(_, _) => true,
        // Shared references are Copy. Mutable references are move-only so two
        // live `&mut` handles to the same place cannot be copied (aliasing).
        Ty::Ref(_, mutable) => !*mutable,
        Ty::Array(inner, _) => is_copy_ty(inner, structs, enums),
        Ty::Struct(id) => structs[*id as usize].fields.iter().all(|(_, t)| is_copy_ty(t, structs, enums)),
        Ty::Enum(id) => enums[*id as usize].variants.iter().all(|v| v.fields.iter().all(|(_, t)| is_copy_ty(t, structs, enums))),
        Ty::Fn(_, _) | Ty::Closure(_) => false,
        Ty::String | Ty::Vec(_) | Ty::GpuBuf(_) | Ty::GpuShared(_) | Ty::Task(_) | Ty::Slice(_, _)
        | Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Deque(_) | Ty::Queue(_) | Ty::PriorityQueue(_)
        | Ty::LinkedList(_) | Ty::Bytes => false,
    }
}

pub fn mangle_ty(ty: &Ty) -> String {
    match ty {
        Ty::Unit => "unit".into(),
        Ty::Never => "never".into(),
        Ty::Bool => "bool".into(),
        Ty::I32 => "i32".into(),
        Ty::I64 => "i64".into(),
        Ty::U64 => "u64".into(),
        Ty::Usize => "usize".into(),
        Ty::F32 => "f32".into(),
        Ty::F64 => "f64".into(),
        Ty::Str => "str".into(),
        Ty::String => "string".into(),
        Ty::Vec(t) => format!("vec_{}", mangle_ty(t)),
        Ty::Array(t, n) => format!("arr_{}_{}", mangle_ty(t), n),
        Ty::Ref(t, m) => format!("{}_{}", if *m { "refmut" } else { "ref" }, mangle_ty(t)),
        Ty::Fn(ps, r) => {
            let mut s = String::from("fn");
            for p in ps {
                s.push('_');
                s.push_str(&mangle_ty(p));
            }
            s.push_str("_to_");
            s.push_str(&mangle_ty(r));
            s
        }
        Ty::Closure(id) => format!("closure_{id}"),
        Ty::Ptr(t, m) => format!("{}_{}", if *m { "ptrmut" } else { "ptr" }, mangle_ty(t)),
        Ty::Slice(t, m) => format!("{}_{}", if *m { "slicemut" } else { "slice" }, mangle_ty(t)),
        Ty::Struct(id) => format!("struct_{id}"),
        Ty::Enum(id) => format!("enum_{id}"),
        Ty::GpuBuf(t) => format!("gpubuf_{}", mangle_ty(t)),
        Ty::GpuShared(t) => format!("gpushared_{}", mangle_ty(t)),
        Ty::Task(t) => format!("task_{}", mangle_ty(t)),
        Ty::HashMap(k, v) => format!("hashmap_{}_{}", mangle_ty(k), mangle_ty(v)),
        Ty::HashSet(k) => format!("hashset_{}", mangle_ty(k)),
        Ty::Deque(t) => format!("deque_{}", mangle_ty(t)),
        Ty::Queue(t) => format!("queue_{}", mangle_ty(t)),
        Ty::PriorityQueue(t) => format!("pq_{}", mangle_ty(t)),
        Ty::LinkedList(t) => format!("list_{}", mangle_ty(t)),
        Ty::Bytes => "bytes".into(),
    }
}

pub fn display_ty(ty: &Ty) -> String {
    match ty {
        Ty::Unit => "()".into(),
        Ty::Never => "!".into(),
        Ty::Bool => "bool".into(),
        Ty::I32 => "i32".into(),
        Ty::I64 => "i64".into(),
        Ty::U64 => "u64".into(),
        Ty::Usize => "usize".into(),
        Ty::F32 => "f32".into(),
        Ty::F64 => "f64".into(),
        Ty::Str => "str".into(),
        Ty::String => "String".into(),
        Ty::Vec(t) => format!("Vec<{}>", display_ty(t)),
        Ty::Array(t, n) => format!("[{}; {}]", display_ty(t), n),
        Ty::Ref(t, m) => format!("&{}{}", if *m { "mut " } else { "" }, display_ty(t)),
        Ty::Fn(ps, r) => {
            let parts: Vec<String> = ps.iter().map(display_ty).collect();
            if **r == Ty::Unit {
                format!("fn({})", parts.join(", "))
            } else {
                format!("fn({}) -> {}", parts.join(", "), display_ty(r))
            }
        }
        Ty::Closure(id) => format!("closure#{id}"),
        Ty::Ptr(t, m) => format!("*{}{}", if *m { "mut " } else { "" }, display_ty(t)),
        Ty::Slice(t, m) => format!("&{}{}", if *m { "mut " } else { "" }, display_ty(t)),
        Ty::Struct(id) => format!("struct#{id}"),
        Ty::Enum(id) => format!("enum#{id}"),
        Ty::GpuBuf(t) => format!("GpuBuf<{}>", display_ty(t)),
        Ty::GpuShared(t) => format!("Threadgroup<{}>", display_ty(t)),
        Ty::Task(t) => format!("Task<{}>", display_ty(t)),
        Ty::HashMap(k, v) => format!("HashMap<{}, {}>", display_ty(k), display_ty(v)),
        Ty::HashSet(k) => format!("HashSet<{}>", display_ty(k)),
        Ty::Deque(t) => format!("Deque<{}>", display_ty(t)),
        Ty::Queue(t) => format!("Queue<{}>", display_ty(t)),
        Ty::PriorityQueue(t) => format!("PriorityQueue<{}>", display_ty(t)),
        Ty::LinkedList(t) => format!("LinkedList<{}>", display_ty(t)),
        Ty::Bytes => "Bytes".into(),
    }
}

/// Like `display_ty`, but uses source-facing names for structs and enums
/// (for example `geo::Rect`, `Box<geo::Rect>`) instead of internal ids.
pub fn display_ty_with(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> String {
    match ty {
        Ty::Vec(t) => format!("Vec<{}>", display_ty_with(t, structs, enums)),
        Ty::Array(t, n) => format!("[{}; {}]", display_ty_with(t, structs, enums), n),
        Ty::Ref(t, m) => format!("&{}{}", if *m { "mut " } else { "" }, display_ty_with(t, structs, enums)),
        Ty::Fn(ps, r) => {
            let parts: Vec<String> = ps.iter().map(|p| display_ty_with(p, structs, enums)).collect();
            if **r == Ty::Unit {
                format!("fn({})", parts.join(", "))
            } else {
                format!("fn({}) -> {}", parts.join(", "), display_ty_with(r, structs, enums))
            }
        }
        Ty::Ptr(t, m) => format!("*{}{}", if *m { "mut " } else { "" }, display_ty_with(t, structs, enums)),
        Ty::Slice(t, m) => format!("&{}{}", if *m { "mut " } else { "" }, display_ty_with(t, structs, enums)),
        Ty::Struct(id) => structs
            .get(*id as usize)
            .map(|inst| inst.name.clone())
            .unwrap_or_else(|| format!("struct#{id}")),
        Ty::Enum(id) => enums
            .get(*id as usize)
            .map(|inst| inst.name.clone())
            .unwrap_or_else(|| format!("enum#{id}")),
        Ty::GpuBuf(t) => format!("GpuBuf<{}>", display_ty_with(t, structs, enums)),
        Ty::GpuShared(t) => format!("Threadgroup<{}>", display_ty_with(t, structs, enums)),
        Ty::Task(t) => format!("Task<{}>", display_ty_with(t, structs, enums)),
        Ty::HashMap(k, v) => format!("HashMap<{}, {}>", display_ty_with(k, structs, enums), display_ty_with(v, structs, enums)),
        Ty::HashSet(k) => format!("HashSet<{}>", display_ty_with(k, structs, enums)),
        Ty::Deque(t) => format!("Deque<{}>", display_ty_with(t, structs, enums)),
        Ty::Queue(t) => format!("Queue<{}>", display_ty_with(t, structs, enums)),
        Ty::PriorityQueue(t) => format!("PriorityQueue<{}>", display_ty_with(t, structs, enums)),
        Ty::LinkedList(t) => format!("LinkedList<{}>", display_ty_with(t, structs, enums)),
        _ => display_ty(ty),
    }
}

#[derive(Clone, Debug)]
pub struct BindingInfo {
    pub name: String,
    pub ty: Ty,
    pub mutable: bool,
    pub is_param: bool,
    /// True for a callable binding that may hold pointers to borrowed locals.
    pub callable_borrow_risky: bool,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    SharedBorrow,
    MutableBorrow,
    Move,
}

#[derive(Clone, Debug)]
pub struct ClosureCapture {
    /// Outer binding captured by this closure.
    pub binding: BindingId,
    pub name: String,
    pub mode: CaptureMode,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub struct ClosureInfo {
    pub id: u32,
    pub symbol: String,
    pub params: Vec<(String, Ty)>,
    pub param_bindings: Vec<BindingId>,
    pub ret: Ty,
    /// Source body with finalized node ids; filled before lowering.
    pub body: Block,
    pub captures: Vec<ClosureCapture>,
    pub env_offsets: Vec<u64>,
    /// Per-capture env drop flag offset (only move captures that need drop).
    pub flag_offsets: Vec<Option<u64>>,
    pub env_size: u64,
    pub env_align: u64,
    pub is_move: bool,
    pub needs_mut: bool,
    pub once: bool,
    /// True when the closure owns everything it captures and can escape.
    pub escaping_safe: bool,
    pub finalized: bool,
    // Deferred checking data (needed until parameter/return inference finishes).
    pub ast_params: Vec<ClosureParam>,
    pub explicit_ret: Option<TypeExpr>,
    pub expected_ret: Option<Ty>,
    pub outer_scope: HashMap<String, BindingId>,
    pub module_path: Vec<String>,
    pub type_env: HashMap<String, Ty>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct ClosureCallInfo {
    /// Local binding holding the callee for `f(...)` calls.
    pub callee_binding: Option<BindingId>,
    pub params: Vec<Ty>,
    pub ret: Ty,
    pub concrete_id: Option<u32>,
    pub once: bool,
    pub needs_mut: bool,
    pub callee_expr_type: Ty,
}

#[derive(Clone, Debug)]
pub enum VarRes {
    Local(BindingId),
    Const(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    VecNew,
    VecWithCapacity,
    StringNew,
    StringFrom,
    Format,
    ReadFile,
    WriteFile,
    Args,
    EnvVar,
    EnvOr,
    EnvHas,
    SetEnv,
    ParseI64,
    ParseU64,
    ParseF64,
    Print,
    Println,
    PtrRead,
    PtrWrite,
    Exit,
    Join,
    Cancel,
    TimeNs,
    Threads,
    ShutdownThreads,
    ParSum,
    ParScale,
    ParAdd,
    ParFill,
    ParMatmul,
    ChannelNew,
    ChannelSend,
    ChannelRecv,
    ChannelClose,
    HashMapNew, HashMapWithCapacity, HashSetNew, HashSetWithCapacity,
    DequeNew, DequeWithCapacity, QueueNew, QueueWithCapacity,
    PriorityQueueNew, LinkedListNew,
    BytesNew, BytesWithCapacity, BytesFromStr,
    Sort, SortUnstable, BinarySearch, Dedup,
    HashI64, HashStr,
    SumF64, SumF32, DotF64, DotF32, MeanF64, VarianceF64, StddevF64, MinF64, MaxF64,
    ParSumF64, ParSumF32, ParDotF64, ParDotF32, ParMinF64, ParMaxF64,
    MatmulF64, MatmulF32,
    RleEncode, RleDecode, Crc32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinMethod {
    Len,
    Push,
    PushStr,
    ToString,
    Capacity,
    IsEmpty,
    Clear,
    Truncate,
    Reserve,
    ShrinkToFit,
    PopOr,
    InsertAt,
    RemoveAt,
    SwapRemove,
    Get,
    GetOr,
    Contains,
    KeysToVec,
    ValuesToVec,
    ToVec,
    PushByte,
    PushBack,
    PushFront,
    PopFrontOr,
    PopBackOr,
    FrontOr,
    BackOr,
    PeekOr,
    MapInsert,
    MapRemoveOr,
    SetInsert,
    SetRemove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuBuiltin {
    Alloc,
    Read,
    Write,
    Upload,
    Download,
    Launch,
    LaunchThreads,
    Sync,
    ThreadId,
    LocalId,
    GroupId,
    GroupSize,
    Barrier,
    Threadgroup,
    LastGpuNs,
    Available,
    Submit,
    Wait,
    Done,
    FutureGpuNs,
    LaunchAsync,
    LaunchAsyncThreads,
    Directive,
    Backend,
    DeviceCount,
    SelectDevice,
    DeviceIndex,
    CapUnifiedMemory,
    CapMaxThreads,
    CapSharedBytes,
    CapSubgroupSize,
    CapGlobalBytes,
    Cleanup,
    LaneId,
    SubgroupSize,
    ShuffleI32,
    ShuffleF32,
}

#[derive(Clone, Debug)]
pub enum SchedBuiltin {
    ModeAuto,
    ModeCpu,
    ModeGpu,
    ModeHybrid,
    SetMode,
    GetMode,
    Available,
    Calibrate,
    SetMemoryBudget,
    MemoryPressure,
    SetLatencyMode,
    LatencyMode,
    LastTarget,
    LastCpuElems,
    LastGpuElems,
    LastCpuNs,
    LastGpuNs,
    LastSyncNs,
    LastTransferBytes,
    StatsReset,
    StatsCpuJobs,
    StatsGpuJobs,
    StatsHybridJobs,
    StatsSkippedGpu,
    StatsCopiesBytes,
    StatsSyncs,
    StatsSyncNs,
    CpuBandwidthMbps,
    GpuBandwidthMbps,
    GpuLaunchNs,
    AddF32,
    ScaleF32,
    ReduceI32,
    StencilI32,
    MatmulF32,
    AddF32Async,
    ScaleF32Async,
    StencilI32Async,
    MatmulF32Async,
    Wait,
    Done,
    TaskTarget,
    TaskGpuNs,
}

#[derive(Clone, Debug)]
pub enum CallKind {
    Fn(String),
    Extern(String),
    /// Indirect call through a closure/function value.
    Closure,
    Builtin(Builtin),
    Method(BuiltinMethod),
    Gpu(GpuBuiltin),
    Sched(SchedBuiltin),
}

#[derive(Clone, Debug)]
pub struct CallInfo {
    pub kind: CallKind,
    pub ret: Ty,
}

#[derive(Clone, Debug)]
pub struct SpawnInfo {
    pub outline_name: String,
    pub target_fn: String,
    pub arg_tys: Vec<Ty>,
    pub ret_ty: Ty,
}

#[derive(Clone, Debug)]
pub enum ParLoopKind {
    Sum { acc: BindingId, array: BindingId, elem_ty: Ty },
    MapScalar { dst: BindingId, src: BindingId, elem_ty: Ty, op: u64, scalar: Expr },
    Map2 { dst: BindingId, a: BindingId, b: BindingId, elem_ty: Ty, op: u64 },
    MapRepeat { ops: Vec<ParLoopKind>, inner_start: Expr, inner_end: Expr },
    SumRepeat { acc_total: BindingId, array: BindingId, elem_ty: Ty, inner_start: Expr, inner_end: Expr },
}

#[derive(Clone, Debug)]
pub struct ParLoopInfo {
    pub var: BindingId,
    pub kind: ParLoopKind,
}

#[derive(Clone, Debug)]
pub struct GpuLaunchInfo {
    pub kernel: usize,
    pub buffer_args: Vec<usize>,
    pub scalar_args: Vec<usize>,
    pub explicit_config: bool,
    pub async_launch: bool,
}

#[derive(Clone, Debug)]
pub struct StructInstance {
    pub id: u32,
    pub template: usize,
    pub name: String,
    pub type_args: Vec<Ty>,
    pub fields: Vec<(String, Ty)>,
    /// Per-field `pub` flag in declaration order.
    pub field_pub: Vec<bool>,
    /// Module where the struct is declared; private fields are visible there and in descendants.
    pub module_path: Vec<String>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariantShape {
    Unit,
    Tuple,
    Named,
}

#[derive(Clone, Debug)]
pub struct VariantInfo {
    pub name: String,
    pub shape: VariantShape,
    pub fields: Vec<(String, Ty)>,
}

#[derive(Clone, Debug)]
pub struct EnumInstance {
    pub id: u32,
    pub template: usize,
    pub name: String,
    pub type_args: Vec<Ty>,
    pub variants: Vec<VariantInfo>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FnInstance {
    pub name: String,
    pub orig_name: String,
    /// Declared with `async fn`: calls return `Task<R>`.
    pub is_async: bool,
    /// Module where this function or method body is written.
    pub module_path: Vec<String>,
    pub is_generic: bool,
    pub is_extern: bool,
    pub params: Vec<(String, Ty)>,
    pub param_bindings: Vec<BindingId>,
    pub ret: Ty,
    pub body: Option<Block>,
    pub type_env: HashMap<String, Ty>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct KernelParam {
    pub name: String,
    pub ty: Ty, // Ty::Slice(elem, mutable) or a scalar type
    pub binding: BindingId,
}

#[derive(Clone, Debug)]
pub struct KernelDirective {
    pub name: String,
    pub value: i64,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct KernelInfo {
    pub name: String,
    pub index: usize,
    pub params: Vec<KernelParam>,
    pub body: Block,
    pub directives: Vec<KernelDirective>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct CheckedProgram {
    pub structs: Vec<StructInstance>,
    pub enums: Vec<EnumInstance>,
    pub functions: Vec<FnInstance>,
    pub fn_by_name: HashMap<String, usize>,
    pub closures: Vec<ClosureInfo>,
    pub expr_closure: HashMap<NodeId, u32>,
    pub closure_calls: HashMap<NodeId, ClosureCallInfo>,
    pub functions_needed: Vec<String>,
    pub kernels: Vec<KernelInfo>,
    pub kernel_by_name: HashMap<String, usize>,
    pub kernels_in_order: Vec<usize>,
    pub const_vals: HashMap<String, ConstVal>,
    pub const_types: HashMap<String, Ty>,
    pub bindings: Vec<BindingInfo>,
    pub expr_ty: HashMap<NodeId, Ty>,
    pub var_res: HashMap<NodeId, VarRes>,
    pub call_info: HashMap<NodeId, CallInfo>,
    pub field_index: HashMap<NodeId, usize>,
    pub struct_lit_ty: HashMap<NodeId, u32>,
    pub pattern_bindings: HashMap<NodeId, Vec<HashMap<String, BindingId>>>,
    pub let_binding: HashMap<NodeId, BindingId>,
    pub for_binding: HashMap<NodeId, BindingId>,
    pub spawn_info: HashMap<NodeId, SpawnInfo>,
    pub par_loops: HashMap<NodeId, ParLoopInfo>,
    pub gpu_launch_info: HashMap<NodeId, GpuLaunchInfo>,
    pub gpu_shared_lens: HashMap<NodeId, usize>,
    pub shared_binding_lens: HashMap<BindingId, usize>,
}

#[derive(Clone, Debug)]
pub struct MethodEntry {
    pub fn_tidx: usize,
    pub impl_params: Vec<String>,
    pub target_te: TypeExpr,
    pub has_self: bool,
    pub is_pub: bool,
    /// Module that controls access: the impl module for inherent methods, or
    /// the trait's module for trait impl and default methods.
    pub module_path: Vec<String>,
    /// Qualified trait name when the method is private because its trait is private.
    pub private_trait: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TraitImplEntry {
    pub trait_name: String,
    pub owner: String,
    pub impl_params: Vec<String>,
    pub target_te: TypeExpr,
}

struct FnTemplate {
    decl: FnDecl,
    is_extern: bool,
    is_method: bool,
}

struct FnCtx {
    scopes: Vec<HashMap<String, BindingId>>,
    ret: Ty,
    ret_known: bool,
    inferred_ret: Option<Ty>,
    in_closure: bool,
    unsafe_depth: u32,
    loop_depth: u32,
    in_kernel: bool,
    type_env: HashMap<String, Ty>,
    /// Module path of the function body being checked, used for member visibility.
    module_path: Vec<String>,
}

impl FnCtx {
    fn lookup(&self, name: &str) -> Option<BindingId> {
        for scope in self.scopes.iter().rev() {
            if let Some(id) = scope.get(name) {
                return Some(*id);
            }
        }
        None
    }
    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
}

pub struct Checker {
    pub out: CheckedProgram,
    struct_templates: Vec<StructDecl>,
    struct_by_name: HashMap<String, usize>,
    struct_inst_by_key: HashMap<(usize, Vec<Ty>), u32>,
    structs_in_progress: HashSet<(usize, Vec<Ty>)>,
    enum_templates: Vec<EnumDecl>,
    enum_by_name: HashMap<String, usize>,
    enum_inst_by_key: HashMap<(usize, Vec<Ty>), u32>,
    enums_in_progress: HashSet<(usize, Vec<Ty>)>,
    trait_decls: HashMap<String, TraitDecl>,
    impl_decls: Vec<ImplDecl>,
    methods: HashMap<(String, String), Vec<MethodEntry>>,
    trait_impls: Vec<TraitImplEntry>,
    fn_templates: Vec<FnTemplate>,
    fn_template_by_name: HashMap<String, usize>,
    comptime_fns: HashMap<String, FnDecl>,
    const_decls: Vec<ConstDecl>,
    kernel_decls: Vec<FnDecl>,
    kernel_directives: Vec<KernelDirective>,
    all_names: HashSet<String>,
    pending: Vec<usize>,
    checked_cursor: usize,
    hint_outer: HashMap<String, Ty>,
    next_node: NodeId,
}

const RESERVED_FNS: &[&str] = &[
    "vec_new", "vec_with_capacity", "string_new", "string_from", "format",
    "read_file", "write_file", "args", "env_var", "env_or", "env_has", "set_env",
    "parse_i64", "parse_u64", "parse_f64", "print", "println",
    "ptr_read", "ptr_write", "exit", "join", "cancel", "time_ns", "threads",
    "shutdown_threads", "par_sum", "par_scale", "par_add", "par_fill", "par_matmul",
    "channel_new", "channel_send", "channel_recv", "channel_close",
    "hash_map_new", "hash_map_with_capacity", "hash_set_new", "hash_set_with_capacity",
    "deque_new", "deque_with_capacity", "queue_new", "queue_with_capacity",
    "priority_queue_new", "linked_list_new", "bytes_new", "bytes_with_capacity", "bytes_from_str",
    "sort", "sort_unstable", "binary_search", "dedup", "hash_i64", "hash_str",
    "sum_f64", "sum_f32", "dot_f64", "dot_f32", "mean_f64", "variance_f64", "stddev_f64",
    "min_f64", "max_f64", "par_sum_f64", "par_sum_f32", "par_dot_f64", "par_dot_f32",
    "par_min_f64", "par_max_f64", "matmul_f64", "matmul_f32",
    "rle_encode", "rle_decode", "crc32",
];

impl Checker {
    fn new() -> Self {
        let structs_in_progress: HashSet<(usize, Vec<Ty>)> = HashSet::new();
        let enum_templates = vec![
            std_enum_decl("Option", vec!["T"], vec![("None", None), ("Some", Some("T"))]),
            std_enum_decl("Result", vec!["T", "E"], vec![("Ok", Some("T")), ("Err", Some("E"))]),
        ];
        let mut enum_by_name = HashMap::new();
        enum_by_name.insert("Option".to_string(), STD_OPTION_TEMPLATE);
        enum_by_name.insert("Result".to_string(), STD_RESULT_TEMPLATE);
        let mut all_names = HashSet::new();
        all_names.insert("Option".to_string());
        all_names.insert("Result".to_string());
        Self {
            out: CheckedProgram {
                structs: Vec::new(),
                enums: Vec::new(),
                functions: Vec::new(),
                fn_by_name: HashMap::new(),
                closures: Vec::new(),
                expr_closure: HashMap::new(),
                closure_calls: HashMap::new(),
                functions_needed: Vec::new(),
                kernels: Vec::new(),
                kernel_by_name: HashMap::new(),
                kernels_in_order: Vec::new(),
                const_vals: HashMap::new(),
                const_types: HashMap::new(),
                bindings: Vec::new(),
                expr_ty: HashMap::new(),
                var_res: HashMap::new(),
                call_info: HashMap::new(),
                field_index: HashMap::new(),
                struct_lit_ty: HashMap::new(),
                pattern_bindings: HashMap::new(),
                let_binding: HashMap::new(),
                for_binding: HashMap::new(),
                spawn_info: HashMap::new(),
                par_loops: HashMap::new(),
                gpu_launch_info: HashMap::new(),
                gpu_shared_lens: HashMap::new(),
                shared_binding_lens: HashMap::new(),
            },
            struct_templates: Vec::new(),
            struct_by_name: HashMap::new(),
            struct_inst_by_key: HashMap::new(),
            structs_in_progress,
            enum_templates,
            enum_by_name,
            enum_inst_by_key: HashMap::new(),
            enums_in_progress: HashSet::new(),
            trait_decls: HashMap::new(),
            impl_decls: Vec::new(),
            methods: HashMap::new(),
            trait_impls: Vec::new(),
            fn_templates: Vec::new(),
            fn_template_by_name: HashMap::new(),
            comptime_fns: HashMap::new(),
            const_decls: Vec::new(),
            kernel_decls: Vec::new(),
            kernel_directives: Vec::new(),
            all_names,
            pending: Vec::new(),
            checked_cursor: 0,
            hint_outer: HashMap::new(),
            next_node: 0,
        }
    }

    fn alloc_binding(&mut self, name: &str, ty: Ty, mutable: bool, is_param: bool, span: Span) -> BindingId {
        let id = self.out.bindings.len() as BindingId;
        self.out.bindings.push(BindingInfo { name: name.to_string(), ty, mutable, is_param, callable_borrow_risky: false, span });
        id
    }

    // ------------------------------------------------------------- collection

    fn collect(&mut self, program: &Program) -> Result<(), CompileError> {
        let mut const_names = HashSet::new();
        let mut comptime_names = HashSet::new();
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    if !self.all_names.insert(s.name.clone()) {
                        return Err(CompileError::new(format!("duplicate item name '{}'", s.name), s.span));
                    }
                    if self.struct_by_name.contains_key(&s.name) {
                        return Err(CompileError::new(format!("duplicate struct '{}'", s.name), s.span));
                    }
                    let mut tp = HashSet::new();
                    for p in &s.type_params {
                        if !tp.insert(p.clone()) {
                            return Err(CompileError::new(format!("duplicate type parameter '{p}'"), s.span));
                        }
                    }
                    let mut fnames = HashSet::new();
                    for f in &s.fields {
                        if !fnames.insert(f.name.clone()) {
                            return Err(CompileError::new(format!("duplicate field '{}' in struct '{}'", f.name, s.name), f.span));
                        }
                    }
                    let idx = self.struct_templates.len();
                    self.struct_templates.push(s.clone());
                    self.struct_by_name.insert(s.name.clone(), idx);
                }
                Item::Enum(e) => {
                    if matches!(e.name.as_str(), "Option" | "Result") {
                        return Err(CompileError::new(format!("standard enum '{}' is predeclared and cannot be redefined", e.name), e.span));
                    }
                    if !self.all_names.insert(e.name.clone()) {
                        return Err(CompileError::new(format!("duplicate item name '{}'", e.name), e.span));
                    }
                    if self.enum_by_name.contains_key(&e.name) {
                        return Err(CompileError::new(format!("duplicate enum '{}'", e.name), e.span));
                    }
                    if e.variants.is_empty() {
                        return Err(CompileError::new(format!("enum '{}' must have at least one variant", e.name), e.span));
                    }
                    let mut tp = HashSet::new();
                    for p in &e.type_params {
                        if !tp.insert(p.clone()) {
                            return Err(CompileError::new(format!("duplicate type parameter '{p}'"), e.span));
                        }
                    }
                    let mut vnames = HashSet::new();
                    for v in &e.variants {
                        if !vnames.insert(v.name.clone()) {
                            return Err(CompileError::new(format!("duplicate variant '{}' in enum '{}'", v.name, e.name), v.span));
                        }
                        if let VariantPayloadDecl::Named(fields) = &v.payload {
                            if fields.is_empty() {
                                return Err(CompileError::new(format!("named variant '{}' must have at least one field", v.name), v.span));
                            }
                            let mut fnames = HashSet::new();
                            for f in fields {
                                if !fnames.insert(f.name.clone()) {
                                    return Err(CompileError::new(format!("duplicate field '{}' in variant '{}'", f.name, v.name), f.span));
                                }
                            }
                        } else if let VariantPayloadDecl::Tuple(tys) = &v.payload {
                            if tys.is_empty() {
                                return Err(CompileError::new(format!("tuple variant '{}' must have at least one field", v.name), v.span));
                            }
                        }
                    }
                    let idx = self.enum_templates.len();
                    self.enum_templates.push(e.clone());
                    self.enum_by_name.insert(e.name.clone(), idx);
                }
                Item::Impl(i) => self.impl_decls.push(i.clone()),
                Item::Trait(t) => {
                    if !self.all_names.insert(t.name.clone()) {
                        return Err(CompileError::new(format!("duplicate item name '{}'", t.name), t.span));
                    }
                    if self.trait_decls.contains_key(&t.name) {
                        return Err(CompileError::new(format!("duplicate trait '{}'", t.name), t.span));
                    }
                    let mut mnames = HashSet::new();
                    for m in &t.methods {
                        if !mnames.insert(m.decl.name.clone()) {
                            return Err(CompileError::new(format!("duplicate method '{}' in trait '{}'", m.decl.name, t.name), m.decl.span));
                        }
                    }
                    self.trait_decls.insert(t.name.clone(), t.clone());
                }
                Item::Fn(f) => self.collect_fn(f.clone(), false)?,
                Item::ExternFn(e) => {
                    if RESERVED_FNS.contains(&e.name.as_str()) {
                        return Err(CompileError::new(format!("'{}' is a reserved builtin name", e.name), e.span));
                    }
                    if !self.all_names.insert(e.name.clone()) {
                        return Err(CompileError::new(format!("duplicate item name '{}'", e.name), e.span));
                    }
                    let idx = self.fn_templates.len();
                    self.fn_template_by_name.insert(e.name.clone(), idx);
                    self.fn_templates.push(FnTemplate {
                        decl: FnDecl {
                            name: e.name.clone(),
                            is_pub: e.is_pub,
                            is_async: false,
                            module_path: Vec::new(),
                            type_params: vec![],
                            type_bounds: vec![],
                            params: e.params.clone(),
                            ret: e.ret.clone(),
                            body: Block { stmts: vec![], tail: None, span: e.span },
                            span: e.span,
                        },
                        is_extern: true,
                        is_method: false,
                    });
                }
                Item::Mod(_) | Item::Use(_) => {
                    return Err(CompileError::new(
                        "modules and use declarations must be expanded before semantic analysis",
                        crate::diag::Span::default(),
                    ));
                }
                Item::GpuFn(f) => {
                    if RESERVED_FNS.contains(&f.name.as_str()) {
                        return Err(CompileError::new(format!("'{}' is a reserved builtin name", f.name), f.span));
                    }
                    if !self.all_names.insert(f.name.clone()) {
                        return Err(CompileError::new(format!("duplicate item name '{}'", f.name), f.span));
                    }
                    if !f.type_params.is_empty() {
                        return Err(CompileError::new("generic gpu functions are not supported yet", f.span));
                    }
                    self.kernel_decls.push(f.clone());
                }
                Item::ComptimeFn(f) => {
                    if !comptime_names.insert(f.name.clone()) {
                        return Err(CompileError::new(format!("duplicate comptime function '{}'", f.name), f.span));
                    }
                    if !f.type_params.is_empty() {
                        return Err(CompileError::new("generic comptime functions are not supported yet", f.span));
                    }
                    let mut pnames = HashSet::new();
                    for p in &f.params {
                        if !pnames.insert(p.name.clone()) {
                            return Err(CompileError::new(format!("duplicate parameter '{}'", p.name), p.span));
                        }
                    }
                    self.comptime_fns.insert(f.name.clone(), f.clone());
                }
                Item::Const(c) => {
                    if !const_names.insert(c.name.clone()) {
                        return Err(CompileError::new(format!("duplicate constant '{}'", c.name), c.span));
                    }
                    self.const_decls.push(c.clone());
                }
            }
        }
        self.collect_traits_and_impls()?;
        Ok(())
    }

    fn collect_traits_and_impls(&mut self) -> Result<(), CompileError> {
        let traits = self.trait_decls.clone();
        let impls = self.impl_decls.clone();
        for (tname, t) in &traits {
            if !t.type_params.is_empty() {
                return Err(CompileError::new(format!("generic trait '{}' is not supported yet; use generic functions with trait bounds", tname), t.span));
            }
            for m in &t.methods {
                if m.decl.is_async {
                    return Err(CompileError::new("async trait methods are not supported yet; use async free functions", m.decl.span));
                }
                if m.decl.type_params.len() != m.decl.type_bounds.len() {
                    return Err(CompileError::new("internal error: mismatched type bounds", m.decl.span));
                }
            }
        }
        for imp in impls {
            let mut seen_params = HashSet::new();
            for p in &imp.type_params {
                if !seen_params.insert(p.clone()) {
                    return Err(CompileError::new(format!("duplicate impl type parameter '{p}'"), imp.span));
                }
            }
            if imp.type_params.len() != imp.type_bounds.len() {
                return Err(CompileError::new("internal error: mismatched impl type bounds", imp.span));
            }
            let TypeExprKind::Named(owner, targs) = &imp.target.kind else {
                return Err(CompileError::new("impl target must be a named struct, enum, or primitive type", imp.target.span));
            };
            let owner = owner.clone();
            let known = self.struct_by_name.contains_key(&owner)
                || self.enum_by_name.contains_key(&owner)
                || is_primitive_type_name(&owner);
            if !known {
                return Err(CompileError::new(format!("impl target type '{owner}' is not known"), imp.target.span));
            }
            let arity = if let Some(&tidx) = self.struct_by_name.get(&owner) {
                self.struct_templates[tidx].type_params.len()
            } else if let Some(&tidx) = self.enum_by_name.get(&owner) {
                self.enum_templates[tidx].type_params.len()
            } else {
                0
            };
            if targs.len() != arity {
                return Err(CompileError::new(format!("impl target '{owner}' expects {arity} type arguments, got {}", targs.len()), imp.target.span));
            }
            let mut used_params = HashSet::new();
            for ta in targs {
                self.validate_impl_target_type(ta, &imp.type_params, &mut used_params)?;
            }
            for p in &imp.type_params {
                if !used_params.contains(p) {
                    return Err(CompileError::new(format!("impl type parameter '{p}' is not used in target type '{owner}'"), imp.span));
                }
            }
            if let Some(tr) = &imp.trait_name {
                if !traits.contains_key(tr) {
                    return Err(CompileError::new(format!("unknown trait '{tr}'"), imp.span));
                }
                let conflict = self.trait_impls.iter().any(|ex| {
                    ex.trait_name == *tr && ex.owner == owner
                        && impl_targets_overlap_raw(&ex.target_te, &ex.impl_params, &imp.target, &imp.type_params)
                });
                if conflict {
                    return Err(CompileError::new(format!("conflicting implementation of trait '{}' for type '{}'", tr, owner), imp.span));
                }
                self.trait_impls.push(TraitImplEntry {
                    trait_name: tr.clone(),
                    owner: owner.clone(),
                    impl_params: imp.type_params.clone(),
                    target_te: imp.target.clone(),
                });
            }
            let trait_vis = imp.trait_name.as_ref().map(|tr| {
                let td = &traits[tr];
                (
                    td.is_pub,
                    td.module_path.clone(),
                    if td.is_pub { None } else { Some(module_qualified_name(&td.name, &td.module_path)) },
                )
            });
            let mut declared_methods = HashSet::new();
            for m in &imp.methods {
                if m.is_async && imp.trait_name.is_some() {
                    return Err(CompileError::new("async trait methods are not supported yet; use async free functions", m.span));
                }
                if !declared_methods.insert(m.name.clone()) {
                    return Err(CompileError::new(format!("duplicate method '{}' in impl block", m.name), m.span));
                }
                if let Some(tr) = &imp.trait_name {
                    let td = &traits[tr];
                    let Some(tm) = td.methods.iter().find(|tm| tm.decl.name == m.name) else {
                        return Err(CompileError::new(format!("method '{}' is not a member of trait '{}'", m.name, tr), m.span));
                    };
                    validate_trait_method_signature(tr, tm, m, &imp.target)?;
                }
                if let Some(list) = self.methods.get(&(owner.clone(), m.name.clone())) {
                    if list.iter().any(|ex| impl_targets_overlap_raw(&ex.target_te, &ex.impl_params, &imp.target, &imp.type_params)) {
                        return Err(CompileError::new(format!("duplicate or ambiguous method '{}' for type '{}'", m.name, owner), m.span));
                    }
                }
                let entry = self.register_method(&owner, &imp, m.clone(), trait_vis.clone())?;
                self.methods.entry((owner.clone(), m.name.clone())).or_default().push(entry);
            }
            if let Some(tr) = &imp.trait_name {
                let td = traits[tr].clone();
                for tm in &td.methods {
                    if declared_methods.contains(&tm.decl.name) {
                        continue;
                    }
                    if !tm.has_default {
                        return Err(CompileError::new(format!("impl of trait '{}' for '{}' is missing required method '{}'", tr, owner, tm.decl.name), imp.span));
                    }
                    if let Some(list) = self.methods.get(&(owner.clone(), tm.decl.name.clone())) {
                        if list.iter().any(|ex| impl_targets_overlap_raw(&ex.target_te, &ex.impl_params, &imp.target, &imp.type_params)) {
                            return Err(CompileError::new(format!("duplicate or ambiguous method '{}' for type '{}'", tm.decl.name, owner), imp.span));
                        }
                    }
                    let entry = self.register_method(&owner, &imp, tm.decl.clone(), trait_vis.clone())?;
                    self.methods.entry((owner.clone(), tm.decl.name.clone())).or_default().push(entry);
                }
            }
        }
        Ok(())
    }

    fn validate_impl_target_type(&self, te: &TypeExpr, impl_params: &[String], used: &mut HashSet<String>) -> Result<(), CompileError> {
        match &te.kind {
            TypeExprKind::Named(name, args) => {
                if args.is_empty() {
                    if impl_params.contains(name) {
                        used.insert(name.clone());
                    } else if !is_primitive_type_name(name)
                        && !self.struct_by_name.contains_key(name)
                        && !self.enum_by_name.contains_key(name)
                        && name != "Vec" && name != "GpuBuf" && name != "Task"
                    {
                        return Err(CompileError::new(format!("unknown type '{name}' in impl target"), te.span));
                    }
                } else {
                    if !matches!(name.as_str(), "Vec" | "GpuBuf" | "Task")
                        && !self.struct_by_name.contains_key(name)
                        && !self.enum_by_name.contains_key(name)
                    {
                        return Err(CompileError::new(format!("unknown generic type '{name}' in impl target"), te.span));
                    }
                    for a in args {
                        self.validate_impl_target_type(a, impl_params, used)?;
                    }
                }
            }
            TypeExprKind::Ref(_, inner) | TypeExprKind::Ptr(_, inner) | TypeExprKind::Slice(inner) => {
                self.validate_impl_target_type(inner, impl_params, used)?;
            }
            TypeExprKind::Array(inner, _) => self.validate_impl_target_type(inner, impl_params, used)?,
            TypeExprKind::Fn { params, ret } => {
                for p in params {
                    self.validate_impl_target_type(p, impl_params, used)?;
                }
                self.validate_impl_target_type(ret, impl_params, used)?;
            }
        }
        Ok(())
    }

    fn register_method(
        &mut self,
        owner: &str,
        imp: &ImplDecl,
        mut m: FnDecl,
        trait_vis: Option<(bool, Vec<String>, Option<String>)>,
    ) -> Result<MethodEntry, CompileError> {
        if m.type_params.len() != m.type_bounds.len() {
            return Err(CompileError::new("internal error: mismatched method type bounds", m.span));
        }
        let mut seen = HashSet::new();
        for p in &imp.type_params {
            seen.insert(p.clone());
        }
        for p in &m.type_params {
            if !seen.insert(p.clone()) {
                return Err(CompileError::new(format!("method type parameter '{p}' duplicates an impl type parameter"), m.span));
            }
        }
        let mut pnames = HashSet::new();
        for p in &m.params {
            if !pnames.insert(p.name.clone()) {
                return Err(CompileError::new(format!("duplicate parameter '{}'", p.name), p.span));
            }
        }
        let has_self = m.params.first().map(|p| p.name == "self").unwrap_or(false);
        for (i, p) in m.params.iter().enumerate() {
            if p.name == "self" && i != 0 {
                return Err(CompileError::new("'self' must be the first parameter", p.span));
            }
        }
        let mut combined_params = imp.type_params.clone();
        combined_params.extend(m.type_params.iter().cloned());
        let mut combined_bounds = imp.type_bounds.clone();
        combined_bounds.extend(m.type_bounds.iter().cloned());
        let (method_is_pub, method_module_path, private_trait) = match &trait_vis {
            Some((trait_pub, trait_module, private_trait)) => {
                (*trait_pub, trait_module.clone(), private_trait.clone())
            }
            None => (m.is_pub, m.module_path.clone(), None),
        };
        m.is_pub = method_is_pub;
        let base_method_name = format!("{}__{}", owner, m.name);
        let mut method_name = base_method_name.clone();
        let mut suffix = 2usize;
        while self.fn_template_by_name.contains_key(&method_name) {
            method_name = format!("{}__{}", base_method_name, suffix);
            suffix += 1;
        }
        m.name = method_name.clone();
        m.type_params = combined_params;
        m.type_bounds = combined_bounds;
        let idx = self.fn_templates.len();
        self.fn_templates.push(FnTemplate { decl: m, is_extern: false, is_method: true });
        self.fn_template_by_name.insert(method_name, idx);
        Ok(MethodEntry {
            fn_tidx: idx,
            impl_params: imp.type_params.clone(),
            target_te: imp.target.clone(),
            has_self,
            is_pub: method_is_pub,
            module_path: method_module_path,
            private_trait,
        })
    }

    fn collect_fn(&mut self, f: FnDecl, is_extern: bool) -> Result<(), CompileError> {
        let _ = is_extern;
        if RESERVED_FNS.contains(&f.name.as_str()) {
            return Err(CompileError::new(format!("'{}' is a reserved builtin name", f.name), f.span));
        }
        if !self.all_names.insert(f.name.clone()) {
            return Err(CompileError::new(format!("duplicate item name '{}'", f.name), f.span));
        }
        let mut tp = HashSet::new();
        for p in &f.type_params {
            if !tp.insert(p.clone()) {
                return Err(CompileError::new(format!("duplicate type parameter '{p}'"), f.span));
            }
        }
        let mut pn = HashSet::new();
        for p in &f.params {
            if !pn.insert(p.name.clone()) {
                return Err(CompileError::new(format!("duplicate parameter '{}'", p.name), p.span));
            }
        }
        let idx = self.fn_templates.len();
        self.fn_template_by_name.insert(f.name.clone(), idx);
        if f.type_params.len() != f.type_bounds.len() {
            return Err(CompileError::new("internal error: mismatched function type bounds", f.span));
        }
        self.fn_templates.push(FnTemplate { decl: f, is_extern: false, is_method: false });
        Ok(())
    }

    // ------------------------------------------------------------ const eval

    fn eval_consts(&mut self) -> Result<(), CompileError> {
        let decls = self.const_decls.clone();
        // Constants may reference constants from imported or nested modules
        // regardless of flattening or declaration order. Evaluate in passes;
        // a constant whose expression names a still-pending constant is
        // deferred until that dependency is available.
        let empty_env: HashMap<String, Ty> = HashMap::new();
        let mut typed: Vec<Ty> = Vec::with_capacity(decls.len());
        for c in &decls {
            let ty = self.resolve_type(&c.ty, &empty_env, false)?;
            match ty {
                Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64 => {}
                _ => return Err(CompileError::new("constants must have a primitive integer, float, or bool type", c.span)),
            }
            typed.push(ty);
        }
        let mut pending: Vec<usize> = (0..decls.len()).collect();
        while !pending.is_empty() {
            let mut progressed = false;
            let mut next_pending = Vec::new();
            for &i in &pending {
                let c = &decls[i];
                match self.eval_const_checked(&c.value, &typed[i]) {
                    Ok(val) => {
                        self.out.const_vals.insert(c.name.clone(), val);
                        self.out.const_types.insert(c.name.clone(), typed[i].clone());
                        progressed = true;
                    }
                    Err(e) => {
                        if let Some(name) = unresolved_const_name(&e.message) {
                            if pending.iter().any(|&j| decls[j].name == name) {
                                next_pending.push(i);
                                continue;
                            }
                        }
                        return Err(e);
                    }
                }
            }
            if !progressed {
                let i = next_pending[0];
                let c = &decls[i];
                match self.eval_const_checked(&c.value, &typed[i]) {
                    Err(e) => {
                        if let Some(name) = unresolved_const_name(&e.message) {
                            return Err(CompileError::new(
                                format!("cyclic or unresolved constant dependency involving '{}'", name),
                                c.span,
                            ));
                        }
                        return Err(e);
                    }
                    Ok(_) => unreachable!("deferred constant unexpectedly evaluated"),
                }
            }
            pending = next_pending;
        }
        Ok(())
    }

    fn eval_const_checked(&self, expr: &Expr, ty: &Ty) -> Result<ConstVal, CompileError> {
        let val = eval_const_expr(expr, &self.out.const_vals, &self.comptime_fns)?;
        convert_const(val, ty, expr.span)
    }

    // ------------------------------------------------------------- structs

    fn instantiate_struct(&mut self, template_idx: usize, args: Vec<Ty>, span: Span) -> Result<u32, CompileError> {
        let tmpl = self.struct_templates[template_idx].clone();
        if tmpl.type_params.len() != args.len() {
            return Err(CompileError::new(
                format!("struct '{}' expects {} type arguments, got {}", tmpl.name, tmpl.type_params.len(), args.len()),
                span,
            ));
        }
        let key = (template_idx, args.clone());
        if let Some(id) = self.struct_inst_by_key.get(&key) {
            return Ok(*id);
        }
        if !self.structs_in_progress.insert(key.clone()) {
            return Err(CompileError::new(format!("recursive struct '{}' has infinite size", tmpl.name), span));
        }
        let mut env = HashMap::new();
        for (p, a) in tmpl.type_params.iter().zip(args.iter()) {
            env.insert(p.clone(), a.clone());
        }
        let mut fields = Vec::new();
        let mut field_pub = Vec::new();
        for f in &tmpl.fields {
            let t = self.resolve_type(&f.ty, &env, false)?;
            if type_contains_ref(&t) {
                return Err(CompileError::new("struct fields cannot contain references in this version of FLUX", f.span));
            }
            if matches!(t, Ty::Never | Ty::Unit) {
                return Err(CompileError::new("struct fields must have a sized, non-unit type", f.span));
            }
            fields.push((f.name.clone(), t));
            field_pub.push(f.is_pub);
        }
        self.structs_in_progress.remove(&key);
        let id = self.out.structs.len() as u32;
        let base = module_qualified_name(&tmpl.name, &tmpl.module_path);
        let name = if tmpl.type_params.is_empty() {
            base
        } else {
            let rendered: Vec<String> = args
                .iter()
                .map(|a| display_ty_with(a, &self.out.structs, &self.out.enums))
                .collect();
            format!("{}<{}>", base, rendered.join(", "))
        };
        self.out.structs.push(StructInstance {
            id,
            template: template_idx,
            name,
            type_args: args,
            fields,
            field_pub,
            module_path: tmpl.module_path.clone(),
            span,
        });
        self.struct_inst_by_key.insert(key, id);
        Ok(id)
    }

    fn instantiate_enum(&mut self, template_idx: usize, args: Vec<Ty>, span: Span) -> Result<u32, CompileError> {
        let tmpl = self.enum_templates[template_idx].clone();
        if tmpl.type_params.len() != args.len() {
            return Err(CompileError::new(
                format!("enum '{}' expects {} type arguments, got {}", tmpl.name, tmpl.type_params.len(), args.len()),
                span,
            ));
        }
        let key = (template_idx, args.clone());
        if let Some(id) = self.enum_inst_by_key.get(&key) {
            return Ok(*id);
        }
        if !self.enums_in_progress.insert(key.clone()) {
            return Err(CompileError::new(format!("recursive enum '{}' has infinite size; use an owned indirection such as Vec", tmpl.name), span));
        }
        let mut env = HashMap::new();
        for (p, a) in tmpl.type_params.iter().zip(args.iter()) {
            env.insert(p.clone(), a.clone());
        }
        let allow_unit_payload = template_idx == STD_OPTION_TEMPLATE || template_idx == STD_RESULT_TEMPLATE;
        let mut variants = Vec::new();
        for v in &tmpl.variants {
            let mut fields = Vec::new();
            match &v.payload {
                VariantPayloadDecl::Unit => {}
                VariantPayloadDecl::Tuple(tys) => {
                    for (i, te) in tys.iter().enumerate() {
                        let t = self.resolve_type(te, &env, false)?;
                        if type_contains_ref(&t) {
                            return Err(CompileError::new("enum variant fields cannot contain references in this version of FLUX", te.span));
                        }
                        if t == Ty::Never || (t == Ty::Unit && !allow_unit_payload) {
                            return Err(CompileError::new("enum variant fields must have a sized, non-unit type", te.span));
                        }
                        fields.push((i.to_string(), t));
                    }
                }
                VariantPayloadDecl::Named(fs) => {
                    for f in fs {
                        let t = self.resolve_type(&f.ty, &env, false)?;
                        if type_contains_ref(&t) {
                            return Err(CompileError::new("enum variant fields cannot contain references in this version of FLUX", f.span));
                        }
                        if t == Ty::Never || (t == Ty::Unit && !allow_unit_payload) {
                            return Err(CompileError::new("enum variant fields must have a sized, non-unit type", f.span));
                        }
                        fields.push((f.name.clone(), t));
                    }
                }
            }
            let shape = match v.payload {
                VariantPayloadDecl::Unit => VariantShape::Unit,
                VariantPayloadDecl::Tuple(_) => VariantShape::Tuple,
                VariantPayloadDecl::Named(_) => VariantShape::Named,
            };
            variants.push(VariantInfo { name: v.name.clone(), shape, fields });
        }
        self.enums_in_progress.remove(&key);
        let id = self.out.enums.len() as u32;
        let base = module_qualified_name(&tmpl.name, &tmpl.module_path);
        let name = if tmpl.type_params.is_empty() {
            base
        } else {
            let rendered: Vec<String> = args
                .iter()
                .map(|a| display_ty_with(a, &self.out.structs, &self.out.enums))
                .collect();
            format!("{}<{}>", base, rendered.join(", "))
        };
        self.out.enums.push(EnumInstance { id, template: template_idx, name, type_args: args, variants, span });
        self.enum_inst_by_key.insert(key, id);
        Ok(id)
    }

    // --------------------------------------------------------------- types

    fn resolve_type(&mut self, te: &TypeExpr, env: &HashMap<String, Ty>, allow_slice: bool) -> Result<Ty, CompileError> {
        let span = te.span;
        match &te.kind {
            TypeExprKind::Named(name, args) => {
                if args.is_empty() {
                    if let Some(t) = env.get(name) {
                        return Ok(t.clone());
                    }
                }
                let prim = match name.as_str() {
                    "unit" | "()" => Some(Ty::Unit),
                    "bool" => Some(Ty::Bool),
                    "i32" => Some(Ty::I32),
                    "i64" => Some(Ty::I64),
                    "u64" => Some(Ty::U64),
                    "usize" => Some(Ty::Usize),
                    "f32" => Some(Ty::F32),
                    "f64" => Some(Ty::F64),
                    "str" => Some(Ty::Str),
                    "String" => Some(Ty::String),
                    _ => None,
                };
                if let Some(p) = prim {
                    if !args.is_empty() {
                        return Err(CompileError::new(format!("type '{name}' does not take type arguments"), span));
                    }
                    return Ok(p);
                }
                if name == "never" {
                    return Err(CompileError::new("the never type is not accepted in type annotations", span));
                }
                if name == "Vec" {
                    if args.len() != 1 {
                        return Err(CompileError::new("Vec expects exactly one type argument", span));
                    }
                    let inner = self.resolve_type(&args[0], env, false)?;
                    if type_contains_ref(&inner) {
                        return Err(CompileError::new("Vec cannot store references in this version of FLUX", span));
                    }
                    return Ok(Ty::Vec(Box::new(inner)));
                }
                if name == "GpuBuf" {
                    if args.len() != 1 {
                        return Err(CompileError::new("GpuBuf expects exactly one type argument", span));
                    }
                    let inner = self.resolve_type(&args[0], env, false)?;
                    if !is_gpu_elem(&inner) {
                        return Err(CompileError::new("GpuBuf element type must be f32 or i32 (Metal does not support f64)", span));
                    }
                    return Ok(Ty::GpuBuf(Box::new(inner)));
                }
                if name == "Task" {
                    if args.len() != 1 {
                        return Err(CompileError::new("Task expects exactly one type argument", span));
                    }
                    let inner = self.resolve_type(&args[0], env, false)?;
                    if !is_task_value_ty(&inner, &self.out.structs, &self.out.enums) {
                        return Err(CompileError::new(format!("Task payload must be an owned value or unit (got {})", display_ty_with(&inner, &self.out.structs, &self.out.enums)), span));
                    }
                    return Ok(Ty::Task(Box::new(inner)));
                }
                if name == "Bytes" {
                    if !args.is_empty() {
                        return Err(CompileError::new("Bytes does not take type arguments", span));
                    }
                    return Ok(Ty::Bytes);
                }
                if name == "HashMap" {
                    if args.len() != 2 {
                        return Err(CompileError::new("HashMap expects exactly two type arguments", span));
                    }
                    let k = self.resolve_type(&args[0], env, false)?;
                    let v = self.resolve_type(&args[1], env, false)?;
                    if !k.is_hash_map_key() {
                        return Err(CompileError::new("HashMap key type must be bool, an integer, str, or String", span));
                    }
                    if !is_collection_owned_value(&v, &self.out.structs, &self.out.enums) {
                        return Err(CompileError::new("HashMap value type must be a non-zero-sized Copy scalar, str, String, Vec, or a struct/enum of supported owned values", span));
                    }
                    return Ok(Ty::HashMap(Box::new(k), Box::new(v)));
                }
                if name == "HashSet" {
                    if args.len() != 1 {
                        return Err(CompileError::new("HashSet expects exactly one type argument", span));
                    }
                    let k = self.resolve_type(&args[0], env, false)?;
                    if !k.is_hash_key() {
                        return Err(CompileError::new("HashSet key type must be bool, an integer, or str", span));
                    }
                    return Ok(Ty::HashSet(Box::new(k)));
                }
                if name == "Deque" || name == "Queue" || name == "LinkedList" {
                    if args.len() != 1 {
                        return Err(CompileError::new(format!("{name} expects exactly one type argument"), span));
                    }
                    let t = self.resolve_type(&args[0], env, false)?;
                    let ok = if name == "Deque" || name == "LinkedList" {
                        is_collection_owned_value(&t, &self.out.structs, &self.out.enums)
                    } else {
                        t.is_std_value()
                    };
                    if !ok {
                        let msg = if name == "Queue" {
                            "Queue element type must be a Copy scalar or str".to_string()
                        } else {
                            format!("{name} element type must be a non-zero-sized Copy scalar, str, String, Vec, or a struct/enum of supported owned values")
                        };
                        return Err(CompileError::new(msg, span));
                    }
                    return Ok(match name.as_str() {
                        "Deque" => Ty::Deque(Box::new(t)),
                        "Queue" => Ty::Queue(Box::new(t)),
                        _ => Ty::LinkedList(Box::new(t)),
                    });
                }
                if name == "PriorityQueue" {
                    if args.len() != 1 {
                        return Err(CompileError::new("PriorityQueue expects exactly one type argument", span));
                    }
                    let t = self.resolve_type(&args[0], env, false)?;
                    if !t.is_numeric() {
                        return Err(CompileError::new("PriorityQueue element type must be numeric", span));
                    }
                    return Ok(Ty::PriorityQueue(Box::new(t)));
                }
                if let Some(&tidx) = self.enum_by_name.get(name) {
                    let resolved_args = args
                        .iter()
                        .map(|a| self.resolve_type(a, env, false))
                        .collect::<Result<Vec<_>, _>>()?;
                    let id = self.instantiate_enum(tidx, resolved_args, span)?;
                    return Ok(Ty::Enum(id));
                }
                if let Some(&tidx) = self.struct_by_name.get(name) {
                    let resolved_args = args
                        .iter()
                        .map(|a| self.resolve_type(a, env, false))
                        .collect::<Result<Vec<_>, _>>()?;
                    let id = self.instantiate_struct(tidx, resolved_args, span)?;
                    return Ok(Ty::Struct(id));
                }
                Err(CompileError::new(format!("unknown type '{name}'"), span))
            }
            TypeExprKind::Ref(mutable, inner) => {
                if let TypeExprKind::Slice(elem_te) = &inner.kind {
                    let elem = self.resolve_type(elem_te, env, false)?;
                    if !allow_slice {
                        return Err(CompileError::new("slice types &[T] are only supported in gpu function parameters in this milestone", span));
                    }
                    if !is_gpu_elem(&elem) {
                        return Err(CompileError::new("GPU slice element type must be f32 or i32 (Metal does not support f64)", span));
                    }
                    return Ok(Ty::Slice(Box::new(elem), *mutable));
                }
                let inner_ty = self.resolve_type(inner, env, false)?;
                if matches!(inner_ty, Ty::Never | Ty::Unit) {
                    return Err(CompileError::new("cannot take a reference to this type", span));
                }
                if type_contains_ref(&inner_ty) {
                    return Err(CompileError::new("nested references are not supported", span));
                }
                if matches!(inner_ty, Ty::Task(_)) {
                    return Err(CompileError::new("cannot borrow a task handle; pass it by value to join", span));
                }
                Ok(Ty::Ref(Box::new(inner_ty), *mutable))
            }
            TypeExprKind::Ptr(mutable, inner) => {
                let inner_ty = self.resolve_type(inner, env, false)?;
                if type_contains_ref(&inner_ty) {
                    return Err(CompileError::new("raw pointers cannot point to references", span));
                }
                Ok(Ty::Ptr(Box::new(inner_ty), *mutable))
            }
            TypeExprKind::Slice(_) => {
                Err(CompileError::new("bare slice type is not supported; write &[T] or &mut [T] as a gpu kernel parameter", span))
            }
            TypeExprKind::Array(inner, len_expr) => {
                let elem = self.resolve_type(inner, env, false)?;
                if type_contains_ref(&elem) {
                    return Err(CompileError::new("arrays cannot store references in this version of FLUX", span));
                }
                if matches!(elem, Ty::Never | Ty::Unit) {
                    return Err(CompileError::new("array element type must be sized and non-unit", span));
                }
                let cv = eval_const_expr(len_expr, &self.out.const_vals, &self.comptime_fns)?;
                let n = match cv {
                    ConstVal::Int(i) if i >= 0 && i <= usize::MAX as i128 => i as usize,
                    _ => return Err(CompileError::new("array length must be a non-negative compile-time integer", len_expr.span)),
                };
                if n > 1_000_000_000 {
                    return Err(CompileError::new("array length is too large", len_expr.span));
                }
                Ok(Ty::Array(Box::new(elem), n))
            }
            TypeExprKind::Fn { params, ret } => {
                let mut ptys = Vec::new();
                for p in params {
                    let t = self.resolve_type(p, env, false)?;
                    if matches!(t, Ty::Unit | Ty::Never) {
                        return Err(CompileError::new("callable parameters must have a sized, non-unit type", p.span));
                    }
                    ptys.push(t);
                }
                let rty = self.resolve_type(ret, env, false)?;
                if matches!(rty, Ty::Ref(_, _) | Ty::Slice(_, _)) {
                    return Err(CompileError::new("callable types cannot return references in this version of FLUX; return an owned value or use unsafe raw pointers", ret.span));
                }
                if rty == Ty::Never {
                    return Err(CompileError::new("the never type is only allowed for builtin exit", ret.span));
                }
                Ok(Ty::Fn(ptys, Box::new(rty)))
            }
        }
    }

    fn resolve_type_args(&mut self, tes: &[TypeExpr], ctx: &FnCtx) -> Result<Vec<Ty>, CompileError> {
        let mut out = Vec::new();
        for t in tes {
            out.push(self.resolve_type(t, &ctx.type_env, false)?);
        }
        Ok(out)
    }
}

// Helper used by the ty checks above. GPU buffers support f32, f64, i32 and
// u32; the AST type system has no u32 primitive yet, so the supported set in
// this milestone is f32, f64 and i32 plus unsigned 32-bit values only through
// raw GPU work later.
fn type_expr_shape(te: &TypeExpr, map: &HashMap<String, String>) -> String {
    match &te.kind {
        TypeExprKind::Named(name, args) => {
            let base = if name == "Self" {
                map.get("Self").cloned().unwrap_or_else(|| name.clone())
            } else {
                map.get(name).cloned().unwrap_or_else(|| name.clone())
            };
            if args.is_empty() {
                base
            } else {
                let parts: Vec<String> = args.iter().map(|a| type_expr_shape(a, map)).collect();
                format!("{}<{}>", base, parts.join(","))
            }
        }
        TypeExprKind::Ref(m, inner) => format!("&{}{}", if *m { "mut " } else { "" }, type_expr_shape(inner, map)),
        TypeExprKind::Ptr(m, inner) => format!("*{}{}", if *m { "mut " } else { "const " }, type_expr_shape(inner, map)),
        TypeExprKind::Array(inner, len) => format!("[{}; {:?}]", type_expr_shape(inner, map), len.kind),
        TypeExprKind::Slice(inner) => format!("[{}]", type_expr_shape(inner, map)),
        TypeExprKind::Fn { params, ret } => {
            let ps: Vec<String> = params.iter().map(|p| type_expr_shape(p, map)).collect();
            format!("fn({})->{}", ps.join(","), type_expr_shape(ret, map))
        }
    }
}

fn validate_trait_method_signature(tr: &str, tm: &TraitMethodDecl, m: &FnDecl, target_te: &TypeExpr) -> Result<(), CompileError> {
    let td = &tm.decl;
    if td.type_params.len() != m.type_params.len() {
        return Err(CompileError::new(format!(
            "method '{}' has {} generic parameters, but trait '{}' requires {}",
            m.name, m.type_params.len(), tr, td.type_params.len()
        ), m.span));
    }
    let target_shape = type_expr_shape(target_te, &HashMap::new());
    let mut tmap: HashMap<String, String> = td.type_params.iter().enumerate().map(|(i, p)| (p.clone(), format!("#{i}"))).collect();
    let mut imap: HashMap<String, String> = m.type_params.iter().enumerate().map(|(i, p)| (p.clone(), format!("#{i}"))).collect();
    tmap.insert("Self".to_string(), target_shape.clone());
    imap.insert("Self".to_string(), target_shape);
    if td.params.len() != m.params.len() {
        return Err(CompileError::new(format!(
            "method '{}' has {} parameters, but trait '{}' requires {}",
            m.name, m.params.len(), tr, td.params.len()
        ), m.span));
    }
    for (i, (tp, ip)) in td.params.iter().zip(m.params.iter()).enumerate() {
        if type_expr_shape(&tp.ty, &tmap) != type_expr_shape(&ip.ty, &imap) {
            return Err(CompileError::new(format!(
                "method '{}' parameter {} does not match trait '{}' declaration",
                m.name, i + 1, tr
            ), ip.span));
        }
    }
    let tret = td.ret.as_ref().map(|r| type_expr_shape(r, &tmap)).unwrap_or_else(|| "()".to_string());
    let iret = m.ret.as_ref().map(|r| type_expr_shape(r, &imap)).unwrap_or_else(|| "()".to_string());
    if tret != iret {
        return Err(CompileError::new(format!("method '{}' return type does not match trait '{}' declaration", m.name, tr), m.span));
    }
    for i in 0..td.type_params.len() {
        let mut tb = td.type_bounds.get(i).cloned().unwrap_or_default();
        let mut ib = m.type_bounds.get(i).cloned().unwrap_or_default();
        tb.sort();
        ib.sort();
        if tb != ib {
            return Err(CompileError::new(format!("method '{}' generic bounds do not match trait '{}' declaration", m.name, tr), m.span));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
enum TargetPattern {
    Var(usize),
    Named(String, Vec<TargetPattern>),
    Ref(bool, Box<TargetPattern>),
    Ptr(bool, Box<TargetPattern>),
    Slice(Box<TargetPattern>),
    Array(Box<TargetPattern>, String),
}

fn target_pattern(te: &TypeExpr, params: &[String], next_var: &mut usize, vars: &mut HashMap<String, usize>) -> TargetPattern {
    match &te.kind {
        TypeExprKind::Named(name, args) => {
            if args.is_empty() && params.iter().any(|p| p == name) {
                let id = *vars.entry(name.clone()).or_insert_with(|| {
                    let id = *next_var;
                    *next_var += 1;
                    id
                });
                return TargetPattern::Var(id);
            }
            TargetPattern::Named(name.clone(), args.iter().map(|a| target_pattern(a, params, next_var, vars)).collect())
        }
        TypeExprKind::Ref(m, inner) => TargetPattern::Ref(*m, Box::new(target_pattern(inner, params, next_var, vars))),
        TypeExprKind::Ptr(m, inner) => TargetPattern::Ptr(*m, Box::new(target_pattern(inner, params, next_var, vars))),
        TypeExprKind::Slice(inner) => TargetPattern::Slice(Box::new(target_pattern(inner, params, next_var, vars))),
        TypeExprKind::Array(inner, len) => TargetPattern::Array(
            Box::new(target_pattern(inner, params, next_var, vars)),
            format!("{:?}", len.kind),
        ),
        TypeExprKind::Fn { params: ps, ret } => {
            let mut args: Vec<TargetPattern> = ps.iter().map(|p| target_pattern(p, params, next_var, vars)).collect();
            args.push(target_pattern(ret, params, next_var, vars));
            TargetPattern::Named("fn".to_string(), args)
        }
    }
}

fn target_resolve(pat: &TargetPattern, subst: &HashMap<usize, TargetPattern>) -> TargetPattern {
    if let TargetPattern::Var(v) = pat {
        if let Some(bound) = subst.get(v) {
            return target_resolve(bound, subst);
        }
    }
    pat.clone()
}

fn target_occurs(v: usize, pat: &TargetPattern, subst: &HashMap<usize, TargetPattern>) -> bool {
    match target_resolve(pat, subst) {
        TargetPattern::Var(id) => id == v,
        TargetPattern::Named(_, args) => args.iter().any(|a| target_occurs(v, a, subst)),
        TargetPattern::Ref(_, inner) | TargetPattern::Ptr(_, inner) | TargetPattern::Slice(inner)
        | TargetPattern::Array(inner, _) => target_occurs(v, &inner, subst),
    }
}

fn target_unify(a: &TargetPattern, b: &TargetPattern, subst: &mut HashMap<usize, TargetPattern>) -> bool {
    let a = target_resolve(a, subst);
    let b = target_resolve(b, subst);
    match (&a, &b) {
        (TargetPattern::Var(x), TargetPattern::Var(y)) if x == y => true,
        (TargetPattern::Var(x), t) => {
            if target_occurs(*x, t, subst) {
                return false;
            }
            subst.insert(*x, t.clone());
            true
        }
        (t, TargetPattern::Var(x)) => {
            if target_occurs(*x, t, subst) {
                return false;
            }
            subst.insert(*x, t.clone());
            true
        }
        (TargetPattern::Named(n1, a1), TargetPattern::Named(n2, a2)) => {
            n1 == n2 && a1.len() == a2.len() && a1.iter().zip(a2.iter()).all(|(x, y)| target_unify(x, y, subst))
        }
        (TargetPattern::Ref(m1, i1), TargetPattern::Ref(m2, i2)) => m1 == m2 && target_unify(i1, i2, subst),
        (TargetPattern::Ptr(m1, i1), TargetPattern::Ptr(m2, i2)) => m1 == m2 && target_unify(i1, i2, subst),
        (TargetPattern::Slice(i1), TargetPattern::Slice(i2)) => target_unify(i1, i2, subst),
        (TargetPattern::Array(i1, l1), TargetPattern::Array(i2, l2)) => l1 == l2 && target_unify(i1, i2, subst),
        _ => false,
    }
}

fn impl_targets_overlap_raw(target1: &TypeExpr, params1: &[String], target2: &TypeExpr, params2: &[String]) -> bool {
    let mut next_var = 0usize;
    let mut vars1 = HashMap::new();
    let p1 = target_pattern(target1, params1, &mut next_var, &mut vars1);
    let mut vars2 = HashMap::new();
    let p2 = target_pattern(target2, params2, &mut next_var, &mut vars2);
    let mut subst = HashMap::new();
    target_unify(&p1, &p2, &mut subst)
}

fn is_primitive_type_name(name: &str) -> bool {
    matches!(name, "bool" | "i32" | "i64" | "u64" | "usize" | "f32" | "f64" | "str" | "String" | "Bytes")
}

/// Returns true when `ty` is a non-zero-sized owned value accepted in owned
/// HashMap value slots and Deque/LinkedList element slots. Copy scalars,
/// `str`, `String`, `Bytes`, `Vec`/arrays, and structs/enums of supported
/// owned fields are accepted; references, raw pointers, collection handles,
/// GPU/task handles, and callables are rejected.
pub fn is_collection_owned_value(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> bool {
    if crate::layout::size_of(ty, structs, enums) == 0 {
        return false;
    }
    match ty {
        Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64
        | Ty::Str | Ty::String | Ty::Bytes => true,
        Ty::Vec(t) | Ty::Array(t, _) => is_collection_owned_value(t, structs, enums),
        Ty::Struct(id) => structs
            .get(*id as usize)
            .map(|s| s.fields.iter().all(|(_, t)| is_collection_owned_value(t, structs, enums)))
            .unwrap_or(false),
        Ty::Enum(id) => enums
            .get(*id as usize)
            .map(|e| e.variants.iter().all(|v| v.fields.iter().all(|(_, t)| is_collection_owned_value(t, structs, enums))))
            .unwrap_or(false),
        _ => false,
    }
}

/// Returns true when `ty` is an owned, self-contained value that can cross a
/// task boundary without borrowing caller storage. Raw pointers, references,
/// `str` slices, GPU shared handles, and callables are rejected.
pub fn is_task_value_ty(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> bool {
    match ty {
        Ty::Unit | Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64
        | Ty::String | Ty::Bytes | Ty::GpuBuf(_) => true,
        Ty::Never | Ty::Str | Ty::Ref(_, _) | Ty::Ptr(_, _) | Ty::Slice(_, _) | Ty::Fn(_, _)
        | Ty::Closure(_) | Ty::GpuShared(_) => false,
        Ty::Vec(t) | Ty::Array(t, _) | Ty::HashSet(t) | Ty::Deque(t) | Ty::Queue(t)
        | Ty::PriorityQueue(t) | Ty::LinkedList(t) | Ty::Task(t) => is_task_value_ty(t, structs, enums),
        Ty::HashMap(k, v) => is_task_value_ty(k, structs, enums) && is_task_value_ty(v, structs, enums),
        Ty::Struct(id) => structs[*id as usize].fields.iter().all(|(_, t)| is_task_value_ty(t, structs, enums)),
        Ty::Enum(id) => enums[*id as usize]
            .variants
            .iter()
            .all(|v| v.fields.iter().all(|(_, t)| is_task_value_ty(t, structs, enums))),
    }
}

fn type_contains_ref(ty: &Ty) -> bool {
    match ty {
        Ty::Ref(_, _) => true,
        Ty::Fn(_, _) | Ty::Closure(_) => false,
        Ty::Vec(t) | Ty::Array(t, _) | Ty::GpuBuf(t) | Ty::GpuShared(t) | Ty::Task(t) | Ty::Slice(t, _)
        | Ty::HashSet(t) | Ty::Deque(t) | Ty::Queue(t) | Ty::PriorityQueue(t) | Ty::LinkedList(t) => type_contains_ref(t),
        Ty::HashMap(k, v) => type_contains_ref(k) || type_contains_ref(v),
        Ty::Ptr(_, _) => false,
        _ => false,
    }
}

fn convert_const(val: ConstVal, ty: &Ty, span: Span) -> Result<ConstVal, CompileError> {
    match (val, ty) {
        (ConstVal::Bool(b), Ty::Bool) => Ok(ConstVal::Bool(b)),
        (ConstVal::Int(i), Ty::I32) => {
            if i < i32::MIN as i128 || i > i32::MAX as i128 {
                Err(CompileError::new("constant out of range for i32", span))
            } else {
                Ok(ConstVal::Int(i))
            }
        }
        (ConstVal::Int(i), Ty::I64) => {
            if i < i64::MIN as i128 || i > i64::MAX as i128 {
                Err(CompileError::new("constant out of range for i64", span))
            } else {
                Ok(ConstVal::Int(i))
            }
        }
        (ConstVal::Int(i), Ty::U64 | Ty::Usize) => {
            if i < 0 || i > u64::MAX as i128 {
                Err(CompileError::new("constant out of range for unsigned 64-bit type", span))
            } else {
                Ok(ConstVal::Int(i))
            }
        }
        (ConstVal::Float(f), Ty::F32 | Ty::F64) => Ok(ConstVal::Float(f)),
        (ConstVal::Int(i), Ty::F32 | Ty::F64) => Ok(ConstVal::Float(i as f64)),
        (_, t) => Err(CompileError::new(
            format!("compile-time value does not match declared type {}", display_ty(t)),
            span,
        )),
    }
}

pub fn check_program(program: &Program) -> Result<CheckedProgram, CompileError> {
    let mut c = Checker::new();
    let mut max_id: NodeId = 0;
    for item in &program.items {
        match item {
            Item::Fn(d) | Item::ComptimeFn(d) | Item::GpuFn(d) => block_max_id(&d.body, &mut max_id),
            Item::Const(cd) => expr_max_id(&cd.value, &mut max_id),
            Item::Impl(i) => {
                for m in &i.methods { block_max_id(&m.body, &mut max_id); }
            }
            Item::Trait(t) => {
                for m in &t.methods { block_max_id(&m.decl.body, &mut max_id); }
            }
            Item::Struct(_) | Item::Enum(_) | Item::ExternFn(_) | Item::Mod(_) | Item::Use(_) => {}
        }
    }
    c.next_node = max_id.saturating_add(1);
    c.collect(program)?;
    c.eval_consts()?;
    c.check_kernels()?;
    c.register_toplevel()?;
    c.check_pending()?;
    c.finalize_pending_closures()?;
    c.ensure_main()?;
    c.run_borrow_checks()?;
    Ok(c.out)
}

fn block_max_id(b: &Block, m: &mut NodeId) {
    for s in &b.stmts {
        if s.id > *m { *m = s.id; }
        match &s.kind {
            StmtKind::Let { init, .. } => expr_max_id(init, m),
            StmtKind::Expr(e) => expr_max_id(e, m),
        }
    }
    if let Some(t) = &b.tail { expr_max_id(t, m); }
}

fn expr_max_id(e: &Expr, m: &mut NodeId) {
    if e.id > *m { *m = e.id; }
    match &e.kind {
        ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::Var(_)
        | ExprKind::Break | ExprKind::Continue => {}
        ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } | ExprKind::Field { base: expr, .. }
        | ExprKind::Spawn(expr) | ExprKind::Try(expr) => expr_max_id(expr, m),
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Assign { lhs, rhs, .. }
        | ExprKind::Index { base: lhs, index: rhs } | ExprKind::ArrayRepeat(lhs, rhs) => {
            expr_max_id(lhs, m);
            expr_max_id(rhs, m);
        }
        ExprKind::Call { args, .. } | ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } | ExprKind::ArrayLit(args)
        | ExprKind::EnumTupleLit { args, .. } => {
            for a in args { expr_max_id(a, m); }
        }
        ExprKind::EnumPath { .. } => {}
        ExprKind::MethodCall { receiver, args, .. } => {
            expr_max_id(receiver, m);
            for a in args { expr_max_id(a, m); }
        }
        ExprKind::CallValue { callee, args } => {
            expr_max_id(callee, m);
            for a in args { expr_max_id(a, m); }
        }
        ExprKind::Closure { body, .. } => block_max_id(body, m),
        ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
            for (_, v) in fields { expr_max_id(v, m); }
        }
        ExprKind::Match { scrutinee, arms } => {
            expr_max_id(scrutinee, m);
            for arm in arms {
                if let Some(g) = &arm.guard { expr_max_id(g, m); }
                expr_max_id(&arm.body, m);
            }
        }
        ExprKind::Block(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => block_max_id(b, m),
        ExprKind::While { cond, body } => {
            expr_max_id(cond, m);
            block_max_id(body, m);
        }
        ExprKind::If { cond, then_block, else_branch } => {
            expr_max_id(cond, m);
            block_max_id(then_block, m);
            if let Some(eb) = else_branch { expr_max_id(eb, m); }
        }
        ExprKind::For { start, end, body, .. } => {
            expr_max_id(start, m);
            expr_max_id(end, m);
            block_max_id(body, m);
        }
        ExprKind::Return(v) => { if let Some(v) = v { expr_max_id(v, m); } }
    }
}

// The remaining implementation lives in sema_check.rs to keep this file
// readable. Rust includes it as a module of the same crate.
include!("sema_check.rs");
