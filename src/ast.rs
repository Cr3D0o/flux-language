use crate::diag::Span;

pub type NodeId = u32;

#[derive(Clone, Debug)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Fn(FnDecl),
    ComptimeFn(FnDecl),
    GpuFn(FnDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Impl(ImplDecl),
    Trait(TraitDecl),
    Const(ConstDecl),
    ExternFn(ExternFnDecl),
    Mod(ModDecl),
    Use(UseDecl),
}

#[derive(Clone, Debug)]
pub struct ModDecl {
    pub name: String,
    pub is_pub: bool,
    pub inline: bool,
    pub items: Vec<Item>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct UseDecl {
    pub is_pub: bool,
    pub tree: UseTree,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum UseTree {
    Path { segments: Vec<String>, alias: Option<String> },
    Group { prefix: Vec<String>, items: Vec<UseTree> },
    Glob { prefix: Vec<String> },
}

#[derive(Clone, Debug)]
pub struct FnDecl {
    pub name: String,
    pub is_pub: bool,
    /// `async fn`: calls return `Task<R>` and run on the task pool.
    pub is_async: bool,
    /// Module path where this declaration is written (empty for the crate root).
    pub module_path: Vec<String>,
    pub type_params: Vec<String>,
    pub type_bounds: Vec<Vec<String>>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: Block,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct StructDecl {
    pub name: String,
    pub is_pub: bool,
    /// Module path where this struct is defined (empty for the crate root).
    pub module_path: Vec<String>,
    pub type_params: Vec<String>,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FieldDecl {
    pub name: String,
    pub ty: TypeExpr,
    pub is_pub: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct EnumDecl {
    pub name: String,
    pub is_pub: bool,
    /// Module path where this enum is defined (empty for the crate root).
    pub module_path: Vec<String>,
    pub type_params: Vec<String>,
    pub variants: Vec<EnumVariantDecl>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct EnumVariantDecl {
    pub name: String,
    pub payload: VariantPayloadDecl,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum VariantPayloadDecl {
    Unit,
    Tuple(Vec<TypeExpr>),
    Named(Vec<FieldDecl>),
}

#[derive(Clone, Debug)]
pub struct ImplDecl {
    pub is_pub: bool,
    pub type_params: Vec<String>,
    pub type_bounds: Vec<Vec<String>>,
    pub trait_name: Option<String>,
    pub target: TypeExpr,
    pub methods: Vec<FnDecl>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TraitDecl {
    pub name: String,
    pub is_pub: bool,
    /// Module path where this trait is defined (empty for the crate root).
    pub module_path: Vec<String>,
    pub type_params: Vec<String>,
    pub methods: Vec<TraitMethodDecl>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TraitMethodDecl {
    pub decl: FnDecl,
    pub has_default: bool,
}

#[derive(Clone, Debug)]
pub struct ConstDecl {
    pub name: String,
    pub is_pub: bool,
    pub ty: TypeExpr,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct ExternFnDecl {
    pub name: String,
    pub is_pub: bool,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TypeExpr {
    pub kind: TypeExprKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TypeExprKind {
    Named(String, Vec<TypeExpr>),
    Ref(bool, Box<TypeExpr>),
    Slice(Box<TypeExpr>),
    Array(Box<TypeExpr>, Box<Expr>),
    Ptr(bool, Box<TypeExpr>),
    /// Callable value type: `fn(T, ...) -> R` (also `Fn`, `FnMut`, `FnOnce`).
    Fn { params: Vec<TypeExpr>, ret: Box<TypeExpr> },
}

#[derive(Clone, Debug)]
pub struct ClosureParam {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub id: NodeId,
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    Let { name: String, mutable: bool, ty: Option<TypeExpr>, init: Expr },
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub id: NodeId,
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    Borrow,
    BorrowMut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add, Sub, Mul, Div, Rem,
    BitAnd, BitOr, BitXor, Shl, Shr,
    And, Or,
    Eq, Ne, Lt, Le, Gt, Ge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Assign, AddAssign, SubAssign, MulAssign, DivAssign, RemAssign,
    BitAndAssign, BitOrAssign, BitXorAssign, ShlAssign, ShrAssign,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(i128, Option<String>),
    Float(f64, Option<String>),
    Bool(bool),
    Str(String),
    Var(String),
    Unary { op: UnOp, expr: Box<Expr> },
    Binary { op: BinOp, lhs: Box<Expr>, rhs: Box<Expr> },
    Assign { op: AssignOp, lhs: Box<Expr>, rhs: Box<Expr> },
    Cast { expr: Box<Expr>, ty: TypeExpr },
    Call { name: String, type_args: Vec<TypeExpr>, args: Vec<Expr> },
    CallValue { callee: Box<Expr>, args: Vec<Expr> },
    Closure {
        is_move: bool,
        params: Vec<ClosureParam>,
        ret: Option<TypeExpr>,
        body: Block,
    },
    MethodCall { receiver: Box<Expr>, name: String, type_args: Vec<TypeExpr>, args: Vec<Expr> },
    GpuCall { name: String, type_args: Vec<TypeExpr>, args: Vec<Expr> },
    SchedCall { name: String, type_args: Vec<TypeExpr>, args: Vec<Expr> },
    Field { base: Box<Expr>, name: String },
    Index { base: Box<Expr>, index: Box<Expr> },
    StructLit { name: String, type_args: Vec<TypeExpr>, fields: Vec<(String, Expr)> },
    EnumPath { enum_name: String, type_args: Vec<TypeExpr>, variant: String },
    EnumTupleLit { enum_name: String, type_args: Vec<TypeExpr>, variant: String, args: Vec<Expr> },
    EnumNamedLit { enum_name: String, type_args: Vec<TypeExpr>, variant: String, fields: Vec<(String, Expr)> },
    Match { scrutinee: Box<Expr>, arms: Vec<MatchArm> },
    ArrayLit(Vec<Expr>),
    ArrayRepeat(Box<Expr>, Box<Expr>),
    Block(Block),
    If { cond: Box<Expr>, then_block: Block, else_branch: Option<Box<Expr>> },
    While { cond: Box<Expr>, body: Block },
    For { var: String, start: Box<Expr>, end: Box<Expr>, body: Block },
    Loop { body: Block },
    Unsafe(Block),
    Return(Option<Box<Expr>>),
    Break,
    Continue,
    Spawn(Box<Expr>),
    Try(Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Wildcard { span: Span },
    Binding { name: String, span: Span },
    Bool { value: bool, span: Span },
    Int { value: i128, span: Span },
    Unit { span: Span },
    Path { enum_name: Option<String>, type_args: Vec<TypeExpr>, variant: String, fields: PatternFields, span: Span },
}

#[derive(Clone, Debug)]
pub enum PatternFields {
    Unit,
    Tuple(Vec<Pattern>),
    Named(Vec<(String, Pattern)>),
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Wildcard { span } | Pattern::Binding { span, .. } | Pattern::Bool { span, .. }
            | Pattern::Int { span, .. } | Pattern::Unit { span } | Pattern::Path { span, .. } => *span,
        }
    }
}

impl Expr {
    pub fn new(id: NodeId, kind: ExprKind, span: Span) -> Self {
        Self { id, kind, span }
    }
}
