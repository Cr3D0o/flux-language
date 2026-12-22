// Ownership, move, and borrow checker. FLUX uses lexical loans (lifetimes end
// with the declaration's scope, not at last use) in this milestone. That is
// stricter than Rust's NLL but sound and easy to predict.

use std::collections::HashSet;

use crate::ast::*;
use crate::diag::{CompileError, Span};
use crate::sema::*;

#[derive(Clone, Debug)]
struct Loan {
    target: BindingId,
    mutable: bool,
    depth: usize,
}

#[derive(Clone, Debug)]
struct State {
    moved: HashSet<BindingId>,
    loans: Vec<Loan>,
    scope_depth: usize,
    in_guard: bool,
}

impl State {
    fn new() -> Self {
        Self { moved: HashSet::new(), loans: Vec::new(), scope_depth: 1, in_guard: false }
    }
    fn push_scope(&mut self) {
        self.scope_depth += 1;
    }
    fn pop_scope(&mut self) {
        let d = self.scope_depth;
        self.loans.retain(|l| l.depth < d);
        self.scope_depth -= 1;
    }
    fn has_any_loan(&self, b: BindingId) -> bool {
        self.loans.iter().any(|l| l.target == b)
    }
    fn has_mut_loan(&self, b: BindingId) -> bool {
        self.loans.iter().any(|l| l.target == b && l.mutable)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Mutate,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Value,
    NonMoving,
}

pub fn check_function(prog: &CheckedProgram, fn_idx: usize) -> Result<(), CompileError> {
    let inst = &prog.functions[fn_idx];
    let Some(body) = &inst.body else { return Ok(()) };
    let bc = BorrowChecker { prog };
    let mut state = State::new();
    let root = inst.name.clone();
    bc.check_block(body, &mut state, true, &root)?;
    Ok(())
}

struct BorrowChecker<'a> {
    prog: &'a CheckedProgram,
}

impl<'a> BorrowChecker<'a> {
    fn ty(&self, e: &Expr) -> Ty {
        self.prog.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit)
    }

    fn is_copy(&self, ty: &Ty) -> bool {
        is_copy_ty(ty, &self.prog.structs, &self.prog.enums)
    }

    fn local_of(&self, e: &Expr) -> Option<BindingId> {
        match self.prog.var_res.get(&e.id) {
            Some(VarRes::Local(b)) => Some(*b),
            _ => None,
        }
    }

    fn bname(&self, b: BindingId) -> &str {
        &self.prog.bindings[b as usize].name
    }

    fn err<T>(&self, msg: String, span: Span) -> Result<T, CompileError> {
        Err(CompileError::new(msg, span))
    }

    fn read_binding(&self, b: BindingId, state: &State, report: bool, span: Span) -> Result<(), CompileError> {
        if state.moved.contains(&b) {
            if report {
                return self.err(format!("use of moved value '{}'", self.bname(b)), span);
            }
            return Ok(());
        }
        if state.has_mut_loan(b) {
            if report {
                return self.err(format!("cannot use '{}' because it is mutably borrowed", self.bname(b)), span);
            }
        }
        Ok(())
    }

    fn mutate_binding(&self, b: BindingId, state: &State, report: bool, span: Span) -> Result<(), CompileError> {
        if state.moved.contains(&b) {
            if report {
                return self.err(format!("cannot assign to moved value '{}'", self.bname(b)), span);
            }
            return Ok(());
        }
        if self.prog.bindings[b as usize].name == "main" {
            // no-op; keeps the branch below simple
        }
        if !self.prog.bindings[b as usize].mutable {
            // Reference-typed parameters are handled through their own path.
            if report {
                return self.err(
                    format!("cannot mutate '{}' because it was not declared with 'let mut' or is an immutable parameter", self.bname(b)),
                    span,
                );
            }
            return Ok(());
        }
        if state.has_any_loan(b) {
            if report {
                return self.err(format!("cannot mutate '{}' while it is borrowed", self.bname(b)), span);
            }
        }
        Ok(())
    }

    fn exclusive_ref(&self, b: BindingId, ref_mut: bool, state: &State, report: bool, span: Span) -> Result<(), CompileError> {
        if state.moved.contains(&b) {
            if report {
                return self.err(format!("use of moved reference '{}'", self.bname(b)), span);
            }
            return Ok(());
        }
        if !ref_mut {
            if report {
                return self.err(format!("cannot mutate through '{}' because it is a shared reference (&T)", self.bname(b)), span);
            }
            return Ok(());
        }
        if state.has_any_loan(b) {
            if report {
                return self.err(format!("cannot mutably use '{}' while the reference itself is borrowed", self.bname(b)), span);
            }
        }
        Ok(())
    }

    fn move_binding(&self, b: BindingId, state: &mut State, report: bool, span: Span) -> Result<(), CompileError> {
        if state.in_guard {
            if report {
                return self.err(format!("cannot move '{}' inside a match guard because the guard may fail and later arms still need it", self.bname(b)), span);
            }
            return Ok(());
        }
        if state.moved.contains(&b) {
            if report {
                return self.err(format!("use of moved value '{}'", self.bname(b)), span);
            }
            return Ok(());
        }
        if state.has_any_loan(b) {
            if report {
                return self.err(format!("cannot move '{}' because it is borrowed", self.bname(b)), span);
            }
            return Ok(());
        }
        state.moved.insert(b);
        Ok(())
    }

    fn check_block(&self, block: &Block, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        state.push_scope();
        for stmt in &block.stmts {
            self.check_stmt(stmt, state, report, fn_name)?;
        }
        if let Some(tail) = &block.tail {
            self.check_expr(tail, Mode::Value, state, report, fn_name)?;
        }
        state.pop_scope();
        Ok(())
    }

    fn check_stmt(&self, stmt: &Stmt, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                self.check_expr(init, Mode::Value, state, report, fn_name)?;
                if let Some(&bid) = self.prog.let_binding.get(&stmt.id) {
                    state.moved.remove(&bid);
                }
                Ok(())
            }
            StmtKind::Expr(e) => self.check_expr(e, Mode::Value, state, report, fn_name),
        }
    }

    fn place_root(&self, e: &Expr) -> Option<BindingId> {
        match &e.kind {
            ExprKind::Var(_) => self.local_of(e),
            ExprKind::Field { base, .. } => self.place_root(base),
            ExprKind::Index { base, .. } => {
                if matches!(self.ty(base), Ty::Ref(_, _)) {
                    // handled through the reference's binding
                    self.local_of(base)
                } else {
                    self.place_root(base)
                }
            }
            _ => None,
        }
    }

    fn place_has_ref_base(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Var(_) => matches!(self.ty(e), Ty::Ref(_, _)),
            ExprKind::Field { base, .. } => matches!(self.ty(base), Ty::Ref(_, _)) || self.place_has_ref_base(base),
            ExprKind::Index { base, .. } => matches!(self.ty(base), Ty::Ref(_, _)) || self.place_has_ref_base(base),
            _ => false,
        }
    }

    fn check_place_base(&self, base: &Expr, access: Access, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        if let Ty::Ref(_, ref_mut) = self.ty(base) {
            if let Some(b) = self.local_of(base) {
                match access {
                    Access::Read => {
                        self.read_binding(b, state, report, base.span)?;
                        if state.has_mut_loan(b) && report {
                            return self.err(format!("cannot read through '{}' while it is mutably borrowed", self.bname(b)), base.span);
                        }
                        // A shared read through an &mut reference is allowed while
                        // no loan exists on that reference variable.
                    }
                    Access::Mutate => {
                        self.exclusive_ref(b, ref_mut, state, report, base.span)?;
                    }
                }
                return Ok(());
            }
            // A reference value that is not a named place (rare; no user
            // function can return references) is evaluated as a value.
            return self.check_expr(base, Mode::Value, state, report, fn_name);
        }
        self.check_place(base, access, false, state, report, fn_name)
    }

    /// Checks evaluation of a place expression. `consume` is true when the
    /// place's value is used by value. Non-Copy values are moved only when the
    /// whole place is a variable; moving a field or element is rejected.
    fn check_place(&self, e: &Expr, access: Access, consume: bool, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        match &e.kind {
            ExprKind::Var(_) => {
                let Some(b) = self.local_of(e) else {
                    return Ok(()); // constant: no ownership state
                };
                let ty = self.ty(e);
                if consume && !self.is_copy(&ty) {
                    return self.move_binding(b, state, report, e.span);
                }
                match access {
                    Access::Read => self.read_binding(b, state, report, e.span),
                    Access::Mutate => {
                        if let Ty::Ref(_, ref_mut) = ty {
                            self.exclusive_ref(b, ref_mut, state, report, e.span)
                        } else {
                            self.mutate_binding(b, state, report, e.span)
                        }
                    }
                }
            }
            ExprKind::Field { base, .. } => {
                let full_ty = self.ty(e);
                if consume && !self.is_copy(&full_ty) {
                    if report {
                        return self.err(
                            "cannot move a non-Copy value out of a struct field; move the whole struct instead".to_string(),
                            e.span,
                        );
                    }
                    return Ok(());
                }
                self.check_place_base(base, access, state, report, fn_name)
            }
            ExprKind::Index { base, index } => {
                let full_ty = self.ty(e);
                if consume && !self.is_copy(&full_ty) {
                    if report {
                        return self.err(
                            "cannot move a non-Copy value out of an indexed place; move the whole variable instead".to_string(),
                            e.span,
                        );
                    }
                    return Ok(());
                }
                self.check_expr(index, Mode::Value, state, report, fn_name)?;
                self.check_place_base(base, access, state, report, fn_name)
            }
            _ => self.check_expr(e, Mode::Value, state, report, fn_name),
        }
    }

    fn check_ref_arg(&self, arg: &Expr, param_mut: bool, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        if let ExprKind::Unary { op: op @ (UnOp::Borrow | UnOp::BorrowMut), expr: inner } = &arg.kind {
            return self.check_borrow(inner, *op == UnOp::BorrowMut, true, state, report, fn_name);
        }
        if let Some(b) = self.local_of(arg) {
            if state.moved.contains(&b) {
                if report {
                    return self.err(format!("use of moved reference '{}'", self.bname(b)), arg.span);
                }
                return Ok(());
            }
            if param_mut {
                if state.has_any_loan(b) {
                    if report {
                        return self.err(format!("cannot mutably reborrow '{}' while it is already borrowed", self.bname(b)), arg.span);
                    }
                    return Ok(());
                }
                state.loans.push(Loan { target: b, mutable: true, depth: state.scope_depth });
            } else {
                if state.has_mut_loan(b) {
                    if report {
                        return self.err(format!("cannot reborrow '{}' while it is mutably borrowed", self.bname(b)), arg.span);
                    }
                    return Ok(());
                }
                state.loans.push(Loan { target: b, mutable: false, depth: state.scope_depth });
            }
            return Ok(());
        }
        // Any other reference-typed expression is a Copy value with no place
        // to track. It was already type checked.
        self.check_expr(arg, Mode::Value, state, report, fn_name)
    }

    fn check_borrow(&self, inner: &Expr, mutable: bool, record_loan: bool, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        if self.place_has_ref_base(inner) {
            if report {
                return self.err(
                    "borrowing a place through a reference is not supported yet; pass the reference directly or copy the value".to_string(),
                    inner.span,
                );
            }
            return Ok(());
        }
        let root = self.place_root(inner);
        let Some(b) = root else {
            if report {
                return self.err("cannot borrow a temporary value".to_string(), inner.span);
            }
            return Ok(());
        };
        let access = if mutable { Access::Mutate } else { Access::Read };
        self.check_place(inner, access, false, state, report, fn_name)?;
        if !record_loan {
            return Ok(());
        }
        state.loans.push(Loan { target: b, mutable, depth: state.scope_depth });
        Ok(())
    }

    fn check_call(&self, e: &Expr, args: &[Expr], state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        let info = self.prog.call_info.get(&e.id).cloned().unwrap_or(CallInfo { kind: CallKind::Builtin(Builtin::TimeNs), ret: Ty::Unit });
        match &info.kind {
            CallKind::Fn(target) | CallKind::Extern(target) => {
                let params: Vec<Ty> = if let Some(&idx) = self.prog.fn_by_name.get(target) {
                    self.prog.functions[idx].params.iter().map(|(_, t)| t.clone()).collect()
                } else {
                    Vec::new()
                };
                state.push_scope();
                for (i, arg) in args.iter().enumerate() {
                    let pt = params.get(i).cloned().unwrap_or(Ty::Unit);
                    if let Ty::Ref(_, pm) = pt {
                        self.check_ref_arg(arg, pm, state, report, fn_name)?;
                    } else {
                        self.check_expr(arg, Mode::Value, state, report, fn_name)?;
                    }
                }
                state.pop_scope();
                Ok(())
            }
            CallKind::Builtin(b) => match b {
                Builtin::Print | Builtin::Println => {
                    if let Some(a) = args.first() {
                        self.check_expr(a, Mode::NonMoving, state, report, fn_name)?;
                    }
                    Ok(())
                }
                Builtin::ParSum => {
                    state.push_scope();
                    if let Some(a) = args.first() {
                        self.check_ref_arg(a, false, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::ParScale | Builtin::ParFill => {
                    for a in args.iter().skip(1) {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                    state.push_scope();
                    if let Some(a) = args.first() {
                        self.check_ref_arg(a, true, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::ParAdd => {
                    state.push_scope();
                    for (i, a) in args.iter().enumerate() {
                        self.check_ref_arg(a, i == 0, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::ParMatmul => {
                    if let Some(a) = args.get(3) {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                    state.push_scope();
                    for (i, a) in args.iter().take(3).enumerate() {
                        self.check_ref_arg(a, i == 0, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::Sort | Builtin::SortUnstable | Builtin::Dedup => {
                    state.push_scope();
                    if let Some(a) = args.first() {
                        self.check_ref_arg(a, true, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::BinarySearch => {
                    state.push_scope();
                    if let Some(a) = args.first() {
                        self.check_ref_arg(a, false, state, report, fn_name)?;
                    }
                    if let Some(a) = args.get(1) {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::SumF64 | Builtin::SumF32 | Builtin::MeanF64 | Builtin::VarianceF64
                | Builtin::StddevF64 | Builtin::MinF64 | Builtin::MaxF64
                | Builtin::ParSumF64 | Builtin::ParSumF32 | Builtin::ParMinF64 | Builtin::ParMaxF64
                | Builtin::RleEncode | Builtin::RleDecode | Builtin::Crc32 => {
                    state.push_scope();
                    if let Some(a) = args.first() {
                        self.check_ref_arg(a, false, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::DotF64 | Builtin::DotF32 | Builtin::ParDotF64 | Builtin::ParDotF32 => {
                    state.push_scope();
                    for a in args.iter() {
                        self.check_ref_arg(a, false, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                Builtin::MatmulF64 | Builtin::MatmulF32 => {
                    if let Some(a) = args.get(3) {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                    state.push_scope();
                    for (i, a) in args.iter().take(3).enumerate() {
                        self.check_ref_arg(a, i == 0, state, report, fn_name)?;
                    }
                    state.pop_scope();
                    Ok(())
                }
                _ => {
                    for a in args {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                    Ok(())
                }
            },
            CallKind::Method(_) | CallKind::Gpu(_) | CallKind::Sched(_) => Ok(()), // handled through their own expression nodes
        }
    }

    fn check_receiver(&self, recv: &Expr, access: Access, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        if matches!(recv.kind, ExprKind::Var(_)) && self.local_of(recv).is_none() && access == Access::Mutate {
            if report {
                return self.err("cannot mutably borrow a constant".to_string(), recv.span);
            }
            return Ok(());
        }
        if let (Ty::Ref(_, ref_mut), ExprKind::Var(_)) = (self.ty(recv), &recv.kind) {
            if let Some(b) = self.local_of(recv) {
                return match access {
                    Access::Read => self.read_binding(b, state, report, recv.span),
                    Access::Mutate => self.exclusive_ref(b, ref_mut, state, report, recv.span),
                };
            }
        }
        self.check_place(recv, access, false, state, report, fn_name)
    }

    fn check_method(&self, e: &Expr, receiver: &Expr, args: &[Expr], state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        let info = self.prog.call_info.get(&e.id).cloned().unwrap_or(CallInfo { kind: CallKind::Method(BuiltinMethod::Len), ret: Ty::Unit });
        if let CallKind::Fn(target) = info.kind.clone() {
            let Some(&idx) = self.prog.fn_by_name.get(&target) else { return Ok(()) };
            let inst = self.prog.functions[idx].clone();
            if !inst.params.first().map(|(n, _)| n == "self").unwrap_or(false) {
                return Ok(());
            }
            let self_pty = inst.params[0].1.clone();
            state.push_scope();
            for (i, a) in args.iter().enumerate() {
                let pt = inst.params.get(i + 1).map(|(_, t)| t.clone()).unwrap_or(Ty::Unit);
                if let Ty::Ref(_, pm) = pt {
                    self.check_ref_arg(a, pm, state, report, fn_name)?;
                } else {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
            }
            // Keep argument loans active while checking the receiver so a call
            // cannot alias its own receiver (for example s.m(&mut s)).
            let res = match self_pty {
                Ty::Ref(_, pm) => self.check_receiver(receiver, if pm { Access::Mutate } else { Access::Read }, state, report, fn_name),
                _ => self.check_expr(receiver, Mode::Value, state, report, fn_name),
            };
            state.pop_scope();
            return res;
        }
        let CallKind::Method(m) = info.kind else { return Ok(()) };
        match m {
            BuiltinMethod::Len | BuiltinMethod::ToString | BuiltinMethod::Capacity
            | BuiltinMethod::IsEmpty | BuiltinMethod::Get | BuiltinMethod::GetOr
            | BuiltinMethod::Contains | BuiltinMethod::KeysToVec | BuiltinMethod::ValuesToVec
            | BuiltinMethod::ToVec | BuiltinMethod::FrontOr | BuiltinMethod::BackOr
            | BuiltinMethod::PeekOr => {
                for a in args {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
                self.check_receiver(receiver, Access::Read, state, report, fn_name)
            }
            BuiltinMethod::Push | BuiltinMethod::PushStr | BuiltinMethod::Clear
            | BuiltinMethod::Truncate | BuiltinMethod::Reserve | BuiltinMethod::ShrinkToFit
            | BuiltinMethod::PopOr | BuiltinMethod::InsertAt | BuiltinMethod::RemoveAt
            | BuiltinMethod::SwapRemove | BuiltinMethod::PushByte | BuiltinMethod::PushBack
            | BuiltinMethod::PushFront | BuiltinMethod::PopFrontOr | BuiltinMethod::PopBackOr
            | BuiltinMethod::MapInsert | BuiltinMethod::MapRemoveOr | BuiltinMethod::SetInsert
            | BuiltinMethod::SetRemove => {
                // Arguments are evaluated before the call's mutable borrow of
                // the receiver (two-phase style), so v.push(v.len()) is valid.
                for a in args {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
                self.check_receiver(receiver, Access::Mutate, state, report, fn_name)
            }
        }
    }

    fn check_gpu(&self, e: &Expr, args: &[Expr], state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        let info = self.prog.call_info.get(&e.id).cloned().unwrap_or(CallInfo { kind: CallKind::Gpu(GpuBuiltin::Sync), ret: Ty::Unit });
        let CallKind::Gpu(g) = info.kind else { return Ok(()) };
        match g {
            GpuBuiltin::Alloc | GpuBuiltin::Sync | GpuBuiltin::Available | GpuBuiltin::ThreadId
            | GpuBuiltin::LocalId | GpuBuiltin::GroupId | GpuBuiltin::GroupSize | GpuBuiltin::Barrier
            | GpuBuiltin::Threadgroup | GpuBuiltin::LastGpuNs | GpuBuiltin::Submit
            | GpuBuiltin::Wait | GpuBuiltin::Done | GpuBuiltin::FutureGpuNs
            | GpuBuiltin::Directive | GpuBuiltin::Backend | GpuBuiltin::DeviceCount
            | GpuBuiltin::SelectDevice | GpuBuiltin::DeviceIndex | GpuBuiltin::CapUnifiedMemory
            | GpuBuiltin::CapMaxThreads | GpuBuiltin::CapSharedBytes | GpuBuiltin::CapSubgroupSize
            | GpuBuiltin::CapGlobalBytes | GpuBuiltin::Cleanup | GpuBuiltin::LaneId
            | GpuBuiltin::SubgroupSize | GpuBuiltin::ShuffleI32 | GpuBuiltin::ShuffleF32 => {
                for a in args {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
                Ok(())
            }
            GpuBuiltin::Read => {
                if let Some(buf) = args.first() {
                    self.check_receiver(buf, Access::Read, state, report, fn_name)?;
                }
                for a in args.iter().skip(1) {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
                Ok(())
            }
            GpuBuiltin::Write => {
                // buffer, index, value: arguments are evaluated, then the
                // buffer is accessed through its handle.
                for a in args.iter().skip(1) {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
                if let Some(buf) = args.first() {
                    self.check_receiver(buf, Access::Mutate, state, report, fn_name)?;
                }
                Ok(())
            }
            GpuBuiltin::Upload => {
                if let Some(buf) = args.first() {
                    self.check_receiver(buf, Access::Mutate, state, report, fn_name)?;
                }
                state.push_scope();
                if let Some(src) = args.get(1) {
                    self.check_ref_arg(src, false, state, report, fn_name)?;
                }
                state.pop_scope();
                Ok(())
            }
            GpuBuiltin::Download => {
                if let Some(buf) = args.first() {
                    self.check_receiver(buf, Access::Read, state, report, fn_name)?;
                }
                state.push_scope();
                if let Some(dst) = args.get(1) {
                    self.check_ref_arg(dst, true, state, report, fn_name)?;
                }
                state.pop_scope();
                Ok(())
            }
            GpuBuiltin::Launch | GpuBuiltin::LaunchThreads | GpuBuiltin::LaunchAsync | GpuBuiltin::LaunchAsyncThreads => {
                let Some(li) = self.prog.gpu_launch_info.get(&e.id) else { return Ok(()) };
                let kernel = &self.prog.kernels[li.kernel];
                let offset = if matches!(g, GpuBuiltin::LaunchThreads | GpuBuiltin::LaunchAsyncThreads) { 3 } else { 1 };
                for a in args.iter().take(offset).skip(1) {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
                for (i, p) in kernel.params.iter().enumerate() {
                    let actual = &args[offset + i];
                    match &p.ty {
                        Ty::Slice(_, mutable) => {
                            let access = if *mutable { Access::Mutate } else { Access::Read };
                            self.check_receiver(actual, access, state, report, fn_name)?;
                        }
                        _ => {
                            self.check_expr(actual, Mode::Value, state, report, fn_name)?;
                        }
                    }
                }
                Ok(())
            }
        }
    }

    fn check_sched(&self, e: &Expr, args: &[Expr], state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        let info = self.prog.call_info.get(&e.id).cloned().unwrap_or(CallInfo { kind: CallKind::Sched(SchedBuiltin::Wait), ret: Ty::Unit });
        let CallKind::Sched(sb) = info.kind else { return Ok(()) };
        let buffer_arg = |arg: &Expr, access: Access, state: &mut State| -> Result<(), CompileError> {
            self.check_receiver(arg, access, state, report, fn_name)
        };
        match sb {
            SchedBuiltin::AddF32 | SchedBuiltin::AddF32Async => {
                for (i, a) in args.iter().enumerate() {
                    buffer_arg(a, if i == 0 { Access::Mutate } else { Access::Read }, state)?;
                }
                Ok(())
            }
            SchedBuiltin::MatmulF32 | SchedBuiltin::MatmulF32Async => {
                for (i, a) in args.iter().enumerate() {
                    if i < 3 {
                        buffer_arg(a, if i == 0 { Access::Mutate } else { Access::Read }, state)?;
                    } else {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                }
                Ok(())
            }
            SchedBuiltin::ScaleF32 | SchedBuiltin::ScaleF32Async => {
                for (i, a) in args.iter().enumerate() {
                    if i < 2 {
                        buffer_arg(a, if i == 0 { Access::Mutate } else { Access::Read }, state)?;
                    } else {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                }
                Ok(())
            }
            SchedBuiltin::StencilI32 | SchedBuiltin::StencilI32Async => {
                for (i, a) in args.iter().enumerate() {
                    if i < 2 {
                        buffer_arg(a, if i == 0 { Access::Mutate } else { Access::Read }, state)?;
                    } else {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                }
                Ok(())
            }
            SchedBuiltin::ReduceI32 => {
                if let Some(a) = args.first() {
                    buffer_arg(a, Access::Read, state)?;
                }
                Ok(())
            }
            _ => {
                for a in args {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
                Ok(())
            }
        }
    }

    fn check_expr(&self, e: &Expr, mode: Mode, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        match &e.kind {
            ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) | ExprKind::Str(_) => Ok(()),
            ExprKind::Var(_) => self.check_place(e, Access::Read, mode == Mode::Value, state, report, fn_name),
            ExprKind::Field { base, .. } => {
                let full_ty = self.ty(e);
                if mode == Mode::Value && !self.is_copy(&full_ty) {
                    if report {
                        return self.err(
                            "cannot move a non-Copy value out of a struct field; move the whole struct instead".to_string(),
                            e.span,
                        );
                    }
                    return Ok(());
                }
                self.check_place_base(base, Access::Read, state, report, fn_name)
            }
            ExprKind::Index { base, index } => {
                let full_ty = self.ty(e);
                if mode == Mode::Value && !self.is_copy(&full_ty) {
                    if report {
                        return self.err(
                            "cannot move a non-Copy value out of an indexed place; move the whole variable instead".to_string(),
                            e.span,
                        );
                    }
                    return Ok(());
                }
                self.check_expr(index, Mode::Value, state, report, fn_name)?;
                self.check_place_base(base, Access::Read, state, report, fn_name)
            }
            ExprKind::Unary { op, expr } => match op {
                UnOp::Neg | UnOp::Not => self.check_expr(expr, Mode::Value, state, report, fn_name),
                UnOp::Borrow | UnOp::BorrowMut => {
                    // Reaching here outside a call/let/cast means the type
                    // checker allowed it through a let initializer or argument.
                    self.check_borrow(expr, *op == UnOp::BorrowMut, true, state, report, fn_name)
                }
            },
            ExprKind::Binary { op, lhs, rhs } => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    self.check_expr(lhs, Mode::Value, state, report, fn_name)?;
                    let after_lhs = state.clone();
                    self.check_expr(rhs, Mode::Value, state, report, fn_name)?;
                    let mut merged = after_lhs.moved.clone();
                    merged.extend(state.moved.iter().copied());
                    state.moved = merged;
                    Ok(())
                } else {
                    self.check_expr(lhs, Mode::Value, state, report, fn_name)?;
                    self.check_expr(rhs, Mode::Value, state, report, fn_name)
                }
            }
            ExprKind::Assign { op, lhs, rhs } => {
                if *op != AssignOp::Assign {
                    self.check_place(lhs, Access::Read, false, state, report, fn_name)?;
                }
                self.check_expr(rhs, Mode::Value, state, report, fn_name)?;
                self.check_place(lhs, Access::Mutate, false, state, report, fn_name)
            }
            ExprKind::Cast { expr, ty } => {
                let target = self.prog.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
                let _ = ty;
                if matches!(target, Ty::Ptr(_, _)) {
                    if let ExprKind::Unary { op: op @ (UnOp::Borrow | UnOp::BorrowMut), expr: inner } = &expr.kind {
                        return self.check_borrow(inner, *op == UnOp::BorrowMut, false, state, report, fn_name);
                    }
                }
                self.check_expr(expr, Mode::Value, state, report, fn_name)
            }
            ExprKind::Call { args, .. } => self.check_call(e, args, state, report, fn_name),
            ExprKind::MethodCall { receiver, args, .. } => self.check_method(e, receiver, args, state, report, fn_name),
            ExprKind::GpuCall { args, .. } => self.check_gpu(e, args, state, report, fn_name),
            ExprKind::SchedCall { args, .. } => self.check_sched(e, args, state, report, fn_name),
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                for (_, fe) in fields {
                    self.check_expr(fe, Mode::Value, state, report, fn_name)?;
                }
                Ok(())
            }
            ExprKind::EnumPath { .. } => {
                if self.prog.call_info.contains_key(&e.id) {
                    self.check_call(e, &[], state, report, fn_name)
                } else {
                    Ok(())
                }
            }
            ExprKind::EnumTupleLit { args, .. } => {
                if self.prog.call_info.contains_key(&e.id) {
                    self.check_call(e, args, state, report, fn_name)
                } else {
                    for a in args {
                        self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    }
                    Ok(())
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_expr(scrutinee, Mode::Value, state, report, fn_name)?;
                let before = state.clone();
                let mut merged = before.clone();
                for (ai, arm) in arms.iter().enumerate() {
                    let mut arm_state = before.clone();
                    arm_state.push_scope();
                    if let Some(map) = self.prog.pattern_bindings.get(&e.id).and_then(|v| v.get(ai)) {
                        for &bid in map.values() {
                            arm_state.moved.remove(&bid);
                        }
                    }
                    if let Some(g) = &arm.guard {
                        let saved_guard = arm_state.in_guard;
                        arm_state.in_guard = true;
                        self.check_expr(g, Mode::Value, &mut arm_state, report, fn_name)?;
                        arm_state.in_guard = saved_guard;
                    }
                    self.check_expr(&arm.body, Mode::Value, &mut arm_state, report, fn_name)?;
                    arm_state.pop_scope();
                    merged.moved.extend(arm_state.moved.iter().copied());
                }
                *state = merged;
                Ok(())
            }
            ExprKind::ArrayLit(elems) => {
                for el in elems {
                    self.check_expr(el, Mode::Value, state, report, fn_name)?;
                }
                Ok(())
            }
            ExprKind::ArrayRepeat(v, _) => self.check_expr(v, Mode::Value, state, report, fn_name),
            ExprKind::Block(b) => self.check_block(b, state, report, fn_name),
            ExprKind::If { cond, then_block, else_branch } => {
                self.check_expr(cond, Mode::Value, state, report, fn_name)?;
                let before = state.clone();
                let mut then_state = before.clone();
                self.check_block(then_block, &mut then_state, report, fn_name)?;
                let mut else_state = before.clone();
                if let Some(eb) = else_branch {
                    self.check_expr(eb, Mode::Value, &mut else_state, report, fn_name)?;
                }
                let mut merged = before.clone();
                merged.moved.extend(then_state.moved.iter().copied());
                merged.moved.extend(else_state.moved.iter().copied());
                *state = merged;
                Ok(())
            }
            ExprKind::While { cond, body } => {
                let before = state.clone();
                let mut loop_state = before.clone();
                for pass in 0..2 {
                    let mut s = loop_state.clone();
                    let rep = report && pass == 1;
                    if let Err(err) = self.check_expr(cond, Mode::Value, &mut s, rep, fn_name).and_then(|_| self.check_block(body, &mut s, rep, fn_name)) {
                        if rep {
                            return Err(err);
                        }
                    }
                    loop_state = s;
                }
                let mut merged = before;
                merged.moved.extend(loop_state.moved.iter().copied());
                *state = merged;
                Ok(())
            }
            ExprKind::For { body, .. } => {
                let start = match &e.kind {
                    ExprKind::For { start, end, .. } => (start, end),
                    _ => unreachable!(),
                };
                self.check_expr(start.0, Mode::Value, state, report, fn_name)?;
                self.check_expr(start.1, Mode::Value, state, report, fn_name)?;
                let before = state.clone();
                let bid = self.prog.for_binding.get(&e.id).copied();
                let mut loop_state = before.clone();
                for pass in 0..2 {
                    let mut s = loop_state.clone();
                    if let Some(b) = bid {
                        s.moved.remove(&b);
                    }
                    let rep = report && pass == 1;
                    if let Err(err) = self.check_block(body, &mut s, rep, fn_name) {
                        if rep {
                            return Err(err);
                        }
                    }
                    loop_state = s;
                }
                let mut merged = before;
                merged.moved.extend(loop_state.moved.iter().copied());
                *state = merged;
                Ok(())
            }
            ExprKind::Loop { body } => {
                let before = state.clone();
                let mut loop_state = before.clone();
                for pass in 0..2 {
                    let mut s = loop_state.clone();
                    let rep = report && pass == 1;
                    if let Err(err) = self.check_block(body, &mut s, rep, fn_name) {
                        if rep {
                            return Err(err);
                        }
                    }
                    loop_state = s;
                }
                let mut merged = before;
                merged.moved.extend(loop_state.moved.iter().copied());
                *state = merged;
                Ok(())
            }
            ExprKind::Unsafe(b) => self.check_block(b, state, report, fn_name),
            ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.check_expr(v, Mode::Value, state, report, fn_name)?;
                }
                Ok(())
            }
            ExprKind::Break | ExprKind::Continue => Ok(()),
            ExprKind::Spawn(inner) => self.check_expr(inner, Mode::Value, state, report, fn_name),
        }
    }
}
