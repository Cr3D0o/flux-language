use std::collections::HashMap;

use crate::ast::*;
use crate::consteval::ConstVal;
use crate::diag::{CompileError, Span};
use crate::ir::{
    BinOp as IrBinOp, BlockId, CastOp, CmpOp, Const, Inst, IrBlock, IrFunction, IrModule, IrParam, IrTy, Operand, Term,
    UnOp as IrUnOp, Val,
};
use crate::layout::{align_of, field_offset, is_aggregate, layout, needs_drop, size_of};
use crate::gpu::GpuProgram;
use crate::sema::*;

#[derive(Clone, Debug)]
pub struct PendingOutline {
    pub name: String,
    pub target_fn: String,
    pub arg_tys: Vec<Ty>,
    pub ret_ty: Ty,
}

#[derive(Clone)]
struct BindingLoc {
    ptr: Val,
    ty: Ty,
    flag: Option<Val>,
    #[allow(dead_code)]
    mutable: bool,
}

#[derive(Clone)]
struct Cleanup {
    ptr: Val,
    ty: Ty,
    flag: Val,
}

#[derive(Clone, Copy)]
enum Owner {
    None,
    Binding(BindingId),
    Flag(Val),
}

#[derive(Clone)]
struct Place {
    ptr: Val,
    ty: Ty,
    owner: Owner,
}

enum Value {
    Unit,
    Scalar(Operand, IrTy),
    Place(Place),
}

enum OutSlot {
    Scalar(Val, IrTy),
    Place(Place),
}

struct LoopCtx {
    break_bb: BlockId,
    continue_bb: BlockId,
    cleanup_depth: usize,
}

struct BlockOutcome {
    value: Option<Value>,
    terminated: bool,
}

pub fn lower_program(checked: &CheckedProgram, gpu: GpuProgram) -> Result<IrModule, CompileError> {
    let mut module = IrModule::new();
    module.gpu_backend = gpu.backend.id();
    module.kernel_count = checked.kernels.len();
    if let Some(artifact) = gpu.artifact {
        module.gpu_init_binary = artifact.is_binary();
        module.gpu_init_data = Some(artifact.bytes());
    }
    module.uses_gpu = checked
        .call_info
        .values()
        .any(|ci| matches!(ci.kind, CallKind::Gpu(_) | CallKind::Sched(_)))
        || checked.kernels.len() > 0;
    module.uses_cli_args = checked
        .call_info
        .values()
        .any(|ci| matches!(ci.kind, CallKind::Builtin(Builtin::Args)));
    let mut outlines: Vec<PendingOutline> = Vec::new();
    let mut helpers: Vec<PendingTypeHelper> = Vec::new();
    for idx in 0..checked.functions.len() {
        if checked.functions[idx].body.is_some() {
            let f = lower_function(checked, idx, &mut module, &mut outlines, &mut helpers)?;
            module.functions.push(f);
        }
    }
    for cid in 0..checked.closures.len() {
        if checked.closures[cid].finalized {
            let f = lower_closure_function(checked, cid, &mut module, &mut outlines, &mut helpers)?;
            module.functions.push(f);
            let d = lower_closure_drop(checked, cid, &mut module)?;
            module.functions.push(d);
        }
    }
    let mut cursor = 0usize;
    while cursor < outlines.len() {
        let spec = outlines[cursor].clone();
        cursor += 1;
        let f = lower_outline(checked, &spec, &mut module, &mut outlines, &mut helpers)?;
        module.functions.push(f);
        if spec.arg_tys.iter().any(|t| needs_drop(t, &checked.structs, &checked.enums)) {
            let name = format!("{}__drop_args", spec.name);
            let d = lower_outline_drop_args(checked, &spec, &mut module, &name)?;
            module.functions.push(d);
        }
        if needs_drop(&spec.ret_ty, &checked.structs, &checked.enums) {
            let name = format!("{}__drop_result", spec.name);
            let d = lower_outline_drop_result(checked, &spec, &mut module, &name)?;
            module.functions.push(d);
        }
    }
    let mut hi = 0usize;
    while hi < helpers.len() {
        let h = helpers[hi].clone();
        hi += 1;
        let mut dummy_outlines = Vec::new();
        let mut dummy_helpers = Vec::new();
        let mut fl = FnLower::new(checked, &mut module, &mut dummy_outlines, &mut dummy_helpers, h.name.clone(), Ty::Unit, false);
        fl.cleanup_scopes.push(Vec::new());
        let mut params = Vec::new();
        if h.clone {
            let dst = fl.fresh();
            let src = fl.fresh();
            params.push(IrParam { name: "dst".into(), ty: IrTy::Ptr, val: dst });
            params.push(IrParam { name: "src".into(), ty: IrTy::Ptr, val: src });
            fl.emit_clone_value(dst, src, &h.ty);
        } else {
            let ptr = fl.fresh();
            params.push(IrParam { name: "value".into(), ty: IrTy::Ptr, val: ptr });
            fl.emit_drop_value(ptr, &h.ty);
        }
        if fl.cur.is_some() {
            fl.terminate(Term::Return(None));
        }
        let mut f = fl.finish();
        f.params = params;
        f.ret = IrTy::Unit;
        module.functions.push(f);
    }
    Ok(module)
}

fn ir_scalar_ty(ty: &Ty) -> Option<IrTy> {
    Some(match ty {
        Ty::Bool => IrTy::Bool,
        Ty::I32 => IrTy::I32,
        Ty::I64 | Ty::U64 | Ty::Usize => IrTy::I64,
        Ty::F32 => IrTy::F32,
        Ty::F64 => IrTy::F64,
        Ty::Ref(_, _) | Ty::Ptr(_, _) => IrTy::Ptr,
        _ => return None,
    })
}

fn scalar_size_align(ty: &Ty) -> (u64, u64) {
    match ty {
        Ty::Bool => (1, 1),
        Ty::I32 | Ty::F32 => (4, 4),
        Ty::I64 | Ty::U64 | Ty::Usize | Ty::F64 | Ty::Ref(_, _) | Ty::Ptr(_, _) => (8, 8),
        _ => (8, 8),
    }
}

#[derive(Clone)]
struct PendingTypeHelper {
    name: String,
    ty: Ty,
    clone: bool,
}

struct FnLower<'a> {
    checked: &'a CheckedProgram,
    module: &'a mut IrModule,
    outlines: &'a mut Vec<PendingOutline>,
    helpers: &'a mut Vec<PendingTypeHelper>,
    name: String,
    ret_ty: Ty,
    sret: Option<Val>,
    is_main: bool,
    next_val: Val,
    blocks: Vec<IrBlock>,
    cur: Option<BlockId>,
    allocas: Vec<Inst>,
    flag_slots: Vec<Val>,
    cleanup_scopes: Vec<Vec<Cleanup>>,
    binding_locs: HashMap<BindingId, BindingLoc>,
    loop_stack: Vec<LoopCtx>,
}

impl<'a> FnLower<'a> {
    fn new(checked: &'a CheckedProgram, module: &'a mut IrModule, outlines: &'a mut Vec<PendingOutline>, helpers: &'a mut Vec<PendingTypeHelper>, name: String, ret_ty: Ty, is_main: bool) -> Self {
        let blocks = vec![IrBlock { id: 0, insts: Vec::new(), term: Term::Unreachable }];
        Self {
            checked,
            module,
            outlines,
            helpers,
            name,
            ret_ty,
            sret: None,
            is_main,
            next_val: 0,
            blocks,
            cur: Some(0),
            allocas: Vec::new(),
            flag_slots: Vec::new(),
            cleanup_scopes: Vec::new(),
            binding_locs: HashMap::new(),
            loop_stack: Vec::new(),
        }
    }

    fn fresh(&mut self) -> Val {
        let v = self.next_val;
        self.next_val += 1;
        v
    }

    fn new_block(&mut self) -> BlockId {
        let id = self.blocks.len() as BlockId;
        self.blocks.push(IrBlock { id, insts: Vec::new(), term: Term::Unreachable });
        id
    }

    fn switch(&mut self, bb: BlockId) {
        self.cur = Some(bb);
    }

    fn emit(&mut self, inst: Inst) {
        if let Some(b) = self.cur {
            self.blocks[b as usize].insts.push(inst);
        }
    }

    fn terminate(&mut self, term: Term) {
        if let Some(b) = self.cur.take() {
            self.blocks[b as usize].term = term;
        }
    }

    fn new_alloca(&mut self, size: u64, align: u64, scalar: Option<IrTy>) -> Val {
        let dst = self.fresh();
        let (s, a) = if scalar.is_some() { (size.max(1), align.max(1)) } else { (size.max(1), align.max(1)) };
        self.allocas.push(Inst::Alloca { dst, size: s, align: a, scalar });
        dst
    }

    fn new_flag(&mut self, initial: i64) -> Val {
        let slot = self.new_alloca(8, 8, Some(IrTy::I64));
        // Zero the flag at function entry so cleanup entries registered in one
        // branch never read an uninitialized flag on another path. The store
        // here keeps the existing initialization point (important in loops).
        self.flag_slots.push(slot);
        self.store(Operand::Val(slot), Operand::int(initial as i128), IrTy::I64);
        slot
    }

    fn load(&mut self, ptr: Operand, ty: IrTy) -> Val {
        let dst = self.fresh();
        self.emit(Inst::Load { dst, ptr, ty });
        dst
    }

    fn store(&mut self, ptr: Operand, val: Operand, ty: IrTy) {
        self.emit(Inst::Store { ptr, val, ty });
    }

    fn load_i64(&mut self, ptr: Val, offset: u64) -> Val {
        let p = self.addr(ptr, offset);
        self.load(Operand::Val(p), IrTy::I64)
    }

    fn store_i64(&mut self, ptr: Val, offset: u64, val: Operand) {
        let p = self.addr(ptr, offset);
        self.store(Operand::Val(p), val, IrTy::I64);
    }

    fn addr(&mut self, base: Val, offset: u64) -> Val {
        if offset == 0 {
            return base;
        }
        let dst = self.fresh();
        self.emit(Inst::Addr { dst, base: Operand::Val(base), offset });
        dst
    }

    fn addr_index(&mut self, base: Operand, index: Operand, stride: u64) -> Val {
        let dst = self.fresh();
        self.emit(Inst::AddrIndex { dst, base, index, stride });
        dst
    }

    fn bin(&mut self, op: IrBinOp, lhs: Operand, rhs: Operand, ty: IrTy) -> Operand {
        let dst = self.fresh();
        self.emit(Inst::Bin { dst, op, lhs, rhs, ty });
        Operand::Val(dst)
    }

    fn un(&mut self, op: IrUnOp, val: Operand, ty: IrTy) -> Operand {
        let dst = self.fresh();
        self.emit(Inst::Un { dst, op, val, ty });
        Operand::Val(dst)
    }

    fn cmp(&mut self, op: CmpOp, lhs: Operand, rhs: Operand, ty: IrTy) -> Operand {
        let dst = self.fresh();
        self.emit(Inst::Cmp { dst, op, lhs, rhs, ty });
        Operand::Val(dst)
    }

    fn cast(&mut self, op: CastOp, val: Operand, from: IrTy, to: IrTy) -> Operand {
        let dst = self.fresh();
        self.emit(Inst::Cast { dst, op, val, from, to });
        Operand::Val(dst)
    }

    fn bitcast(&mut self, val: Operand, from: IrTy, to: IrTy) -> Operand {
        let dst = self.fresh();
        self.emit(Inst::BitCast { dst, val, from, to });
        Operand::Val(dst)
    }

    fn memcpy(&mut self, dst: Val, src: Val, size: u64) {
        if size > 0 {
            self.emit(Inst::Memcpy { dst: Operand::Val(dst), src: Operand::Val(src), size });
        }
    }

    fn extern_call(&mut self, name: &str, params: Vec<IrTy>, sig_ret: IrTy, args: Vec<Operand>, ret: IrTy) -> Option<Val> {
        self.module.declare_extern(name, params, sig_ret);
        let dst = if ret == IrTy::Unit { None } else { Some(self.fresh()) };
        self.emit(Inst::Call { dst, callee: name.to_string(), args, ret });
        dst
    }

    fn decl_runtime(&mut self, name: &str, params: Vec<IrTy>, ret: IrTy) {
        self.module.declare_extern(name, params, ret);
    }

    fn as_scalar(v: Value) -> Result<(Operand, IrTy), CompileError> {
        match v {
            Value::Scalar(op, ty) => Ok((op, ty)),
            _ => Err(CompileError::new("internal lowering error: expected a scalar value", Span::default())),
        }
    }

    fn as_place(v: Value) -> Result<Place, CompileError> {
        match v {
            Value::Place(p) => Ok(p),
            _ => Err(CompileError::new("internal lowering error: expected an aggregate value in memory", Span::default())),
        }
    }

    fn alloc_scalar_slot(&mut self, ty: &Ty) -> Val {
        let (sz, al) = scalar_size_align(ty);
        let irty = ir_scalar_ty(ty).unwrap_or(IrTy::I64);
        self.new_alloca(sz, al, Some(irty))
    }

    // ------------------------------------------------------------- allocation

    fn make_temp(&mut self, ty: &Ty) -> Place {
        let (sz, al) = if is_aggregate(ty) {
            (size_of(ty, &self.checked.structs, &self.checked.enums), align_of(ty, &self.checked.structs, &self.checked.enums))
        } else {
            scalar_size_align(ty)
        };
        let ptr = self.new_alloca(sz.max(1), al.max(1), None);
        if needs_drop(ty, &self.checked.structs, &self.checked.enums) {
            let flag = self.new_flag(1);
            self.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr, ty: ty.clone(), flag });
            Place { ptr, ty: ty.clone(), owner: Owner::Flag(flag) }
        } else {
            Place { ptr, ty: ty.clone(), owner: Owner::None }
        }
    }

    fn make_temp_with_zero_flag(&mut self, ty: &Ty) -> (Val, Option<Val>) {
        let (sz, al) = (size_of(ty, &self.checked.structs, &self.checked.enums), align_of(ty, &self.checked.structs, &self.checked.enums));
        let ptr = self.new_alloca(sz.max(1), al.max(1), None);
        let flag = if needs_drop(ty, &self.checked.structs, &self.checked.enums) { Some(self.new_flag(0)) } else { None };
        (ptr, flag)
    }

    fn register_escaped_temp(&mut self, ptr: Val, ty: &Ty) -> Place {
        if needs_drop(ty, &self.checked.structs, &self.checked.enums) {
            let flag = self.new_flag(1);
            self.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr, ty: ty.clone(), flag });
            Place { ptr, ty: ty.clone(), owner: Owner::Flag(flag) }
        } else {
            Place { ptr, ty: ty.clone(), owner: Owner::None }
        }
    }

    fn kill_place(&mut self, p: &Place) {
        match p.owner {
            Owner::Binding(bid) => {
                if let Some(flag) = self.binding_locs.get(&bid).and_then(|l| l.flag) {
                    self.store(Operand::Val(flag), Operand::int(0), IrTy::I64);
                }
            }
            Owner::Flag(flag) => {
                self.store(Operand::Val(flag), Operand::int(0), IrTy::I64);
            }
            Owner::None => {}
        }
    }

    fn mark_owner_alive(&mut self, p: &Place) {
        match p.owner {
            Owner::Binding(bid) => {
                if let Some(flag) = self.binding_locs.get(&bid).and_then(|l| l.flag) {
                    self.store(Operand::Val(flag), Operand::int(1), IrTy::I64);
                }
            }
            Owner::Flag(flag) => {
                self.store(Operand::Val(flag), Operand::int(1), IrTy::I64);
            }
            Owner::None => {}
        }
    }

    // --------------------------------------------------------------- cleanup

    fn finish_scope(&mut self) {
        if let Some(entries) = self.cleanup_scopes.pop() {
            self.emit_cleanup_entries(entries);
        }
    }

    fn emit_cleanup_until(&mut self, min_depth: usize) {
        if self.cur.is_none() {
            return;
        }
        let mut all: Vec<Cleanup> = Vec::new();
        for sc in self.cleanup_scopes.iter().skip(min_depth).rev() {
            for c in sc.iter().rev() {
                all.push(c.clone());
            }
        }
        self.emit_cleanup_entries(all);
    }

    fn emit_cleanup_entries(&mut self, entries: Vec<Cleanup>) {
        for c in entries {
            if self.cur.is_none() {
                return;
            }
            let flagv = self.load(Operand::Val(c.flag), IrTy::I64);
            let cond = self.cmp(CmpOp::Ne, Operand::Val(flagv), Operand::int(0), IrTy::I64);
            let drop_bb = self.new_block();
            let cont_bb = self.new_block();
            self.terminate(Term::CondBr { cond, t: drop_bb, f: cont_bb });
            self.switch(drop_bb);
            self.emit_drop_value(c.ptr, &c.ty);
            if self.cur.is_some() {
                self.terminate(Term::Br(cont_bb));
            }
            self.switch(cont_bb);
        }
    }

    fn request_type_helper(&mut self, ty: &Ty, clone: bool) -> String {
        let name = format!("__flux_type_{}_{}", if clone { "clone" } else { "drop" }, mangle_ty(ty));
        if !self.helpers.iter().any(|h| h.name == name) {
            self.helpers.push(PendingTypeHelper { name: name.clone(), ty: ty.clone(), clone });
        }
        name
    }

    fn type_drop_callback(&mut self, ty: &Ty) -> Operand {
        if needs_drop(ty, &self.checked.structs, &self.checked.enums) {
            let name = self.request_type_helper(ty, false);
            Operand::Const(Const::FuncPtr(name))
        } else {
            Operand::Const(Const::Null)
        }
    }

    fn type_clone_callback(&mut self, ty: &Ty) -> Operand {
        if !is_copy_ty(ty, &self.checked.structs, &self.checked.enums) {
            let name = self.request_type_helper(ty, true);
            Operand::Const(Const::FuncPtr(name))
        } else {
            Operand::Const(Const::Null)
        }
    }

    fn emit_clone_value(&mut self, dst: Val, src: Val, ty: &Ty) {
        let sz = size_of(ty, &self.checked.structs, &self.checked.enums);
        if is_copy_ty(ty, &self.checked.structs, &self.checked.enums) {
            self.memcpy(dst, src, sz);
            return;
        }
        match ty {
            Ty::String => {
                let ptr = self.load(Operand::Val(src), IrTy::Ptr);
                let len = self.load_i64(src, 8);
                self.extern_call(
                    "__flux_string_from",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(ptr), Operand::Val(len), Operand::Val(dst)],
                    IrTy::Unit,
                );
            }
            Ty::Bytes => {
                self.extern_call(
                    "__flux_bytes_clone",
                    vec![IrTy::Ptr, IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(dst), Operand::Val(src)],
                    IrTy::Unit,
                );
            }
            Ty::Vec(elem) => {
                let elem = (**elem).clone();
                let sp = self.load(Operand::Val(src), IrTy::Ptr);
                let len = self.load_i64(src, 8);
                let esz = size_of(&elem, &self.checked.structs, &self.checked.enums);
                let eal = align_of(&elem, &self.checked.structs, &self.checked.enums);
                let dp = self.extern_call(
                    "__flux_vec_alloc",
                    vec![IrTy::I64, IrTy::I64, IrTy::I64],
                    IrTy::Ptr,
                    vec![Operand::Val(len), Operand::int(esz as i128), Operand::int(eal as i128)],
                    IrTy::Ptr,
                ).unwrap();
                let idx_slot = self.new_alloca(8, 8, Some(IrTy::I64));
                self.store(Operand::Val(idx_slot), Operand::int(0), IrTy::I64);
                let cond_bb = self.new_block();
                let body_bb = self.new_block();
                let exit_bb = self.new_block();
                self.terminate(Term::Br(cond_bb));
                self.switch(cond_bb);
                let iv = self.load(Operand::Val(idx_slot), IrTy::I64);
                let c = self.cmp(CmpOp::LtU, Operand::Val(iv), Operand::Val(len), IrTy::I64);
                self.terminate(Term::CondBr { cond: c, t: body_bb, f: exit_bb });
                self.switch(body_bb);
                let iv2 = self.load(Operand::Val(idx_slot), IrTy::I64);
                let sp_elem = self.addr_index(Operand::Val(sp), Operand::Val(iv2), esz);
                let dp_elem = self.addr_index(Operand::Val(dp), Operand::Val(iv2), esz);
                self.emit_clone_value(dp_elem, sp_elem, &elem);
                if self.cur.is_some() {
                    let iv3 = self.load(Operand::Val(idx_slot), IrTy::I64);
                    let next = self.bin(IrBinOp::Add, Operand::Val(iv3), Operand::int(1), IrTy::I64);
                    self.store(Operand::Val(idx_slot), next, IrTy::I64);
                    self.terminate(Term::Br(cond_bb));
                }
                self.switch(exit_bb);
                self.store(Operand::Val(dst), Operand::Val(dp), IrTy::Ptr);
                self.store_i64(dst, 8, Operand::Val(len));
                self.store_i64(dst, 16, Operand::Val(len));
            }
            Ty::Array(elem, n) => {
                let elem = (**elem).clone();
                if *n > 0 {
                    let esz = size_of(&elem, &self.checked.structs, &self.checked.enums);
                    let idx_slot = self.new_alloca(8, 8, Some(IrTy::I64));
                    self.store(Operand::Val(idx_slot), Operand::int(0), IrTy::I64);
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let exit_bb = self.new_block();
                    self.terminate(Term::Br(cond_bb));
                    self.switch(cond_bb);
                    let iv = self.load(Operand::Val(idx_slot), IrTy::I64);
                    let c = self.cmp(CmpOp::LtU, Operand::Val(iv), Operand::int(*n as i128), IrTy::I64);
                    self.terminate(Term::CondBr { cond: c, t: body_bb, f: exit_bb });
                    self.switch(body_bb);
                    let iv2 = self.load(Operand::Val(idx_slot), IrTy::I64);
                    let sp_elem = self.addr_index(Operand::Val(src), Operand::Val(iv2), esz);
                    let dp_elem = self.addr_index(Operand::Val(dst), Operand::Val(iv2), esz);
                    self.emit_clone_value(dp_elem, sp_elem, &elem);
                    if self.cur.is_some() {
                        let iv3 = self.load(Operand::Val(idx_slot), IrTy::I64);
                        let next = self.bin(IrBinOp::Add, Operand::Val(iv3), Operand::int(1), IrTy::I64);
                        self.store(Operand::Val(idx_slot), next, IrTy::I64);
                        self.terminate(Term::Br(cond_bb));
                    }
                    self.switch(exit_bb);
                }
            }
            Ty::Struct(id) => {
                let inst = self.checked.structs[*id as usize].clone();
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                for (i, (_, fty)) in inst.fields.iter().enumerate() {
                    let off = lay.fields[i];
                    let d = self.addr(dst, off);
                    let s = self.addr(src, off);
                    if is_copy_ty(fty, &self.checked.structs, &self.checked.enums) {
                        let fsz = size_of(fty, &self.checked.structs, &self.checked.enums);
                        self.memcpy(d, s, fsz);
                    } else {
                        self.emit_clone_value(d, s, fty);
                    }
                }
            }
            Ty::Enum(id) => {
                let inst = self.checked.enums[*id as usize].clone();
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                let tag = self.load(Operand::Val(src), IrTy::I32);
                self.store(Operand::Val(dst), Operand::Val(tag), IrTy::I32);
                let cont_bb = self.new_block();
                for (vi, v) in inst.variants.iter().enumerate() {
                    if v.fields.is_empty() || self.cur.is_none() {
                        continue;
                    }
                    let eq = self.cmp(CmpOp::Eq, Operand::Val(tag), Operand::int(vi as i128), IrTy::I32);
                    let v_bb = self.new_block();
                    let next_bb = self.new_block();
                    self.terminate(Term::CondBr { cond: eq, t: v_bb, f: next_bb });
                    self.switch(v_bb);
                    for (fi, (_, fty)) in v.fields.iter().enumerate() {
                        let off = lay.variant_fields[vi][fi];
                        let d = self.addr(dst, off);
                        let s = self.addr(src, off);
                        if is_copy_ty(fty, &self.checked.structs, &self.checked.enums) {
                            let fsz = size_of(fty, &self.checked.structs, &self.checked.enums);
                            self.memcpy(d, s, fsz);
                        } else {
                            self.emit_clone_value(d, s, fty);
                        }
                        if self.cur.is_none() {
                            break;
                        }
                    }
                    if self.cur.is_some() {
                        self.terminate(Term::Br(cont_bb));
                    }
                    self.switch(next_bb);
                }
                if self.cur.is_some() {
                    self.terminate(Term::Br(cont_bb));
                }
                self.switch(cont_bb);
            }
            _ => {
                self.memcpy(dst, src, sz);
            }
        }
    }

    fn emit_drop_value(&mut self, ptr: Val, ty: &Ty) {
        match ty {
            Ty::String => {
                self.extern_call("__flux_string_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(ptr)], IrTy::Unit);
            }
            Ty::GpuBuf(_) => {
                let handle = self.load(Operand::Val(ptr), IrTy::I64);
                self.extern_call("__flux_gpu_free", vec![IrTy::I64], IrTy::Unit, vec![Operand::Val(handle)], IrTy::Unit);
            }
            Ty::Task(_) => {
                let handle = self.load(Operand::Val(ptr), IrTy::Ptr);
                self.extern_call("__flux_task_drop", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(handle)], IrTy::Unit);
                self.store(Operand::Val(ptr), Operand::Const(Const::Null), IrTy::Ptr);
            }
            Ty::Bytes => {
                self.extern_call("__flux_bytes_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(ptr)], IrTy::Unit);
            }
            Ty::HashMap(_, _) | Ty::HashSet(_) => {
                let handle = self.load(Operand::Val(ptr), IrTy::Ptr);
                self.extern_call("__flux_hashmap_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(handle)], IrTy::Unit);
            }
            Ty::Deque(elem) => {
                let data = self.load(Operand::Val(ptr), IrTy::Ptr);
                if needs_drop(elem, &self.checked.structs, &self.checked.enums) {
                    let head = self.load_i64(ptr, 8);
                    let len = self.load_i64(ptr, 16);
                    let cap = self.load_i64(ptr, 24);
                    let esz = self.load_i64(ptr, 32);
                    let p40 = self.addr(ptr, 40);
                    let drop = self.load(Operand::Val(p40), IrTy::Ptr);
                    self.extern_call(
                        "__flux_deque_drop_elements",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::Ptr],
                        IrTy::Unit,
                        vec![Operand::Val(data), Operand::Val(head), Operand::Val(len), Operand::Val(cap), Operand::Val(esz), Operand::Val(drop)],
                        IrTy::Unit,
                    );
                }
                self.extern_call("__flux_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(data)], IrTy::Unit);
                self.store(Operand::Val(ptr), Operand::Const(Const::Null), IrTy::Ptr);
                self.store_i64(ptr, 8, Operand::int(0));
                self.store_i64(ptr, 16, Operand::int(0));
                self.store_i64(ptr, 24, Operand::int(0));
                self.store_i64(ptr, 32, Operand::int(0));
                let p40 = self.addr(ptr, 40);
                self.store(Operand::Val(p40), Operand::Const(Const::Null), IrTy::Ptr);
                let p48 = self.addr(ptr, 48);
                self.store(Operand::Val(p48), Operand::Const(Const::Null), IrTy::Ptr);
            }
            Ty::Queue(_) => {
                let handle = self.load(Operand::Val(ptr), IrTy::Ptr);
                self.extern_call("__flux_deque_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(handle)], IrTy::Unit);
            }
            Ty::PriorityQueue(_) => {
                let handle = self.load(Operand::Val(ptr), IrTy::Ptr);
                self.extern_call("__flux_pq_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(handle)], IrTy::Unit);
            }
            Ty::LinkedList(_) => {
                let handle = self.load(Operand::Val(ptr), IrTy::Ptr);
                self.extern_call("__flux_linked_list_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(handle)], IrTy::Unit);
            }
            Ty::Vec(elem) => {
                let data = self.load(Operand::Val(ptr), IrTy::Ptr);
                if needs_drop(elem, &self.checked.structs, &self.checked.enums) {
                    let len = self.load_i64(ptr, 8);
                    let (esize, _) = (size_of(elem, &self.checked.structs, &self.checked.enums), align_of(elem, &self.checked.structs, &self.checked.enums));
                    let idx_slot = self.new_alloca(8, 8, Some(IrTy::I64));
                    self.store(Operand::Val(idx_slot), Operand::int(0), IrTy::I64);
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let exit_bb = self.new_block();
                    self.terminate(Term::Br(cond_bb));
                    self.switch(cond_bb);
                    let iv = self.load(Operand::Val(idx_slot), IrTy::I64);
                    let c = self.cmp(CmpOp::LtU, Operand::Val(iv), Operand::Val(len), IrTy::I64);
                    self.terminate(Term::CondBr { cond: c, t: body_bb, f: exit_bb });
                    self.switch(body_bb);
                    let iv2 = self.load(Operand::Val(idx_slot), IrTy::I64);
                    let eptr = self.addr_index(Operand::Val(data), Operand::Val(iv2), esize);
                    self.emit_drop_value(eptr, elem);
                    if self.cur.is_some() {
                        let iv3 = self.load(Operand::Val(idx_slot), IrTy::I64);
                        let next = self.bin(IrBinOp::Add, Operand::Val(iv3), Operand::int(1), IrTy::I64);
                        self.store(Operand::Val(idx_slot), next, IrTy::I64);
                        self.terminate(Term::Br(cond_bb));
                    }
                    self.switch(exit_bb);
                }
                // Free the data pointer directly; keeping the Vec struct out of
                // runtime calls lets LLVM scalarize its ptr/len/cap fields.
                self.extern_call("__flux_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(data)], IrTy::Unit);
                // Clear the fields after freeing, matching the old runtime
                // helper's defensive behavior if cleanup ever runs twice.
                self.store(Operand::Val(ptr), Operand::Const(Const::Null), IrTy::Ptr);
                self.store_i64(ptr, 8, Operand::int(0));
                self.store_i64(ptr, 16, Operand::int(0));
            }
            Ty::Fn(_, _) | Ty::Closure(_) => {
                let envp = self.addr(ptr, 8);
                let env = self.load(Operand::Val(envp), IrTy::Ptr);
                let not_null = self.cmp(CmpOp::Ne, Operand::Val(env), Operand::Const(Const::Null), IrTy::Ptr);
                let drop_bb = self.new_block();
                let cont_bb = self.new_block();
                self.terminate(Term::CondBr { cond: not_null, t: drop_bb, f: cont_bb });
                self.switch(drop_bb);
                let dropfn = self.load(Operand::Val(env), IrTy::Ptr);
                self.emit(Inst::CallIndirect {
                    dst: None,
                    callee: Operand::Val(dropfn),
                    args: vec![Operand::Val(env)],
                    arg_tys: vec![IrTy::Ptr],
                    ret: IrTy::Unit,
                });
                self.store(Operand::Val(envp), Operand::Const(Const::Null), IrTy::Ptr);
                if self.cur.is_some() {
                    self.terminate(Term::Br(cont_bb));
                }
                self.switch(cont_bb);
            }
            Ty::Array(elem, n) => {
                if *n > 0 && needs_drop(elem, &self.checked.structs, &self.checked.enums) {
                    let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                    let idx_slot = self.new_alloca(8, 8, Some(IrTy::I64));
                    self.store(Operand::Val(idx_slot), Operand::int(0), IrTy::I64);
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let exit_bb = self.new_block();
                    self.terminate(Term::Br(cond_bb));
                    self.switch(cond_bb);
                    let iv = self.load(Operand::Val(idx_slot), IrTy::I64);
                    let c = self.cmp(CmpOp::LtU, Operand::Val(iv), Operand::int(*n as i128), IrTy::I64);
                    self.terminate(Term::CondBr { cond: c, t: body_bb, f: exit_bb });
                    self.switch(body_bb);
                    let iv2 = self.load(Operand::Val(idx_slot), IrTy::I64);
                    let eptr = self.addr_index(Operand::Val(ptr), Operand::Val(iv2), esz);
                    self.emit_drop_value(eptr, elem);
                    if self.cur.is_some() {
                        let iv3 = self.load(Operand::Val(idx_slot), IrTy::I64);
                        let next = self.bin(IrBinOp::Add, Operand::Val(iv3), Operand::int(1), IrTy::I64);
                        self.store(Operand::Val(idx_slot), next, IrTy::I64);
                        self.terminate(Term::Br(cond_bb));
                    }
                    self.switch(exit_bb);
                }
            }
            Ty::Struct(id) => {
                let inst = &self.checked.structs[*id as usize];
                let fields = inst.fields.clone();
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                for (i, (_, fty)) in fields.iter().enumerate() {
                    if needs_drop(fty, &self.checked.structs, &self.checked.enums) {
                        let off = lay.fields[i];
                        let fp = self.addr(ptr, off);
                        self.emit_drop_value(fp, fty);
                    }
                }
            }
            Ty::Enum(id) => {
                let inst = self.checked.enums[*id as usize].clone();
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                let tag = self.load(Operand::Val(ptr), IrTy::I32);
                let cont_bb = self.new_block();
                for (vi, v) in inst.variants.iter().enumerate() {
                    let any_drop = v.fields.iter().any(|(_, t)| needs_drop(t, &self.checked.structs, &self.checked.enums));
                    if !any_drop || self.cur.is_none() {
                        continue;
                    }
                    let eq = self.cmp(CmpOp::Eq, Operand::Val(tag), Operand::int(vi as i128), IrTy::I32);
                    let v_bb = self.new_block();
                    let next_bb = self.new_block();
                    self.terminate(Term::CondBr { cond: eq, t: v_bb, f: next_bb });
                    self.switch(v_bb);
                    for (fi, (_, fty)) in v.fields.iter().enumerate() {
                        if needs_drop(fty, &self.checked.structs, &self.checked.enums) {
                            let off = lay.variant_fields[vi][fi];
                            let fp = self.addr(ptr, off);
                            self.emit_drop_value(fp, fty);
                            if self.cur.is_none() {
                                break;
                            }
                        }
                    }
                    if self.cur.is_some() {
                        self.terminate(Term::Br(cont_bb));
                    }
                    self.switch(next_bb);
                }
                if self.cur.is_some() {
                    self.terminate(Term::Br(cont_bb));
                }
                self.switch(cont_bb);
            }
            _ => {}
        }
    }

    // --------------------------------------------------------------- returns

    fn lower_return(&mut self, value: Option<&Expr>) -> Result<Value, CompileError> {
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        match self.ret_ty.clone() {
            Ty::Unit => {
                if let Some(e) = value {
                    self.lower_value(e)?;
                    if self.cur.is_none() {
                        return Ok(Value::Unit);
                    }
                }
                self.emit_cleanup_until(0);
                self.terminate(Term::Return(None));
            }
            ref rt if is_aggregate(rt) => {
                let Some(e) = value else {
                    return Err(CompileError::new("missing return value", Span::default()));
                };
                let v = self.lower_value(e)?;
                if self.cur.is_none() {
                    return Ok(Value::Unit);
                }
                let p = Self::as_place(v)?;
                let sret = self.sret.unwrap();
                let size = size_of(&self.ret_ty, &self.checked.structs, &self.checked.enums);
                self.memcpy(sret, p.ptr, size);
                self.kill_place(&p);
                self.emit_cleanup_until(0);
                self.terminate(Term::Return(None));
            }
            _ => {
                let Some(e) = value else {
                    return Err(CompileError::new("missing return value", Span::default()));
                };
                let v = self.lower_value(e)?;
                if self.cur.is_none() {
                    return Ok(Value::Unit);
                }
                let (op, _) = Self::as_scalar(v)?;
                self.emit_cleanup_until(0);
                self.terminate(Term::Return(Some(op)));
            }
        }
        Ok(Value::Unit)
    }

    fn finish(mut self) -> IrFunction {
        let allocas = std::mem::take(&mut self.allocas);
        let n_allocas = allocas.len();
        self.blocks[0].insts.splice(0..0, allocas);
        let zero_inits: Vec<Inst> = self
            .flag_slots
            .iter()
            .map(|&slot| Inst::Store {
                ptr: Operand::Val(slot),
                val: Operand::int(0),
                ty: IrTy::I64,
            })
            .collect();
        self.blocks[0].insts.splice(n_allocas..n_allocas, zero_inits);
        IrFunction { name: self.name, params: Vec::new(), ret: IrTy::Unit, blocks: self.blocks, entry: 0 }
    }

    // ----------------------------------------------------------- statements

    fn lower_stmt(&mut self, stmt: &Stmt) -> Result<(), CompileError> {
        if self.cur.is_none() {
            return Ok(());
        }
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                let ty = self.checked.expr_ty[&init.id].clone();
                let v = self.lower_value(init)?;
                if self.cur.is_none() {
                    return Ok(());
                }
                let bid = *self.checked.let_binding.get(&stmt.id).ok_or_else(|| CompileError::new("internal error: missing let binding", stmt.span))?;
                match (&v, is_aggregate(&ty)) {
                    (Value::Place(p), true) => {
                        let (sz, al) = (size_of(&ty, &self.checked.structs, &self.checked.enums), align_of(&ty, &self.checked.structs, &self.checked.enums));
                        let slot = self.new_alloca(sz.max(1), al.max(1), None);
                        self.memcpy(slot, p.ptr, sz);
                        self.kill_place(p);
                        let flag = if needs_drop(&ty, &self.checked.structs, &self.checked.enums) {
                            let fl = self.new_flag(1);
                            self.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr: slot, ty: ty.clone(), flag: fl });
                            Some(fl)
                        } else {
                            None
                        };
                        self.binding_locs.insert(bid, BindingLoc { ptr: slot, ty: ty.clone(), flag, mutable: true });
                    }
                    (Value::Scalar(op, irty), false) => {
                        let slot = self.alloc_scalar_slot(&ty);
                        self.store(Operand::Val(slot), op.clone(), *irty);
                        self.binding_locs.insert(bid, BindingLoc { ptr: slot, ty: ty.clone(), flag: None, mutable: true });
                    }
                    _ => {
                        return Err(CompileError::new("internal lowering error: initializer does not match binding type", init.span));
                    }
                }
            }
            StmtKind::Expr(e) => {
                self.lower_value(e)?;
            }
        }
        Ok(())
    }

    fn lower_block_value(&mut self, block: &Block) -> Result<BlockOutcome, CompileError> {
        if self.cur.is_none() {
            return Ok(BlockOutcome { value: None, terminated: true });
        }
        self.cleanup_scopes.push(Vec::new());
        for stmt in &block.stmts {
            if self.cur.is_none() {
                break;
            }
            self.lower_stmt(stmt)?;
        }
        if self.cur.is_none() {
            self.cleanup_scopes.pop();
            return Ok(BlockOutcome { value: None, terminated: true });
        }
        let tail = match &block.tail {
            Some(t) => Some(self.lower_value(t)?),
            None => None,
        };
        if self.cur.is_none() {
            self.cleanup_scopes.pop();
            return Ok(BlockOutcome { value: None, terminated: true });
        }
        let val = tail.unwrap_or(Value::Unit);
        let ty = self.value_ty(&val);
        if let Value::Place(p) = &val {
            if is_aggregate(&p.ty) && !is_copy_ty(&p.ty, &self.checked.structs, &self.checked.enums) && needs_drop(&p.ty, &self.checked.structs, &self.checked.enums) {
                // Escape the owned result to the outer scope before inner
                // cleanup runs. The inner owner is killed so it will not be
                // dropped twice.
                let (sz, al) = (size_of(&p.ty, &self.checked.structs, &self.checked.enums), align_of(&p.ty, &self.checked.structs, &self.checked.enums));
                let esc = self.new_alloca(sz.max(1), al.max(1), None);
                let src = p.ptr;
                let pty = p.ty.clone();
                let p_owner = p.owner;
                self.memcpy(esc, src, sz);
                self.kill_place(&Place { ptr: src, ty: pty.clone(), owner: p_owner });
                self.finish_scope();
                let newp = self.register_escaped_temp(esc, &pty);
                return Ok(BlockOutcome { value: Some(Value::Place(newp)), terminated: false });
            }
            if is_aggregate(&p.ty) && !is_copy_ty(&p.ty, &self.checked.structs, &self.checked.enums) && !needs_drop(&p.ty, &self.checked.structs, &self.checked.enums) {
                // Values whose types have no destructor keep their stack slot
                // valid for the whole function, so ownership can pass through.
                let pty = p.ty.clone();
                let ptr = p.ptr;
                self.finish_scope();
                return Ok(BlockOutcome { value: Some(Value::Place(Place { ptr, ty: pty, owner: Owner::None })), terminated: false });
            }
        }
        let _ = ty;
        self.finish_scope();
        Ok(BlockOutcome { value: Some(val), terminated: false })
    }

    fn value_ty(&self, v: &Value) -> Ty {
        match v {
            Value::Unit => Ty::Unit,
            Value::Scalar(_, _) => Ty::Unit,
            Value::Place(p) => p.ty.clone(),
        }
    }

    // --------------------------------------------------------------- places

    fn lower_place_any(&mut self, e: &Expr) -> Result<Place, CompileError> {
        match &e.kind {
            ExprKind::Var(_) | ExprKind::Field { .. } | ExprKind::Index { .. } => self.lower_place(e),
            _ => {
                let v = self.lower_value(e)?;
                Self::as_place(v)
            }
        }
    }

    fn lower_place(&mut self, e: &Expr) -> Result<Place, CompileError> {
        let ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        match &e.kind {
            ExprKind::Var(_) => {
                let Some(VarRes::Local(bid)) = self.checked.var_res.get(&e.id) else {
                    return Err(CompileError::new("internal lowering error: constant used as a place", e.span));
                };
                let loc = self.binding_locs.get(bid).cloned().ok_or_else(|| CompileError::new("internal lowering error: missing binding slot", e.span))?;
                let owner = if needs_drop(&ty, &self.checked.structs, &self.checked.enums) { Owner::Binding(*bid) } else { Owner::None };
                Ok(Place { ptr: loc.ptr, ty, owner })
            }
            ExprKind::Field { base, .. } => {
                let base_ty = self.checked.expr_ty[&base.id].clone();
                let (base_ptr, peeled) = if let Ty::Ref(inner, _) = &base_ty {
                    let (op, _) = Self::as_scalar(self.lower_value(base)?)?;
                    let p = match op {
                        Operand::Val(v) => v,
                        _ => return Err(CompileError::new("internal lowering error: reference is not a value", base.span)),
                    };
                    (p, (**inner).clone())
                } else {
                    let bp = self.lower_place_any(base)?;
                    (bp.ptr, bp.ty)
                };
                let fidx = *self.checked.field_index.get(&e.id).ok_or_else(|| CompileError::new("internal lowering error: missing field index", e.span))?;
                let off = field_offset(&peeled, fidx, &self.checked.structs, &self.checked.enums);
                let ptr = self.addr(base_ptr, off);
                Ok(Place { ptr, ty, owner: Owner::None })
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.checked.expr_ty[&base.id].clone();
                // Evaluate the index first, matching the borrow checker and
                // liveness pass. Side effects in the index complete before the
                // base storage pointer/length are loaded.
                let (iop, ity) = Self::as_scalar(self.lower_value(index)?)?;
                let idx_i64 = self.to_index_i64(iop, ity, &self.checked.expr_ty[&index.id].clone());
                let (base_ptr, peeled) = if let Ty::Ref(inner, _) = &base_ty {
                    let (op, _) = Self::as_scalar(self.lower_value(base)?)?;
                    let p = match op {
                        Operand::Val(v) => v,
                        _ => return Err(CompileError::new("internal lowering error: reference is not a value", base.span)),
                    };
                    (p, (**inner).clone())
                } else {
                    let bp = self.lower_place_any(base)?;
                    (bp.ptr, bp.ty)
                };
                let (elem_ty, data_ptr, len) = match &peeled {
                    Ty::Vec(elem) => {
                        let dptr = self.load(Operand::Val(base_ptr), IrTy::Ptr);
                        let len = self.load_i64(base_ptr, 8);
                        ((**elem).clone(), dptr, len)
                    }
                    Ty::Array(elem, n) => {
                        ((**elem).clone(), base_ptr, {
                            // represent a constant length as an operand handled below
                            let _ = n;
                            0
                        })
                    }
                    _ => return Err(CompileError::new("internal lowering error: indexing a non-indexable type", e.span)),
                };
                let elem_size = size_of(&elem_ty, &self.checked.structs, &self.checked.enums);
                match &peeled {
                    Ty::Vec(_) => {
                        let ok = self.emit_bounds_check(idx_i64.clone(), Operand::Val(len));
                        let _ = ok;
                        let ep = self.addr_index(Operand::Val(data_ptr), idx_i64, elem_size);
                        Ok(Place { ptr: ep, ty: elem_ty, owner: Owner::None })
                    }
                    Ty::Array(_, n) => {
                        let const_idx = self.const_int_of_expr(index);
                        if !matches!(const_idx, Some(i) if i >= 0 && (i as u64) < *n as u64) {
                            if *n > 0 {
                                let ok = self.emit_bounds_check(idx_i64.clone(), Operand::int(*n as i128));
                                let _ = ok;
                            } else {
                                self.emit_always_fail(idx_i64.clone(), Operand::int(0));
                            }
                        }
                        let ep = self.addr_index(Operand::Val(data_ptr), idx_i64, elem_size);
                        Ok(Place { ptr: ep, ty: elem_ty, owner: Owner::None })
                    }
                    _ => unreachable!(),
                }
            }
            _ => {
                let v = self.lower_value(e)?;
                Self::as_place(v)
            }
        }
    }

    fn const_int_of_expr(&self, e: &Expr) -> Option<i128> {
        match &e.kind {
            ExprKind::Int(v, _) => Some(*v),
            ExprKind::Var(_) => match self.checked.var_res.get(&e.id) {
                Some(VarRes::Const(name)) => match self.checked.const_vals.get(name) {
                    Some(ConstVal::Int(v)) => Some(*v),
                    _ => None,
                },
                _ => None,
            },
            ExprKind::Unary { op: UnOp::Neg, expr } => self.const_int_of_expr(expr).map(|v| -v),
            _ => None,
        }
    }

    fn to_index_i64(&mut self, op: Operand, irty: IrTy, ty: &Ty) -> Operand {
        match (irty, ty) {
            (IrTy::I64, _) => op,
            (IrTy::I32, Ty::I32) => self.cast(CastOp::SExt, op, IrTy::I32, IrTy::I64),
            (IrTy::I32, _) => self.cast(CastOp::ZExt, op, IrTy::I32, IrTy::I64),
            _ => op,
        }
    }

    fn emit_bounds_check(&mut self, index: Operand, len: Operand) -> Val {
        let cond = self.cmp(CmpOp::LtU, index.clone(), len.clone(), IrTy::I64);
        let ok_bb = self.new_block();
        let fail_bb = self.new_block();
        self.terminate(Term::CondBr { cond, t: ok_bb, f: fail_bb });
        self.switch(fail_bb);
        self.decl_runtime("__flux_bounds_fail", vec![IrTy::I64, IrTy::I64], IrTy::Unit);
        self.emit(Inst::Call { dst: None, callee: "__flux_bounds_fail".into(), args: vec![index, len], ret: IrTy::Unit });
        self.terminate(Term::Unreachable);
        self.switch(ok_bb);
        ok_bb
    }

    fn emit_always_fail(&mut self, index: Operand, len: Operand) {
        self.decl_runtime("__flux_bounds_fail", vec![IrTy::I64, IrTy::I64], IrTy::Unit);
        self.emit(Inst::Call { dst: None, callee: "__flux_bounds_fail".into(), args: vec![index, len], ret: IrTy::Unit });
        self.terminate(Term::Unreachable);
    }

    // -------------------------------------------------------------- values

    fn lower_scalar(&mut self, e: &Expr) -> Result<(Operand, IrTy), CompileError> {
        let v = self.lower_value(e)?;
        Self::as_scalar(v)
    }

    fn lower_value(&mut self, e: &Expr) -> Result<Value, CompileError> {
        let ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        if is_aggregate(&ty) {
            match &e.kind {
                ExprKind::Var(_) | ExprKind::Field { .. } | ExprKind::Index { .. } => {
                    return Ok(Value::Place(self.lower_place(e)?));
                }
                _ => {}
            }
        }
        match &e.kind {
            ExprKind::Int(v, _) => {
                let irty = ir_scalar_ty(&ty).unwrap_or(IrTy::I64);
                Ok(Value::Scalar(Operand::Const(Const::Int(*v)), irty))
            }
            ExprKind::Float(v, _) => {
                let irty = ir_scalar_ty(&ty).unwrap_or(IrTy::F64);
                Ok(Value::Scalar(Operand::Const(Const::Float(*v)), irty))
            }
            ExprKind::Bool(b) => Ok(Value::Scalar(Operand::Const(Const::Bool(*b)), IrTy::Bool)),
            ExprKind::Str(s) => {
                let g = self.module.add_string(s.as_bytes());
                let p = self.make_temp(&Ty::Str);
                self.store(Operand::Val(p.ptr), Operand::Const(Const::GlobalPtr(g)), IrTy::Ptr);
                self.store_i64(p.ptr, 8, Operand::int(s.len() as i128));
                Ok(Value::Place(p))
            }
            ExprKind::Var(name) => {
                match self.checked.var_res.get(&e.id) {
                    Some(VarRes::Const(cname)) => {
                        let cv = self.checked.const_vals.get(cname).cloned().unwrap_or(ConstVal::Int(0));
                        let cty = self.checked.const_types.get(cname).cloned().unwrap_or(ty.clone());
                        Ok(self.const_value(cv, &cty))
                    }
                    Some(VarRes::Local(bid)) => {
                        if is_aggregate(&ty) {
                            return Ok(Value::Place(self.lower_place(e)?));
                        }
                        let loc = self.binding_locs.get(bid).cloned().ok_or_else(|| CompileError::new(format!("internal error: missing slot for '{}'", name), e.span))?;
                        let irty = ir_scalar_ty(&ty).ok_or_else(|| CompileError::new("internal lowering error: unknown scalar type", e.span))?;
                        let v = self.load(Operand::Val(loc.ptr), irty);
                        Ok(Value::Scalar(Operand::Val(v), irty))
                    }
                    None => Err(CompileError::new("internal lowering error: unresolved variable", e.span)),
                }
            }
            ExprKind::Field { .. } | ExprKind::Index { .. } => {
                let p = self.lower_place(e)?;
                if is_aggregate(&ty) {
                    Ok(Value::Place(p))
                } else {
                    let irty = ir_scalar_ty(&ty).ok_or_else(|| CompileError::new("internal lowering error: unknown field/index type", e.span))?;
                    let v = self.load(Operand::Val(p.ptr), irty);
                    Ok(Value::Scalar(Operand::Val(v), irty))
                }
            }
            ExprKind::Unary { op, expr } => match op {
                UnOp::Neg => {
                    let (o, irty) = self.lower_scalar(expr)?;
                    if irty.is_float() {
                        Ok(Value::Scalar(self.un(IrUnOp::FNeg, o, irty), irty))
                    } else {
                        let zero = Operand::int(0);
                        let r = self.bin(IrBinOp::Sub, zero, o, irty);
                        Ok(Value::Scalar(r, irty))
                    }
                }
                UnOp::Not => {
                    let (o, irty) = self.lower_scalar(expr)?;
                    if irty == IrTy::Bool {
                        let r = self.un(IrUnOp::Not, o, irty);
                        Ok(Value::Scalar(r, irty))
                    } else {
                        let ones = Operand::int(-1);
                        let r = self.bin(IrBinOp::Xor, o, ones, irty);
                        Ok(Value::Scalar(r, irty))
                    }
                }
                UnOp::Borrow | UnOp::BorrowMut => {
                    let p = self.lower_place(expr)?;
                    Ok(Value::Scalar(Operand::Val(p.ptr), IrTy::Ptr))
                }
            },
            ExprKind::Binary { op, lhs, rhs } => self.lower_binary(*op, lhs, rhs, &ty),
            ExprKind::Assign { op, lhs, rhs } => {
                self.lower_assign(*op, lhs, rhs, &ty)?;
                Ok(Value::Unit)
            }
            ExprKind::Cast { expr, .. } => self.lower_cast(expr, &ty),
            ExprKind::Call { name, args, .. } => self.lower_call(e, name, args),
            ExprKind::CallValue { callee, args } => self.lower_closure_call(e, Some(callee), args),
            ExprKind::Closure { .. } => self.lower_closure_expr(e),
            ExprKind::MethodCall { receiver, args, .. } => self.lower_method(e, receiver, args),
            ExprKind::GpuCall { args, .. } => self.lower_gpu(e, args),
            ExprKind::SchedCall { args, .. } => self.lower_sched(e, args),
            ExprKind::StructLit { fields, .. } => self.lower_struct_lit(e, fields),
            ExprKind::EnumPath { variant, .. } => {
                if self.checked.call_info.contains_key(&e.id) {
                    self.lower_call(e, "associated", &[])
                } else {
                    self.lower_enum_lit(e, variant, Vec::new())
                }
            }
            ExprKind::EnumTupleLit { variant, args, .. } => {
                if self.checked.call_info.contains_key(&e.id) {
                    self.lower_call(e, "associated", args)
                } else {
                    let mut vals = Vec::new();
                    for (i, a) in args.iter().enumerate() {
                        vals.push((i, self.lower_value(a)?));
                    }
                    self.lower_enum_lit(e, variant, vals)
                }
            }
            ExprKind::EnumNamedLit { variant, fields, .. } => {
                let ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
                let Ty::Enum(eid) = ty else { return Err(CompileError::new("internal lowering error: enum literal without enum type", e.span)); };
                let inst = self.checked.enums[eid as usize].clone();
                let v = inst.variants.iter().find(|v| v.name == *variant).ok_or_else(|| CompileError::new("internal error: unknown enum variant", e.span))?;
                let mut vals = Vec::new();
                for (fname, fexpr) in fields {
                    let idx = v.fields.iter().position(|(n, _)| n == fname).ok_or_else(|| CompileError::new("internal error: unknown variant field", fexpr.span))?;
                    let val = self.lower_value(fexpr)?;
                    vals.push((idx, val));
                }
                self.lower_enum_lit(e, variant, vals)
            }
            ExprKind::Match { scrutinee, arms } => self.lower_match(e, scrutinee, arms),
            ExprKind::ArrayLit(elems) => self.lower_array_lit(elems, &ty),
            ExprKind::ArrayRepeat(value, _) => self.lower_array_repeat(value, &ty),
            ExprKind::Block(b) => {
                let out = self.lower_block_value(b)?;
                Ok(if out.terminated { Value::Unit } else { out.value.unwrap_or(Value::Unit) })
            }
            ExprKind::If { cond, then_block, else_branch } => self.lower_if(e, cond, then_block, else_branch.as_deref()),
            ExprKind::While { cond, body } => {
                self.lower_while(cond, body)?;
                Ok(Value::Unit)
            }
            ExprKind::For { var, start, end, body } => {
                let _ = var;
                self.lower_for(e, start, end, body)?;
                Ok(Value::Unit)
            }
            ExprKind::Loop { body } => {
                self.lower_loop(body)?;
                Ok(Value::Unit)
            }
            ExprKind::Unsafe(b) => {
                let out = self.lower_block_value(b)?;
                Ok(if out.terminated { Value::Unit } else { out.value.unwrap_or(Value::Unit) })
            }
            ExprKind::Return(v) => self.lower_return(v.as_deref()),
            ExprKind::Break => {
                let Some(ctx) = self.loop_stack.last() else { return Err(CompileError::new("internal error: break outside loop", e.span)); };
                let target = ctx.break_bb;
                let depth = ctx.cleanup_depth;
                self.emit_cleanup_until(depth);
                if self.cur.is_some() {
                    self.terminate(Term::Br(target));
                }
                Ok(Value::Unit)
            }
            ExprKind::Continue => {
                let Some(ctx) = self.loop_stack.last() else { return Err(CompileError::new("internal error: continue outside loop", e.span)); };
                let target = ctx.continue_bb;
                let depth = ctx.cleanup_depth;
                self.emit_cleanup_until(depth);
                if self.cur.is_some() {
                    self.terminate(Term::Br(target));
                }
                Ok(Value::Unit)
            }
            ExprKind::Spawn(inner) => self.lower_spawn(e, inner),
            ExprKind::Try(inner) => self.lower_try(e, inner),
        }
    }

    fn const_value(&self, cv: ConstVal, ty: &Ty) -> Value {
        let irty = ir_scalar_ty(ty).unwrap_or(IrTy::I64);
        match cv {
            ConstVal::Int(i) => Value::Scalar(Operand::Const(Const::Int(i)), irty),
            ConstVal::Float(f) => Value::Scalar(Operand::Const(Const::Float(f)), irty),
            ConstVal::Bool(b) => Value::Scalar(Operand::Const(Const::Bool(b)), IrTy::Bool),
            ConstVal::Unit => Value::Unit,
        }
    }

    // ------------------------------------------------------------- operators

    fn lower_binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, result_ty: &Ty) -> Result<Value, CompileError> {
        if matches!(op, BinOp::And | BinOp::Or) {
            let (lo, _) = self.lower_scalar(lhs)?;
            let rhs_bb = self.new_block();
            let short_bb = self.new_block();
            let merge_bb = self.new_block();
            let slot = self.new_alloca(1, 1, Some(IrTy::Bool));
            if op == BinOp::And {
                self.terminate(Term::CondBr { cond: lo, t: rhs_bb, f: short_bb });
                self.switch(short_bb);
                self.store(Operand::Val(slot), Operand::Const(Const::Bool(false)), IrTy::Bool);
                self.terminate(Term::Br(merge_bb));
            } else {
                self.terminate(Term::CondBr { cond: lo, t: short_bb, f: rhs_bb });
                self.switch(short_bb);
                self.store(Operand::Val(slot), Operand::Const(Const::Bool(true)), IrTy::Bool);
                self.terminate(Term::Br(merge_bb));
            }
            self.switch(rhs_bb);
            let (ro, _) = self.lower_scalar(rhs)?;
            if self.cur.is_some() {
                self.store(Operand::Val(slot), ro, IrTy::Bool);
                self.terminate(Term::Br(merge_bb));
            }
            self.switch(merge_bb);
            let v = self.load(Operand::Val(slot), IrTy::Bool);
            return Ok(Value::Scalar(Operand::Val(v), IrTy::Bool));
        }
        let (lo, lty) = self.lower_scalar(lhs)?;
        let (ro, _rty) = self.lower_scalar(rhs)?;
        let lft = self.checked.expr_ty[&lhs.id].clone();
        let out = match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                if lty.is_float() {
                    let bop = match op {
                        BinOp::Add => IrBinOp::FAdd,
                        BinOp::Sub => IrBinOp::FSub,
                        _ => IrBinOp::FMul,
                    };
                    self.bin(bop, lo, ro, lty)
                } else {
                    let bop = match op {
                        BinOp::Add => IrBinOp::Add,
                        BinOp::Sub => IrBinOp::Sub,
                        _ => IrBinOp::Mul,
                    };
                    self.bin(bop, lo, ro, lty)
                }
            }
            BinOp::Div | BinOp::Rem => {
                if lty.is_float() {
                    let bop = if op == BinOp::Div { IrBinOp::FDiv } else { IrBinOp::FRem };
                    self.bin(bop, lo, ro, lty)
                } else {
                    self.emit_int_div_guard(&lo, &ro, &lft, lty, op == BinOp::Rem);
                    let bop = match (op, lft.is_signed_int()) {
                        (BinOp::Div, true) => IrBinOp::DivS,
                        (BinOp::Div, false) => IrBinOp::DivU,
                        (BinOp::Rem, true) => IrBinOp::RemS,
                        _ => IrBinOp::RemU,
                    };
                    self.bin(bop, lo, ro, lty)
                }
            }
            BinOp::BitAnd => self.bin(IrBinOp::And, lo, ro, lty),
            BinOp::BitOr => self.bin(IrBinOp::Or, lo, ro, lty),
            BinOp::BitXor => self.bin(IrBinOp::Xor, lo, ro, lty),
            BinOp::Shl => {
                self.emit_shift_guard(&ro, lty);
                self.bin(IrBinOp::Shl, lo, ro, lty)
            }
            BinOp::Shr => {
                self.emit_shift_guard(&ro, lty);
                self.bin(if lft.is_signed_int() { IrBinOp::ShrS } else { IrBinOp::ShrU }, lo, ro, lty)
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let cop = if lty.is_float() {
                    match op {
                        BinOp::Eq => CmpOp::FEq,
                        BinOp::Ne => CmpOp::FNe,
                        BinOp::Lt => CmpOp::FLt,
                        BinOp::Le => CmpOp::FLe,
                        BinOp::Gt => CmpOp::FGt,
                        _ => CmpOp::FGe,
                    }
                } else if lty == IrTy::Bool || lty == IrTy::Ptr {
                    match op {
                        BinOp::Eq => CmpOp::Eq,
                        BinOp::Ne => CmpOp::Ne,
                        _ => CmpOp::Eq,
                    }
                } else if lft.is_signed_int() {
                    match op {
                        BinOp::Eq => CmpOp::Eq,
                        BinOp::Ne => CmpOp::Ne,
                        BinOp::Lt => CmpOp::LtS,
                        BinOp::Le => CmpOp::LeS,
                        BinOp::Gt => CmpOp::GtS,
                        _ => CmpOp::GeS,
                    }
                } else {
                    match op {
                        BinOp::Eq => CmpOp::Eq,
                        BinOp::Ne => CmpOp::Ne,
                        BinOp::Lt => CmpOp::LtU,
                        BinOp::Le => CmpOp::LeU,
                        BinOp::Gt => CmpOp::GtU,
                        _ => CmpOp::GeU,
                    }
                };
                self.cmp(cop, lo, ro, lty)
            }
            BinOp::And | BinOp::Or => unreachable!(),
        };
        let out_ty = ir_scalar_ty(result_ty).unwrap_or(IrTy::I64);
        Ok(Value::Scalar(out, out_ty))
    }

    fn emit_shift_guard(&mut self, rhs: &Operand, irty: IrTy) {
        // Shift counts at or above the bit width are UB in hardware/LLVM.
        // Unsigned comparison also rejects negative signed counts.
        let bits = if irty == IrTy::I32 { 32 } else { 64 };
        let bad = self.cmp(CmpOp::GeU, rhs.clone(), Operand::int(bits), irty);
        let ok = self.new_block();
        let fail = self.new_block();
        self.terminate(Term::CondBr { cond: bad, t: fail, f: ok });
        self.switch(fail);
        self.decl_runtime("__flux_bounds_fail", vec![IrTy::I64, IrTy::I64], IrTy::Unit);
        self.emit(Inst::Call {
            dst: None,
            callee: "__flux_bounds_fail".into(),
            args: vec![Operand::int(0), Operand::int(0)],
            ret: IrTy::Unit,
        });
        self.terminate(Term::Unreachable);
        self.switch(ok);
    }

    fn emit_int_div_guard(&mut self, lhs: &Operand, rhs: &Operand, lft: &Ty, irty: IrTy, is_rem: bool) {
        // Division by zero panics through the runtime instead of trapping with
        // undefined behavior. Signed overflow (MIN / -1) is guarded too.
        let zero_cmp = self.cmp(CmpOp::Eq, rhs.clone(), Operand::int(0), irty);
        let ok1 = self.new_block();
        let fail = self.new_block();
        self.terminate(Term::CondBr { cond: zero_cmp, t: fail, f: ok1 });
        self.switch(fail);
        self.decl_runtime("__flux_bounds_fail", vec![IrTy::I64, IrTy::I64], IrTy::Unit);
        self.emit(Inst::Call { dst: None, callee: "__flux_bounds_fail".into(), args: vec![Operand::int(0), Operand::int(0)], ret: IrTy::Unit });
        self.terminate(Term::Unreachable);
        self.switch(ok1);
        if lft.is_signed_int() {
            let _ = is_rem;
            let min = if irty == IrTy::I32 { i32::MIN as i128 } else { i64::MIN as i128 };
            let lhs_min = self.cmp(CmpOp::Eq, lhs.clone(), Operand::int(min), irty);
            let rhs_m1 = self.cmp(CmpOp::Eq, rhs.clone(), Operand::int(-1), irty);
            let both = self.bin(IrBinOp::And, lhs_min, rhs_m1, IrTy::Bool);
            let ok2 = self.new_block();
            let fail2 = self.new_block();
            self.terminate(Term::CondBr { cond: both, t: fail2, f: ok2 });
            self.switch(fail2);
            self.decl_runtime("__flux_bounds_fail", vec![IrTy::I64, IrTy::I64], IrTy::Unit);
            self.emit(Inst::Call { dst: None, callee: "__flux_bounds_fail".into(), args: vec![Operand::int(0), Operand::int(0)], ret: IrTy::Unit });
            self.terminate(Term::Unreachable);
            self.switch(ok2);
        }
    }

    fn lower_assign(&mut self, op: AssignOp, lhs: &Expr, rhs: &Expr, _ty: &Ty) -> Result<(), CompileError> {
        if self.cur.is_none() {
            return Ok(());
        }
        let lty = self.checked.expr_ty[&lhs.id].clone();
        if op == AssignOp::Assign {
            let rv = self.lower_value(rhs)?;
            if self.cur.is_none() {
                return Ok(());
            }
            let lp = self.lower_place(lhs)?;
            if is_aggregate(&lty) {
                let p = Self::as_place(rv)?;
                let sz = size_of(&lty, &self.checked.structs, &self.checked.enums);
                if needs_drop(&lty, &self.checked.structs, &self.checked.enums) {
                    self.emit_drop_value(lp.ptr, &lty);
                }
                self.memcpy(lp.ptr, p.ptr, sz);
                self.kill_place(&p);
                self.mark_owner_alive(&lp);
            } else {
                let (o, irty) = Self::as_scalar(rv)?;
                self.store(Operand::Val(lp.ptr), o, irty);
            }
            return Ok(());
        }
        // Compound assignment: read, compute, write.
        let lp = self.lower_place(lhs)?;
        let irty = ir_scalar_ty(&lty).ok_or_else(|| CompileError::new("compound assignment on non-scalar type", lhs.span))?;
        let old = self.load(Operand::Val(lp.ptr), irty);
        let (ro, _) = self.lower_scalar(rhs)?;
        let bop = match op {
            AssignOp::AddAssign => if irty.is_float() { IrBinOp::FAdd } else { IrBinOp::Add },
            AssignOp::SubAssign => if irty.is_float() { IrBinOp::FSub } else { IrBinOp::Sub },
            AssignOp::MulAssign => if irty.is_float() { IrBinOp::FMul } else { IrBinOp::Mul },
            AssignOp::DivAssign => if irty.is_float() { IrBinOp::FDiv } else if lty.is_signed_int() { IrBinOp::DivS } else { IrBinOp::DivU },
            AssignOp::RemAssign => if irty.is_float() { IrBinOp::FRem } else if lty.is_signed_int() { IrBinOp::RemS } else { IrBinOp::RemU },
            AssignOp::BitAndAssign => IrBinOp::And,
            AssignOp::BitOrAssign => IrBinOp::Or,
            AssignOp::BitXorAssign => IrBinOp::Xor,
            AssignOp::ShlAssign => IrBinOp::Shl,
            AssignOp::ShrAssign => if lty.is_signed_int() { IrBinOp::ShrS } else { IrBinOp::ShrU },
            AssignOp::Assign => unreachable!(),
        };
        if matches!(op, AssignOp::DivAssign | AssignOp::RemAssign) && !irty.is_float() {
            self.emit_int_div_guard(&Operand::Val(old), &ro, &lty, irty, op == AssignOp::RemAssign);
        }
        if matches!(op, AssignOp::ShlAssign | AssignOp::ShrAssign) {
            self.emit_shift_guard(&ro, irty);
        }
        let res = self.bin(bop, Operand::Val(old), ro, irty);
        self.store(Operand::Val(lp.ptr), res, irty);
        Ok(())
    }

    fn lower_cast(&mut self, inner: &Expr, target_ty: &Ty) -> Result<Value, CompileError> {
        if let ExprKind::Unary { op: UnOp::Borrow | UnOp::BorrowMut, expr } = &inner.kind {
            let p = self.lower_place(expr)?;
            return Ok(Value::Scalar(Operand::Val(p.ptr), IrTy::Ptr));
        }
        let src_ty = self.checked.expr_ty[&inner.id].clone();
        let (op, from) = self.lower_scalar(inner)?;
        let to = ir_scalar_ty(target_ty).ok_or_else(|| CompileError::new("cast target must be a scalar type", inner.span))?;
        if from == to {
            return Ok(Value::Scalar(op, to));
        }
        let out = match (from, to) {
            (IrTy::Ptr, IrTy::Ptr) => op,
            (IrTy::Bool, IrTy::I32 | IrTy::I64) => self.cast(CastOp::ZExt, op, from, to),
            (IrTy::I32, IrTy::Bool) | (IrTy::I64, IrTy::Bool) => self.cmp(CmpOp::Ne, op, Operand::int(0), from),
            (IrTy::I32, IrTy::I64) => self.cast(if src_ty.is_signed_int() { CastOp::SExt } else { CastOp::ZExt }, op, from, to),
            (IrTy::I64, IrTy::I32) => self.cast(CastOp::Trunc, op, from, to),
            (a, b) if a.is_int() && b.is_int() => self.cast(CastOp::Trunc, op, from, to),
            (a, b) if a.is_int() && b.is_float() => {
                let cop = if src_ty.is_signed_int() { CastOp::SIToFP } else { CastOp::UIToFP };
                self.cast(cop, op, from, to)
            }
            (a, b) if a.is_float() && b.is_int() => {
                let cop = if target_ty.is_signed_int() { CastOp::FPToSI } else { CastOp::FPToUI };
                self.cast(cop, op, from, to)
            }
            (IrTy::F32, IrTy::F64) => self.cast(CastOp::FPExt, op, from, to),
            (IrTy::F64, IrTy::F32) => self.cast(CastOp::FPTrunc, op, from, to),
            _ => return Err(CompileError::new("unsupported cast in lowering", inner.span)),
        };
        Ok(Value::Scalar(out, to))
    }

    // ---------------------------------------------------------- control flow

    fn lower_if(&mut self, e: &Expr, cond: &Expr, then_block: &Block, else_branch: Option<&Expr>) -> Result<Value, CompileError> {
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        let result_ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        let (co, _) = self.lower_scalar(cond)?;
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        let merge_bb = self.new_block();
        let mut slot: Option<Val> = None;
        let mut flag: Option<Val> = None;
        if is_aggregate(&result_ty) {
            let (ptr, fl) = self.make_temp_with_zero_flag(&result_ty);
            slot = Some(ptr);
            flag = fl;
        } else if result_ty != Ty::Unit && result_ty != Ty::Never {
            let (sz, al) = scalar_size_align(&result_ty);
            let irty = ir_scalar_ty(&result_ty).unwrap_or(IrTy::I64);
            slot = Some(self.new_alloca(sz, al, Some(irty)));
        }
        self.terminate(Term::CondBr { cond: co, t: then_bb, f: else_bb });

        // then
        self.switch(then_bb);
        let tout = self.lower_block_value(then_block)?;
        let mut then_reaches = false;
        if !tout.terminated {
            if self.cur.is_some() {
                self.store_if_result(&result_ty, slot, flag, tout.value)?;
                self.terminate(Term::Br(merge_bb));
                then_reaches = true;
            }
        }
        // else
        self.switch(else_bb);
        let mut else_reaches = false;
        let eout = if let Some(eb) = else_branch {
            match &eb.kind {
                ExprKind::Block(b) => self.lower_block_value(b)?,
                _ => {
                    let v = self.lower_value(eb)?;
                    if self.cur.is_none() {
                        BlockOutcome { value: None, terminated: true }
                    } else {
                        BlockOutcome { value: Some(v), terminated: false }
                    }
                }
            }
        } else {
            BlockOutcome { value: Some(Value::Unit), terminated: false }
        };
        if !eout.terminated && self.cur.is_some() {
            self.store_if_result(&result_ty, slot, flag, eout.value)?;
            self.terminate(Term::Br(merge_bb));
            else_reaches = true;
        }
        if !then_reaches && !else_reaches {
            self.cur = None;
            return Ok(Value::Unit);
        }
        self.switch(merge_bb);
        if result_ty == Ty::Unit || result_ty == Ty::Never {
            return Ok(Value::Unit);
        }
        if is_aggregate(&result_ty) {
            let ptr = slot.unwrap();
            if let Some(fl) = flag {
                self.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr, ty: result_ty.clone(), flag: fl });
                Ok(Value::Place(Place { ptr, ty: result_ty, owner: Owner::Flag(fl) }))
            } else {
                Ok(Value::Place(Place { ptr, ty: result_ty, owner: Owner::None }))
            }
        } else {
            let irty = ir_scalar_ty(&result_ty).unwrap_or(IrTy::I64);
            let v = self.load(Operand::Val(slot.unwrap()), irty);
            Ok(Value::Scalar(Operand::Val(v), irty))
        }
    }

    fn store_if_result(&mut self, result_ty: &Ty, slot: Option<Val>, flag: Option<Val>, value: Option<Value>) -> Result<(), CompileError> {
        if result_ty == &Ty::Unit || result_ty == &Ty::Never {
            if let Some(v) = value {
                let _ = v;
            }
            return Ok(());
        }
        let Some(slot) = slot else { return Ok(()) };
        let Some(v) = value else {
            return Err(CompileError::new("internal lowering error: if branch did not produce a value", Span::default()));
        };
        if is_aggregate(result_ty) {
            let p = Self::as_place(v)?;
            let sz = size_of(result_ty, &self.checked.structs, &self.checked.enums);
            self.memcpy(slot, p.ptr, sz);
            self.kill_place(&p);
            if let Some(fl) = flag {
                self.store(Operand::Val(fl), Operand::int(1), IrTy::I64);
            }
        } else {
            let (op, irty) = Self::as_scalar(v)?;
            self.store(Operand::Val(slot), op, irty);
        }
        Ok(())
    }

    fn lower_while(&mut self, cond: &Expr, body: &Block) -> Result<(), CompileError> {
        let cond_bb = self.new_block();
        let body_bb = self.new_block();
        let exit_bb = self.new_block();
        self.terminate(Term::Br(cond_bb));
        self.switch(cond_bb);
        // Temporaries in the condition are dropped after each evaluation.
        self.cleanup_scopes.push(Vec::new());
        let (co, _) = self.lower_scalar(cond)?;
        self.finish_scope();
        if self.cur.is_none() {
            return Ok(());
        }
        self.terminate(Term::CondBr { cond: co, t: body_bb, f: exit_bb });
        self.switch(body_bb);
        self.loop_stack.push(LoopCtx { break_bb: exit_bb, continue_bb: cond_bb, cleanup_depth: self.cleanup_scopes.len() });
        let out = self.lower_block_value(body)?;
        self.loop_stack.pop();
        if !out.terminated && self.cur.is_some() {
            self.terminate(Term::Br(cond_bb));
        }
        self.switch(exit_bb);
        Ok(())
    }

    fn lower_loop(&mut self, body: &Block) -> Result<(), CompileError> {
        let body_bb = self.new_block();
        let exit_bb = self.new_block();
        self.terminate(Term::Br(body_bb));
        self.switch(body_bb);
        self.loop_stack.push(LoopCtx { break_bb: exit_bb, continue_bb: body_bb, cleanup_depth: self.cleanup_scopes.len() });
        let out = self.lower_block_value(body)?;
        self.loop_stack.pop();
        if !out.terminated && self.cur.is_some() {
            self.terminate(Term::Br(body_bb));
        }
        self.switch(exit_bb);
        Ok(())
    }

    fn lower_for(&mut self, e: &Expr, start: &Expr, end: &Expr, body: &Block) -> Result<(), CompileError> {
        if let Some(info) = self.checked.par_loops.get(&e.id).cloned() {
            return self.lower_par_loop(&info, start, end);
        }
        let sty = self.checked.expr_ty[&start.id].clone();
        let bid = *self.checked.for_binding.get(&e.id).ok_or_else(|| CompileError::new("internal error: missing for binding", e.span))?;
        let (so, sirty) = self.lower_scalar(start)?;
        let (eo, _) = self.lower_scalar(end)?;
        let i_slot = self.new_alloca(8, 8, Some(sirty));
        let end_slot = self.new_alloca(8, 8, Some(sirty));
        self.store(Operand::Val(i_slot), so, sirty);
        self.store(Operand::Val(end_slot), eo, sirty);
        self.binding_locs.insert(bid, BindingLoc { ptr: i_slot, ty: sty.clone(), flag: None, mutable: false });
        let cond_bb = self.new_block();
        let body_bb = self.new_block();
        let inc_bb = self.new_block();
        let exit_bb = self.new_block();
        self.terminate(Term::Br(cond_bb));
        self.switch(cond_bb);
        let cur_i = self.load(Operand::Val(i_slot), sirty);
        let cur_end = self.load(Operand::Val(end_slot), sirty);
        let cmp_op = if sty.is_signed_int() { CmpOp::LtS } else { CmpOp::LtU };
        let c = self.cmp(cmp_op, Operand::Val(cur_i), Operand::Val(cur_end), sirty);
        self.terminate(Term::CondBr { cond: c, t: body_bb, f: exit_bb });
        self.switch(body_bb);
        self.loop_stack.push(LoopCtx { break_bb: exit_bb, continue_bb: inc_bb, cleanup_depth: self.cleanup_scopes.len() });
        let out = self.lower_block_value(body)?;
        self.loop_stack.pop();
        if !out.terminated && self.cur.is_some() {
            self.terminate(Term::Br(inc_bb));
        }
        self.switch(inc_bb);
        let iv = self.load(Operand::Val(i_slot), sirty);
        let next = self.bin(IrBinOp::Add, Operand::Val(iv), Operand::int(1), sirty);
        self.store(Operand::Val(i_slot), next, sirty);
        self.terminate(Term::Br(cond_bb));
        self.switch(exit_bb);
        Ok(())
    }

    // ------------------------------------------------------------- literals

    fn lower_struct_lit(&mut self, e: &Expr, fields: &[(String, Expr)]) -> Result<Value, CompileError> {
        let sid = *self.checked.struct_lit_ty.get(&e.id).ok_or_else(|| CompileError::new("internal error: missing struct literal type", e.span))?;
        let ty = Ty::Struct(sid);
        let inst = self.checked.structs[sid as usize].clone();
        let mut vals: Vec<(usize, Value)> = Vec::new();
        for (fname, fexpr) in fields {
            let idx = inst.fields.iter().position(|(n, _)| n == fname).ok_or_else(|| CompileError::new("internal error: unknown struct field", fexpr.span))?;
            let v = self.lower_value(fexpr)?;
            vals.push((idx, v));
        }
        let p = self.make_temp(&ty);
        let lay = layout(&ty, &self.checked.structs, &self.checked.enums);
        for (idx, v) in vals {
            let (_, fty) = &inst.fields[idx];
            let fp = self.addr(p.ptr, lay.fields[idx]);
            if is_aggregate(fty) {
                let sp = Self::as_place(v)?;
                let sz = size_of(fty, &self.checked.structs, &self.checked.enums);
                self.memcpy(fp, sp.ptr, sz);
                self.kill_place(&sp);
            } else {
                let (op, irty) = Self::as_scalar(v)?;
                self.store(Operand::Val(fp), op, irty);
            }
        }
        Ok(Value::Place(p))
    }

    fn lower_enum_lit(&mut self, e: &Expr, variant: &str, vals: Vec<(usize, Value)>) -> Result<Value, CompileError> {
        let ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        let Ty::Enum(eid) = ty.clone() else {
            return Err(CompileError::new("internal lowering error: enum literal without enum type", e.span));
        };
        let inst = self.checked.enums[eid as usize].clone();
        let vi = inst.variants.iter().position(|v| v.name == variant)
            .ok_or_else(|| CompileError::new(format!("internal error: unknown variant '{variant}'"), e.span))?;
        let v = inst.variants[vi].clone();
        let p = self.make_temp(&ty);
        let lay = layout(&ty, &self.checked.structs, &self.checked.enums);
        self.store(Operand::Val(p.ptr), Operand::int(vi as i128), IrTy::I32);
        for (idx, val) in vals {
            let (_, fty) = &v.fields[idx];
            if *fty == Ty::Unit {
                continue;
            }
            let fp = self.addr(p.ptr, lay.variant_fields[vi][idx]);
            if is_aggregate(fty) {
                let sp = Self::as_place(val)?;
                let sz = size_of(fty, &self.checked.structs, &self.checked.enums);
                self.memcpy(fp, sp.ptr, sz);
                self.kill_place(&sp);
            } else {
                let (op, irty) = Self::as_scalar(val)?;
                self.store(Operand::Val(fp), op, irty);
            }
        }
        Ok(Value::Place(p))
    }

    fn emit_pattern_test(&mut self, pat: &Pattern, base: &Place, ty: &Ty, ok_bb: Val, fail_bb: Val) -> Result<(), CompileError> {
        if self.cur.is_none() {
            return Ok(());
        }
        match pat {
            Pattern::Wildcard { .. } | Pattern::Binding { .. } | Pattern::Unit { .. } => {
                self.terminate(Term::Br(ok_bb));
            }
            Pattern::Bool { value, .. } => {
                let v = self.load(Operand::Val(base.ptr), IrTy::Bool);
                let c = self.cmp(CmpOp::Eq, Operand::Val(v), Operand::Const(Const::Bool(*value)), IrTy::Bool);
                self.terminate(Term::CondBr { cond: c, t: ok_bb, f: fail_bb });
            }
            Pattern::Int { value, .. } => {
                let irty = ir_scalar_ty(ty).ok_or_else(|| CompileError::new("internal error: integer pattern on non-scalar type", pat.span()))?;
                let v = self.load(Operand::Val(base.ptr), irty);
                let c = self.cmp(CmpOp::Eq, Operand::Val(v), Operand::int(*value), irty);
                self.terminate(Term::CondBr { cond: c, t: ok_bb, f: fail_bb });
            }
            Pattern::Path { variant, fields, .. } => {
                let Ty::Enum(eid) = ty else {
                    return Err(CompileError::new("internal lowering error: enum pattern on non-enum type", pat.span()));
                };
                let inst = self.checked.enums[*eid as usize].clone();
                let vi = inst.variants.iter().position(|v| v.name == *variant)
                    .ok_or_else(|| CompileError::new("internal lowering error: unknown variant in pattern", pat.span()))?;
                let v = inst.variants[vi].clone();
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                let tag = self.load(Operand::Val(base.ptr), IrTy::I32);
                let c = self.cmp(CmpOp::Eq, Operand::Val(tag), Operand::int(vi as i128), IrTy::I32);
                let after_bb = self.new_block();
                self.terminate(Term::CondBr { cond: c, t: after_bb, f: fail_bb });
                self.switch(after_bb);
                let mut subs: Vec<(usize, &Pattern)> = Vec::new();
                match fields {
                    PatternFields::Unit => {}
                    PatternFields::Tuple(ps) => {
                        for (i, p) in ps.iter().enumerate() {
                            subs.push((i, p));
                        }
                    }
                    PatternFields::Named(fs) => {
                        for (fname, p) in fs {
                            let idx = v.fields.iter().position(|(n, _)| n == fname)
                                .ok_or_else(|| CompileError::new("internal lowering error: unknown pattern field", p.span()))?;
                            subs.push((idx, p));
                        }
                    }
                }
                for (fi, sub) in subs {
                    let (_, fty) = &v.fields[fi];
                    if *fty == Ty::Unit {
                        continue;
                    }
                    let fp = self.addr(base.ptr, lay.variant_fields[vi][fi]);
                    let sub_place = Place { ptr: fp, ty: fty.clone(), owner: Owner::None };
                    let sub_ok = self.new_block();
                    self.emit_pattern_test(sub, &sub_place, fty, sub_ok, fail_bb)?;
                    self.switch(sub_ok);
                }
                if self.cur.is_some() {
                    self.terminate(Term::Br(ok_bb));
                }
            }
        }
        Ok(())
    }

    fn bind_pattern(&mut self, pat: &Pattern, base: &Place, ty: &Ty, borrowed: bool, bindings: &HashMap<String, BindingId>) -> Result<(), CompileError> {
        if self.cur.is_none() {
            return Ok(());
        }
        match pat {
            Pattern::Wildcard { .. } => {
                if !borrowed && is_aggregate(ty) && needs_drop(ty, &self.checked.structs, &self.checked.enums) {
                    self.emit_drop_value(base.ptr, ty);
                }
            }
            Pattern::Binding { name, span } => {
                let bid = *bindings.get(name).ok_or_else(|| CompileError::new("internal lowering error: missing pattern binding", *span))?;
                if is_aggregate(ty) {
                    let (sz, al) = (size_of(ty, &self.checked.structs, &self.checked.enums), align_of(ty, &self.checked.structs, &self.checked.enums));
                    let slot = self.new_alloca(sz.max(1), al.max(1), None);
                    self.memcpy(slot, base.ptr, sz);
                    let flag = if needs_drop(ty, &self.checked.structs, &self.checked.enums) {
                        let fl = self.new_flag(1);
                        self.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr: slot, ty: ty.clone(), flag: fl });
                        Some(fl)
                    } else {
                        None
                    };
                    self.binding_locs.insert(bid, BindingLoc { ptr: slot, ty: ty.clone(), flag, mutable: false });
                } else {
                    let irty = ir_scalar_ty(ty).ok_or_else(|| CompileError::new("internal lowering error: unknown pattern binding type", *span))?;
                    let v = self.load(Operand::Val(base.ptr), irty);
                    let slot = self.alloc_scalar_slot(ty);
                    self.store(Operand::Val(slot), Operand::Val(v), irty);
                    self.binding_locs.insert(bid, BindingLoc { ptr: slot, ty: ty.clone(), flag: None, mutable: false });
                }
            }
            Pattern::Bool { .. } | Pattern::Int { .. } | Pattern::Unit { .. } => {}
            Pattern::Path { variant, fields, .. } => {
                let Ty::Enum(eid) = ty else {
                    return Err(CompileError::new("internal lowering error: enum pattern on non-enum type", pat.span()));
                };
                let inst = self.checked.enums[*eid as usize].clone();
                let vi = inst.variants.iter().position(|v| v.name == *variant)
                    .ok_or_else(|| CompileError::new("internal lowering error: unknown variant in pattern", pat.span()))?;
                let v = inst.variants[vi].clone();
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                let mut subs: Vec<(usize, &Pattern)> = Vec::new();
                match fields {
                    PatternFields::Unit => {}
                    PatternFields::Tuple(ps) => {
                        for (i, p) in ps.iter().enumerate() {
                            subs.push((i, p));
                        }
                    }
                    PatternFields::Named(fs) => {
                        for (fname, p) in fs {
                            let idx = v.fields.iter().position(|(n, _)| n == fname)
                                .ok_or_else(|| CompileError::new("internal lowering error: unknown pattern field", p.span()))?;
                            subs.push((idx, p));
                        }
                    }
                }
                for (fi, sub) in subs {
                    let (_, fty) = &v.fields[fi];
                    if *fty == Ty::Unit {
                        continue;
                    }
                    let fp = self.addr(base.ptr, lay.variant_fields[vi][fi]);
                    let sub_place = Place { ptr: fp, ty: fty.clone(), owner: Owner::None };
                    self.bind_pattern(sub, &sub_place, fty, borrowed, bindings)?;
                }
            }
        }
        Ok(())
    }

    fn lower_match(&mut self, e: &Expr, scrutinee: &Expr, arms: &[MatchArm]) -> Result<Value, CompileError> {
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        let raw_sty = self.checked.expr_ty.get(&scrutinee.id).cloned().unwrap_or(Ty::Unit);
        let mut sty = raw_sty.clone();
        let mut borrowed = false;
        while let Ty::Ref(inner, _) = sty {
            borrowed = true;
            sty = *inner;
        }
        let result_ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        let sv = self.lower_value(scrutinee)?;
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        let sptr = if borrowed {
            let (op, _) = Self::as_scalar(sv)?;
            match op {
                Operand::Val(v) => v,
                _ => return Err(CompileError::new("internal lowering error: borrowed match scrutinee is not a pointer", scrutinee.span)),
            }
        } else if is_aggregate(&sty) {
            let sp = Self::as_place(sv)?;
            let (sz, al) = (size_of(&sty, &self.checked.structs, &self.checked.enums), align_of(&sty, &self.checked.structs, &self.checked.enums));
            let slot = self.new_alloca(sz.max(1), al.max(1), None);
            self.memcpy(slot, sp.ptr, sz);
            self.kill_place(&sp);
            slot
        } else {
            let (op, irty) = Self::as_scalar(sv)?;
            let slot = self.alloc_scalar_slot(&sty);
            self.store(Operand::Val(slot), op, irty);
            slot
        };
        let base = Place { ptr: sptr, ty: sty.clone(), owner: Owner::None };
        let mut slot: Option<Val> = None;
        let mut flag: Option<Val> = None;
        if is_aggregate(&result_ty) {
            let (ptr, fl) = self.make_temp_with_zero_flag(&result_ty);
            slot = Some(ptr);
            flag = fl;
        } else if result_ty != Ty::Unit && result_ty != Ty::Never {
            let (sz, al) = scalar_size_align(&result_ty);
            let irty = ir_scalar_ty(&result_ty).unwrap_or(IrTy::I64);
            slot = Some(self.new_alloca(sz, al, Some(irty)));
        }
        let merge_bb = self.new_block();
        let first_test = self.new_block();
        self.terminate(Term::Br(first_test));
        let mut fail_bb = first_test;
        let mut body_bbs: Vec<(Val, Val)> = Vec::new();
        for arm in arms.iter() {
            let next_fail = self.new_block();
            let body_bb = self.new_block();
            self.switch(fail_bb);
            self.emit_pattern_test(&arm.pattern, &base, &sty, body_bb, next_fail)?;
            body_bbs.push((body_bb, next_fail));
            fail_bb = next_fail;
        }
        self.switch(fail_bb);
        self.terminate(Term::Unreachable);
        let mut any_reaches = false;
        for (ai, arm) in arms.iter().enumerate() {
            self.switch(body_bbs[ai].0);
            self.cleanup_scopes.push(Vec::new());
            let bindings = self.checked.pattern_bindings.get(&e.id).and_then(|v| v.get(ai)).cloned().unwrap_or_default();
            self.bind_pattern(&arm.pattern, &base, &sty, borrowed, &bindings)?;
            if self.cur.is_none() {
                self.cleanup_scopes.pop();
                continue;
            }
            if let Some(g) = &arm.guard {
                let (go, _) = self.lower_scalar(g)?;
                if self.cur.is_none() {
                    self.cleanup_scopes.pop();
                    continue;
                }
                let proceed_bb = self.new_block();
                let guard_fail_bb = self.new_block();
                let guard_entries = self.cleanup_scopes.last().cloned().unwrap_or_default();
                self.terminate(Term::CondBr { cond: go, t: proceed_bb, f: guard_fail_bb });
                self.switch(guard_fail_bb);
                self.emit_cleanup_entries(guard_entries);
                if self.cur.is_some() {
                    self.terminate(Term::Br(body_bbs[ai].1));
                }
                self.switch(proceed_bb);
            }
            let v = self.lower_value(&arm.body)?;
            if self.cur.is_none() {
                self.cleanup_scopes.pop();
                continue;
            }
            self.store_if_result(&result_ty, slot, flag, Some(v))?;
            self.finish_scope();
            if self.cur.is_some() {
                self.terminate(Term::Br(merge_bb));
                any_reaches = true;
            }
        }
        if !any_reaches {
            self.cur = None;
            return Ok(Value::Unit);
        }
        self.switch(merge_bb);
        if result_ty == Ty::Unit || result_ty == Ty::Never {
            return Ok(Value::Unit);
        }
        if is_aggregate(&result_ty) {
            let ptr = slot.unwrap();
            if let Some(fl) = flag {
                self.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr, ty: result_ty.clone(), flag: fl });
                Ok(Value::Place(Place { ptr, ty: result_ty, owner: Owner::Flag(fl) }))
            } else {
                Ok(Value::Place(Place { ptr, ty: result_ty, owner: Owner::None }))
            }
        } else {
            let irty = ir_scalar_ty(&result_ty).unwrap_or(IrTy::I64);
            let v = self.load(Operand::Val(slot.unwrap()), irty);
            Ok(Value::Scalar(Operand::Val(v), irty))
        }
    }

    fn lower_array_lit(&mut self, elems: &[Expr], ty: &Ty) -> Result<Value, CompileError> {
        let Ty::Array(elem_ty, _) = ty else { return Err(CompileError::new("internal error: array literal without array type", Span::default())); };
        let mut vals = Vec::new();
        for el in elems {
            vals.push((self.lower_value(el)?, self.checked.expr_ty[&el.id].clone()));
        }
        let p = self.make_temp(ty);
        let esz = size_of(elem_ty, &self.checked.structs, &self.checked.enums);
        for (i, (v, ety)) in vals.into_iter().enumerate() {
            let ep = self.addr(p.ptr, i as u64 * esz);
            if is_aggregate(&ety) {
                let sp = Self::as_place(v)?;
                self.memcpy(ep, sp.ptr, esz);
                self.kill_place(&sp);
            } else {
                let (op, irty) = Self::as_scalar(v)?;
                self.store(Operand::Val(ep), op, irty);
            }
        }
        Ok(Value::Place(p))
    }

    fn lower_array_repeat(&mut self, value: &Expr, ty: &Ty) -> Result<Value, CompileError> {
        let Ty::Array(elem_ty, n) = ty else { return Err(CompileError::new("internal error: array repeat without array type", Span::default())); };
        let n = *n;
        let v = self.lower_value(value)?;
        let p = self.make_temp(ty);
        let esz = size_of(elem_ty, &self.checked.structs, &self.checked.enums);
        if n == 0 {
            return Ok(Value::Place(p));
        }
        if n <= 8 {
            for i in 0..n {
                let ep = self.addr(p.ptr, i as u64 * esz);
                self.store_repeated_element(ep, &v, elem_ty, esz);
            }
            return Ok(Value::Place(p));
        }
        // Loop for large repeat counts: evaluate the value once, then copy.
        let idx_slot = self.new_alloca(8, 8, Some(IrTy::I64));
        self.store(Operand::Val(idx_slot), Operand::int(0), IrTy::I64);
        let cond_bb = self.new_block();
        let body_bb = self.new_block();
        let exit_bb = self.new_block();
        self.terminate(Term::Br(cond_bb));
        self.switch(cond_bb);
        let iv = self.load(Operand::Val(idx_slot), IrTy::I64);
        let c = self.cmp(CmpOp::LtU, Operand::Val(iv), Operand::int(n as i128), IrTy::I64);
        self.terminate(Term::CondBr { cond: c, t: body_bb, f: exit_bb });
        self.switch(body_bb);
        let iv2 = self.load(Operand::Val(idx_slot), IrTy::I64);
        let ep = self.addr_index(Operand::Val(p.ptr), Operand::Val(iv2), esz);
        self.store_repeated_element(ep, &v, elem_ty, esz);
        let iv3 = self.load(Operand::Val(idx_slot), IrTy::I64);
        let next = self.bin(IrBinOp::Add, Operand::Val(iv3), Operand::int(1), IrTy::I64);
        self.store(Operand::Val(idx_slot), next, IrTy::I64);
        self.terminate(Term::Br(cond_bb));
        self.switch(exit_bb);
        Ok(Value::Place(p))
    }

    fn store_repeated_element(&mut self, ep: Val, v: &Value, elem_ty: &Ty, esz: u64) {
        if is_aggregate(elem_ty) {
            if let Value::Place(sp) = v {
                self.memcpy(ep, sp.ptr, esz);
            }
        } else if let Value::Scalar(op, irty) = v {
            self.store(Operand::Val(ep), op.clone(), *irty);
        }
    }

    // ---------------------------------------------------------------- calls

    fn lower_call(&mut self, e: &Expr, name: &str, args: &[Expr]) -> Result<Value, CompileError> {
        // Calls to `async fn` are lowered like `spawn`: they schedule an
        // outline on the task pool and return a Task<T> handle.
        if let Some(info) = self.checked.spawn_info.get(&e.id).cloned() {
            return self.lower_task_spawn(args, &info);
        }
        let info = self.checked.call_info.get(&e.id).cloned().ok_or_else(|| CompileError::new("internal error: missing call info", e.span))?;
        match info.kind {
            CallKind::Fn(target) | CallKind::Extern(target) => {
                let idx = *self.checked.fn_by_name.get(&target).ok_or_else(|| CompileError::new(format!("internal error: missing function '{target}'"), e.span))?;
                let inst = self.checked.functions[idx].clone();
                let mut arg_vals = Vec::new();
                for a in args {
                    arg_vals.push(self.lower_value(a)?);
                }
                let mut call_args: Vec<Operand> = Vec::new();
                let mut sret_place: Option<Place> = None;
                let ret_ty = inst.ret.clone();
                if is_aggregate(&ret_ty) {
                    let p = self.make_temp(&ret_ty);
                    call_args.push(Operand::Val(p.ptr));
                    sret_place = Some(p);
                }
                for (i, (pname, pty)) in inst.params.iter().enumerate() {
                    let _ = pname;
                    let v = std::mem::replace(&mut arg_vals[i], Value::Unit);
                    if let Ty::Ref(_, _) = pty {
                        let (op, _) = Self::as_scalar(v)?;
                        call_args.push(op);
                    } else if is_aggregate(pty) {
                        let p = Self::as_place(v)?;
                        let (sz, al) = (size_of(pty, &self.checked.structs, &self.checked.enums), align_of(pty, &self.checked.structs, &self.checked.enums));
                        let slot = self.new_alloca(sz.max(1), al.max(1), None);
                        self.memcpy(slot, p.ptr, sz);
                        self.kill_place(&p);
                        call_args.push(Operand::Val(slot));
                    } else {
                        let (op, _) = Self::as_scalar(v)?;
                        call_args.push(op);
                    }
                }
                let ret_ir = if is_aggregate(&ret_ty) { IrTy::Unit } else { ir_scalar_ty(&ret_ty).unwrap_or(IrTy::Unit) };
                if inst.is_extern {
                    let params_ir: Vec<IrTy> = inst.params.iter().filter_map(|(_, t)| ir_scalar_ty(t)).collect();
                    self.module.declare_extern(&target, params_ir, ret_ir);
                }
                let dst = if ret_ir == IrTy::Unit { None } else { Some(self.fresh()) };
                self.emit(Inst::Call { dst, callee: target, args: call_args, ret: ret_ir });
                if let Some(p) = sret_place {
                    Ok(Value::Place(p))
                } else if ret_ir == IrTy::Unit {
                    Ok(Value::Unit)
                } else {
                    Ok(Value::Scalar(Operand::Val(dst.unwrap()), ret_ir))
                }
            }
            CallKind::Closure => self.lower_closure_call(e, None, args),
            CallKind::Builtin(b) => self.lower_builtin(e, b, args, info.ret),
            CallKind::Method(_) | CallKind::Gpu(_) | CallKind::Sched(_) => Err(CompileError::new(format!("internal error: unexpected call kind for '{name}'"), e.span)),
        }
    }

    fn lower_closure_call(&mut self, e: &Expr, callee_expr: Option<&Expr>, args: &[Expr]) -> Result<Value, CompileError> {
        let cc = self.checked.closure_calls.get(&e.id).cloned()
            .ok_or_else(|| CompileError::new("internal error: missing closure call info", e.span))?;
        let ret_ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(cc.ret.clone());
        let (cp, callee_ty) = if let Some(cal) = callee_expr {
            let v = self.lower_value(cal)?;
            let p = Self::as_place(v)?;
            let ty = self.checked.expr_ty.get(&cal.id).cloned().unwrap_or(cc.callee_expr_type.clone());
            (p, ty)
        } else {
            let bid = cc.callee_binding.ok_or_else(|| CompileError::new("internal error: closure call has no local callee", e.span))?;
            let loc = self.binding_locs.get(&bid).cloned()
                .ok_or_else(|| CompileError::new("internal error: missing closure callee slot", e.span))?;
            let ty = loc.ty.clone();
            let owner = if needs_drop(&ty, &self.checked.structs, &self.checked.enums) { Owner::Binding(bid) } else { Owner::None };
            (Place { ptr: loc.ptr, ty: ty.clone(), owner }, ty)
        };
        let mut arg_vals = Vec::new();
        for a in args {
            arg_vals.push(self.lower_value(a)?);
        }
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        let mut call_args: Vec<Operand> = Vec::new();
        let mut call_arg_tys: Vec<IrTy> = Vec::new();
        let sret_place = if is_aggregate(&ret_ty) {
            let p = self.make_temp(&ret_ty);
            call_args.push(Operand::Val(p.ptr));
            call_arg_tys.push(IrTy::Ptr);
            Some(p)
        } else {
            None
        };
        let envp = self.addr(cp.ptr, 8);
        let env = self.load(Operand::Val(envp), IrTy::Ptr);
        call_args.push(Operand::Val(env));
        call_arg_tys.push(IrTy::Ptr);
        for (i, v) in arg_vals.into_iter().enumerate() {
            let pty = cc.params.get(i).cloned().unwrap_or(Ty::Unit);
            if is_aggregate(&pty) {
                let p = Self::as_place(v)?;
                let sz = size_of(&pty, &self.checked.structs, &self.checked.enums);
                let al = align_of(&pty, &self.checked.structs, &self.checked.enums);
                if self.cur.is_none() {
                    return Ok(Value::Unit);
                }
                let slot = self.new_alloca(sz.max(1), al.max(1), None);
                if sz > 0 {
                    self.memcpy(slot, p.ptr, sz);
                }
                self.kill_place(&p);
                call_args.push(Operand::Val(slot));
                call_arg_tys.push(IrTy::Ptr);
            } else {
                let (op, _) = Self::as_scalar(v)?;
                let irty = ir_scalar_ty(&pty).unwrap_or(IrTy::I64);
                call_args.push(op);
                call_arg_tys.push(irty);
            }
        }
        let code = self.load(Operand::Val(cp.ptr), IrTy::Ptr);
        let ret_ir = if is_aggregate(&ret_ty) || ret_ty == Ty::Unit { IrTy::Unit } else { ir_scalar_ty(&ret_ty).unwrap_or(IrTy::Unit) };
        let dst = if ret_ir == IrTy::Unit { None } else { Some(self.fresh()) };
        self.emit(Inst::CallIndirect { dst, callee: Operand::Val(code), args: call_args, arg_tys: call_arg_tys, ret: ret_ir });
        if cc.once {
            self.kill_place(&cp);
            self.emit_drop_value(cp.ptr, &callee_ty);
        }
        if let Some(p) = sret_place {
            Ok(Value::Place(p))
        } else if ret_ir == IrTy::Unit {
            Ok(Value::Unit)
        } else {
            Ok(Value::Scalar(Operand::Val(dst.unwrap()), ret_ir))
        }
    }

    fn lower_closure_expr(&mut self, e: &Expr) -> Result<Value, CompileError> {
        let cid = *self.checked.expr_closure.get(&e.id)
            .ok_or_else(|| CompileError::new("internal error: missing closure info", e.span))?;
        let info = self.checked.closures[cid as usize].clone();
        let env = self.extern_call(
            "__flux_alloc",
            vec![IrTy::I64, IrTy::I64],
            IrTy::Ptr,
            vec![Operand::int(info.env_size as i128), Operand::int(info.env_align as i128)],
            IrTy::Ptr,
        ).ok_or_else(|| CompileError::new("internal lowering error: allocation failed", e.span))?;
        self.store(
            Operand::Val(env),
            Operand::Const(Const::FuncPtr(format!("flux_closure_drop_{cid}"))),
            IrTy::Ptr,
        );
        for (idx, cap) in info.captures.iter().enumerate() {
            let src = self.binding_locs.get(&cap.binding).cloned()
                .ok_or_else(|| CompileError::new(format!("internal lowering error: missing capture slot '{}'", cap.name), e.span))?;
            let dst = self.addr(env, info.env_offsets[idx]);
            match cap.mode {
                CaptureMode::Move => {
                    let sz = size_of(&cap.ty, &self.checked.structs, &self.checked.enums);
                    if sz > 0 {
                        self.memcpy(dst, src.ptr, sz);
                    }
                    if !is_copy_ty(&cap.ty, &self.checked.structs, &self.checked.enums) {
                        if let Some(flag) = src.flag {
                            self.store(Operand::Val(flag), Operand::int(0), IrTy::I64);
                        }
                    }
                }
                CaptureMode::SharedBorrow | CaptureMode::MutableBorrow => {
                    self.store(Operand::Val(dst), Operand::Val(src.ptr), IrTy::Ptr);
                }
            }
        }
        for roff in &info.flag_offsets {
            if let Some(off) = roff {
                self.store_i64(env, *off, Operand::int(1));
            }
        }
        let ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Closure(cid));
        let p = self.make_temp(&ty);
        self.store(Operand::Val(p.ptr), Operand::Const(Const::FuncPtr(info.symbol.clone())), IrTy::Ptr);
        let ep = self.addr(p.ptr, 8);
        self.store(Operand::Val(ep), Operand::Val(env), IrTy::Ptr);
        Ok(Value::Place(p))
    }

    fn lower_user_method(&mut self, e: &Expr, receiver: &Expr, args: &[Expr], target: &str, ret_ty: &Ty) -> Result<Value, CompileError> {
        let idx = *self.checked.fn_by_name.get(target).ok_or_else(|| CompileError::new(format!("internal error: missing method function '{target}'"), e.span))?;
        let inst = self.checked.functions[idx].clone();
        let mut call_args: Vec<Operand> = Vec::new();
        let mut sret_place: Option<Place> = None;
        if is_aggregate(ret_ty) {
            let p = self.make_temp(ret_ty);
            call_args.push(Operand::Val(p.ptr));
            sret_place = Some(p);
        }
        if inst.params.is_empty() {
            return Err(CompileError::new("internal lowering error: method has no self parameter", e.span));
        }
        let recv_raw_ty = self.checked.expr_ty[&receiver.id].clone();
        let self_pty = inst.params[0].1.clone();
        let recv_op = if matches!(self_pty, Ty::Ref(_, _)) {
            let ptr = if matches!(recv_raw_ty, Ty::Ref(_, _)) {
                let (op, _) = Self::as_scalar(self.lower_value(receiver)?)?;
                match op {
                    Operand::Val(v) => v,
                    _ => return Err(CompileError::new("internal error: reference receiver is not a pointer", receiver.span)),
                }
            } else if is_aggregate(&recv_raw_ty) {
                self.lower_place_any(receiver)?.ptr
            } else if match &receiver.kind {
                ExprKind::Var(_) => matches!(self.checked.var_res.get(&receiver.id), Some(VarRes::Local(_))),
                ExprKind::Field { .. } | ExprKind::Index { .. } => true,
                _ => false,
            } {
                self.lower_place(receiver)?.ptr
            } else {
                let (op, irty) = Self::as_scalar(self.lower_value(receiver)?)?;
                let slot = self.alloc_scalar_slot(&recv_raw_ty);
                self.store(Operand::Val(slot), op, irty);
                slot
            };
            Operand::Val(ptr)
        } else {
            let v = self.lower_value(receiver)?;
            if is_aggregate(&self_pty) {
                let p = Self::as_place(v)?;
                let (sz, al) = (size_of(&self_pty, &self.checked.structs, &self.checked.enums), align_of(&self_pty, &self.checked.structs, &self.checked.enums));
                let slot = self.new_alloca(sz.max(1), al.max(1), None);
                self.memcpy(slot, p.ptr, sz);
                self.kill_place(&p);
                Operand::Val(slot)
            } else {
                Self::as_scalar(v)?.0
            }
        };
        call_args.push(recv_op);
        let mut arg_vals = Vec::new();
        for a in args {
            arg_vals.push(self.lower_value(a)?);
        }
        for (i, (_, pty)) in inst.params.iter().enumerate().skip(1) {
            let v = std::mem::replace(&mut arg_vals[i - 1], Value::Unit);
            if matches!(pty, Ty::Ref(_, _)) {
                let (op, _) = Self::as_scalar(v)?;
                call_args.push(op);
            } else if is_aggregate(pty) {
                let p = Self::as_place(v)?;
                let (sz, al) = (size_of(pty, &self.checked.structs, &self.checked.enums), align_of(pty, &self.checked.structs, &self.checked.enums));
                let slot = self.new_alloca(sz.max(1), al.max(1), None);
                self.memcpy(slot, p.ptr, sz);
                self.kill_place(&p);
                call_args.push(Operand::Val(slot));
            } else {
                let (op, _) = Self::as_scalar(v)?;
                call_args.push(op);
            }
        }
        let ret_ir = if is_aggregate(ret_ty) { IrTy::Unit } else { ir_scalar_ty(ret_ty).unwrap_or(IrTy::Unit) };
        let dst = if ret_ir == IrTy::Unit { None } else { Some(self.fresh()) };
        self.emit(Inst::Call { dst, callee: target.to_string(), args: call_args, ret: ret_ir });
        if let Some(p) = sret_place {
            Ok(Value::Place(p))
        } else if ret_ir == IrTy::Unit {
            Ok(Value::Unit)
        } else {
            Ok(Value::Scalar(Operand::Val(dst.unwrap()), ret_ir))
        }
    }

    fn spill_arg(&mut self, expr: &Expr, ty: &Ty) -> Result<Val, CompileError> {
        let val = self.lower_value(expr)?;
        let sz = size_of(ty, &self.checked.structs, &self.checked.enums);
        let al = align_of(ty, &self.checked.structs, &self.checked.enums);
        if is_aggregate(ty) {
            let p = Self::as_place(val)?;
            let tmp = self.new_alloca(sz.max(1), al.max(1), None);
            self.memcpy(tmp, p.ptr, sz);
            if !is_copy_ty(ty, &self.checked.structs, &self.checked.enums) {
                self.kill_place(&p);
            }
            Ok(tmp)
        } else {
            let (op, irty) = Self::as_scalar(val)?;
            let (ssz, sal) = scalar_size_align(ty);
            let tmp = self.new_alloca(ssz, sal, Some(irty));
            self.store(Operand::Val(tmp), op, irty);
            Ok(tmp)
        }
    }

    fn make_out(&mut self, ty: &Ty) -> Result<(Val, OutSlot), CompileError> {
        if is_aggregate(ty) {
            let p = self.make_temp(ty);
            let ptr = p.ptr;
            Ok((ptr, OutSlot::Place(p)))
        } else {
            let irty = ir_scalar_ty(ty).ok_or_else(|| CompileError::new("internal error: non-scalar output slot", Span::default()))?;
            let (sz, al) = scalar_size_align(ty);
            let slot = self.new_alloca(sz, al, Some(irty));
            Ok((slot, OutSlot::Scalar(slot, irty)))
        }
    }

    fn finish_out(&mut self, slot: OutSlot) -> Value {
        match slot {
            OutSlot::Place(p) => Value::Place(p),
            OutSlot::Scalar(ptr, irty) => {
                let v = self.load(Operand::Val(ptr), irty);
                Value::Scalar(Operand::Val(v), irty)
            }
        }
    }

    fn lower_usize_arg(&mut self, arg: &Expr) -> Result<Operand, CompileError> {
        let (op, irty) = self.lower_scalar(arg)?;
        let ty = self.checked.expr_ty.get(&arg.id).cloned().unwrap_or(Ty::Usize);
        Ok(self.to_index_i64(op, irty, &ty))
    }

    fn str_parts(&mut self, arg: &Expr) -> Result<(Val, Val), CompileError> {
        let sp = Self::as_place(self.lower_value(arg)?)?;
        let ptr = self.load(Operand::Val(sp.ptr), IrTy::Ptr);
        let len = self.load_i64(sp.ptr, 8);
        Ok((ptr, len))
    }

    fn bytes_ref_ptr(&mut self, arg: &Expr) -> Result<Val, CompileError> {
        let (op, _) = self.lower_scalar(arg)?;
        match op {
            Operand::Val(v) => Ok(v),
            _ => Err(CompileError::new("internal error: Bytes reference is not a pointer", arg.span)),
        }
    }

    fn collection_handle(&mut self, rp: Val) -> Val {
        self.load(Operand::Val(rp), IrTy::Ptr)
    }

    // Inline the hot i64 deque ring operations. The ring lives in the caller's
    // stack slot; growth and drop use field-by-value runtime helpers so the
    // ring pointer never escapes and LLVM can keep its fields in registers.
    // Fields match FluxRing in runtime/flux_std.c.
    fn deque_i64_push(&mut self, h: Val, v: Operand, front: bool) {
        let len = self.load_i64(h, 16);
        let cap = self.load_i64(h, 24);
        let full = self.cmp(CmpOp::Eq, Operand::Val(len), Operand::Val(cap), IrTy::I64);
        let slow_bb = self.new_block();
        let fast_bb = self.new_block();
        let merge_bb = self.new_block();
        self.terminate(Term::CondBr { cond: full, t: slow_bb, f: fast_bb });
        self.switch(slow_bb);
        let state = self.new_alloca(24, 8, None);
        let head0 = self.load_i64(h, 8);
        let data0 = self.load(Operand::Val(h), IrTy::Ptr);
        self.extern_call(
            "__flux_deque_grow_i64",
            vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64],
            IrTy::Unit,
            vec![Operand::Val(state), Operand::Val(data0), Operand::Val(head0), Operand::Val(len), Operand::Val(cap)],
            IrTy::Unit,
        );
        let newdata = self.load(Operand::Val(state), IrTy::Ptr);
        let newcap = self.load_i64(state, 8);
        let newhead = self.load_i64(state, 16);
        self.store(Operand::Val(h), Operand::Val(newdata), IrTy::Ptr);
        self.store_i64(h, 8, Operand::Val(newhead));
        self.store_i64(h, 24, Operand::Val(newcap));
        let mask = self.bin(IrBinOp::Sub, Operand::Val(newcap), Operand::int(1), IrTy::I64);
        let idx = if front {
            let sum = self.bin(IrBinOp::Add, Operand::Val(newhead), mask.clone(), IrTy::I64);
            self.bin(IrBinOp::And, sum, mask, IrTy::I64)
        } else {
            let sum = self.bin(IrBinOp::Add, Operand::Val(newhead), Operand::Val(len), IrTy::I64);
            self.bin(IrBinOp::And, sum, mask, IrTy::I64)
        };
        let ep = self.addr_index(Operand::Val(newdata), idx.clone(), 8);
        self.store(Operand::Val(ep), v.clone(), IrTy::I64);
        if front {
            self.store_i64(h, 8, idx);
        }
        let newlen = self.bin(IrBinOp::Add, Operand::Val(len), Operand::int(1), IrTy::I64);
        self.store_i64(h, 16, newlen);
        self.terminate(Term::Br(merge_bb));
        self.switch(fast_bb);
        let mask = self.bin(IrBinOp::Sub, Operand::Val(cap), Operand::int(1), IrTy::I64);
        let head = self.load_i64(h, 8);
        let data = self.load(Operand::Val(h), IrTy::Ptr);
        let idx = if front {
            let sum = self.bin(IrBinOp::Add, Operand::Val(head), mask.clone(), IrTy::I64);
            self.bin(IrBinOp::And, sum, mask, IrTy::I64)
        } else {
            let sum = self.bin(IrBinOp::Add, Operand::Val(head), Operand::Val(len), IrTy::I64);
            self.bin(IrBinOp::And, sum, mask, IrTy::I64)
        };
        let ep = self.addr_index(Operand::Val(data), idx.clone(), 8);
        self.store(Operand::Val(ep), v, IrTy::I64);
        if front {
            self.store_i64(h, 8, idx);
        }
        let newlen = self.bin(IrBinOp::Add, Operand::Val(len), Operand::int(1), IrTy::I64);
        self.store_i64(h, 16, newlen);
        self.terminate(Term::Br(merge_bb));
        self.switch(merge_bb);
    }

    fn deque_i64_pop(&mut self, h: Val, def: Operand, front: bool) -> Value {
        let slot = self.new_alloca(8, 8, Some(IrTy::I64));
        let len = self.load_i64(h, 16);
        let empty = self.cmp(CmpOp::Eq, Operand::Val(len), Operand::int(0), IrTy::I64);
        let empty_bb = self.new_block();
        let fast_bb = self.new_block();
        let merge_bb = self.new_block();
        self.terminate(Term::CondBr { cond: empty, t: empty_bb, f: fast_bb });
        self.switch(empty_bb);
        self.store(Operand::Val(slot), def, IrTy::I64);
        self.terminate(Term::Br(merge_bb));
        self.switch(fast_bb);
        let cap = self.load_i64(h, 24);
        let mask = self.bin(IrBinOp::Sub, Operand::Val(cap), Operand::int(1), IrTy::I64);
        let data = self.load(Operand::Val(h), IrTy::Ptr);
        let head = self.load_i64(h, 8);
        let idx = if front {
            Operand::Val(head)
        } else {
            let sum = self.bin(IrBinOp::Add, Operand::Val(head), Operand::Val(len), IrTy::I64);
            let last = self.bin(IrBinOp::Sub, sum, Operand::int(1), IrTy::I64);
            self.bin(IrBinOp::And, last, mask.clone(), IrTy::I64)
        };
        let ep = self.addr_index(Operand::Val(data), idx, 8);
        let v = self.load(Operand::Val(ep), IrTy::I64);
        self.store(Operand::Val(slot), Operand::Val(v), IrTy::I64);
        if front {
            let next = self.bin(IrBinOp::Add, Operand::Val(head), Operand::int(1), IrTy::I64);
            let newhead = self.bin(IrBinOp::And, next, mask, IrTy::I64);
            self.store_i64(h, 8, newhead);
        }
        let newlen = self.bin(IrBinOp::Sub, Operand::Val(len), Operand::int(1), IrTy::I64);
        self.store_i64(h, 16, newlen);
        self.terminate(Term::Br(merge_bb));
        self.switch(merge_bb);
        let out = self.load(Operand::Val(slot), IrTy::I64);
        Value::Scalar(Operand::Val(out), IrTy::I64)
    }

    fn i32_to_bool(&mut self, v: Val) -> Value {
        let cond = self.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I32);
        Value::Scalar(cond, IrTy::Bool)
    }

    fn lower_len_operand(&mut self, ty: &Ty, rp: Val) -> Result<Operand, CompileError> {
        match ty {
            Ty::Str | Ty::String | Ty::Vec(_) | Ty::Bytes => Ok(Operand::Val(self.load_i64(rp, 8))),
            Ty::Array(_, n) => Ok(Operand::int(*n as i128)),
            Ty::HashMap(_, _) | Ty::HashSet(_) => {
                let h = self.collection_handle(rp);
                let v = self.extern_call("__flux_hashmap_len", vec![IrTy::Ptr], IrTy::I64, vec![Operand::Val(h)], IrTy::I64).unwrap();
                Ok(Operand::Val(v))
            }
            Ty::Deque(_) => {
                let v = self.load_i64(rp, 16);
                Ok(Operand::Val(v))
            }
            Ty::Queue(_) => {
                let h = self.collection_handle(rp);
                let v = self.extern_call("__flux_deque_len", vec![IrTy::Ptr], IrTy::I64, vec![Operand::Val(h)], IrTy::I64).unwrap();
                Ok(Operand::Val(v))
            }
            Ty::PriorityQueue(_) => {
                let h = self.collection_handle(rp);
                let v = self.extern_call("__flux_pq_len", vec![IrTy::Ptr], IrTy::I64, vec![Operand::Val(h)], IrTy::I64).unwrap();
                Ok(Operand::Val(v))
            }
            Ty::LinkedList(_) => {
                let h = self.collection_handle(rp);
                let v = self.extern_call("__flux_linked_list_len", vec![IrTy::Ptr], IrTy::I64, vec![Operand::Val(h)], IrTy::I64).unwrap();
                Ok(Operand::Val(v))
            }
            _ => Err(CompileError::new("internal error: len on unsupported receiver", Span::default())),
        }
    }

    fn lower_builtin(&mut self, e: &Expr, b: Builtin, args: &[Expr], ret_ty: Ty) -> Result<Value, CompileError> {
        match b {
            Builtin::VecNew => {
                let p = self.make_temp(&ret_ty);
                self.store(Operand::Val(p.ptr), Operand::Const(Const::Null), IrTy::Ptr);
                self.store_i64(p.ptr, 8, Operand::int(0));
                self.store_i64(p.ptr, 16, Operand::int(0));
                Ok(Value::Place(p))
            }
            Builtin::VecWithCapacity => {
                let (n, nty) = self.lower_scalar(&args[0])?;
                let n64 = self.to_index_i64(n, nty, &self.checked.expr_ty[&args[0].id].clone());
                let Ty::Vec(elem) = &ret_ty else { return Err(CompileError::new("internal error: vec_with_capacity return type", e.span)); };
                let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                let eal = align_of(elem, &self.checked.structs, &self.checked.enums);
                let p = self.make_temp(&ret_ty);
                let data = self
                    .extern_call(
                        "__flux_vec_alloc",
                        vec![IrTy::I64, IrTy::I64, IrTy::I64],
                        IrTy::Ptr,
                        vec![n64.clone(), Operand::int(esz as i128), Operand::int(eal as i128)],
                        IrTy::Ptr,
                    )
                    .unwrap();
                self.store(Operand::Val(p.ptr), Operand::Val(data), IrTy::Ptr);
                self.store_i64(p.ptr, 8, Operand::int(0));
                self.store_i64(p.ptr, 16, n64);
                Ok(Value::Place(p))
            }
            Builtin::StringNew => {
                let p = self.make_temp(&ret_ty);
                self.extern_call("__flux_string_new", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(p.ptr)], IrTy::Unit);
                Ok(Value::Place(p))
            }
            Builtin::StringFrom => {
                let sp = Self::as_place(self.lower_value(&args[0])?)?;
                let ptr = self.load(Operand::Val(sp.ptr), IrTy::Ptr);
                let len = self.load_i64(sp.ptr, 8);
                let p = self.make_temp(&ret_ty);
                self.extern_call(
                    "__flux_string_from",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(ptr), Operand::Val(len), Operand::Val(p.ptr)],
                    IrTy::Unit,
                );
                Ok(Value::Place(p))
            }
            Builtin::Format => self.lower_format(args),
            Builtin::ReadFile => {
                let (path_tmp, path, plen) = self.lower_text_temp(&args[0])?;
                let p = self.make_temp(&ret_ty);
                self.extern_call(
                    "__flux_read_file",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr],
                    IrTy::Unit,
                    vec![path, plen, Operand::Val(p.ptr)],
                    IrTy::Unit,
                );
                self.free_temp_string(path_tmp);
                Ok(Value::Place(p))
            }
            Builtin::WriteFile => {
                let (path_tmp, path, plen) = self.lower_text_temp(&args[0])?;
                let (data_tmp, data, dlen) = self.lower_text_temp(&args[1])?;
                self.extern_call(
                    "__flux_write_file",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![path, plen, data, dlen],
                    IrTy::Unit,
                );
                self.free_temp_string(path_tmp);
                self.free_temp_string(data_tmp);
                Ok(Value::Unit)
            }
            Builtin::Args => {
                let p = self.make_temp(&ret_ty);
                self.extern_call(
                    "__flux_args_vec",
                    vec![IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(p.ptr)],
                    IrTy::Unit,
                );
                Ok(Value::Place(p))
            }
            Builtin::EnvVar => {
                let (name_tmp, name, nlen) = self.lower_text_temp(&args[0])?;
                let p = self.make_temp(&ret_ty);
                self.extern_call(
                    "__flux_env_get",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr],
                    IrTy::Unit,
                    vec![name, nlen, Operand::Val(p.ptr)],
                    IrTy::Unit,
                );
                self.free_temp_string(name_tmp);
                Ok(Value::Place(p))
            }
            Builtin::EnvOr => {
                let (name_tmp, name, nlen) = self.lower_text_temp(&args[0])?;
                let (def_tmp, def, dlen) = self.lower_text_temp(&args[1])?;
                let p = self.make_temp(&ret_ty);
                self.extern_call(
                    "__flux_env_or",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr],
                    IrTy::Unit,
                    vec![name, nlen, def, dlen, Operand::Val(p.ptr)],
                    IrTy::Unit,
                );
                self.free_temp_string(name_tmp);
                self.free_temp_string(def_tmp);
                Ok(Value::Place(p))
            }
            Builtin::EnvHas => {
                let (name_tmp, name, nlen) = self.lower_text_temp(&args[0])?;
                let v = self
                    .extern_call("__flux_env_has", vec![IrTy::Ptr, IrTy::I64], IrTy::I32, vec![name, nlen], IrTy::I32)
                    .unwrap();
                self.free_temp_string(name_tmp);
                let yes = self.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I32);
                Ok(Value::Scalar(yes, IrTy::Bool))
            }
            Builtin::SetEnv => {
                let (name_tmp, name, nlen) = self.lower_text_temp(&args[0])?;
                let (value_tmp, value, vlen) = self.lower_text_temp(&args[1])?;
                let v = self
                    .extern_call(
                        "__flux_set_env",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64],
                        IrTy::I32,
                        vec![name, nlen, value, vlen],
                        IrTy::I32,
                    )
                    .unwrap();
                self.free_temp_string(name_tmp);
                self.free_temp_string(value_tmp);
                let yes = self.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I32);
                Ok(Value::Scalar(yes, IrTy::Bool))
            }
            Builtin::ParseI64 | Builtin::ParseU64 | Builtin::ParseF64 => {
                let (text_tmp, text, len) = self.lower_text_temp(&args[0])?;
                let (name, irty) = match b {
                    Builtin::ParseI64 => ("__flux_parse_i64", IrTy::I64),
                    Builtin::ParseU64 => ("__flux_parse_u64", IrTy::I64),
                    _ => ("__flux_parse_f64", IrTy::F64),
                };
                let v = self
                    .extern_call(name, vec![IrTy::Ptr, IrTy::I64], irty, vec![text, len], irty)
                    .unwrap();
                self.free_temp_string(text_tmp);
                Ok(Value::Scalar(Operand::Val(v), irty))
            }
            Builtin::Print | Builtin::Println => {
                let aty = self.checked.expr_ty[&args[0].id].clone();
                self.lower_print_arg(&args[0], &aty)?;
                if b == Builtin::Println {
                    self.extern_call("__flux_print_newline", vec![], IrTy::Unit, vec![], IrTy::Unit);
                }
                Ok(Value::Unit)
            }
            Builtin::PtrRead => {
                let (ptrop, _) = self.lower_scalar(&args[0])?;
                let irty = ir_scalar_ty(&ret_ty).ok_or_else(|| CompileError::new("internal error: ptr_read return type", e.span))?;
                let v = self.load(ptrop, irty);
                Ok(Value::Scalar(Operand::Val(v), irty))
            }
            Builtin::PtrWrite => {
                let (ptrop, _) = self.lower_scalar(&args[0])?;
                let (vo, irty) = self.lower_scalar(&args[1])?;
                self.store(ptrop, vo, irty);
                Ok(Value::Unit)
            }
            Builtin::Exit => {
                let (co, cty) = self.lower_scalar(&args[0])?;
                let c32 = if cty == IrTy::I32 { co } else { self.cast(CastOp::Trunc, co, cty, IrTy::I32) };
                self.decl_runtime("__flux_exit", vec![IrTy::I32], IrTy::Unit);
                self.emit(Inst::Call { dst: None, callee: "__flux_exit".into(), args: vec![c32], ret: IrTy::Unit });
                self.terminate(Term::Unreachable);
                Ok(Value::Unit)
            }
            Builtin::Join => {
                let tp = Self::as_place(self.lower_value(&args[0])?)?;
                let handle = self.load(Operand::Val(tp.ptr), IrTy::Ptr);
                self.kill_place(&tp);
                self.store(Operand::Val(tp.ptr), Operand::Const(Const::Null), IrTy::Ptr);
                if ret_ty == Ty::Unit {
                    self.extern_call(
                        "__flux_task_join",
                        vec![IrTy::Ptr, IrTy::Ptr],
                        IrTy::Unit,
                        vec![Operand::Val(handle), Operand::Const(Const::Null)],
                        IrTy::Unit,
                    );
                    return Ok(Value::Unit);
                }
                if is_aggregate(&ret_ty) {
                    let p = self.make_temp(&ret_ty);
                    self.extern_call(
                        "__flux_task_join",
                        vec![IrTy::Ptr, IrTy::Ptr],
                        IrTy::Unit,
                        vec![Operand::Val(handle), Operand::Val(p.ptr)],
                        IrTy::Unit,
                    );
                    return Ok(Value::Place(p));
                }
                let irty = ir_scalar_ty(&ret_ty).ok_or_else(|| CompileError::new("internal error: join return type", e.span))?;
                let (sz, al) = scalar_size_align(&ret_ty);
                let out_slot = self.new_alloca(sz.max(1), al.max(1), Some(irty));
                self.extern_call(
                    "__flux_task_join",
                    vec![IrTy::Ptr, IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(handle), Operand::Val(out_slot)],
                    IrTy::Unit,
                );
                let v = self.load(Operand::Val(out_slot), irty);
                Ok(Value::Scalar(Operand::Val(v), irty))
            }
            Builtin::TimeNs => {
                let v = self.extern_call("__flux_time_ns", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            Builtin::Threads => {
                let v = self.extern_call("__flux_threads", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            Builtin::Cancel => {
                let tp = Self::as_place(self.lower_value(&args[0])?)?;
                let handle = self.load(Operand::Val(tp.ptr), IrTy::Ptr);
                self.kill_place(&tp);
                self.store(Operand::Val(tp.ptr), Operand::Const(Const::Null), IrTy::Ptr);
                self.extern_call("__flux_task_cancel", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(handle)], IrTy::Unit);
                Ok(Value::Unit)
            }
            Builtin::ShutdownThreads => {
                self.extern_call("__flux_pool_shutdown", vec![], IrTy::Unit, vec![], IrTy::Unit);
                Ok(Value::Unit)
            }
            Builtin::ParSum => {
                let (data, len, elem) = self.collection_ref_data(&args[0])?;
                let (esz, _) = self.par_elem_layout(&elem);
                let res = self
                    .extern_call(
                        "__flux_par_sum_whole",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::I64],
                        IrTy::I64,
                        vec![Operand::Val(data), len, Operand::int(esz as i128)],
                        IrTy::I64,
                    )
                    .unwrap();
                let irty = ir_scalar_ty(&ret_ty).ok_or_else(|| CompileError::new("internal error: par_sum return type", e.span))?;
                let out = if irty == IrTy::I32 {
                    self.cast(CastOp::Trunc, Operand::Val(res), IrTy::I64, IrTy::I32)
                } else {
                    Operand::Val(res)
                };
                Ok(Value::Scalar(out, irty))
            }
            Builtin::ParScale | Builtin::ParFill => {
                let (data, len, elem) = self.collection_ref_data(&args[0])?;
                let scalar = self.par_scalar_bits(&args[1], &elem)?;
                let (esz, fl) = self.par_elem_layout(&elem);
                let fname = if b == Builtin::ParScale { "__flux_par_scale_whole" } else { "__flux_par_fill_whole" };
                self.extern_call(
                    fname,
                    vec![IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(data), len, Operand::int(esz as i128), Operand::int(fl as i128), scalar],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            Builtin::ParAdd => {
                let (dptr, dlen, delem) = self.collection_ref_data(&args[0])?;
                let (aptr, alen, aelem) = self.collection_ref_data(&args[1])?;
                let (bptr, blen, belem) = self.collection_ref_data(&args[2])?;
                if aelem != delem || belem != delem {
                    return Err(CompileError::new("internal error: par_add element type mismatch", e.span));
                }
                let (esz, fl) = self.par_elem_layout(&delem);
                self.extern_call(
                    "__flux_par_add_collections",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![
                        Operand::Val(dptr),
                        dlen,
                        Operand::Val(aptr),
                        alen,
                        Operand::Val(bptr),
                        blen,
                        Operand::int(esz as i128),
                        Operand::int(fl as i128),
                    ],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            Builtin::ParMatmul => {
                let (cptr, clen, celem) = self.collection_ref_data(&args[0])?;
                let (aptr, alen, aelem) = self.collection_ref_data(&args[1])?;
                let (bptr, blen, belem) = self.collection_ref_data(&args[2])?;
                if celem != Ty::F64 || aelem != Ty::F64 || belem != Ty::F64 {
                    return Err(CompileError::new("internal error: par_matmul element type mismatch", e.span));
                }
                let nty = self.checked.expr_ty[&args[3].id].clone();
                let (no, nirty) = self.lower_scalar(&args[3])?;
                let n64 = self.to_index_i64(no, nirty, &nty);
                self.extern_call(
                    "__flux_par_matmul",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(cptr), clen, Operand::Val(aptr), alen, Operand::Val(bptr), blen, n64],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            Builtin::HashMapNew | Builtin::HashMapWithCapacity => {
                let Ty::HashMap(k, v) = &ret_ty else { return Err(CompileError::new("internal error: hash_map_new return type", e.span)); };
                let k = (**k).clone();
                let v = (**v).clone();
                let kk = k.std_kind().unwrap_or_else(|| if matches!(k, Ty::String) { 8 } else { 9 });
                let vk = v.std_kind().unwrap_or_else(|| if matches!(v, Ty::String) { 8 } else { 9 });
                let ksize = size_of(&k, &self.checked.structs, &self.checked.enums);
                let vsize = size_of(&v, &self.checked.structs, &self.checked.enums);
                let kdrop = self.type_drop_callback(&k);
                let kclone = self.type_clone_callback(&k);
                let vdrop = self.type_drop_callback(&v);
                let vclone = self.type_clone_callback(&v);
                let cap = if b == Builtin::HashMapWithCapacity { self.lower_usize_arg(&args[0])? } else { Operand::int(0) };
                let p = self.make_temp(&ret_ty);
                let h = self.extern_call(
                    "__flux_hashmap_new_ex",
                    vec![IrTy::I32, IrTy::I32, IrTy::I64, IrTy::I64, IrTy::Ptr, IrTy::Ptr, IrTy::Ptr, IrTy::Ptr, IrTy::I64],
                    IrTy::Ptr,
                    vec![
                        Operand::int(kk as i128), Operand::int(vk as i128),
                        Operand::int(ksize as i128), Operand::int(vsize as i128),
                        kdrop, kclone, vdrop, vclone, cap,
                    ],
                    IrTy::Ptr,
                ).unwrap();
                self.store(Operand::Val(p.ptr), Operand::Val(h), IrTy::Ptr);
                Ok(Value::Place(p))
            }
            Builtin::HashSetNew | Builtin::HashSetWithCapacity => {
                let Ty::HashSet(k) = &ret_ty else { return Err(CompileError::new("internal error: hash_set_new return type", e.span)); };
                let kk = k.std_kind().ok_or_else(|| CompileError::new("internal error: invalid HashSet key kind", e.span))?;
                let cap = if b == Builtin::HashSetWithCapacity { self.lower_usize_arg(&args[0])? } else { Operand::int(0) };
                let p = self.make_temp(&ret_ty);
                let h = self.extern_call(
                    "__flux_hashset_new",
                    vec![IrTy::I32, IrTy::I64],
                    IrTy::Ptr,
                    vec![Operand::int(kk as i128), cap],
                    IrTy::Ptr,
                ).unwrap();
                self.store(Operand::Val(p.ptr), Operand::Val(h), IrTy::Ptr);
                Ok(Value::Place(p))
            }
            Builtin::DequeNew | Builtin::DequeWithCapacity | Builtin::QueueNew
            | Builtin::QueueWithCapacity | Builtin::PriorityQueueNew | Builtin::LinkedListNew => {
                let elem = match &ret_ty {
                    Ty::Deque(t) | Ty::Queue(t) | Ty::PriorityQueue(t) | Ty::LinkedList(t) => (**t).clone(),
                    _ => return Err(CompileError::new("internal error: collection constructor return type", e.span)),
                };
                let esz = size_of(&elem, &self.checked.structs, &self.checked.enums);
                let eal = align_of(&elem, &self.checked.structs, &self.checked.enums);
                let with_cap = matches!(b, Builtin::DequeWithCapacity | Builtin::QueueWithCapacity);
                let cap = if with_cap { self.lower_usize_arg(&args[0])? } else { Operand::int(0) };
                if matches!(ret_ty, Ty::Deque(_)) {
                    let drop = self.type_drop_callback(&elem);
                    let clone = self.type_clone_callback(&elem);
                    let p = self.make_temp(&ret_ty);
                    let cap_val = self.extern_call(
                        "__flux_deque_cap_for",
                        vec![IrTy::I64],
                        IrTy::I64,
                        vec![cap],
                        IrTy::I64,
                    ).unwrap();
                    let data = self.extern_call(
                        "__flux_deque_alloc_data",
                        vec![IrTy::I64, IrTy::I64, IrTy::I64],
                        IrTy::Ptr,
                        vec![Operand::Val(cap_val), Operand::int(esz as i128), Operand::int(eal as i128)],
                        IrTy::Ptr,
                    ).unwrap();
                    self.store(Operand::Val(p.ptr), Operand::Val(data), IrTy::Ptr);
                    self.store_i64(p.ptr, 8, Operand::int(0));
                    self.store_i64(p.ptr, 16, Operand::int(0));
                    self.store_i64(p.ptr, 24, Operand::Val(cap_val));
                    self.store_i64(p.ptr, 32, Operand::int(esz as i128));
                    let drop_slot = self.addr(p.ptr, 40);
                    self.store(Operand::Val(drop_slot), drop, IrTy::Ptr);
                    let clone_slot = self.addr(p.ptr, 48);
                    self.store(Operand::Val(clone_slot), clone, IrTy::Ptr);
                    return Ok(Value::Place(p));
                }
                let p = self.make_temp(&ret_ty);
                let h = match &ret_ty {
                    Ty::Deque(_) => unreachable!(),
                    Ty::Queue(_) => self.extern_call(
                        "__flux_queue_new",
                        vec![IrTy::I64, IrTy::I64, IrTy::I64],
                        IrTy::Ptr,
                        vec![Operand::int(esz as i128), Operand::int(eal as i128), cap],
                        IrTy::Ptr,
                    ).unwrap(),
                    Ty::PriorityQueue(_) => {
                        let kind = elem.std_kind().ok_or_else(|| CompileError::new("internal error: invalid PriorityQueue kind", e.span))?;
                        self.extern_call(
                            "__flux_pq_new",
                            vec![IrTy::I32, IrTy::I64, IrTy::I64],
                            IrTy::Ptr,
                            vec![Operand::int(kind as i128), Operand::int(esz as i128), cap],
                            IrTy::Ptr,
                        ).unwrap()
                    }
                    _ => {
                        let drop = self.type_drop_callback(&elem);
                        let clone = self.type_clone_callback(&elem);
                        self.extern_call(
                            "__flux_linked_list_new_ex",
                            vec![IrTy::I64, IrTy::I64, IrTy::Ptr, IrTy::Ptr],
                            IrTy::Ptr,
                            vec![Operand::int(esz as i128), Operand::int(eal as i128), drop, clone],
                            IrTy::Ptr,
                        ).unwrap()
                    }
                };
                self.store(Operand::Val(p.ptr), Operand::Val(h), IrTy::Ptr);
                Ok(Value::Place(p))
            }
            Builtin::BytesNew => {
                let p = self.make_temp(&ret_ty);
                self.extern_call("__flux_bytes_new", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(p.ptr)], IrTy::Unit);
                Ok(Value::Place(p))
            }
            Builtin::BytesWithCapacity => {
                let cap = self.lower_usize_arg(&args[0])?;
                let p = self.make_temp(&ret_ty);
                self.extern_call("__flux_bytes_with_capacity", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(p.ptr), cap], IrTy::Unit);
                Ok(Value::Place(p))
            }
            Builtin::BytesFromStr => {
                let (ptr, len) = self.str_parts(&args[0])?;
                let p = self.make_temp(&ret_ty);
                self.extern_call(
                    "__flux_bytes_from_str",
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(p.ptr), Operand::Val(ptr), Operand::Val(len)],
                    IrTy::Unit,
                );
                Ok(Value::Place(p))
            }
            Builtin::Sort | Builtin::SortUnstable => {
                let (data, len, elem) = self.collection_ref_data(&args[0])?;
                let kind = elem.std_kind().ok_or_else(|| CompileError::new("internal error: invalid sort element kind", e.span))?;
                let name = if b == Builtin::Sort { "__flux_sort_data" } else { "__flux_sort_unstable_data" };
                self.extern_call(
                    name,
                    vec![IrTy::Ptr, IrTy::I64, IrTy::I32],
                    IrTy::Unit,
                    vec![Operand::Val(data), len, Operand::int(kind as i128)],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            Builtin::BinarySearch => {
                let (data, len, elem) = self.collection_ref_data(&args[0])?;
                let kind = elem.std_kind().ok_or_else(|| CompileError::new("internal error: invalid binary_search element kind", e.span))?;
                let valptr = self.spill_arg(&args[1], &elem)?;
                let r = self.extern_call(
                    "__flux_binary_search",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::I32, IrTy::Ptr],
                    IrTy::I64,
                    vec![Operand::Val(data), len, Operand::int(kind as i128), Operand::Val(valptr)],
                    IrTy::I64,
                ).unwrap();
                Ok(Value::Scalar(Operand::Val(r), IrTy::I64))
            }
            Builtin::Dedup => {
                let arg_ty = self.checked.expr_ty.get(&args[0].id).cloned().unwrap_or(Ty::Unit);
                let kind = match &arg_ty {
                    Ty::Ref(inner, _) => match &**inner {
                        Ty::Vec(elem) => elem.std_kind().ok_or_else(|| CompileError::new("internal error: invalid dedup element kind", e.span))?,
                        _ => return Err(CompileError::new("internal error: dedup requires Vec", e.span)),
                    },
                    _ => return Err(CompileError::new("internal error: dedup requires reference", e.span)),
                };
                let (op, _) = self.lower_scalar(&args[0])?;
                let ptr = match op {
                    Operand::Val(v) => v,
                    _ => return Err(CompileError::new("internal error: dedup reference is not a pointer", e.span)),
                };
                let r = self.extern_call(
                    "__flux_vec_dedup",
                    vec![IrTy::Ptr, IrTy::I32],
                    IrTy::I64,
                    vec![Operand::Val(ptr), Operand::int(kind as i128)],
                    IrTy::I64,
                ).unwrap();
                Ok(Value::Scalar(Operand::Val(r), IrTy::I64))
            }
            Builtin::HashI64 => {
                let (v, _) = self.lower_scalar(&args[0])?;
                let h = self.extern_call("__flux_hash_i64", vec![IrTy::I64], IrTy::I64, vec![v], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(h), IrTy::I64))
            }
            Builtin::HashStr => {
                let (ptr, len) = self.str_parts(&args[0])?;
                let h = self.extern_call("__flux_hash_str", vec![IrTy::Ptr, IrTy::I64], IrTy::I64, vec![Operand::Val(ptr), Operand::Val(len)], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(h), IrTy::I64))
            }
            Builtin::SumF64 | Builtin::SumF32 | Builtin::MeanF64 | Builtin::VarianceF64
            | Builtin::StddevF64 | Builtin::MinF64 | Builtin::MaxF64
            | Builtin::ParSumF64 | Builtin::ParSumF32 | Builtin::ParMinF64 | Builtin::ParMaxF64 => {
                let (data, len, _) = self.collection_ref_data(&args[0])?;
                let (name, irty) = match b {
                    Builtin::SumF64 => ("__flux_sum_f64", IrTy::F64),
                    Builtin::SumF32 => ("__flux_sum_f32", IrTy::F32),
                    Builtin::MeanF64 => ("__flux_mean_f64", IrTy::F64),
                    Builtin::VarianceF64 => ("__flux_variance_f64", IrTy::F64),
                    Builtin::StddevF64 => ("__flux_stddev_f64", IrTy::F64),
                    Builtin::MinF64 => ("__flux_min_f64", IrTy::F64),
                    Builtin::MaxF64 => ("__flux_max_f64", IrTy::F64),
                    Builtin::ParSumF64 => ("__flux_par_sum_f64", IrTy::F64),
                    Builtin::ParSumF32 => ("__flux_par_sum_f32", IrTy::F32),
                    Builtin::ParMinF64 => ("__flux_par_min_f64", IrTy::F64),
                    _ => ("__flux_par_max_f64", IrTy::F64),
                };
                let v = self.extern_call(name, vec![IrTy::Ptr, IrTy::I64], irty, vec![Operand::Val(data), len], irty).unwrap();
                Ok(Value::Scalar(Operand::Val(v), irty))
            }
            Builtin::DotF64 | Builtin::DotF32 | Builtin::ParDotF64 | Builtin::ParDotF32 => {
                let (a_data, a_len, _) = self.collection_ref_data(&args[0])?;
                let (b_data, b_len, _) = self.collection_ref_data(&args[1])?;
                let (name, irty) = match b {
                    Builtin::DotF64 => ("__flux_dot_f64", IrTy::F64),
                    Builtin::DotF32 => ("__flux_dot_f32", IrTy::F32),
                    Builtin::ParDotF64 => ("__flux_par_dot_f64", IrTy::F64),
                    _ => ("__flux_par_dot_f32", IrTy::F32),
                };
                let v = self.extern_call(
                    name,
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64],
                    irty,
                    vec![Operand::Val(a_data), a_len, Operand::Val(b_data), b_len],
                    irty,
                ).unwrap();
                Ok(Value::Scalar(Operand::Val(v), irty))
            }
            Builtin::MatmulF64 | Builtin::MatmulF32 => {
                let (c, clen, _) = self.collection_ref_data(&args[0])?;
                let (a, alen, _) = self.collection_ref_data(&args[1])?;
                let (bm, blen, _) = self.collection_ref_data(&args[2])?;
                let (no, nty) = self.lower_scalar(&args[3])?;
                let n_ty = self.checked.expr_ty.get(&args[3].id).cloned().unwrap_or(Ty::Usize);
                let n = self.to_index_i64(no, nty, &n_ty);
                let name = if b == Builtin::MatmulF64 { "__flux_matmul_f64" } else { "__flux_matmul_f32" };
                self.extern_call(
                    name,
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(c), clen, Operand::Val(a), alen, Operand::Val(bm), blen, n],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            Builtin::RleEncode | Builtin::RleDecode => {
                let inp = self.bytes_ref_ptr(&args[0])?;
                let p = self.make_temp(&ret_ty);
                let name = if b == Builtin::RleEncode { "__flux_rle_encode" } else { "__flux_rle_decode" };
                self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(inp), Operand::Val(p.ptr)], IrTy::Unit);
                Ok(Value::Place(p))
            }
            Builtin::Crc32 => {
                let inp = self.bytes_ref_ptr(&args[0])?;
                let v = self.extern_call("__flux_crc32", vec![IrTy::Ptr], IrTy::I64, vec![Operand::Val(inp)], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            Builtin::ChannelNew => {
                let (cap, _) = self.lower_scalar(&args[0])?;
                let h = self
                    .extern_call("__flux_channel_new", vec![IrTy::I64], IrTy::I64, vec![cap], IrTy::I64)
                    .unwrap();
                Ok(Value::Scalar(Operand::Val(h), IrTy::I64))
            }
            Builtin::ChannelSend => {
                let (h, _) = self.lower_scalar(&args[0])?;
                let (v, _) = self.lower_scalar(&args[1])?;
                self.extern_call("__flux_channel_send", vec![IrTy::I64, IrTy::I64], IrTy::Unit, vec![h, v], IrTy::Unit);
                Ok(Value::Unit)
            }
            Builtin::ChannelRecv => {
                let (h, _) = self.lower_scalar(&args[0])?;
                let v = self
                    .extern_call("__flux_channel_recv", vec![IrTy::I64], IrTy::I64, vec![h], IrTy::I64)
                    .unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            Builtin::ChannelClose => {
                let (h, _) = self.lower_scalar(&args[0])?;
                self.extern_call("__flux_channel_close", vec![IrTy::I64], IrTy::Unit, vec![h], IrTy::Unit);
                Ok(Value::Unit)
            }
        }
    }

    // Evaluate a str/String argument and copy it into an owned temporary before
    // later arguments run. Earlier arguments must stay valid if a later
    // argument mutates or reallocates the same String.
    fn lower_text_temp(&mut self, e: &Expr) -> Result<(Val, Operand, Operand), CompileError> {
        let src = self.lower_place_any(e)?;
        let ptr = self.load(Operand::Val(src.ptr), IrTy::Ptr);
        let len = self.load_i64(src.ptr, 8);
        let p = self.make_temp(&Ty::String);
        self.extern_call(
            "__flux_string_from",
            vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr],
            IrTy::Unit,
            vec![Operand::Val(ptr), Operand::Val(len), Operand::Val(p.ptr)],
            IrTy::Unit,
        );
        let snap_ptr = self.load(Operand::Val(p.ptr), IrTy::Ptr);
        let snap_len = self.load_i64(p.ptr, 8);
        Ok((p.ptr, Operand::Val(snap_ptr), Operand::Val(snap_len)))
    }

    fn free_temp_string(&mut self, ptr: Val) {
        self.extern_call(
            "__flux_string_free",
            vec![IrTy::Ptr],
            IrTy::Unit,
            vec![Operand::Val(ptr)],
            IrTy::Unit,
        );
    }

    fn lower_format(&mut self, args: &[Expr]) -> Result<Value, CompileError> {
        let (fmt_tmp, fmt, fmt_len) = self.lower_text_temp(&args[0])?;
        let nargs = args.len() - 1;
        let parts = self.new_alloca((nargs.max(1) * 16) as u64, 8, None);
        let mut temps: Vec<Val> = vec![fmt_tmp];
        for (i, arg) in args.iter().skip(1).enumerate() {
            let aty = self.checked.expr_ty.get(&arg.id).cloned().unwrap_or(Ty::Unit);
            let (ptr, len) = if matches!(aty, Ty::Str | Ty::String) {
                let (tmp, ptr, len) = self.lower_text_temp(arg)?;
                temps.push(tmp);
                (ptr, len)
            } else {
                let s = self.make_temp(&Ty::String);
                self.extern_call(
                    "__flux_string_new",
                    vec![IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(s.ptr)],
                    IrTy::Unit,
                );
                self.render_expr_to_string(arg, &aty, s.ptr)?;
                let ptr = self.load(Operand::Val(s.ptr), IrTy::Ptr);
                let len = self.load_i64(s.ptr, 8);
                temps.push(s.ptr);
                (Operand::Val(ptr), Operand::Val(len))
            };
            let off = (i * 16) as u64;
            let slot = self.addr(parts, off);
            self.store(Operand::Val(slot), ptr, IrTy::Ptr);
            let slot_len = self.addr(parts, off + 8);
            self.store(Operand::Val(slot_len), len, IrTy::I64);
        }
        let out = self.make_temp(&Ty::String);
        self.extern_call(
            "__flux_format",
            vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr],
            IrTy::Unit,
            vec![fmt, fmt_len, Operand::Val(parts), Operand::int(nargs as i128), Operand::Val(out.ptr)],
            IrTy::Unit,
        );
        for t in temps {
            self.free_temp_string(t);
        }
        Ok(Value::Place(out))
    }

    fn string_push_literal(&mut self, out: Val, text: &str) {
        if text.is_empty() {
            return;
        }
        let g = self.module.add_string(text.as_bytes());
        self.extern_call(
            "__flux_string_push_str",
            vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64],
            IrTy::Unit,
            vec![
                Operand::Val(out),
                Operand::Const(Const::GlobalPtr(g)),
                Operand::int(text.len() as i128),
            ],
            IrTy::Unit,
        );
    }

    fn string_push_scalar(&mut self, out: Val, ty: &Ty, op: Operand, irty: IrTy) {
        match ty {
            Ty::Bool => {
                let z = self.cast(CastOp::ZExt, op, IrTy::Bool, IrTy::I32);
                self.extern_call(
                    "__flux_string_push_bool",
                    vec![IrTy::Ptr, IrTy::I32],
                    IrTy::Unit,
                    vec![Operand::Val(out), z],
                    IrTy::Unit,
                );
            }
            Ty::I32 => {
                let z = self.cast(CastOp::SExt, op, IrTy::I32, IrTy::I64);
                self.extern_call(
                    "__flux_string_push_i64",
                    vec![IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(out), z],
                    IrTy::Unit,
                );
            }
            Ty::I64 => {
                self.extern_call(
                    "__flux_string_push_i64",
                    vec![IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(out), op],
                    IrTy::Unit,
                );
            }
            Ty::U64 | Ty::Usize => {
                self.extern_call(
                    "__flux_string_push_u64",
                    vec![IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(out), op],
                    IrTy::Unit,
                );
            }
            Ty::F32 => {
                let d = self.cast(CastOp::FPExt, op, IrTy::F32, IrTy::F64);
                self.extern_call(
                    "__flux_string_push_f64",
                    vec![IrTy::Ptr, IrTy::F64],
                    IrTy::Unit,
                    vec![Operand::Val(out), d],
                    IrTy::Unit,
                );
            }
            Ty::F64 => {
                self.extern_call(
                    "__flux_string_push_f64",
                    vec![IrTy::Ptr, IrTy::F64],
                    IrTy::Unit,
                    vec![Operand::Val(out), op],
                    IrTy::Unit,
                );
            }
            _ => {
                let _ = irty;
            }
        }
    }

    fn render_expr_to_string(&mut self, arg: &Expr, ty: &Ty, out: Val) -> Result<(), CompileError> {
        match ty {
            Ty::Str | Ty::String => {
                let p = self.lower_place_any(arg)?;
                let ptr = self.load(Operand::Val(p.ptr), IrTy::Ptr);
                let len = self.load_i64(p.ptr, 8);
                self.extern_call(
                    "__flux_string_push_str",
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(out), Operand::Val(ptr), Operand::Val(len)],
                    IrTy::Unit,
                );
            }
            Ty::Struct(_) | Ty::Enum(_) => {
                let p = self.lower_place_any(arg)?;
                self.render_place_to_string(&p, ty, out)?;
            }
            _ => {
                let (op, irty) = self.lower_scalar(arg)?;
                self.string_push_scalar(out, ty, op, irty);
            }
        }
        Ok(())
    }

    fn render_place_to_string(&mut self, p: &Place, ty: &Ty, out: Val) -> Result<(), CompileError> {
        match ty {
            Ty::Str | Ty::String => {
                let ptr = self.load(Operand::Val(p.ptr), IrTy::Ptr);
                let len = self.load_i64(p.ptr, 8);
                self.extern_call(
                    "__flux_string_push_str",
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(out), Operand::Val(ptr), Operand::Val(len)],
                    IrTy::Unit,
                );
            }
            Ty::Struct(id) => {
                let inst = self.checked.structs[*id as usize].clone();
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                self.string_push_literal(out, &inst.name);
                if inst.fields.is_empty() {
                    self.string_push_literal(out, " {}");
                } else {
                    self.string_push_literal(out, " { ");
                    for (i, (fname, fty)) in inst.fields.iter().enumerate() {
                        if i != 0 {
                            self.string_push_literal(out, ", ");
                        }
                        self.string_push_literal(out, fname);
                        self.string_push_literal(out, ": ");
                        let fp = self.addr(p.ptr, lay.fields[i]);
                        let child = Place { ptr: fp, ty: fty.clone(), owner: Owner::None };
                        self.render_place_to_string(&child, fty, out)?;
                    }
                    self.string_push_literal(out, " }");
                }
            }
            Ty::Enum(id) => {
                let inst = self.checked.enums[*id as usize].clone();
                if inst.variants.is_empty() {
                    return Ok(());
                }
                let lay = layout(ty, &self.checked.structs, &self.checked.enums);
                let tag = self.load(Operand::Val(p.ptr), IrTy::I32);
                let cont = self.new_block();
                for (vi, v) in inst.variants.iter().enumerate() {
                    let case_bb = self.new_block();
                    if vi + 1 < inst.variants.len() {
                        let next_bb = self.new_block();
                        let eq = self.cmp(CmpOp::Eq, Operand::Val(tag), Operand::int(vi as i128), IrTy::I32);
                        self.terminate(Term::CondBr { cond: eq, t: case_bb, f: next_bb });
                        self.switch(case_bb);
                        self.render_enum_variant(v, p.ptr, &lay.variant_fields[vi], &inst.name, out)?;
                        self.terminate(Term::Br(cont));
                        self.switch(next_bb);
                    } else {
                        self.terminate(Term::Br(case_bb));
                        self.switch(case_bb);
                        self.render_enum_variant(v, p.ptr, &lay.variant_fields[vi], &inst.name, out)?;
                        self.terminate(Term::Br(cont));
                    }
                }
                self.switch(cont);
            }
            _ => {
                let irty = ir_scalar_ty(ty).unwrap_or(IrTy::I64);
                let v = self.load(Operand::Val(p.ptr), irty);
                self.string_push_scalar(out, ty, Operand::Val(v), irty);
            }
        }
        Ok(())
    }

    fn render_enum_variant(
        &mut self,
        v: &VariantInfo,
        base: Val,
        offsets: &[u64],
        enum_name: &str,
        out: Val,
    ) -> Result<(), CompileError> {
        self.string_push_literal(out, &format!("{}::{}", enum_name, v.name));
        match v.shape {
            VariantShape::Unit => {}
            VariantShape::Tuple => {
                self.string_push_literal(out, "(");
                for (fi, (_, fty)) in v.fields.iter().enumerate() {
                    if fi != 0 {
                        self.string_push_literal(out, ", ");
                    }
                    let fp = self.addr(base, offsets[fi]);
                    let child = Place { ptr: fp, ty: fty.clone(), owner: Owner::None };
                    self.render_place_to_string(&child, fty, out)?;
                }
                self.string_push_literal(out, ")");
            }
            VariantShape::Named => {
                if v.fields.is_empty() {
                    self.string_push_literal(out, " {}");
                } else {
                    self.string_push_literal(out, " { ");
                    for (fi, (fname, fty)) in v.fields.iter().enumerate() {
                        if fi != 0 {
                            self.string_push_literal(out, ", ");
                        }
                        self.string_push_literal(out, fname);
                        self.string_push_literal(out, ": ");
                        let fp = self.addr(base, offsets[fi]);
                        let child = Place { ptr: fp, ty: fty.clone(), owner: Owner::None };
                        self.render_place_to_string(&child, fty, out)?;
                    }
                    self.string_push_literal(out, " }");
                }
            }
        }
        Ok(())
    }

    fn lower_print_arg(&mut self, arg: &Expr, ty: &Ty) -> Result<(), CompileError> {
        match ty {
            Ty::Str | Ty::String => {
                let p = self.lower_place_any(arg)?;
                let ptr = self.load(Operand::Val(p.ptr), IrTy::Ptr);
                let len = self.load_i64(p.ptr, 8);
                self.extern_call("__flux_write", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(ptr), Operand::Val(len)], IrTy::Unit);
            }
            Ty::Struct(_) | Ty::Enum(_) => {
                let s = self.make_temp(&Ty::String);
                self.extern_call(
                    "__flux_string_new",
                    vec![IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(s.ptr)],
                    IrTy::Unit,
                );
                self.render_expr_to_string(arg, ty, s.ptr)?;
                let ptr = self.load(Operand::Val(s.ptr), IrTy::Ptr);
                let len = self.load_i64(s.ptr, 8);
                self.extern_call(
                    "__flux_write",
                    vec![IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(ptr), Operand::Val(len)],
                    IrTy::Unit,
                );
                self.extern_call(
                    "__flux_string_free",
                    vec![IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(s.ptr)],
                    IrTy::Unit,
                );
            }
            _ => {
                let (o, irty) = self.lower_scalar(arg)?;
                match ty {
                    Ty::Bool => {
                        let z = self.cast(CastOp::ZExt, o, IrTy::Bool, IrTy::I32);
                        self.extern_call("__flux_print_bool", vec![IrTy::I32], IrTy::Unit, vec![z], IrTy::Unit);
                    }
                    Ty::I32 => {
                        let z = self.cast(CastOp::SExt, o, IrTy::I32, IrTy::I64);
                        self.extern_call("__flux_print_i64", vec![IrTy::I64], IrTy::Unit, vec![z], IrTy::Unit);
                    }
                    Ty::I64 => {
                        self.extern_call("__flux_print_i64", vec![IrTy::I64], IrTy::Unit, vec![o], IrTy::Unit);
                    }
                    Ty::U64 | Ty::Usize => {
                        self.extern_call("__flux_print_u64", vec![IrTy::I64], IrTy::Unit, vec![o], IrTy::Unit);
                    }
                    Ty::F32 => {
                        let d = self.cast(CastOp::FPExt, o, IrTy::F32, IrTy::F64);
                        self.extern_call("__flux_print_f64", vec![IrTy::F64], IrTy::Unit, vec![d], IrTy::Unit);
                    }
                    Ty::F64 => {
                        self.extern_call("__flux_print_f64", vec![IrTy::F64], IrTy::Unit, vec![o], IrTy::Unit);
                    }
                    _ => {
                        let _ = irty;
                    }
                }
            }
        }
        Ok(())
    }

    fn lower_method(&mut self, e: &Expr, receiver: &Expr, args: &[Expr]) -> Result<Value, CompileError> {
        if let Some(info) = self.checked.spawn_info.get(&e.id).cloned() {
            let mut all_args = Vec::with_capacity(args.len() + 1);
            all_args.push(receiver.clone());
            all_args.extend_from_slice(args);
            return self.lower_task_spawn(&all_args, &info);
        }
        let info = self.checked.call_info.get(&e.id).cloned().ok_or_else(|| CompileError::new("internal error: missing method info", e.span))?;
        if let CallKind::Fn(target) = info.kind.clone() {
            return self.lower_user_method(e, receiver, args, &target, &info.ret);
        }
        let CallKind::Method(m) = info.kind else { return Err(CompileError::new("internal error: not a method call", e.span)); };
        let ret_ty = info.ret.clone();
        let recv_raw_ty = self.checked.expr_ty[&receiver.id].clone();
        let mut peeled = recv_raw_ty.clone();
        while let Ty::Ref(inner, _) = peeled {
            peeled = *inner;
        }
        let recv_ptr = |this: &mut Self| -> Result<Val, CompileError> {
            if matches!(recv_raw_ty, Ty::Ref(_, _)) {
                let (op, _) = Self::as_scalar(this.lower_value(receiver)?)?;
                match op {
                    Operand::Val(v) => Ok(v),
                    _ => Err(CompileError::new("internal error: reference receiver is not a pointer", receiver.span)),
                }
            } else {
                Ok(this.lower_place_any(receiver)?.ptr)
            }
        };
        match m {
            BuiltinMethod::Len => {
                let rp = recv_ptr(self)?;
                let len = self.lower_len_operand(&peeled, rp)?;
                Ok(Value::Scalar(len, IrTy::I64))
            }
            BuiltinMethod::IsEmpty => {
                let rp = recv_ptr(self)?;
                let len = self.lower_len_operand(&peeled, rp)?;
                let b = self.cmp(CmpOp::Eq, len, Operand::int(0), IrTy::I64);
                Ok(Value::Scalar(b, IrTy::Bool))
            }
            BuiltinMethod::Capacity => {
                let rp = recv_ptr(self)?;
                let cap = self.load_i64(rp, 16);
                Ok(Value::Scalar(Operand::Val(cap), IrTy::I64))
            }
            BuiltinMethod::Clear => {
                let rp = recv_ptr(self)?;
                match &peeled {
                    Ty::Vec(_) => self.store_i64(rp, 8, Operand::int(0)),
                    Ty::String => {
                        self.extern_call("__flux_string_clear", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(rp)], IrTy::Unit);
                    }
                    Ty::Bytes => {
                        self.extern_call("__flux_bytes_clear", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(rp)], IrTy::Unit);
                    }
                    Ty::HashMap(_, _) | Ty::HashSet(_) => {
                        let h = self.collection_handle(rp);
                        self.extern_call("__flux_hashmap_clear", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h)], IrTy::Unit);
                    }
                    Ty::Deque(_) => {
                        self.extern_call("__flux_deque_clear", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(rp)], IrTy::Unit);
                    }
                    Ty::Queue(_) => {
                        let h = self.collection_handle(rp);
                        self.extern_call("__flux_deque_clear", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h)], IrTy::Unit);
                    }
                    Ty::PriorityQueue(_) => {
                        let h = self.collection_handle(rp);
                        self.extern_call("__flux_pq_clear", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h)], IrTy::Unit);
                    }
                    Ty::LinkedList(_) => {
                        let h = self.collection_handle(rp);
                        self.extern_call("__flux_linked_list_clear", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h)], IrTy::Unit);
                    }
                    _ => return Err(CompileError::new("internal error: clear on unsupported receiver", e.span)),
                }
                Ok(Value::Unit)
            }
            BuiltinMethod::Truncate => {
                let rp = recv_ptr(self)?;
                let n = self.lower_usize_arg(&args[0])?;
                let name = if matches!(peeled, Ty::Bytes) { "__flux_bytes_truncate" } else { "__flux_vec_truncate" };
                self.extern_call(name, vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(rp), n], IrTy::Unit);
                Ok(Value::Unit)
            }
            BuiltinMethod::Reserve => {
                let rp = recv_ptr(self)?;
                let extra = self.lower_usize_arg(&args[0])?;
                match &peeled {
                    Ty::Vec(elem) => {
                        let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                        self.extern_call("__flux_vec_reserve_more", vec![IrTy::Ptr, IrTy::I64, IrTy::I64], IrTy::Unit, vec![Operand::Val(rp), extra, Operand::int(esz as i128)], IrTy::Unit);
                    }
                    Ty::String => {
                        self.extern_call("__flux_string_reserve_more", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(rp), extra], IrTy::Unit);
                    }
                    Ty::Bytes => {
                        self.extern_call("__flux_bytes_reserve", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(rp), extra], IrTy::Unit);
                    }
                    Ty::HashMap(_, _) => {
                        let h = self.collection_handle(rp);
                        self.extern_call("__flux_hashmap_reserve", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(h), extra], IrTy::Unit);
                    }
                    Ty::HashSet(_) => {
                        let h = self.collection_handle(rp);
                        self.extern_call("__flux_hashset_reserve", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(h), extra], IrTy::Unit);
                    }
                    _ => return Err(CompileError::new("internal error: reserve on unsupported receiver", e.span)),
                }
                Ok(Value::Unit)
            }
            BuiltinMethod::ShrinkToFit => {
                let rp = recv_ptr(self)?;
                match &peeled {
                    Ty::Vec(elem) => {
                        let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                        self.extern_call("__flux_vec_shrink_to_fit", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(rp), Operand::int(esz as i128)], IrTy::Unit);
                    }
                    Ty::String => {
                        self.extern_call("__flux_string_shrink", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(rp)], IrTy::Unit);
                    }
                    Ty::Bytes => {
                        self.extern_call("__flux_bytes_shrink", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(rp)], IrTy::Unit);
                    }
                    _ => return Err(CompileError::new("internal error: shrink_to_fit on unsupported receiver", e.span)),
                }
                Ok(Value::Unit)
            }
            BuiltinMethod::Push => {
                let Ty::Vec(elem) = peeled.clone() else {
                    let Ty::PriorityQueue(elem) = peeled.clone() else { return Err(CompileError::new("internal error: push on unsupported receiver", e.span)); };
                    let rp = recv_ptr(self)?;
                    let h = self.collection_handle(rp);
                    let vp = self.spill_arg(&args[0], &elem)?;
                    self.extern_call("__flux_pq_push", vec![IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h), Operand::Val(vp)], IrTy::Unit);
                    return Ok(Value::Unit);
                };
                let rp = recv_ptr(self)?;
                let ev = self.lower_value(&args[0])?;
                let esz = size_of(&elem, &self.checked.structs, &self.checked.enums);
                let eal = align_of(&elem, &self.checked.structs, &self.checked.enums);
                let (elem_ptr, elem_scalar) = if is_aggregate(&elem) {
                    let p = Self::as_place(ev)?;
                    // Always spill the element to a fresh temporary first. If
                    // the argument is `v[i]` from the same vector, the slow
                    // path may reallocate and free the old buffer before
                    // copying the element.
                    let tmp = self.new_alloca(esz.max(1), eal.max(1), None);
                    self.memcpy(tmp, p.ptr, esz);
                    if needs_drop(&elem, &self.checked.structs, &self.checked.enums) {
                        self.kill_place(&p);
                    }
                    (Some(tmp), None)
                } else {
                    let (op, irty) = Self::as_scalar(ev)?;
                    (None, Some((op, irty)))
                };
                // Inline the common push fast path (len < cap). Scalar
                // elements are stored directly, with no temporary slot on the
                // fast path; aggregates copy from the alias-safe spill above.
                // The slow path calls a field-based runtime helper and writes
                // the returned fields back, so the Vec alloca never escapes.
                let ptr = self.load(Operand::Val(rp), IrTy::Ptr);
                let len = self.load_i64(rp, 8);
                let cap = self.load_i64(rp, 16);
                let room = self.cmp(CmpOp::LtU, Operand::Val(len), Operand::Val(cap), IrTy::I64);
                let fast_bb = self.new_block();
                let slow_bb = self.new_block();
                let merge_bb = self.new_block();
                self.terminate(Term::CondBr { cond: room, t: fast_bb, f: slow_bb });
                self.switch(fast_bb);
                if esz > 0 {
                    let dst = self.addr_index(Operand::Val(ptr), Operand::Val(len), esz);
                    if let Some((op, irty)) = elem_scalar.clone() {
                        self.store(Operand::Val(dst), op, irty);
                    } else if let Some(ep) = elem_ptr {
                        self.memcpy(dst, ep, esz);
                    }
                }
                let newlen = self.bin(IrBinOp::Add, Operand::Val(len), Operand::int(1), IrTy::I64);
                self.store_i64(rp, 8, newlen);
                self.terminate(Term::Br(merge_bb));
                self.switch(slow_bb);
                let arg_ptr = if let Some(ep) = elem_ptr {
                    ep
                } else {
                    let (op, irty) = elem_scalar.clone().unwrap();
                    let slot = self.new_alloca(esz.max(1), eal.max(1), Some(irty));
                    self.store(Operand::Val(slot), op, irty);
                    slot
                };
                let out_tmp = self.new_alloca(24, 8, None);
                self.extern_call(
                    "__flux_vec_push_grow",
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![
                        Operand::Val(out_tmp),
                        Operand::Val(ptr),
                        Operand::Val(len),
                        Operand::Val(cap),
                        Operand::Val(arg_ptr),
                        Operand::int(esz as i128),
                        Operand::int(eal as i128),
                    ],
                    IrTy::Unit,
                );
                let nptr = self.load(Operand::Val(out_tmp), IrTy::Ptr);
                let nlen = self.load_i64(out_tmp, 8);
                let ncap = self.load_i64(out_tmp, 16);
                self.store(Operand::Val(rp), Operand::Val(nptr), IrTy::Ptr);
                self.store_i64(rp, 8, Operand::Val(nlen));
                self.store_i64(rp, 16, Operand::Val(ncap));
                self.terminate(Term::Br(merge_bb));
                self.switch(merge_bb);
                Ok(Value::Unit)
            }
            BuiltinMethod::PushStr => {
                let rp = recv_ptr(self)?;
                let (ptr, len) = self.str_parts(&args[0])?;
                let name = if matches!(peeled, Ty::Bytes) { "__flux_bytes_push_str" } else { "__flux_string_push_str" };
                self.extern_call(
                    name,
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(rp), Operand::Val(ptr), Operand::Val(len)],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            BuiltinMethod::ToString => {
                let rp = recv_ptr(self)?;
                let p = self.make_temp(&ret_ty);
                if matches!(peeled, Ty::Bytes) {
                    self.extern_call("__flux_bytes_to_string", vec![IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(rp), Operand::Val(p.ptr)], IrTy::Unit);
                } else {
                    let ptr = self.load(Operand::Val(rp), IrTy::Ptr);
                    let len = self.load_i64(rp, 8);
                    self.extern_call(
                        "__flux_string_from",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr],
                        IrTy::Unit,
                        vec![Operand::Val(ptr), Operand::Val(len), Operand::Val(p.ptr)],
                        IrTy::Unit,
                    );
                }
                Ok(Value::Place(p))
            }
            BuiltinMethod::PopOr => match &peeled {
                Ty::Vec(elem) => {
                    let rp = recv_ptr(self)?;
                    let def = self.spill_arg(&args[0], elem)?;
                    let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                    let (out_ptr, out_slot) = self.make_out(elem)?;
                    self.extern_call(
                        "__flux_vec_pop_or",
                        vec![IrTy::Ptr, IrTy::Ptr, IrTy::Ptr, IrTy::I64],
                        IrTy::Unit,
                        vec![Operand::Val(rp), Operand::Val(def), Operand::Val(out_ptr), Operand::int(esz as i128)],
                        IrTy::Unit,
                    );
                    Ok(self.finish_out(out_slot))
                }
                Ty::PriorityQueue(elem) => {
                    let rp = recv_ptr(self)?;
                    let h = self.collection_handle(rp);
                    let def = self.spill_arg(&args[0], elem)?;
                    let (out_ptr, out_slot) = self.make_out(elem)?;
                    self.extern_call(
                        "__flux_pq_pop_or",
                        vec![IrTy::Ptr, IrTy::Ptr, IrTy::Ptr],
                        IrTy::Unit,
                        vec![Operand::Val(h), Operand::Val(def), Operand::Val(out_ptr)],
                        IrTy::Unit,
                    );
                    Ok(self.finish_out(out_slot))
                }
                _ => Err(CompileError::new("internal error: pop_or on unsupported receiver", e.span)),
            },
            BuiltinMethod::InsertAt => {
                let Ty::Vec(elem) = &peeled else { return Err(CompileError::new("internal error: insert on non-Vec", e.span)); };
                let rp = recv_ptr(self)?;
                let idx = self.lower_usize_arg(&args[0])?;
                let val = self.spill_arg(&args[1], elem)?;
                let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                self.extern_call(
                    "__flux_vec_insert",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(rp), idx, Operand::Val(val), Operand::int(esz as i128)],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            BuiltinMethod::RemoveAt | BuiltinMethod::SwapRemove => {
                let Ty::Vec(elem) = &peeled else { return Err(CompileError::new("internal error: remove on non-Vec", e.span)); };
                let rp = recv_ptr(self)?;
                let idx = self.lower_usize_arg(&args[0])?;
                let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                let (out_ptr, out_slot) = self.make_out(elem)?;
                let name = if m == BuiltinMethod::RemoveAt { "__flux_vec_remove" } else { "__flux_vec_swap_remove" };
                self.extern_call(
                    name,
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(rp), idx, Operand::Val(out_ptr), Operand::int(esz as i128)],
                    IrTy::Unit,
                );
                Ok(self.finish_out(out_slot))
            }
            BuiltinMethod::MapInsert => {
                let Ty::HashMap(k, v) = &peeled else { return Err(CompileError::new("internal error: map insert on non-HashMap", e.span)); };
                let rp = recv_ptr(self)?;
                let h = self.collection_handle(rp);
                if matches!((&**k, &**v), (Ty::I64, Ty::I64)) {
                    let (ko, _) = self.lower_scalar(&args[0])?;
                    let (vo, _) = self.lower_scalar(&args[1])?;
                    let r = self.extern_call(
                        "__flux_hashmap_insert_i64",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::I64],
                        IrTy::I32,
                        vec![Operand::Val(h), ko, vo],
                        IrTy::I32,
                    ).unwrap();
                    return Ok(self.i32_to_bool(r));
                }
                let kp = self.spill_arg(&args[0], k)?;
                let vp = self.spill_arg(&args[1], v)?;
                let r = self.extern_call(
                    "__flux_hashmap_insert",
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::Ptr],
                    IrTy::I32,
                    vec![Operand::Val(h), Operand::Val(kp), Operand::Val(vp)],
                    IrTy::I32,
                ).unwrap();
                Ok(self.i32_to_bool(r))
            }
            BuiltinMethod::MapRemoveOr => {
                let Ty::HashMap(k, v) = &peeled else { return Err(CompileError::new("internal error: map remove_or on non-HashMap", e.span)); };
                let rp = recv_ptr(self)?;
                let h = self.collection_handle(rp);
                if matches!((&**k, &**v), (Ty::I64, Ty::I64)) {
                    let (ko, _) = self.lower_scalar(&args[0])?;
                    let (def, _) = self.lower_scalar(&args[1])?;
                    let r = self.extern_call(
                        "__flux_hashmap_remove_or_i64",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::I64],
                        IrTy::I64,
                        vec![Operand::Val(h), ko, def],
                        IrTy::I64,
                    ).unwrap();
                    return Ok(Value::Scalar(Operand::Val(r), IrTy::I64));
                }
                let kp = self.spill_arg(&args[0], k)?;
                let def = self.spill_arg(&args[1], v)?;
                let (out_ptr, out_slot) = self.make_out(v)?;
                self.extern_call(
                    "__flux_hashmap_remove_or",
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::Ptr, IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(h), Operand::Val(kp), Operand::Val(def), Operand::Val(out_ptr)],
                    IrTy::Unit,
                );
                Ok(self.finish_out(out_slot))
            }
            BuiltinMethod::GetOr => {
                let Ty::HashMap(k, v) = &peeled else { return Err(CompileError::new("internal error: get_or on non-HashMap", e.span)); };
                let rp = recv_ptr(self)?;
                let h = self.collection_handle(rp);
                if matches!((&**k, &**v), (Ty::I64, Ty::I64)) {
                    let (ko, _) = self.lower_scalar(&args[0])?;
                    let (def, _) = self.lower_scalar(&args[1])?;
                    let r = self.extern_call(
                        "__flux_hashmap_get_or_i64",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::I64],
                        IrTy::I64,
                        vec![Operand::Val(h), ko, def],
                        IrTy::I64,
                    ).unwrap();
                    return Ok(Value::Scalar(Operand::Val(r), IrTy::I64));
                }
                let kp = self.spill_arg(&args[0], k)?;
                let def = self.spill_arg(&args[1], v)?;
                let (out_ptr, out_slot) = self.make_out(v)?;
                self.extern_call(
                    "__flux_hashmap_get_or",
                    vec![IrTy::Ptr, IrTy::Ptr, IrTy::Ptr, IrTy::Ptr],
                    IrTy::Unit,
                    vec![Operand::Val(h), Operand::Val(kp), Operand::Val(def), Operand::Val(out_ptr)],
                    IrTy::Unit,
                );
                Ok(self.finish_out(out_slot))
            }
            BuiltinMethod::Contains => {
                let k = match &peeled {
                    Ty::HashMap(k, _) | Ty::HashSet(k) => k,
                    _ => return Err(CompileError::new("internal error: contains on unsupported receiver", e.span)),
                };
                let rp = recv_ptr(self)?;
                let h = self.collection_handle(rp);
                let kp = self.spill_arg(&args[0], k)?;
                let name = if matches!(peeled, Ty::HashSet(_)) { "__flux_hashset_contains" } else { "__flux_hashmap_contains" };
                let r = self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr], IrTy::I32, vec![Operand::Val(h), Operand::Val(kp)], IrTy::I32).unwrap();
                Ok(self.i32_to_bool(r))
            }
            BuiltinMethod::SetInsert | BuiltinMethod::SetRemove => {
                let Ty::HashSet(k) = &peeled else { return Err(CompileError::new("internal error: set operation on non-HashSet", e.span)); };
                let rp = recv_ptr(self)?;
                let h = self.collection_handle(rp);
                let kp = self.spill_arg(&args[0], k)?;
                let name = if m == BuiltinMethod::SetInsert { "__flux_hashset_insert" } else { "__flux_hashset_remove" };
                let r = self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr], IrTy::I32, vec![Operand::Val(h), Operand::Val(kp)], IrTy::I32).unwrap();
                Ok(self.i32_to_bool(r))
            }
            BuiltinMethod::KeysToVec | BuiltinMethod::ValuesToVec => {
                let rp = recv_ptr(self)?;
                let h = self.collection_handle(rp);
                let p = self.make_temp(&ret_ty);
                let name = if m == BuiltinMethod::KeysToVec { "__flux_hashmap_keys_to_vec" } else { "__flux_hashmap_values_to_vec" };
                self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h), Operand::Val(p.ptr)], IrTy::Unit);
                Ok(Value::Place(p))
            }
            BuiltinMethod::ToVec => {
                let rp = recv_ptr(self)?;
                let h = if matches!(peeled, Ty::Deque(_)) { rp } else { self.collection_handle(rp) };
                let p = self.make_temp(&ret_ty);
                let name = match &peeled {
                    Ty::HashSet(_) => "__flux_hashset_to_vec",
                    Ty::Deque(_) => "__flux_deque_to_vec",
                    Ty::Queue(_) => "__flux_queue_to_vec",
                    Ty::PriorityQueue(_) => "__flux_pq_to_vec",
                    Ty::LinkedList(_) => "__flux_linked_list_to_vec",
                    _ => return Err(CompileError::new("internal error: to_vec on unsupported receiver", e.span)),
                };
                self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h), Operand::Val(p.ptr)], IrTy::Unit);
                Ok(Value::Place(p))
            }
            BuiltinMethod::Get => match &peeled {
                Ty::Deque(elem) => {
                    let rp = recv_ptr(self)?;
                    let idx = self.lower_usize_arg(&args[0])?;
                    let (out_ptr, out_slot) = self.make_out(elem)?;
                    self.extern_call("__flux_deque_get", vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(rp), idx, Operand::Val(out_ptr)], IrTy::Unit);
                    Ok(self.finish_out(out_slot))
                }
                Ty::Bytes => {
                    let rp = recv_ptr(self)?;
                    let idx = self.lower_usize_arg(&args[0])?;
                    let v = self.extern_call("__flux_bytes_get", vec![IrTy::Ptr, IrTy::I64], IrTy::I64, vec![Operand::Val(rp), idx], IrTy::I64).unwrap();
                    Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
                }
                _ => Err(CompileError::new("internal error: get on unsupported receiver", e.span)),
            },
            BuiltinMethod::PushByte => {
                let rp = recv_ptr(self)?;
                let (v, _) = self.lower_scalar(&args[0])?;
                self.extern_call("__flux_bytes_push_byte", vec![IrTy::Ptr, IrTy::I64], IrTy::Unit, vec![Operand::Val(rp), v], IrTy::Unit);
                Ok(Value::Unit)
            }
            BuiltinMethod::PushBack | BuiltinMethod::PushFront => {
                let elem = match &peeled {
                    Ty::Deque(t) | Ty::LinkedList(t) => (**t).clone(),
                    Ty::Queue(t) if m == BuiltinMethod::PushBack => (**t).clone(),
                    _ => return Err(CompileError::new("internal error: push_back/push_front on unsupported receiver", e.span)),
                };
                if matches!(peeled, Ty::Deque(_)) && matches!(&elem, Ty::I64) {
                    let rp = recv_ptr(self)?;
                    let (v, _) = self.lower_scalar(&args[0])?;
                    self.deque_i64_push(rp, v, m == BuiltinMethod::PushFront);
                    return Ok(Value::Unit);
                }
                let rp = recv_ptr(self)?;
                let val = self.spill_arg(&args[0], &elem)?;
                let h = if matches!(peeled, Ty::Deque(_)) { rp } else { self.collection_handle(rp) };
                let name = match (&peeled, m) {
                    (Ty::Deque(_), BuiltinMethod::PushFront) => "__flux_deque_push_front",
                    (Ty::Deque(_), _) => "__flux_deque_push_back",
                    (Ty::Queue(_), _) => "__flux_queue_push",
                    (Ty::LinkedList(_), BuiltinMethod::PushFront) => "__flux_linked_list_push_front",
                    _ => "__flux_linked_list_push_back",
                };
                self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h), Operand::Val(val)], IrTy::Unit);
                Ok(Value::Unit)
            }
            BuiltinMethod::PopFrontOr | BuiltinMethod::PopBackOr => {
                if let Ty::Deque(t) = &peeled {
                    if matches!(&**t, Ty::I64) {
                        let rp = recv_ptr(self)?;
                        let (def, _) = self.lower_scalar(&args[0])?;
                        let v = self.deque_i64_pop(rp, def, m == BuiltinMethod::PopFrontOr);
                        return Ok(v);
                    }
                }
                let (elem, name) = match (&peeled, m) {
                    (Ty::Deque(t), BuiltinMethod::PopFrontOr) => ((**t).clone(), "__flux_deque_pop_front_or"),
                    (Ty::Deque(t), _) => ((**t).clone(), "__flux_deque_pop_back_or"),
                    (Ty::Queue(t), BuiltinMethod::PopFrontOr) => ((**t).clone(), "__flux_queue_pop_or"),
                    (Ty::LinkedList(t), BuiltinMethod::PopFrontOr) => ((**t).clone(), "__flux_linked_list_pop_front_or"),
                    (Ty::LinkedList(t), _) => ((**t).clone(), "__flux_linked_list_pop_back_or"),
                    _ => return Err(CompileError::new("internal error: pop_front_or/pop_back_or on unsupported receiver", e.span)),
                };
                let rp = recv_ptr(self)?;
                let h = if matches!(peeled, Ty::Deque(_)) { rp } else { self.collection_handle(rp) };
                let def = self.spill_arg(&args[0], &elem)?;
                let (out_ptr, out_slot) = self.make_out(&elem)?;
                self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h), Operand::Val(def), Operand::Val(out_ptr)], IrTy::Unit);
                Ok(self.finish_out(out_slot))
            }
            BuiltinMethod::FrontOr | BuiltinMethod::BackOr | BuiltinMethod::PeekOr => {
                let (elem, name) = match (&peeled, m) {
                    (Ty::Deque(t), BuiltinMethod::FrontOr) => ((**t).clone(), "__flux_deque_front_or"),
                    (Ty::Deque(t), _) => ((**t).clone(), "__flux_deque_back_or"),
                    (Ty::Queue(t), BuiltinMethod::FrontOr) => ((**t).clone(), "__flux_queue_front_or"),
                    (Ty::LinkedList(t), BuiltinMethod::FrontOr) => ((**t).clone(), "__flux_linked_list_front_or"),
                    (Ty::LinkedList(t), _) => ((**t).clone(), "__flux_linked_list_back_or"),
                    (Ty::PriorityQueue(t), BuiltinMethod::PeekOr) => ((**t).clone(), "__flux_pq_peek_or"),
                    _ => return Err(CompileError::new("internal error: front_or/back_or/peek_or on unsupported receiver", e.span)),
                };
                let rp = recv_ptr(self)?;
                let h = if matches!(peeled, Ty::Deque(_)) { rp } else { self.collection_handle(rp) };
                let def = self.spill_arg(&args[0], &elem)?;
                let (out_ptr, out_slot) = self.make_out(&elem)?;
                self.extern_call(name, vec![IrTy::Ptr, IrTy::Ptr, IrTy::Ptr], IrTy::Unit, vec![Operand::Val(h), Operand::Val(def), Operand::Val(out_ptr)], IrTy::Unit);
                Ok(self.finish_out(out_slot))
            }
        }
    }

    fn encode_slot_i64(&mut self, op: Operand, irty: IrTy, ty: &Ty, for_scalar: bool) -> Operand {
        let _ = for_scalar;
        match ty {
            Ty::Bool => self.cast(CastOp::ZExt, op, IrTy::Bool, IrTy::I64),
            Ty::I32 => self.cast(CastOp::SExt, op, IrTy::I32, IrTy::I64),
            Ty::I64 | Ty::U64 | Ty::Usize => op,
            Ty::F32 => {
                let bits = self.bitcast(op, IrTy::F32, IrTy::I32);
                self.cast(CastOp::ZExt, bits, IrTy::I32, IrTy::I64)
            }
            Ty::F64 => self.bitcast(op, IrTy::F64, IrTy::I64),
            _ => {
                let _ = irty;
                op
            }
        }
    }

    fn lower_gpu(&mut self, e: &Expr, all_args: &[Expr]) -> Result<Value, CompileError> {
        let info = self.checked.call_info.get(&e.id).cloned().ok_or_else(|| CompileError::new("internal error: missing gpu call info", e.span))?;
        let CallKind::Gpu(g) = info.kind else { return Err(CompileError::new("internal error: not a gpu call", e.span)); };
        let args: &[Expr] = match g {
            GpuBuiltin::Launch | GpuBuiltin::LaunchAsync => &all_args[1..],
            GpuBuiltin::LaunchThreads | GpuBuiltin::LaunchAsyncThreads => &all_args[3..],
            _ => all_args,
        };
        match g {
            GpuBuiltin::Alloc => {
                let ret_ty = info.ret.clone();
                let Ty::GpuBuf(elem) = &ret_ty else { return Err(CompileError::new("internal error: gpu.alloc return type", e.span)); };
                let (n, nty) = self.lower_scalar(&args[0])?;
                let n64 = self.to_index_i64(n, nty, &self.checked.expr_ty[&args[0].id].clone());
                let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
                // Pass element count and element size separately; the runtime
                // checks for multiplication overflow and records the element
                // count for host read/write bounds checks.
                let handle = self.extern_call(
                    "__flux_gpu_alloc",
                    vec![IrTy::I64, IrTy::I64],
                    IrTy::I64,
                    vec![n64.clone(), Operand::int(esz as i128)],
                    IrTy::I64,
                )
                .unwrap();
                let p = self.make_temp(&ret_ty);
                self.store(Operand::Val(p.ptr), Operand::Val(handle), IrTy::I64);
                let (vo, _) = self.lower_scalar(&args[1])?;
                let (fill_name, val_for_call) = match elem.as_ref() {
                    Ty::F32 => ("__flux_gpu_fill_f32", vo),
                    Ty::F64 => ("__flux_gpu_fill_f64", vo),
                    Ty::I32 => ("__flux_gpu_fill_i32", vo),
                    _ => return Err(CompileError::new("unsupported gpu buffer element type", e.span)),
                };
                let expect_ir = ir_scalar_ty(elem).unwrap();
                self.extern_call(
                    fill_name,
                    vec![IrTy::I64, IrTy::I64, expect_ir],
                    IrTy::Unit,
                    vec![Operand::Val(handle), n64, val_for_call],
                    IrTy::Unit,
                );
                Ok(Value::Place(p))
            }
            GpuBuiltin::Read => {
                let bp = Self::as_place(self.lower_value(&args[0])?)?;
                let handle = self.load(Operand::Val(bp.ptr), IrTy::I64);
                let (idx, ity) = self.lower_scalar(&args[1])?;
                let idx64 = self.to_index_i64(idx, ity, &self.checked.expr_ty[&args[1].id].clone());
                let elem = match &info.ret {
                    Ty::F32 => ("__flux_gpu_read_f32", IrTy::F32),
                    Ty::F64 => ("__flux_gpu_read_f64", IrTy::F64),
                    Ty::I32 => ("__flux_gpu_read_i32", IrTy::I32),
                    _ => return Err(CompileError::new("unsupported gpu read type", e.span)),
                };
                let v = self.extern_call(elem.0, vec![IrTy::I64, IrTy::I64], elem.1, vec![Operand::Val(handle), idx64], elem.1).unwrap();
                Ok(Value::Scalar(Operand::Val(v), elem.1))
            }
            GpuBuiltin::Write => {
                let bp = Self::as_place(self.lower_value(&args[0])?)?;
                let handle = self.load(Operand::Val(bp.ptr), IrTy::I64);
                let (idx, ity) = self.lower_scalar(&args[1])?;
                let idx64 = self.to_index_i64(idx, ity, &self.checked.expr_ty[&args[1].id].clone());
                let (vo, vir) = self.lower_scalar(&args[2])?;
                let bty = self.checked.expr_ty[&args[0].id].clone();
                let Ty::GpuBuf(elem) = bty else { return Err(CompileError::new("internal error: gpu.write buffer type", e.span)); };
                let name = match elem.as_ref() {
                    Ty::F32 => "__flux_gpu_write_f32",
                    Ty::F64 => "__flux_gpu_write_f64",
                    Ty::I32 => "__flux_gpu_write_i32",
                    _ => return Err(CompileError::new("unsupported gpu write type", e.span)),
                };
                self.extern_call(
                    name,
                    vec![IrTy::I64, IrTy::I64, vir],
                    IrTy::Unit,
                    vec![Operand::Val(handle), idx64, vo],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            GpuBuiltin::Upload | GpuBuiltin::Download => {
                let bp = Self::as_place(self.lower_value(&args[0])?)?;
                let handle = self.load(Operand::Val(bp.ptr), IrTy::I64);
                let (data, len, elem) = self.collection_ref_data(&args[1])?;
                let esz = size_of(&elem, &self.checked.structs, &self.checked.enums);
                let name = if g == GpuBuiltin::Upload { "__flux_gpu_upload" } else { "__flux_gpu_download" };
                self.extern_call(
                    name,
                    vec![IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![Operand::Val(handle), Operand::Val(data), len, Operand::int(esz as i128)],
                    IrTy::Unit,
                );
                Ok(Value::Unit)
            }
            GpuBuiltin::Sync => {
                self.extern_call("__flux_gpu_sync", vec![], IrTy::Unit, vec![], IrTy::Unit);
                Ok(Value::Unit)
            }
            GpuBuiltin::Available => {
                let v = self.extern_call("__flux_gpu_available", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                let b = self.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I64);
                Ok(Value::Scalar(b, IrTy::Bool))
            }
            GpuBuiltin::LastGpuNs => {
                let v = self.extern_call("__flux_gpu_last_gpu_ns", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::Backend => {
                let v = self.extern_call("__flux_gpu_backend_id", vec![], IrTy::I32, vec![], IrTy::I32).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I32))
            }
            GpuBuiltin::DeviceCount => {
                let v = self.extern_call("__flux_gpu_device_count", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::DeviceIndex => {
                let v = self.extern_call("__flux_gpu_device_index", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::SelectDevice => {
                let (iv, ity) = self.lower_scalar(&args[0])?;
                let i64v = self.coerce_int(iv, ity, IrTy::I64);
                let v = self.extern_call("__flux_gpu_select_device", vec![IrTy::I64], IrTy::I32, vec![i64v], IrTy::I32).unwrap();
                let b = self.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I32);
                Ok(Value::Scalar(b, IrTy::Bool))
            }
            GpuBuiltin::CapUnifiedMemory => {
                let v = self.extern_call("__flux_gpu_cap_unified_memory", vec![], IrTy::I32, vec![], IrTy::I32).unwrap();
                let b = self.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I32);
                Ok(Value::Scalar(b, IrTy::Bool))
            }
            GpuBuiltin::CapMaxThreads => {
                let v = self.extern_call("__flux_gpu_cap_max_threads", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::CapSharedBytes => {
                let v = self.extern_call("__flux_gpu_cap_shared_bytes", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::CapSubgroupSize => {
                let v = self.extern_call("__flux_gpu_cap_subgroup_size", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::CapGlobalBytes => {
                let v = self.extern_call("__flux_gpu_cap_global_bytes", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::Cleanup => {
                self.extern_call("__flux_gpu_cleanup", vec![], IrTy::Unit, vec![], IrTy::Unit);
                Ok(Value::Unit)
            }
            GpuBuiltin::Submit => {
                let v = self.extern_call("__flux_gpu_submit", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::Wait | GpuBuiltin::Done => {
                let (fv, fty) = self.lower_scalar(&args[0])?;
                let f64 = self.coerce_int(fv, fty, IrTy::I64);
                let fname = if matches!(g, GpuBuiltin::Wait) { "__flux_gpu_future_wait" } else { "__flux_gpu_future_done" };
                let v = self.extern_call(fname, vec![IrTy::I64], IrTy::I32, vec![f64], IrTy::I32).unwrap();
                let b = self.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I32);
                Ok(Value::Scalar(b, IrTy::Bool))
            }
            GpuBuiltin::FutureGpuNs => {
                let (fv, fty) = self.lower_scalar(&args[0])?;
                let f64 = self.coerce_int(fv, fty, IrTy::I64);
                let v = self.extern_call("__flux_gpu_future_gpu_ns", vec![IrTy::I64], IrTy::I64, vec![f64], IrTy::I64).unwrap();
                Ok(Value::Scalar(Operand::Val(v), IrTy::I64))
            }
            GpuBuiltin::Launch | GpuBuiltin::LaunchThreads | GpuBuiltin::LaunchAsync | GpuBuiltin::LaunchAsyncThreads => {
                let li = self.checked.gpu_launch_info[&e.id].clone();
                let kernel = self.checked.kernels[li.kernel].clone();
                let nbuf = kernel.params.iter().filter(|p| matches!(p.ty, Ty::Slice(_, _))).count();
                let n_scalars = kernel.params.len() - nbuf;
                let nslots = n_scalars + nbuf;
                // Host argument order is grid, group, then kernel arguments.
                // Lower grid/group first so side effects in those expressions
                // happen in source order, before kernel parameter expressions.
                let (grid, group) = if li.explicit_config {
                    let (gv, gty) = self.lower_scalar(&all_args[1])?;
                    let g64 = self.to_index_i64(gv, gty, &self.checked.expr_ty[&all_args[1].id].clone());
                    let (tv, tty) = self.lower_scalar(&all_args[2])?;
                    let t64 = self.to_index_i64(tv, tty, &self.checked.expr_ty[&all_args[2].id].clone());
                    (g64, t64)
                } else {
                    (Operand::int(0), Operand::int(0))
                };
                let handles_slot = self.new_alloca(((nbuf as u64) * 8).max(8), 8, None);
                let slots_slot = self.new_alloca(((nslots as u64) * 8).max(8), 8, None);
                let mut scalar_index = 0usize;
                let mut slice_index = 0usize;
                for (i, p) in kernel.params.iter().enumerate() {
                    let actual = &args[i];
                    match &p.ty {
                        Ty::Slice(_, _) => {
                            let bp = Self::as_place(self.lower_value(actual)?)?;
                            let handle = self.load(Operand::Val(bp.ptr), IrTy::I64);
                            let hp = self.addr(handles_slot, slice_index as u64 * 8);
                            self.store(Operand::Val(hp), Operand::Val(handle), IrTy::I64);
                            slice_index += 1;
                        }
                        scalar => {
                            let (so, _irty) = self.lower_scalar(actual)?;
                            let slot_val = self.encode_slot_i64(so, ir_scalar_ty(scalar).unwrap_or(IrTy::I64), scalar, true);
                            let sp = self.addr(slots_slot, scalar_index as u64 * 8);
                            self.store(Operand::Val(sp), slot_val, IrTy::I64);
                            scalar_index += 1;
                        }
                    }
                }
                // The runtime fills the hidden slice lengths from the buffer
                // table after decoding each handle once, so the host launch
                // path does not call __flux_gpu_bytes per slice per launch.
                self.extern_call(
                    "__flux_gpu_launch",
                    vec![IrTy::I32, IrTy::Ptr, IrTy::I32, IrTy::Ptr, IrTy::I32, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![
                        Operand::int(li.kernel as i128),
                        Operand::Val(handles_slot),
                        Operand::int(nbuf as i128),
                        Operand::Val(slots_slot),
                        Operand::int(nslots as i128),
                        grid,
                        group,
                    ],
                    IrTy::Unit,
                );
                if matches!(g, GpuBuiltin::LaunchAsync | GpuBuiltin::LaunchAsyncThreads) {
                    let tok = self.extern_call("__flux_gpu_submit", vec![], IrTy::I64, vec![], IrTy::I64).unwrap();
                    Ok(Value::Scalar(Operand::Val(tok), IrTy::I64))
                } else {
                    Ok(Value::Unit)
                }
            }
            GpuBuiltin::ThreadId | GpuBuiltin::LocalId | GpuBuiltin::GroupId | GpuBuiltin::GroupSize
            | GpuBuiltin::Barrier | GpuBuiltin::Threadgroup | GpuBuiltin::Directive
            | GpuBuiltin::LaneId | GpuBuiltin::SubgroupSize | GpuBuiltin::ShuffleI32 | GpuBuiltin::ShuffleF32 => {
                Err(CompileError::new("internal error: gpu kernel builtin in host code", e.span))
            }
        }
    }

    fn coerce_int(&mut self, op: Operand, from: IrTy, to: IrTy) -> Operand {
        if from == to { return op; }
        match (from, to) {
            (IrTy::I32, IrTy::I64) => self.cast(CastOp::SExt, op, IrTy::I32, IrTy::I64),
            (IrTy::I64, IrTy::I32) => self.cast(CastOp::Trunc, op, IrTy::I64, IrTy::I32),
            (IrTy::Bool, IrTy::I32) => self.cast(CastOp::ZExt, op, IrTy::Bool, IrTy::I32),
            (IrTy::Bool, IrTy::I64) => self.cast(CastOp::ZExt, op, IrTy::Bool, IrTy::I64),
            _ => op,
        }
    }

    fn lower_sched_handle(&mut self, arg: &Expr) -> Result<Operand, CompileError> {
        let bp = Self::as_place(self.lower_value(arg)?)?;
        Ok(Operand::Val(self.load(Operand::Val(bp.ptr), IrTy::I64)))
    }

    fn lower_sched(&mut self, e: &Expr, args: &[Expr]) -> Result<Value, CompileError> {
        let info = self.checked.call_info.get(&e.id).cloned().ok_or_else(|| CompileError::new("internal error: missing sched call info", e.span))?;
        let CallKind::Sched(sb) = info.kind else { return Err(CompileError::new("internal error: not a sched call", e.span)); };
        let i32_from = |v: Val| Value::Scalar(Operand::Val(v), IrTy::I32);
        let i64_from = |v: Val| Value::Scalar(Operand::Val(v), IrTy::I64);
        let bool_from_i32 = |this: &mut Self, v: Val| {
            let b = this.cmp(CmpOp::Ne, Operand::Val(v), Operand::int(0), IrTy::I32);
            Value::Scalar(b, IrTy::Bool)
        };
        match sb {
            SchedBuiltin::ModeAuto => Ok(Value::Scalar(Operand::int(0), IrTy::I32)),
            SchedBuiltin::ModeCpu => Ok(Value::Scalar(Operand::int(1), IrTy::I32)),
            SchedBuiltin::ModeGpu => Ok(Value::Scalar(Operand::int(2), IrTy::I32)),
            SchedBuiltin::ModeHybrid => Ok(Value::Scalar(Operand::int(3), IrTy::I32)),
            SchedBuiltin::SetMode => {
                let (v, ty) = self.lower_scalar(&args[0])?;
                let v32 = self.coerce_int(v, ty, IrTy::I32);
                self.extern_call("__flux_sched_set_mode", vec![IrTy::I32], IrTy::Unit, vec![v32], IrTy::Unit);
                Ok(Value::Unit)
            }
            SchedBuiltin::GetMode => {
                let v = self.extern_call("__flux_sched_get_mode", vec![], IrTy::I32, vec![], IrTy::I32).unwrap();
                Ok(i32_from(v))
            }
            SchedBuiltin::Available => {
                let v = self.extern_call("__flux_sched_available", vec![], IrTy::I32, vec![], IrTy::I32).unwrap();
                Ok(bool_from_i32(self, v))
            }
            SchedBuiltin::Calibrate => {
                self.extern_call("__flux_sched_calibrate", vec![], IrTy::Unit, vec![], IrTy::Unit);
                Ok(Value::Unit)
            }
            SchedBuiltin::SetMemoryBudget => {
                let (v, ty) = self.lower_scalar(&args[0])?;
                let v64 = self.coerce_int(v, ty, IrTy::I64);
                self.extern_call("__flux_sched_set_memory_budget", vec![IrTy::I64], IrTy::Unit, vec![v64], IrTy::Unit);
                Ok(Value::Unit)
            }
            SchedBuiltin::MemoryPressure => {
                let v = self.extern_call("__flux_sched_memory_pressure", vec![], IrTy::I32, vec![], IrTy::I32).unwrap();
                Ok(bool_from_i32(self, v))
            }
            SchedBuiltin::SetLatencyMode => {
                let (v, ty) = self.lower_scalar(&args[0])?;
                let v32 = self.coerce_int(v, ty, IrTy::I32);
                self.extern_call("__flux_sched_set_latency_mode", vec![IrTy::I32], IrTy::Unit, vec![v32], IrTy::Unit);
                Ok(Value::Unit)
            }
            SchedBuiltin::LatencyMode => {
                let v = self.extern_call("__flux_sched_latency_mode", vec![], IrTy::I32, vec![], IrTy::I32).unwrap();
                Ok(bool_from_i32(self, v))
            }
            SchedBuiltin::LastTarget => {
                let v = self.extern_call("__flux_sched_last_target", vec![], IrTy::I32, vec![], IrTy::I32).unwrap();
                Ok(i32_from(v))
            }
            SchedBuiltin::LastCpuElems => { let v = self.extern_call("__flux_sched_last_cpu_elems", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::LastGpuElems => { let v = self.extern_call("__flux_sched_last_gpu_elems", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::LastCpuNs => { let v = self.extern_call("__flux_sched_last_cpu_ns", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::LastGpuNs => { let v = self.extern_call("__flux_sched_last_gpu_ns", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::LastSyncNs => { let v = self.extern_call("__flux_sched_last_sync_ns", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::LastTransferBytes => { let v = self.extern_call("__flux_sched_last_transfer_bytes", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::StatsReset => { self.extern_call("__flux_sched_stats_reset", vec![], IrTy::Unit, vec![], IrTy::Unit); Ok(Value::Unit) }
            SchedBuiltin::StatsCpuJobs => { let v = self.extern_call("__flux_sched_stats_cpu_jobs", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::StatsGpuJobs => { let v = self.extern_call("__flux_sched_stats_gpu_jobs", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::StatsHybridJobs => { let v = self.extern_call("__flux_sched_stats_hybrid_jobs", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::StatsSkippedGpu => { let v = self.extern_call("__flux_sched_stats_skipped_gpu", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::StatsCopiesBytes => { let v = self.extern_call("__flux_sched_stats_copies_bytes", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::StatsSyncs => { let v = self.extern_call("__flux_sched_stats_syncs", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::StatsSyncNs => { let v = self.extern_call("__flux_sched_stats_sync_ns", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::CpuBandwidthMbps => { let v = self.extern_call("__flux_sched_cpu_bw_mbps", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::GpuBandwidthMbps => { let v = self.extern_call("__flux_sched_gpu_bw_mbps", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::GpuLaunchNs => { let v = self.extern_call("__flux_sched_gpu_launch_ns", vec![], IrTy::I64, vec![], IrTy::I64).unwrap(); Ok(i64_from(v)) }
            SchedBuiltin::AddF32 | SchedBuiltin::AddF32Async => {
                let is_async = matches!(sb, SchedBuiltin::AddF32Async);
                let h0 = self.lower_sched_handle(&args[0])?;
                let h1 = self.lower_sched_handle(&args[1])?;
                let h2 = self.lower_sched_handle(&args[2])?;
                let name = if is_async { "__flux_sched_add_f32_async" } else { "__flux_sched_add_f32" };
                let r = self.extern_call(name, vec![IrTy::I64, IrTy::I64, IrTy::I64], IrTy::I64, vec![h0, h1, h2], IrTy::I64);
                Ok(if is_async { i64_from(r.unwrap()) } else { Value::Unit })
            }
            SchedBuiltin::ScaleF32 | SchedBuiltin::ScaleF32Async => {
                let is_async = matches!(sb, SchedBuiltin::ScaleF32Async);
                let h0 = self.lower_sched_handle(&args[0])?;
                let h1 = self.lower_sched_handle(&args[1])?;
                let (a, _) = self.lower_scalar(&args[2])?;
                let name = if is_async { "__flux_sched_scale_f32_async" } else { "__flux_sched_scale_f32" };
                let r = self.extern_call(name, vec![IrTy::I64, IrTy::I64, IrTy::F32], IrTy::I64, vec![h0, h1, a], IrTy::I64);
                Ok(if is_async { i64_from(r.unwrap()) } else { Value::Unit })
            }
            SchedBuiltin::ReduceI32 => {
                let h = self.lower_sched_handle(&args[0])?;
                let v = self.extern_call("__flux_sched_reduce_i32", vec![IrTy::I64], IrTy::I64, vec![h], IrTy::I64).unwrap();
                Ok(i64_from(v))
            }
            SchedBuiltin::StencilI32 | SchedBuiltin::StencilI32Async => {
                let is_async = matches!(sb, SchedBuiltin::StencilI32Async);
                let h0 = self.lower_sched_handle(&args[0])?;
                let h1 = self.lower_sched_handle(&args[1])?;
                let (w, wty) = self.lower_scalar(&args[2])?;
                let w64 = self.to_index_i64(w, wty, &self.checked.expr_ty[&args[2].id].clone());
                let (h, hty) = self.lower_scalar(&args[3])?;
                let h64 = self.to_index_i64(h, hty, &self.checked.expr_ty[&args[3].id].clone());
                let name = if is_async { "__flux_sched_stencil_i32_async" } else { "__flux_sched_stencil_i32" };
                let r = self.extern_call(name, vec![IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64], IrTy::I64, vec![h0, h1, w64, h64], IrTy::I64);
                Ok(if is_async { i64_from(r.unwrap()) } else { Value::Unit })
            }
            SchedBuiltin::MatmulF32 | SchedBuiltin::MatmulF32Async => {
                let is_async = matches!(sb, SchedBuiltin::MatmulF32Async);
                let h0 = self.lower_sched_handle(&args[0])?;
                let h1 = self.lower_sched_handle(&args[1])?;
                let h2 = self.lower_sched_handle(&args[2])?;
                let (n, nty) = self.lower_scalar(&args[3])?;
                let n64 = self.to_index_i64(n, nty, &self.checked.expr_ty[&args[3].id].clone());
                let name = if is_async { "__flux_sched_matmul_f32_async" } else { "__flux_sched_matmul_f32" };
                let r = self.extern_call(name, vec![IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64], IrTy::I64, vec![h0, h1, h2, n64], IrTy::I64);
                Ok(if is_async { i64_from(r.unwrap()) } else { Value::Unit })
            }
            SchedBuiltin::Wait | SchedBuiltin::Done => {
                let (v, ty) = self.lower_scalar(&args[0])?;
                let v64 = self.coerce_int(v, ty, IrTy::I64);
                let name = if matches!(sb, SchedBuiltin::Wait) { "__flux_sched_wait" } else { "__flux_sched_done" };
                let r = self.extern_call(name, vec![IrTy::I64], IrTy::I32, vec![v64], IrTy::I32).unwrap();
                Ok(bool_from_i32(self, r))
            }
            SchedBuiltin::TaskTarget => {
                let (v, ty) = self.lower_scalar(&args[0])?;
                let v64 = self.coerce_int(v, ty, IrTy::I64);
                let r = self.extern_call("__flux_sched_task_target", vec![IrTy::I64], IrTy::I32, vec![v64], IrTy::I32).unwrap();
                Ok(i32_from(r))
            }
            SchedBuiltin::TaskGpuNs => {
                let (v, ty) = self.lower_scalar(&args[0])?;
                let v64 = self.coerce_int(v, ty, IrTy::I64);
                let r = self.extern_call("__flux_sched_task_gpu_ns", vec![IrTy::I64], IrTy::I64, vec![v64], IrTy::I64).unwrap();
                Ok(i64_from(r))
            }
        }
    }


    fn binding_array_data(&mut self, bid: BindingId) -> Result<(Val, Operand, Ty), CompileError> {
        let loc = self.binding_locs.get(&bid).cloned().ok_or_else(|| CompileError::new("internal error: missing array binding", Span::default()))?;
        let mut cur = loc.ty.clone();
        let mut base_ptr = loc.ptr;
        // A reference binding stores a pointer value in its scalar slot; load
        // it (and any nested reference level) to reach the collection value.
        while let Ty::Ref(inner, _) = cur {
            base_ptr = self.load(Operand::Val(base_ptr), IrTy::Ptr);
            cur = *inner;
        }
        match &cur {
            Ty::Vec(elem) => {
                let data = self.load(Operand::Val(base_ptr), IrTy::Ptr);
                let len = self.load_i64(base_ptr, 8);
                Ok((data, Operand::Val(len), (**elem).clone()))
            }
            Ty::Array(elem, n) => Ok((base_ptr, Operand::int(*n as i128), (**elem).clone())),
            _ => Err(CompileError::new("internal error: parallel loop target is not an array or Vec", Span::default())),
        }
    }

    fn collection_ref_data(&mut self, arg: &Expr) -> Result<(Val, Operand, Ty), CompileError> {
        let aty = self.checked.expr_ty.get(&arg.id).cloned().unwrap_or(Ty::Unit);
        let Ty::Ref(inner, _) = aty else {
            return Err(CompileError::new("internal error: parallel builtin argument is not a reference", arg.span));
        };
        let (op, _) = self.lower_scalar(arg)?;
        let ptr = match op {
            Operand::Val(v) => v,
            _ => return Err(CompileError::new("internal error: collection reference is not a pointer", arg.span)),
        };
        match &*inner {
            Ty::Vec(elem) => {
                let data = self.load(Operand::Val(ptr), IrTy::Ptr);
                let len = self.load_i64(ptr, 8);
                Ok((data, Operand::Val(len), (**elem).clone()))
            }
            Ty::Array(elem, n) => Ok((ptr, Operand::int(*n as i128), (**elem).clone())),
            _ => Err(CompileError::new("internal error: parallel builtin argument is not a Vec or array", arg.span)),
        }
    }

    fn par_elem_layout(&self, elem: &Ty) -> (u64, u64) {
        let esz = size_of(elem, &self.checked.structs, &self.checked.enums);
        let fl = if matches!(elem, Ty::F32 | Ty::F64) { 1u64 } else { 0u64 };
        (esz, fl)
    }

    fn par_scalar_bits(&mut self, expr: &Expr, elem: &Ty) -> Result<Operand, CompileError> {
        let (op, irty) = self.lower_scalar(expr)?;
        Ok(self.encode_slot_i64(op, irty, elem, true))
    }

    fn lower_par_range(&mut self, start: &Expr, end: &Expr) -> Result<(Operand, Operand, i128), CompileError> {
        let sty = self.checked.expr_ty[&start.id].clone();
        let (so, sirty) = self.lower_scalar(start)?;
        let start64 = self.to_index_i64(so, sirty, &sty);
        let (eo, eirty) = self.lower_scalar(end)?;
        let end64 = self.to_index_i64(eo, eirty, &sty);
        let flags = if sty.is_signed_int() { 1i128 } else { 0i128 };
        Ok((start64, end64, flags))
    }

    fn par_accumulate(&mut self, acc: BindingId, sum: Operand) -> Result<(), CompileError> {
        let loc = self.binding_locs.get(&acc).cloned().ok_or_else(|| CompileError::new("internal error: missing accumulator binding", Span::default()))?;
        let irty = ir_scalar_ty(&loc.ty).ok_or_else(|| CompileError::new("internal error: accumulator is not scalar", Span::default()))?;
        let sum_op = if irty == IrTy::I32 {
            self.cast(CastOp::Trunc, sum, IrTy::I64, IrTy::I32)
        } else {
            sum
        };
        let old = self.load(Operand::Val(loc.ptr), irty);
        let new = self.bin(IrBinOp::Add, Operand::Val(old), sum_op, irty);
        self.store(Operand::Val(loc.ptr), new, irty);
        Ok(())
    }

    fn lower_par_map_repeat(&mut self, ops: &[ParLoopKind], inner_start: &Expr, inner_end: &Expr,
                            outer_start: Operand, outer_end: Operand, outer_flags: i128) -> Result<(), CompileError> {
        let (istart, iend, iflags) = self.lower_par_range(inner_start, inner_end)?;
        let mut args: Vec<Operand> = Vec::new();
        let mut arg_types: Vec<IrTy> = Vec::new();
        let op_types = [IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64];
        let mut shared_esz: Option<u64> = None;
        let mut shared_fl: u64 = 0;
        let mut dummy_id: Option<u32> = None;
        for i in 0..2 {
            if let Some(op) = ops.get(i) {
                match op {
                    ParLoopKind::MapScalar { dst, src, elem_ty, op, scalar } => {
                        let (dptr, dlen, delem) = self.binding_array_data(*dst)?;
                        if delem != *elem_ty {
                            return Err(CompileError::new("internal error: repeated parallel map element type mismatch", Span::default()));
                        }
                        let (sptr, slen) = if dst == src {
                            (dptr.clone(), dlen.clone())
                        } else {
                            let (sp, sl, se) = self.binding_array_data(*src)?;
                            if se != delem {
                                return Err(CompileError::new("internal error: repeated parallel map source type mismatch", Span::default()));
                            }
                            (sp, sl)
                        };
                        let (esz, fl) = self.par_elem_layout(&delem);
                        if let Some(e0) = shared_esz {
                            if e0 != esz || shared_fl != fl {
                                return Err(CompileError::new("internal error: repeated parallel map element layout mismatch", Span::default()));
                            }
                        } else {
                            shared_esz = Some(esz);
                            shared_fl = fl;
                        }
                        if dummy_id.is_none() { dummy_id = Some(dptr); }
                        let scalar_bits = self.par_scalar_bits(scalar, &delem)?;
                        args.push(Operand::int(0));
                        args.push(Operand::Val(dptr));
                        args.push(dlen);
                        args.push(Operand::Val(sptr.clone()));
                        args.push(slen.clone());
                        args.push(Operand::Val(sptr));
                        args.push(slen);
                        args.push(Operand::int(*op as i128));
                        args.push(scalar_bits);
                        arg_types.extend_from_slice(&op_types);
                    }
                    ParLoopKind::Map2 { dst, a, b, elem_ty, op } => {
                        let (dptr, dlen, delem) = self.binding_array_data(*dst)?;
                        let (aptr, alen, aelem) = self.binding_array_data(*a)?;
                        let (bptr, blen, belem) = self.binding_array_data(*b)?;
                        if delem != *elem_ty || aelem != *elem_ty || belem != *elem_ty {
                            return Err(CompileError::new("internal error: repeated parallel map element type mismatch", Span::default()));
                        }
                        let (esz, fl) = self.par_elem_layout(&delem);
                        if let Some(e0) = shared_esz {
                            if e0 != esz || shared_fl != fl {
                                return Err(CompileError::new("internal error: repeated parallel map element layout mismatch", Span::default()));
                            }
                        } else {
                            shared_esz = Some(esz);
                            shared_fl = fl;
                        }
                        if dummy_id.is_none() { dummy_id = Some(dptr); }
                        args.push(Operand::int(1));
                        args.push(Operand::Val(dptr));
                        args.push(dlen);
                        args.push(Operand::Val(aptr));
                        args.push(alen);
                        args.push(Operand::Val(bptr));
                        args.push(blen);
                        args.push(Operand::int(*op as i128));
                        args.push(Operand::int(0));
                        arg_types.extend_from_slice(&op_types);
                    }
                    _ => {
                        return Err(CompileError::new("internal error: unsupported repeated parallel map operation", Span::default()));
                    }
                }
            } else {
                let p = Operand::Val(dummy_id.ok_or_else(|| CompileError::new("internal error: empty repeated parallel map", Span::default()))?);
                args.push(Operand::int(2));
                args.push(p.clone());
                args.push(Operand::int(0));
                args.push(p.clone());
                args.push(Operand::int(0));
                args.push(p);
                args.push(Operand::int(0));
                args.push(Operand::int(0));
                args.push(Operand::int(0));
                arg_types.extend_from_slice(&op_types);
            }
        }
        let esz = shared_esz.ok_or_else(|| CompileError::new("internal error: empty repeated parallel map", Span::default()))?;
        args.push(Operand::int(esz as i128));
        args.push(Operand::int(shared_fl as i128));
        args.push(istart);
        args.push(iend);
        args.push(Operand::int(iflags));
        args.push(outer_start);
        args.push(outer_end);
        args.push(Operand::int(outer_flags));
        arg_types.extend_from_slice(&[IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64]);
        self.extern_call("__flux_par_map_repeat", arg_types, IrTy::Unit, args, IrTy::Unit);
        Ok(())
    }

    fn lower_par_sum_repeat(&mut self, acc_total: BindingId, array: BindingId, elem_ty: &Ty,
                            inner_start: &Expr, inner_end: &Expr,
                            outer_start: Operand, outer_end: Operand, outer_flags: i128) -> Result<(), CompileError> {
        let (data, len, elem) = self.binding_array_data(array)?;
        if elem != *elem_ty {
            return Err(CompileError::new("internal error: repeated parallel sum element type mismatch", Span::default()));
        }
        let (esz, _) = self.par_elem_layout(&elem);
        let (istart, iend, iflags) = self.lower_par_range(inner_start, inner_end)?;
        let sum = self
            .extern_call(
                "__flux_par_sum_range_repeat",
                vec![IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64],
                IrTy::I64,
                vec![
                    Operand::Val(data),
                    istart,
                    iend,
                    len,
                    Operand::int(esz as i128),
                    Operand::int(iflags),
                    outer_start,
                    outer_end,
                    Operand::int(outer_flags),
                ],
                IrTy::I64,
            )
            .unwrap();
        self.par_accumulate(acc_total, Operand::Val(sum))
    }

    fn lower_par_loop(&mut self, info: &ParLoopInfo, start: &Expr, end: &Expr) -> Result<(), CompileError> {
        let (start64, end64, flags) = self.lower_par_range(start, end)?;
        match &info.kind {
            ParLoopKind::Sum { acc, array, elem_ty } => {
                let (data, len, elem) = self.binding_array_data(*array)?;
                if elem != *elem_ty {
                    return Err(CompileError::new("internal error: parallel sum element type mismatch", Span::default()));
                }
                let (esz, _) = self.par_elem_layout(&elem);
                let sum = self
                    .extern_call(
                        "__flux_par_sum_range",
                        vec![IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64],
                        IrTy::I64,
                        vec![
                            Operand::Val(data),
                            start64,
                            end64,
                            len,
                            Operand::int(esz as i128),
                            Operand::int(flags),
                        ],
                        IrTy::I64,
                    )
                    .unwrap();
                let loc = self.binding_locs.get(acc).cloned().ok_or_else(|| CompileError::new("internal error: missing accumulator binding", Span::default()))?;
                let irty = ir_scalar_ty(&loc.ty).ok_or_else(|| CompileError::new("internal error: accumulator is not scalar", Span::default()))?;
                let sum_op = if irty == IrTy::I32 {
                    self.cast(CastOp::Trunc, Operand::Val(sum), IrTy::I64, IrTy::I32)
                } else {
                    Operand::Val(sum)
                };
                let old = self.load(Operand::Val(loc.ptr), irty);
                let new = self.bin(IrBinOp::Add, Operand::Val(old), sum_op, irty);
                self.store(Operand::Val(loc.ptr), new, irty);
            }
            ParLoopKind::MapScalar { dst, src, elem_ty, op, scalar } => {
                let (dptr, dlen, delem) = self.binding_array_data(*dst)?;
                if delem != *elem_ty {
                    return Err(CompileError::new("internal error: parallel map element type mismatch", Span::default()));
                }
                let (sptr, slen) = if dst == src {
                    (dptr, dlen.clone())
                } else {
                    let (sp, sl, se) = self.binding_array_data(*src)?;
                    if se != delem {
                        return Err(CompileError::new("internal error: parallel map source type mismatch", Span::default()));
                    }
                    (sp, sl)
                };
                let scalar_bits = self.par_scalar_bits(scalar, &delem)?;
                let (esz, fl) = self.par_elem_layout(&delem);
                self.extern_call(
                    "__flux_par_map_scalar",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![
                        Operand::Val(dptr),
                        dlen,
                        Operand::Val(sptr),
                        slen,
                        start64,
                        end64,
                        Operand::int(esz as i128),
                        Operand::int(fl as i128),
                        Operand::int(*op as i128),
                        scalar_bits,
                        Operand::int(flags),
                    ],
                    IrTy::Unit,
                );
            }
            ParLoopKind::Map2 { dst, a, b, elem_ty, op } => {
                let (dptr, dlen, delem) = self.binding_array_data(*dst)?;
                let (aptr, alen, aelem) = self.binding_array_data(*a)?;
                let (bptr, blen, belem) = self.binding_array_data(*b)?;
                if delem != *elem_ty || aelem != *elem_ty || belem != *elem_ty {
                    return Err(CompileError::new("internal error: parallel map element type mismatch", Span::default()));
                }
                let (esz, fl) = self.par_elem_layout(&delem);
                self.extern_call(
                    "__flux_par_map2",
                    vec![IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64, IrTy::I64],
                    IrTy::Unit,
                    vec![
                        Operand::Val(dptr),
                        dlen,
                        Operand::Val(aptr),
                        alen,
                        Operand::Val(bptr),
                        blen,
                        start64,
                        end64,
                        Operand::int(esz as i128),
                        Operand::int(fl as i128),
                        Operand::int(*op as i128),
                        Operand::int(flags),
                    ],
                    IrTy::Unit,
                );
            }
            ParLoopKind::MapRepeat { ops, inner_start, inner_end } => {
                self.lower_par_map_repeat(ops, inner_start, inner_end, start64, end64, flags)?;
            }
            ParLoopKind::SumRepeat { acc_total, array, elem_ty, inner_start, inner_end } => {
                self.lower_par_sum_repeat(*acc_total, *array, elem_ty, inner_start, inner_end, start64, end64, flags)?;
            }
        }
        Ok(())
    }

    fn lower_try(&mut self, e: &Expr, inner: &Expr) -> Result<Value, CompileError> {
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        let inner_ty = self.checked.expr_ty.get(&inner.id).cloned().unwrap_or(Ty::Unit);
        if inner_ty == Ty::Never {
            let _ = self.lower_value(inner)?;
            return Ok(Value::Unit);
        }
        let Ty::Enum(inner_eid) = inner_ty.clone() else {
            return Err(CompileError::new("internal lowering error: '?' operand is not Option or Result", e.span));
        };
        let inner_inst = self.checked.enums[inner_eid as usize].clone();
        let kind = inner_inst.template;
        if kind != STD_OPTION_TEMPLATE && kind != STD_RESULT_TEMPLATE {
            return Err(CompileError::new("internal lowering error: '?' operand is not Option or Result", e.span));
        }
        let ok_ty = inner_inst.type_args[0].clone();
        let expr_ty = self.checked.expr_ty.get(&e.id).cloned().unwrap_or(ok_ty.clone());
        let succ_ty = if expr_ty == Ty::Never { ok_ty.clone() } else { expr_ty };
        let ret_ty = self.ret_ty.clone();
        let Ty::Enum(ret_eid) = ret_ty.clone() else {
            return Err(CompileError::new("internal lowering error: '?' enclosing return type is not Option or Result", e.span));
        };
        let ret_inst = self.checked.enums[ret_eid as usize].clone();
        if ret_inst.template != kind {
            return Err(CompileError::new("internal lowering error: '?' return type does not match operand", e.span));
        }

        // Take ownership of the operand once into a raw slot that is not in
        // any cleanup scope; each branch moves its live payload out.
        let v = self.lower_value(inner)?;
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        let p = Self::as_place(v)?;
        let inner_sz = size_of(&inner_ty, &self.checked.structs, &self.checked.enums);
        let inner_al = align_of(&inner_ty, &self.checked.structs, &self.checked.enums);
        let raw = self.new_alloca(inner_sz.max(1), inner_al.max(1), None);
        self.memcpy(raw, p.ptr, inner_sz);
        self.kill_place(&p);

        let operand_lay = layout(&inner_ty, &self.checked.structs, &self.checked.enums);
        let (succ_name, fail_name) = if kind == STD_OPTION_TEMPLATE { ("Some", "None") } else { ("Ok", "Err") };
        let succ_vi = inner_inst
            .variants
            .iter()
            .position(|v| v.name == succ_name)
            .ok_or_else(|| CompileError::new("internal lowering error: missing success variant", e.span))?;
        let fail_vi = inner_inst
            .variants
            .iter()
            .position(|v| v.name == fail_name)
            .ok_or_else(|| CompileError::new("internal lowering error: missing failure variant", e.span))?;
        let ret_lay = layout(&ret_ty, &self.checked.structs, &self.checked.enums);
        let ret_fail_vi = ret_inst
            .variants
            .iter()
            .position(|v| v.name == fail_name)
            .ok_or_else(|| CompileError::new("internal lowering error: missing return failure variant", e.span))?;

        let tag = self.load(Operand::Val(raw), IrTy::I32);
        let is_success = self.cmp(CmpOp::Eq, Operand::Val(tag), Operand::int(succ_vi as i128), IrTy::I32);
        let success_bb = self.new_block();
        let failure_bb = self.new_block();
        let merge_bb = self.new_block();
        self.terminate(Term::CondBr { cond: is_success, t: success_bb, f: failure_bb });

        // Failure: move the error payload (if any) into sret, run outer cleanup
        // and return from the enclosing function.
        self.switch(failure_bb);
        let sret = self.sret.ok_or_else(|| CompileError::new("internal lowering error: missing sret for '?' return", e.span))?;
        self.store(Operand::Val(sret), Operand::int(ret_fail_vi as i128), IrTy::I32);
        if kind == STD_RESULT_TEMPLATE {
            let err_ty = ret_inst.type_args[1].clone();
            if err_ty != Ty::Unit {
                let src_off = operand_lay.variant_fields[fail_vi][0];
                let dst_off = ret_lay.variant_fields[ret_fail_vi][0];
                let src_ptr = self.addr(raw, src_off);
                let dst_ptr = self.addr(sret, dst_off);
                let err_sz = size_of(&err_ty, &self.checked.structs, &self.checked.enums);
                self.memcpy(dst_ptr, src_ptr, err_sz);
            }
        }
        self.emit_cleanup_until(0);
        if self.cur.is_some() {
            self.terminate(Term::Return(None));
        }

        // Success: move the payload into the result slot and continue.
        self.switch(success_bb);
        let mut out_slot: Option<Val> = None;
        let mut out_flag: Option<Val> = None;
        if succ_ty != Ty::Unit && succ_ty != Ty::Never {
            if is_aggregate(&succ_ty) {
                let (ptr, fl) = self.make_temp_with_zero_flag(&succ_ty);
                out_slot = Some(ptr);
                out_flag = fl;
            } else {
                out_slot = Some(self.alloc_scalar_slot(&succ_ty));
            }
            let src_off = operand_lay.variant_fields[succ_vi][0];
            let src_ptr = self.addr(raw, src_off);
            let dst_ptr = out_slot.unwrap();
            if is_aggregate(&succ_ty) {
                let sz = size_of(&succ_ty, &self.checked.structs, &self.checked.enums);
                self.memcpy(dst_ptr, src_ptr, sz);
                if let Some(fl) = out_flag {
                    self.store(Operand::Val(fl), Operand::int(1), IrTy::I64);
                }
            } else {
                let irty = ir_scalar_ty(&succ_ty)
                    .ok_or_else(|| CompileError::new("internal lowering error: '?' success payload is not a scalar", e.span))?;
                let sv = self.load(Operand::Val(src_ptr), irty);
                self.store(Operand::Val(dst_ptr), Operand::Val(sv), irty);
            }
        }
        self.terminate(Term::Br(merge_bb));
        self.switch(merge_bb);

        if succ_ty == Ty::Unit || succ_ty == Ty::Never {
            Ok(Value::Unit)
        } else if is_aggregate(&succ_ty) {
            let ptr = out_slot.unwrap();
            if let Some(fl) = out_flag {
                self.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr, ty: succ_ty.clone(), flag: fl });
                Ok(Value::Place(Place { ptr, ty: succ_ty, owner: Owner::Flag(fl) }))
            } else {
                Ok(Value::Place(Place { ptr, ty: succ_ty, owner: Owner::None }))
            }
        } else {
            let irty = ir_scalar_ty(&succ_ty)
                .ok_or_else(|| CompileError::new("internal lowering error: '?' success payload is not a scalar", e.span))?;
            let v = self.load(Operand::Val(out_slot.unwrap()), irty);
            Ok(Value::Scalar(Operand::Val(v), irty))
        }
    }

    fn lower_spawn(&mut self, e: &Expr, inner: &Expr) -> Result<Value, CompileError> {
        let info = self.checked.spawn_info[&e.id].clone();
        let ExprKind::Call { args, .. } = &inner.kind else { return Err(CompileError::new("internal error: spawn without call", e.span)); };
        self.lower_task_spawn(args, &info)
    }

    fn lower_task_spawn(&mut self, args: &[Expr], info: &SpawnInfo) -> Result<Value, CompileError> {
        if args.len() != info.arg_tys.len() {
            return Err(CompileError::new("internal lowering error: task argument count mismatch", Span::default()));
        }
        // Evaluate every argument before transferring ownership into the task
        // buffer so a diverging later argument still lets normal cleanup drop
        // values that were already evaluated.
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(self.lower_value(a)?);
        }
        if self.cur.is_none() {
            return Ok(Value::Unit);
        }
        let (offsets, args_size) = task_arg_layout(&info.arg_tys, &self.checked.structs, &self.checked.enums);
        let slots = self.new_alloca(args_size.max(1), 8, None);
        for (i, v) in vals.into_iter().enumerate() {
            let ty = &info.arg_tys[i];
            let dst = self.addr(slots, offsets[i]);
            if is_aggregate(ty) {
                let p = Self::as_place(v)?;
                let sz = size_of(ty, &self.checked.structs, &self.checked.enums);
                self.memcpy(dst, p.ptr, sz);
                self.kill_place(&p);
            } else {
                let (op, irty) = Self::as_scalar(v)?;
                self.store(Operand::Val(dst), op, irty);
            }
        }
        self.outlines.push(PendingOutline {
            name: info.outline_name.clone(),
            target_fn: info.target_fn.clone(),
            arg_tys: info.arg_tys.clone(),
            ret_ty: info.ret_ty.clone(),
        });
        let arg_drop = if info.arg_tys.iter().any(|t| needs_drop(t, &self.checked.structs, &self.checked.enums)) {
            Operand::Const(Const::FuncPtr(format!("{}__drop_args", info.outline_name)))
        } else {
            Operand::Const(Const::Null)
        };
        let result_drop = if needs_drop(&info.ret_ty, &self.checked.structs, &self.checked.enums) {
            Operand::Const(Const::FuncPtr(format!("{}__drop_result", info.outline_name)))
        } else {
            Operand::Const(Const::Null)
        };
        let result_size = if info.ret_ty == Ty::Unit { 0 } else { size_of(&info.ret_ty, &self.checked.structs, &self.checked.enums) };
        self.decl_runtime("__flux_task_spawn_ex", vec![IrTy::Ptr, IrTy::Ptr, IrTy::I64, IrTy::I64, IrTy::Ptr, IrTy::Ptr], IrTy::Ptr);
        let dst = self.fresh();
        self.emit(Inst::Call {
            dst: Some(dst),
            callee: "__flux_task_spawn_ex".into(),
            args: vec![
                Operand::Const(Const::FuncPtr(info.outline_name.clone())),
                Operand::Val(slots),
                Operand::int(args_size as i128),
                Operand::int(result_size as i128),
                arg_drop,
                result_drop,
            ],
            ret: IrTy::Ptr,
        });
        let task_ty = Ty::Task(Box::new(info.ret_ty.clone()));
        let p = self.make_temp(&task_ty);
        self.store(Operand::Val(p.ptr), Operand::Val(dst), IrTy::Ptr);
        Ok(Value::Place(p))
    }
}

fn task_arg_layout(arg_tys: &[Ty], structs: &[StructInstance], enums: &[EnumInstance]) -> (Vec<u64>, u64) {
    let mut offsets = Vec::with_capacity(arg_tys.len());
    let mut off = 0u64;
    for ty in arg_tys {
        let al = align_of(ty, structs, enums).max(1);
        off = (off + al - 1) / al * al;
        offsets.push(off);
        off += size_of(ty, structs, enums);
    }
    (offsets, off)
}

fn lower_function(checked: &CheckedProgram, fn_idx: usize, module: &mut IrModule, outlines: &mut Vec<PendingOutline>, helpers: &mut Vec<PendingTypeHelper>) -> Result<IrFunction, CompileError> {
    let inst = checked.functions[fn_idx].clone();
    let body = inst.body.clone().ok_or_else(|| CompileError::new("internal error: missing body", inst.span))?;
    let mut fl = FnLower::new(checked, module, outlines, helpers, inst.name.clone(), inst.ret.clone(), inst.name == "main");
    let mut params = Vec::new();
    if is_aggregate(&inst.ret) {
        let v = fl.fresh();
        params.push(IrParam { name: "sret".into(), ty: IrTy::Ptr, val: v });
        fl.sret = Some(v);
    }
    fl.cleanup_scopes.push(Vec::new()); // root scope (params)
    for (i, ((pname, pty), bid)) in inst.params.iter().zip(inst.param_bindings.iter()).enumerate() {
        if is_aggregate(pty) {
            let v = fl.fresh();
            params.push(IrParam { name: format!("p{i}_{pname}"), ty: IrTy::Ptr, val: v });
            let flag = if needs_drop(pty, &checked.structs, &checked.enums) { Some(fl.new_flag(1)) } else { None };
            fl.binding_locs.insert(*bid, BindingLoc { ptr: v, ty: pty.clone(), flag, mutable: false });
            if let Some(flg) = flag {
                fl.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr: v, ty: pty.clone(), flag: flg });
            }
        } else {
            let irty = ir_scalar_ty(pty).ok_or_else(|| CompileError::new("internal error: bad scalar parameter type", inst.span))?;
            let v = fl.fresh();
            params.push(IrParam { name: format!("p{i}_{pname}"), ty: irty, val: v });
            let (sz, al) = scalar_size_align(pty);
            let slot = fl.new_alloca(sz, al, Some(irty));
            fl.store(Operand::Val(slot), Operand::Val(v), irty);
            fl.binding_locs.insert(*bid, BindingLoc { ptr: slot, ty: pty.clone(), flag: None, mutable: false });
        }
    }
    if fl.is_main && (fl.module.kernel_count > 0 || fl.module.uses_gpu) {
        fl.decl_runtime("__flux_gpu_set_backend", vec![IrTy::I32], IrTy::Unit);
        fl.emit(Inst::Call {
            dst: None,
            callee: "__flux_gpu_set_backend".into(),
            args: vec![Operand::int(fl.module.gpu_backend as i128)],
            ret: IrTy::Unit,
        });
        if fl.module.kernel_count > 0 {
            if let Some(data) = fl.module.gpu_init_data.clone() {
                let kc = fl.module.kernel_count;
                let backend = fl.module.gpu_backend;
                if fl.module.gpu_init_binary {
                    let g = fl.module.add_string(&data);
                    fl.decl_runtime("__flux_gpu_init_binary", vec![IrTy::I32, IrTy::Ptr, IrTy::I64, IrTy::I32], IrTy::Unit);
                    fl.emit(Inst::Call {
                        dst: None,
                        callee: "__flux_gpu_init_binary".into(),
                        args: vec![
                            Operand::int(backend as i128),
                            Operand::Const(Const::GlobalPtr(g)),
                            Operand::int(data.len() as i128),
                            Operand::int(kc as i128),
                        ],
                        ret: IrTy::Unit,
                    });
                } else {
                    let mut bytes = data;
                    bytes.push(0);
                    let g = fl.module.add_string(&bytes);
                    fl.decl_runtime("__flux_gpu_init_text", vec![IrTy::I32, IrTy::Ptr, IrTy::I32], IrTy::Unit);
                    fl.emit(Inst::Call {
                        dst: None,
                        callee: "__flux_gpu_init_text".into(),
                        args: vec![
                            Operand::int(backend as i128),
                            Operand::Const(Const::GlobalPtr(g)),
                            Operand::int(kc as i128),
                        ],
                        ret: IrTy::Unit,
                    });
                }
            }
        }
    }
    fl.cleanup_scopes.push(Vec::new()); // function body scope
    for stmt in &body.stmts {
        if fl.cur.is_none() {
            break;
        }
        fl.lower_stmt(stmt)?;
    }
    if fl.cur.is_some() {
        if let Some(tail) = &body.tail {
            fl.lower_return(Some(tail))?;
        } else if inst.ret == Ty::Unit {
            fl.emit_cleanup_until(0);
            fl.terminate(Term::Return(None));
        } else {
            return Err(CompileError::new("internal lowering error: function body has no value", inst.span));
        }
    }
    let mut func = fl.finish();
    func.params = params;
    func.ret = if is_aggregate(&inst.ret) || inst.ret == Ty::Unit { IrTy::Unit } else { ir_scalar_ty(&inst.ret).unwrap_or(IrTy::Unit) };
    Ok(func)
}

fn lower_closure_function(
    checked: &CheckedProgram,
    cid: usize,
    module: &mut IrModule,
    outlines: &mut Vec<PendingOutline>,
    helpers: &mut Vec<PendingTypeHelper>,
) -> Result<IrFunction, CompileError> {
    let info = checked.closures[cid].clone();
    let mut fl = FnLower::new(checked, module, outlines, helpers, info.symbol.clone(), info.ret.clone(), false);
    let mut params = Vec::new();
    if is_aggregate(&info.ret) {
        let v = fl.fresh();
        params.push(IrParam { name: "sret".into(), ty: IrTy::Ptr, val: v });
        fl.sret = Some(v);
    }
    let env = fl.fresh();
    params.push(IrParam { name: "env".into(), ty: IrTy::Ptr, val: env });
    fl.cleanup_scopes.push(Vec::new());
    for (i, ((pname, pty), bid)) in info.params.iter().zip(info.param_bindings.iter()).enumerate() {
        if is_aggregate(pty) {
            let v = fl.fresh();
            params.push(IrParam { name: format!("p{i}_{pname}"), ty: IrTy::Ptr, val: v });
            let flag = if needs_drop(pty, &checked.structs, &checked.enums) { Some(fl.new_flag(1)) } else { None };
            fl.binding_locs.insert(*bid, BindingLoc { ptr: v, ty: pty.clone(), flag, mutable: true });
            if let Some(fg) = flag {
                fl.cleanup_scopes.last_mut().unwrap().push(Cleanup { ptr: v, ty: pty.clone(), flag: fg });
            }
        } else {
            let irty = ir_scalar_ty(pty).ok_or_else(|| CompileError::new("internal error: bad closure parameter type", info.span))?;
            let v = fl.fresh();
            params.push(IrParam { name: format!("p{i}_{pname}"), ty: irty, val: v });
            let (sz, al) = scalar_size_align(pty);
            let slot = fl.new_alloca(sz, al, Some(irty));
            fl.store(Operand::Val(slot), Operand::Val(v), irty);
            fl.binding_locs.insert(*bid, BindingLoc { ptr: slot, ty: pty.clone(), flag: None, mutable: true });
        }
    }
    for (idx, cap) in info.captures.iter().enumerate() {
        let off = info.env_offsets[idx];
        match cap.mode {
            CaptureMode::Move => {
                let ptr = fl.addr(env, off);
                let flag = info.flag_offsets[idx].map(|fo| fl.addr(env, fo));
                fl.binding_locs.insert(cap.binding, BindingLoc { ptr, ty: cap.ty.clone(), flag, mutable: true });
            }
            CaptureMode::SharedBorrow | CaptureMode::MutableBorrow => {
                let slot = fl.addr(env, off);
                let ptr = fl.load(Operand::Val(slot), IrTy::Ptr);
                fl.binding_locs.insert(cap.binding, BindingLoc { ptr, ty: cap.ty.clone(), flag: None, mutable: true });
            }
        }
    }
    fl.cleanup_scopes.push(Vec::new());
    for stmt in &info.body.stmts {
        if fl.cur.is_none() {
            break;
        }
        fl.lower_stmt(stmt)?;
    }
    if fl.cur.is_some() {
        if let Some(tail) = &info.body.tail {
            fl.lower_return(Some(tail))?;
        } else if info.ret == Ty::Unit {
            fl.emit_cleanup_until(0);
            fl.terminate(Term::Return(None));
        } else {
            return Err(CompileError::new("internal lowering error: closure body has no value", info.span));
        }
    }
    let mut func = fl.finish();
    func.params = params;
    func.ret = if is_aggregate(&info.ret) || info.ret == Ty::Unit { IrTy::Unit } else { ir_scalar_ty(&info.ret).unwrap_or(IrTy::Unit) };
    Ok(func)
}

fn lower_closure_drop(checked: &CheckedProgram, cid: usize, module: &mut IrModule) -> Result<IrFunction, CompileError> {
    let info = checked.closures[cid].clone();
    let name = format!("flux_closure_drop_{cid}");
    let mut outlines = Vec::new();
    let mut helpers = Vec::new();
    let mut fl = FnLower::new(checked, module, &mut outlines, &mut helpers, name, Ty::Unit, false);
    let env = fl.fresh();
    let params = vec![IrParam { name: "env".into(), ty: IrTy::Ptr, val: env }];
    fl.cleanup_scopes.push(Vec::new());
    for (idx, cap) in info.captures.iter().enumerate() {
        if cap.mode != CaptureMode::Move {
            continue;
        }
        if let Some(off) = info.flag_offsets[idx] {
            let fp = fl.addr(env, off);
            let fv = fl.load(Operand::Val(fp), IrTy::I64);
            let cond = fl.cmp(CmpOp::Ne, Operand::Val(fv), Operand::int(0), IrTy::I64);
            let drop_bb = fl.new_block();
            let cont_bb = fl.new_block();
            fl.terminate(Term::CondBr { cond, t: drop_bb, f: cont_bb });
            fl.switch(drop_bb);
            fl.store(Operand::Val(fp), Operand::int(0), IrTy::I64);
            let cp = fl.addr(env, info.env_offsets[idx]);
            fl.emit_drop_value(cp, &cap.ty);
            if fl.cur.is_some() {
                fl.terminate(Term::Br(cont_bb));
            }
            fl.switch(cont_bb);
        }
    }
    if fl.cur.is_some() {
        fl.extern_call("__flux_free", vec![IrTy::Ptr], IrTy::Unit, vec![Operand::Val(env)], IrTy::Unit);
        fl.terminate(Term::Return(None));
    }
    let mut func = fl.finish();
    func.params = params;
    func.ret = IrTy::Unit;
    Ok(func)
}

fn lower_outline(checked: &CheckedProgram, spec: &PendingOutline, module: &mut IrModule, outlines: &mut Vec<PendingOutline>, helpers: &mut Vec<PendingTypeHelper>) -> Result<IrFunction, CompileError> {
    let (arg_offsets, _) = task_arg_layout(&spec.arg_tys, &checked.structs, &checked.enums);
    let mut fl = FnLower::new(checked, module, outlines, helpers, spec.name.clone(), Ty::Unit, false);
    let argp = fl.fresh();
    let resp = fl.fresh();
    let params = vec![
        IrParam { name: "args".into(), ty: IrTy::Ptr, val: argp },
        IrParam { name: "result".into(), ty: IrTy::Ptr, val: resp },
    ];
    let mut call_args = Vec::new();
    let aggregate_ret = is_aggregate(&spec.ret_ty);
    if aggregate_ret {
        call_args.push(Operand::Val(resp));
    }
    for (i, ty) in spec.arg_tys.iter().enumerate() {
        let p = fl.addr(argp, arg_offsets[i]);
        if is_aggregate(ty) {
            // The target owns aggregate parameters and drops them at return, so
            // pass its storage directly from the job argument buffer.
            call_args.push(Operand::Val(p));
        } else {
            let irty = ir_scalar_ty(ty).ok_or_else(|| CompileError::new("internal lowering error: outline scalar argument", Span::default()))?;
            let v = fl.load(Operand::Val(p), irty);
            call_args.push(Operand::Val(v));
        }
    }
    let unit_ret = spec.ret_ty == Ty::Unit;
    let scalar_ret = !unit_ret && !aggregate_ret;
    let ret_ir = if scalar_ret { ir_scalar_ty(&spec.ret_ty).unwrap_or(IrTy::I64) } else { IrTy::Unit };
    let dst = if scalar_ret { Some(fl.fresh()) } else { None };
    fl.emit(Inst::Call { dst, callee: spec.target_fn.clone(), args: call_args, ret: ret_ir });
    if scalar_ret {
        fl.store(Operand::Val(resp), Operand::Val(dst.unwrap()), ret_ir);
    }
    fl.terminate(Term::Return(None));
    let mut f = fl.finish();
    f.params = params;
    f.ret = IrTy::Unit;
    Ok(f)
}

fn lower_outline_drop_args(checked: &CheckedProgram, spec: &PendingOutline, module: &mut IrModule, name: &str) -> Result<IrFunction, CompileError> {
    let (arg_offsets, _) = task_arg_layout(&spec.arg_tys, &checked.structs, &checked.enums);
    let mut dummy_outlines = Vec::new();
    let mut dummy_helpers = Vec::new();
    let mut fl = FnLower::new(checked, module, &mut dummy_outlines, &mut dummy_helpers, name.to_string(), Ty::Unit, false);
    let argp = fl.fresh();
    fl.cleanup_scopes.push(Vec::new());
    for (i, ty) in spec.arg_tys.iter().enumerate() {
        if needs_drop(ty, &checked.structs, &checked.enums) {
            let p = fl.addr(argp, arg_offsets[i]);
            fl.emit_drop_value(p, ty);
            if fl.cur.is_none() {
                break;
            }
        }
    }
    if fl.cur.is_some() {
        fl.terminate(Term::Return(None));
    }
    let mut f = fl.finish();
    f.params = vec![IrParam { name: "args".into(), ty: IrTy::Ptr, val: argp }];
    f.ret = IrTy::Unit;
    Ok(f)
}

fn lower_outline_drop_result(checked: &CheckedProgram, spec: &PendingOutline, module: &mut IrModule, name: &str) -> Result<IrFunction, CompileError> {
    let mut dummy_outlines = Vec::new();
    let mut dummy_helpers = Vec::new();
    let mut fl = FnLower::new(checked, module, &mut dummy_outlines, &mut dummy_helpers, name.to_string(), Ty::Unit, false);
    let resp = fl.fresh();
    fl.cleanup_scopes.push(Vec::new());
    fl.emit_drop_value(resp, &spec.ret_ty);
    if fl.cur.is_some() {
        fl.terminate(Term::Return(None));
    }
    let mut f = fl.finish();
    f.params = vec![IrParam { name: "result".into(), ty: IrTy::Ptr, val: resp }];
    f.ret = IrTy::Unit;
    Ok(f)
}
