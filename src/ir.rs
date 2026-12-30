use std::collections::HashMap;

pub type Val = u32;
pub type BlockId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IrTy {
    Unit,
    Bool,
    I32,
    I64,
    F32,
    F64,
    Ptr,
}

impl IrTy {
    pub fn is_int(self) -> bool {
        matches!(self, IrTy::I32 | IrTy::I64)
    }
    pub fn is_float(self) -> bool {
        matches!(self, IrTy::F32 | IrTy::F64)
    }
    pub fn llvm(self) -> &'static str {
        match self {
            IrTy::Unit => "void",
            IrTy::Bool => "i1",
            IrTy::I32 => "i32",
            IrTy::I64 => "i64",
            IrTy::F32 => "float",
            IrTy::F64 => "double",
            IrTy::Ptr => "ptr",
        }
    }
    pub fn bits(self) -> u32 {
        match self {
            IrTy::Unit => 0,
            IrTy::Bool => 1,
            IrTy::I32 | IrTy::F32 => 32,
            IrTy::I64 | IrTy::F64 | IrTy::Ptr => 64,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Const {
    Int(i128),
    Float(f64),
    Bool(bool),
    Null,
    Undef,
    FuncPtr(String),
    GlobalPtr(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Val(Val),
    Const(Const),
}

impl Operand {
    pub fn val(&self) -> Option<Val> {
        match self {
            Operand::Val(v) => Some(*v),
            _ => None,
        }
    }
    pub fn int(v: i128) -> Self {
        Operand::Const(Const::Int(v))
    }
    pub fn is_zero_int(&self) -> bool {
        matches!(self, Operand::Const(Const::Int(0)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BinOp {
    Add, Sub, Mul, DivS, DivU, RemS, RemU,
    And, Or, Xor, Shl, ShrS, ShrU,
    FAdd, FSub, FMul, FDiv, FRem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UnOp {
    Neg,
    FNeg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CmpOp {
    Eq, Ne,
    LtS, LeS, GtS, GeS,
    LtU, LeU, GtU, GeU,
    FLt, FLe, FGt, FGe,
    FEq, FNe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CastOp {
    Trunc,
    ZExt,
    SExt,
    FPToSI,
    FPToUI,
    SIToFP,
    UIToFP,
    FPTrunc,
    FPExt,
}

#[derive(Clone, Debug)]
pub enum Inst {
    Alloca { dst: Val, size: u64, align: u64, scalar: Option<IrTy> },
    Load { dst: Val, ptr: Operand, ty: IrTy },
    Store { ptr: Operand, val: Operand, ty: IrTy },
    Bin { dst: Val, op: BinOp, lhs: Operand, rhs: Operand, ty: IrTy },
    Un { dst: Val, op: UnOp, val: Operand, ty: IrTy },
    Cmp { dst: Val, op: CmpOp, lhs: Operand, rhs: Operand, ty: IrTy },
    Cast { dst: Val, op: CastOp, val: Operand, from: IrTy, to: IrTy },
    BitCast { dst: Val, val: Operand, from: IrTy, to: IrTy },
    Addr { dst: Val, base: Operand, offset: u64 },
    AddrIndex { dst: Val, base: Operand, index: Operand, stride: u64 },
    Call { dst: Option<Val>, callee: String, args: Vec<Operand>, ret: IrTy },
    CallIndirect { dst: Option<Val>, callee: Operand, args: Vec<Operand>, arg_tys: Vec<IrTy>, ret: IrTy },
    Memcpy { dst: Operand, src: Operand, size: u64 },
    Phi { dst: Val, ty: IrTy, incoming: Vec<(Operand, BlockId)> },
}

impl Inst {
    pub fn defined(&self) -> Option<Val> {
        match self {
            Inst::Alloca { dst, .. }
            | Inst::Load { dst, .. }
            | Inst::Bin { dst, .. }
            | Inst::Un { dst, .. }
            | Inst::Cmp { dst, .. }
            | Inst::Cast { dst, .. }
            | Inst::BitCast { dst, .. }
            | Inst::Addr { dst, .. }
            | Inst::AddrIndex { dst, .. }
            | Inst::Phi { dst, .. } => Some(*dst),
            Inst::Call { dst, .. } | Inst::CallIndirect { dst, .. } => *dst,
            Inst::Store { .. } | Inst::Memcpy { .. } => None,
        }
    }

    pub fn is_pure(&self) -> bool {
        matches!(
            self,
            Inst::Bin { .. }
                | Inst::Un { .. }
                | Inst::Cmp { .. }
                | Inst::Cast { .. }
                | Inst::BitCast { .. }
                | Inst::Addr { .. }
                | Inst::AddrIndex { .. }
                | Inst::Phi { .. }
        )
    }

    pub fn is_terminator_side_effect_free(&self) -> bool {
        matches!(self, Inst::Load { .. })
    }

    pub fn for_each_use<F: FnMut(Val)>(&self, mut f: F) {
        let mut op = |o: &Operand| {
            if let Operand::Val(v) = o {
                f(*v);
            }
        };
        match self {
            Inst::Alloca { .. } => {}
            Inst::Load { ptr, .. } => op(ptr),
            Inst::Store { ptr, val, .. } => {
                op(ptr);
                op(val);
            }
            Inst::Bin { lhs, rhs, .. } => {
                op(lhs);
                op(rhs);
            }
            Inst::Un { val, .. } => op(val),
            Inst::Cmp { lhs, rhs, .. } => {
                op(lhs);
                op(rhs);
            }
            Inst::Cast { val, .. } | Inst::BitCast { val, .. } => op(val),
            Inst::Addr { base, .. } => op(base),
            Inst::AddrIndex { base, index, .. } => {
                op(base);
                op(index);
            }
            Inst::Call { args, .. } => {
                for a in args {
                    op(a);
                }
            }
            Inst::CallIndirect { callee, args, .. } => {
                op(callee);
                for a in args {
                    op(a);
                }
            }
            Inst::Memcpy { dst, src, .. } => {
                op(dst);
                op(src);
            }
            Inst::Phi { incoming, .. } => {
                for (o, _) in incoming {
                    op(o);
                }
            }
        }
    }

    pub fn map_uses<F: FnMut(&mut Operand)>(&mut self, mut f: F) {
        let mut m = |o: &mut Operand| f(o);
        match self {
            Inst::Alloca { .. } => {}
            Inst::Load { ptr, .. } => m(ptr),
            Inst::Store { ptr, val, .. } => {
                m(ptr);
                m(val);
            }
            Inst::Bin { lhs, rhs, .. } => {
                m(lhs);
                m(rhs);
            }
            Inst::Un { val, .. } => m(val),
            Inst::Cmp { lhs, rhs, .. } => {
                m(lhs);
                m(rhs);
            }
            Inst::Cast { val, .. } | Inst::BitCast { val, .. } => m(val),
            Inst::Addr { base, .. } => m(base),
            Inst::AddrIndex { base, index, .. } => {
                m(base);
                m(index);
            }
            Inst::Call { args, .. } => {
                for a in args {
                    m(a);
                }
            }
            Inst::CallIndirect { callee, args, .. } => {
                m(callee);
                for a in args {
                    m(a);
                }
            }
            Inst::Memcpy { dst, src, .. } => {
                m(dst);
                m(src);
            }
            Inst::Phi { incoming, .. } => {
                for (o, _) in incoming {
                    m(o);
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum Term {
    Br(BlockId),
    CondBr { cond: Operand, t: BlockId, f: BlockId },
    Return(Option<Operand>),
    Unreachable,
}

impl Term {
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Term::Br(b) => vec![*b],
            Term::CondBr { t, f, .. } => vec![*t, *f],
            Term::Return(_) | Term::Unreachable => vec![],
        }
    }
    pub fn for_each_use<F: FnMut(Val)>(&self, mut f: F) {
        if let Term::CondBr { cond, .. } = self {
            if let Operand::Val(v) = cond {
                f(*v);
            }
        }
        if let Term::Return(Some(Operand::Val(v))) = self {
            f(*v);
        }
    }
    pub fn map_uses<F: FnMut(&mut Operand)>(&mut self, mut f: F) {
        if let Term::CondBr { cond, .. } = self {
            f(cond);
        }
        if let Term::Return(Some(v)) = self {
            f(v);
        }
    }
}

#[derive(Clone, Debug)]
pub struct IrBlock {
    pub id: BlockId,
    pub insts: Vec<Inst>,
    pub term: Term,
}

#[derive(Clone, Debug)]
pub struct IrParam {
    pub name: String,
    pub ty: IrTy,
    pub val: Val,
}

#[derive(Clone, Debug)]
pub struct IrFunction {
    pub name: String,
    pub params: Vec<IrParam>,
    pub ret: IrTy,
    pub blocks: Vec<IrBlock>,
    pub entry: BlockId,
}

#[derive(Clone, Debug)]
pub struct ExternFn {
    pub name: String,
    pub params: Vec<IrTy>,
    pub ret: IrTy,
}

#[derive(Clone, Debug)]
pub struct IrModule {
    pub functions: Vec<IrFunction>,
    pub externs: HashMap<String, ExternFn>,
    pub strings: Vec<Vec<u8>>, // NUL-terminated global string constants
    pub gpu_backend: u32,
    pub gpu_init_data: Option<Vec<u8>>,
    pub gpu_init_binary: bool,
    pub kernel_count: usize,
    pub uses_gpu: bool,
    pub uses_cli_args: bool,
    pub opt_stats: Vec<(String, u64)>,
}

impl IrModule {
    pub fn new() -> Self {
        Self {
            functions: Vec::new(),
            externs: HashMap::new(),
            strings: Vec::new(),
            gpu_backend: 0,
            gpu_init_data: None,
            gpu_init_binary: false,
            kernel_count: 0,
            uses_gpu: false,
            uses_cli_args: false,
            opt_stats: Vec::new(),
        }
    }

    pub fn declare_extern(&mut self, name: &str, params: Vec<IrTy>, ret: IrTy) {
        self.externs.entry(name.to_string()).or_insert_with(|| ExternFn {
            name: name.to_string(),
            params,
            ret,
        });
    }

    pub fn add_string(&mut self, bytes: &[u8]) -> String {
        let mut data = bytes.to_vec();
        data.push(0);
        let idx = self.strings.len();
        self.strings.push(data);
        format!("flux_str_{idx}")
    }
}
