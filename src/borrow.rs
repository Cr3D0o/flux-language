// Ownership, move, and borrow checker with non-lexical lifetimes (NLL).
// Named loans track the reference bindings that hold them. A backward
// liveness pass over each function body finds the last use of every binding
// on every control-flow path, so a loan can end after the last use of its
// holders instead of at the end of the declaration's lexical scope. Loans
// with no holder (temporary borrows passed directly to calls) stay active
// until the call's scope ends.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diag::{CompileError, Span};
use crate::sema::*;

#[derive(Clone, Debug)]
struct Loan {
    target: BindingId,
    mutable: bool,
    depth: usize,
    holders: HashSet<BindingId>,
    span: Span,
}

#[derive(Clone, Debug)]
struct State {
    moved: HashSet<BindingId>,
    loans: Vec<Loan>,
    scope_depth: usize,
    in_guard: bool,
    /// Receiver roots protected from moves and mutable access while method
    /// arguments run (the receiver place or pointer is evaluated first).
    /// Simple receivers use `reserved_soft` so nested method calls on the same
    /// stable place can still run; complex receivers such as indexes use
    /// `reserved_hard` to block every mutation until the receiver check.
    reserved_soft: HashSet<BindingId>,
    reserved_hard: HashSet<BindingId>,
    /// Reference bindings whose underlying loans must stay active through a
    /// borrowed match or a reference receiver's arguments and check.
    pinned: HashSet<BindingId>,
    /// Outer bindings whose values were moved into the closure being checked.
    owned_captures: HashSet<BindingId>,
}

impl State {
    fn new() -> Self {
        Self {
            moved: HashSet::new(),
            loans: Vec::new(),
            scope_depth: 1,
            in_guard: false,
            reserved_soft: HashSet::new(),
            reserved_hard: HashSet::new(),
            pinned: HashSet::new(),
            owned_captures: HashSet::new(),
        }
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

/// Backward liveness analysis over the checked AST. `live_after[node]` is the
/// set of bindings whose value can be read after `node` completes on some path;
/// `live_before[node]` is the set read at or after `node`. Evaluation order is
/// the reverse of the borrow checker's evaluation order so the two stay in
/// sync (call arguments run left to right, method receiver uses stay live
/// through argument checking, and index expressions run before the base data
/// is loaded).
struct Liveness<'a> {
    prog: &'a CheckedProgram,
    live_after: HashMap<NodeId, HashSet<BindingId>>,
    live_before: HashMap<NodeId, HashSet<BindingId>>,
    break_live: Vec<HashSet<BindingId>>,
    continue_live: Vec<HashSet<BindingId>>,
}

impl<'a> Liveness<'a> {
    fn analyze(
        prog: &'a CheckedProgram,
        body: &Block,
    ) -> (HashMap<NodeId, HashSet<BindingId>>, HashMap<NodeId, HashSet<BindingId>>) {
        let mut liveness = Self {
            prog,
            live_after: HashMap::new(),
            live_before: HashMap::new(),
            break_live: Vec::new(),
            continue_live: Vec::new(),
        };
        liveness.block(body, HashSet::new());
        (liveness.live_after, liveness.live_before)
    }

    fn add_local(&self, e: &Expr, live: &mut HashSet<BindingId>) {
        if let Some(VarRes::Local(b)) = self.prog.var_res.get(&e.id) {
            live.insert(*b);
        }
    }

    fn block(&mut self, block: &Block, after: HashSet<BindingId>) -> HashSet<BindingId> {
        let mut live = after;
        if let Some(tail) = &block.tail {
            live = self.expr(tail, live);
        }
        for stmt in block.stmts.iter().rev() {
            live = self.stmt(stmt, live);
        }
        live
    }

    fn stmt(&mut self, stmt: &Stmt, after: HashSet<BindingId>) -> HashSet<BindingId> {
        self.live_after.insert(stmt.id, after.clone());
        let before = match &stmt.kind {
            StmtKind::Let { init, .. } => {
                let mut cont = after;
                if let Some(&bid) = self.prog.let_binding.get(&stmt.id) {
                    cont.remove(&bid);
                }
                let mut before = self.expr(init, cont);
                if let Some(&bid) = self.prog.let_binding.get(&stmt.id) {
                    before.remove(&bid);
                }
                before
            }
            StmtKind::Expr(e) => self.expr(e, after),
        };
        self.live_before.insert(stmt.id, before.clone());
        before
    }

    fn expr(&mut self, e: &Expr, after: HashSet<BindingId>) -> HashSet<BindingId> {
        self.live_after.insert(e.id, after.clone());
        let before = self.expr_inner(e, after);
        self.live_before.insert(e.id, before.clone());
        before
    }

    fn expr_inner(&mut self, e: &Expr, after: HashSet<BindingId>) -> HashSet<BindingId> {
        match &e.kind {
            ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) | ExprKind::Str(_) => after,
            ExprKind::Var(_) => {
                let mut live = after;
                self.add_local(e, &mut live);
                live
            }
            ExprKind::Field { base, .. } => self.expr(base, after),
            ExprKind::Index { base, index } => {
                let base_before = self.expr(base, after);
                self.expr(index, base_before)
            }
            ExprKind::Unary { expr, .. } => self.expr(expr, after),
            ExprKind::Binary { op, lhs, rhs } => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    let rhs_before = self.expr(rhs, after.clone());
                    let mut lhs_after = after;
                    lhs_after.extend(rhs_before.iter().copied());
                    self.expr(lhs, lhs_after)
                } else {
                    let rhs_before = self.expr(rhs, after);
                    self.expr(lhs, rhs_before)
                }
            }
            ExprKind::Assign { op, lhs, rhs } => {
                let lhs_mutate_after = self.expr(lhs, after);
                let rhs_before = self.expr(rhs, lhs_mutate_after);
                if *op == AssignOp::Assign {
                    rhs_before
                } else {
                    self.expr(lhs, rhs_before)
                }
            }
            ExprKind::Cast { expr, .. } => self.expr(expr, after),
            ExprKind::Call { args, .. } => {
                let mut live = after;
                for arg in args.iter().rev() {
                    live = self.expr(arg, live);
                }
                if let Some(cc) = self.prog.closure_calls.get(&e.id) {
                    if let Some(b) = cc.callee_binding {
                        live.insert(b);
                    }
                }
                live
            }
            ExprKind::CallValue { callee, args } => {
                let mut live = after;
                for arg in args.iter().rev() {
                    live = self.expr(arg, live);
                }
                self.expr(callee, live)
            }
            ExprKind::Closure { .. } => after,
            ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } => {
                let mut live = after;
                for arg in args.iter().rev() {
                    live = self.expr(arg, live);
                }
                live
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                // The borrow checker checks arguments first, then the receiver;
                // receiver protection keeps arguments from changing a captured
                // owned receiver or a receiver place needed by the call.
                let mut live = self.expr(receiver, after);
                for arg in args.iter().rev() {
                    live = self.expr(arg, live);
                }
                live
            }
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                let mut live = after;
                for (_, fe) in fields.iter().rev() {
                    live = self.expr(fe, live);
                }
                live
            }
            ExprKind::EnumPath { .. } => after,
            ExprKind::EnumTupleLit { args, .. } => {
                let mut live = after;
                for arg in args.iter().rev() {
                    live = self.expr(arg, live);
                }
                live
            }
            ExprKind::Match { scrutinee, arms } => {
                let mut arms_live = after.clone();
                for (ai, arm) in arms.iter().enumerate() {
                    let mut arm_before = self.expr(&arm.body, after.clone());
                    if let Some(guard) = &arm.guard {
                        let guard_before = self.expr(guard, arm_before);
                        arm_before = guard_before;
                    }
                    if let Some(map) = self.prog.pattern_bindings.get(&e.id).and_then(|v| v.get(ai)) {
                        for &bid in map.values() {
                            arm_before.remove(&bid);
                        }
                    }
                    arms_live.extend(arm_before.iter().copied());
                }
                self.expr(scrutinee, arms_live)
            }
            ExprKind::ArrayLit(elems) => {
                let mut live = after;
                for el in elems.iter().rev() {
                    live = self.expr(el, live);
                }
                live
            }
            ExprKind::ArrayRepeat(v, _) => self.expr(v, after),
            ExprKind::Block(b) | ExprKind::Unsafe(b) => self.block(b, after),
            ExprKind::If { cond, then_block, else_branch } => {
                let then_before = self.block(then_block, after.clone());
                let else_before = match else_branch {
                    Some(eb) => self.expr(eb, after.clone()),
                    None => after.clone(),
                };
                let mut cond_after = after;
                cond_after.extend(then_before.iter().copied());
                cond_after.extend(else_before.iter().copied());
                self.expr(cond, cond_after)
            }
            ExprKind::While { cond, body } => {
                let mut header = after.clone();
                loop {
                    self.continue_live.push(header.clone());
                    self.break_live.push(after.clone());
                    let body_before = self.block(body, header.clone());
                    self.break_live.pop();
                    self.continue_live.pop();
                    let mut cond_after = after.clone();
                    cond_after.extend(body_before.iter().copied());
                    let new_header = self.expr(cond, cond_after);
                    if new_header == header {
                        break;
                    }
                    header = new_header;
                }
                header
            }
            ExprKind::For { start, end, body, .. } => {
                let bid = self.prog.for_binding.get(&e.id).copied();
                let mut header = after.clone();
                loop {
                    self.continue_live.push(header.clone());
                    self.break_live.push(after.clone());
                    let mut body_before = self.block(body, header.clone());
                    self.break_live.pop();
                    self.continue_live.pop();
                    if let Some(b) = bid {
                        body_before.remove(&b);
                    }
                    let mut new_header = after.clone();
                    new_header.extend(body_before.iter().copied());
                    if new_header == header {
                        break;
                    }
                    header = new_header;
                }
                let end_before = self.expr(end, header);
                self.expr(start, end_before)
            }
            ExprKind::Loop { body } => {
                let mut header = after.clone();
                loop {
                    self.continue_live.push(header.clone());
                    self.break_live.push(after.clone());
                    let body_before = self.block(body, header.clone());
                    self.break_live.pop();
                    self.continue_live.pop();
                    let mut new_header = after.clone();
                    new_header.extend(body_before.iter().copied());
                    if new_header == header {
                        break;
                    }
                    header = new_header;
                }
                header
            }
            ExprKind::Return(v) => match v {
                Some(v) => self.expr(v, HashSet::new()),
                None => HashSet::new(),
            },
            ExprKind::Break => self.break_live.last().cloned().unwrap_or_default(),
            ExprKind::Continue => self.continue_live.last().cloned().unwrap_or_default(),
            ExprKind::Spawn(inner) | ExprKind::Try(inner) => self.expr(inner, after),
        }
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
    let (live_after, live_before) = Liveness::analyze(prog, body);
    let bc = BorrowChecker { prog, live_after, live_before };
    let mut state = State::new();
    let root = inst.name.clone();
    bc.check_block(body, &mut state, true, &root)?;
    Ok(())
}

pub fn check_closure(prog: &CheckedProgram, cid: usize) -> Result<(), CompileError> {
    let info = &prog.closures[cid];
    if !info.finalized {
        return Ok(());
    }
    let (live_after, live_before) = Liveness::analyze(prog, &info.body);
    let bc = BorrowChecker { prog, live_after, live_before };
    let mut state = State::new();
    for cap in &info.captures {
        if cap.mode == CaptureMode::Move {
            state.owned_captures.insert(cap.binding);
        }
    }
    bc.check_block(&info.body, &mut state, true, &info.symbol)?;
    Ok(())
}

struct ReceiverGuard {
    newly_reserved: Vec<(BindingId, bool)>,
    own_root: Option<BindingId>,
    own_is_soft: bool,
    own_removed: bool,
    pinned_new: Option<BindingId>,
}

struct BorrowChecker<'a> {
    prog: &'a CheckedProgram,
    live_after: HashMap<NodeId, HashSet<BindingId>>,
    live_before: HashMap<NodeId, HashSet<BindingId>>,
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

    fn retain_live_loans(state: &mut State, live: &HashSet<BindingId>) {
        let pinned = state.pinned.clone();
        state.loans.retain(|l| {
            l.holders.is_empty()
                || l.holders
                    .iter()
                    .any(|h| live.contains(h) || pinned.contains(h))
        });
    }

    fn arg_is_risky_callable(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Closure { .. } => match self.prog.expr_closure.get(&e.id) {
                Some(cid) => !self.prog.closures[*cid as usize].escaping_safe,
                None => false,
            },
            ExprKind::Var(_) => match self.local_of(e) {
                Some(b) => {
                    let info = &self.prog.bindings[b as usize];
                    info.callable_borrow_risky
                        || matches!(info.ty, Ty::Closure(cid) if !self.prog.closures[cid as usize].escaping_safe)
                }
                None => false,
            },
            ExprKind::Field { base, .. } | ExprKind::Index { base, .. } => self.arg_is_risky_callable(base),
            ExprKind::Block(b) => b
                .tail
                .as_ref()
                .map(|t| self.arg_is_risky_callable(t))
                .unwrap_or(false),
            _ => false,
        }
    }

    /// Loans owned by a closure argument moved into a method receiver (for
    /// example `v.push(closure)`) must stay tied to the receiver binding so the
    /// borrowed target cannot be dropped or mutated while the receiver lives.
    fn transfer_arg_loans_to_receiver(&self, receiver: &Expr, arg: &Expr, loan_start: usize, state: &mut State) {
        if !self.arg_is_risky_callable(arg) {
            return;
        }
        let Some(rb) = self.place_root(receiver) else { return };
        let arg_binding = self.local_of(arg);
        for (idx, loan) in state.loans.iter_mut().enumerate() {
            let from_arg_binding = arg_binding.map(|b| loan.holders.contains(&b)).unwrap_or(false);
            let new_borrow_loan = idx >= loan_start && loan.holders.is_empty();
            if from_arg_binding || new_borrow_loan {
                if let Some(b) = arg_binding {
                    loan.holders.remove(&b);
                }
                loan.holders.insert(rb);
            }
        }
    }

    fn simple_method_receiver(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Var(_) => true,
            ExprKind::Field { base, .. } => self.simple_method_receiver(base),
            _ => false,
        }
    }

    /// Protect the receiver place while arguments are checked. Lowering
    /// evaluates the receiver before arguments, so arguments must not move or
    /// mutably access the receiver root, and a reference receiver's underlying
    /// loan (and any reference handler it uses) must stay live.
    fn reserve_receiver(&self, receiver: &Expr, simple: bool, state: &mut State) -> ReceiverGuard {
        let mut guard = ReceiverGuard {
            newly_reserved: Vec::new(),
            own_root: None,
            own_is_soft: simple,
            own_removed: false,
            pinned_new: None,
        };
        if let Some(root) = self.place_root(receiver) {
            guard.own_root = Some(root);
            let already = if simple {
                state.reserved_soft.contains(&root)
            } else {
                state.reserved_hard.contains(&root)
            };
            if !already {
                if simple {
                    state.reserved_soft.insert(root);
                } else {
                    state.reserved_hard.insert(root);
                }
                guard.newly_reserved.push((root, simple));
            }
            if matches!(self.prog.bindings[root as usize].ty, Ty::Ref(_, _))
                && !state.pinned.contains(&root)
            {
                state.pinned.insert(root);
                guard.pinned_new = Some(root);
            }
        }
        guard
    }

    fn before_receiver_check(&self, state: &mut State, guard: &mut ReceiverGuard) {
        let Some(root) = guard.own_root else { return };
        if guard.own_is_soft {
            // A simple receiver's place/pointer is stable; allow the nested
            // receiver check itself while outer soft reservations remain for
            // arguments checked after this call.
            guard.own_removed = state.reserved_soft.remove(&root);
        } else if guard
            .newly_reserved
            .iter()
            .any(|(b, soft)| *b == root && !*soft)
        {
            // Release only this receiver's own hard protection; an enclosing
            // hard reservation on the same root stays active.
            guard.own_removed = state.reserved_hard.remove(&root);
        }
    }

    fn restore_own_reservation(&self, state: &mut State, guard: &ReceiverGuard) {
        if !guard.own_removed {
            return;
        }
        let Some(root) = guard.own_root else { return };
        if guard.own_is_soft {
            state.reserved_soft.insert(root);
        } else {
            state.reserved_hard.insert(root);
        }
    }

    fn release_receiver_guard(&self, state: &mut State, guard: &ReceiverGuard) {
        for &(b, soft) in &guard.newly_reserved {
            if soft {
                state.reserved_soft.remove(&b);
            } else {
                state.reserved_hard.remove(&b);
            }
        }
        if let Some(b) = guard.pinned_new {
            state.pinned.remove(&b);
        }
    }

    /// End loans whose holder references are not live after `node`.
    fn prune(&self, state: &mut State, node: NodeId) {
        if let Some(live) = self.live_after.get(&node) {
            Self::retain_live_loans(state, live);
        }
    }

    fn prune_before(&self, state: &mut State, node: NodeId) {
        if let Some(live) = self.live_before.get(&node) {
            Self::retain_live_loans(state, live);
        }
    }

    fn prune_block_entry(&self, block: &Block, state: &mut State) {
        let entry = block
            .stmts
            .first()
            .map(|s| s.id)
            .or_else(|| block.tail.as_ref().map(|t| t.id));
        if let Some(id) = entry {
            self.prune_before(state, id);
        }
    }

    /// Combine loans from two control-flow paths. The same loan keeps the
    /// union of the holders that keep it active on either path.
    fn merge_loans(into: &mut Vec<Loan>, other: &[Loan]) {
        for loan in other {
            if let Some(existing) = into.iter_mut().find(|l| {
                l.target == loan.target
                    && l.mutable == loan.mutable
                    && l.depth == loan.depth
                    && l.span == loan.span
            }) {
                existing.holders.extend(loan.holders.iter().copied());
            } else {
                into.push(loan.clone());
            }
        }
    }

    /// Attach a freshly created reference binding to its loans. Direct
    /// borrows create a new unheld loan; copying a shared reference adds the
    /// new binding as a holder, and moving an `&mut T` transfers the holder.
    fn attach_closure_holder(&self, init: &Expr, bid: BindingId, loan_start: usize, state: &mut State) {
        if let ExprKind::Closure { .. } = &init.kind {
            if let Some(&cid) = self.prog.expr_closure.get(&init.id) {
                let info = &self.prog.closures[cid as usize];
                for loan in state.loans.iter_mut().skip(loan_start) {
                    if loan.holders.is_empty() {
                        loan.holders.insert(bid);
                    }
                }
                for cap in &info.captures {
                    let copy = self.is_copy(&cap.ty);
                    for loan in state.loans.iter_mut() {
                        if loan.holders.contains(&cap.binding) {
                            if cap.mode == CaptureMode::Move && !copy {
                                loan.holders.remove(&cap.binding);
                                loan.holders.insert(bid);
                            } else {
                                loan.holders.insert(bid);
                            }
                        }
                    }
                }
            }
        } else if let Some(src) = self.local_of(init) {
            if !self.is_copy(&self.prog.bindings[bid as usize].ty) {
                for loan in state.loans.iter_mut() {
                    if loan.holders.contains(&src) {
                        loan.holders.remove(&src);
                        loan.holders.insert(bid);
                    }
                }
            }
        }
    }

    fn attach_reference_holder(&self, init: &Expr, bid: BindingId, loan_start: usize, state: &mut State) {
        let binding_ty = self.prog.bindings[bid as usize].ty.clone();
        let direct_borrow = matches!(
            init.kind,
            ExprKind::Unary { op: UnOp::Borrow | UnOp::BorrowMut, .. }
        );
        if direct_borrow {
            for loan in state.loans.iter_mut().skip(loan_start) {
                if loan.holders.is_empty() {
                    loan.holders.insert(bid);
                }
            }
            return;
        }
        if let Some(src) = self.local_of(init) {
            let copy = self.is_copy(&binding_ty);
            for loan in state.loans.iter_mut() {
                if loan.holders.contains(&src) {
                    if copy {
                        loan.holders.insert(bid);
                    } else {
                        loan.holders.remove(&src);
                        loan.holders.insert(bid);
                    }
                }
            }
            return;
        }
        for loan in state.loans.iter_mut().skip(loan_start) {
            if loan.holders.is_empty() {
                loan.holders.insert(bid);
            }
        }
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
        if !self.prog.bindings[b as usize].mutable && !state.owned_captures.contains(&b) {
            // Reference-typed parameters are handled through their own path.
            if report {
                return self.err(
                    format!("cannot mutate '{}' because it was not declared with 'let mut' or is an immutable parameter", self.bname(b)),
                    span,
                );
            }
            return Ok(());
        }
        if state.reserved_soft.contains(&b) || state.reserved_hard.contains(&b) {
            if report {
                return self.err(format!("cannot mutate '{}' while it is borrowed", self.bname(b)), span);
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
        if state.reserved_soft.contains(&b) || state.reserved_hard.contains(&b) {
            if report {
                return self.err(format!("cannot move '{}' because it is borrowed", self.bname(b)), span);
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
        self.prune_block_entry(block, state);
        for stmt in &block.stmts {
            self.check_stmt(stmt, state, report, fn_name)?;
            self.prune(state, stmt.id);
        }
        if let Some(tail) = &block.tail {
            self.check_expr(tail, Mode::Value, state, report, fn_name)?;
            self.prune(state, tail.id);
        }
        // Defensive dangling-reference check: a loan created in this scope
        // must not still have a live holder when the scope ends.
        if report {
            if let Some(loan) = state
                .loans
                .iter()
                .find(|l| l.depth >= state.scope_depth && !l.holders.is_empty())
            {
                return self.err(
                    "reference would outlive the value it borrows".to_string(),
                    loan.span,
                );
            }
        }
        state.pop_scope();
        Ok(())
    }

    fn check_stmt(&self, stmt: &Stmt, state: &mut State, report: bool, fn_name: &str) -> Result<(), CompileError> {
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                let loan_start = state.loans.len();
                self.check_expr(init, Mode::Value, state, report, fn_name)?;
                if let Some(&bid) = self.prog.let_binding.get(&stmt.id) {
                    state.moved.remove(&bid);
                    if matches!(self.prog.bindings[bid as usize].ty, Ty::Ref(_, _)) {
                        self.attach_reference_holder(init, bid, loan_start, state);
                    } else if matches!(self.prog.bindings[bid as usize].ty, Ty::Closure(_) | Ty::Fn(_, _)) {
                        self.attach_closure_holder(init, bid, loan_start, state);
                    }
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
                if state.reserved_soft.contains(&b)
                    || state.reserved_hard.contains(&b)
                    || state.has_any_loan(b)
                {
                    if report {
                        return self.err(format!("cannot mutably reborrow '{}' while it is already borrowed", self.bname(b)), arg.span);
                    }
                    return Ok(());
                }
                state.loans.push(Loan {
                    target: b,
                    mutable: true,
                    depth: state.scope_depth,
                    holders: HashSet::new(),
                    span: arg.span,
                });
            } else {
                if state.has_mut_loan(b) {
                    if report {
                        return self.err(format!("cannot reborrow '{}' while it is mutably borrowed", self.bname(b)), arg.span);
                    }
                    return Ok(());
                }
                state.loans.push(Loan {
                    target: b,
                    mutable: false,
                    depth: state.scope_depth,
                    holders: HashSet::new(),
                    span: arg.span,
                });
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
        state.loans.push(Loan {
            target: b,
            mutable,
            depth: state.scope_depth,
            holders: HashSet::new(),
            span: inner.span,
        });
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
                        // A closure argument may run inside the callee, so its
                        // capture loans must stay active while later arguments
                        // are evaluated; otherwise a later argument could move,
                        // mutate or drop the borrowed target before the call.
                        if !self.arg_is_risky_callable(arg) {
                            self.prune(state, arg.id);
                        }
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
                Builtin::Format | Builtin::ReadFile | Builtin::WriteFile | Builtin::EnvVar
                | Builtin::EnvOr | Builtin::EnvHas | Builtin::SetEnv
                | Builtin::ParseI64 | Builtin::ParseU64 | Builtin::ParseF64 => {
                    for a in args {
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
            CallKind::Closure => self.check_closure_call(e, None, args, state, report, fn_name),
            CallKind::Method(_) | CallKind::Gpu(_) | CallKind::Sched(_) => Ok(()), // handled through their own expression nodes
        }
    }

    fn check_closure_call(
        &self,
        e: &Expr,
        callee: Option<&Expr>,
        args: &[Expr],
        state: &mut State,
        report: bool,
        fn_name: &str,
    ) -> Result<(), CompileError> {
        let Some(cc) = self.prog.closure_calls.get(&e.id).cloned() else {
            for a in args {
                self.check_expr(a, Mode::Value, state, report, fn_name)?;
            }
            return Ok(());
        };
        let span = callee.map(|c| c.span).unwrap_or(e.span);
        state.push_scope();
        let mut handled = false;
        if let Some(bid) = cc.callee_binding {
            handled = true;
            if cc.once {
                self.move_binding(bid, state, report, span)?;
            } else if cc.needs_mut {
                self.mutate_binding(bid, state, report, span)?;
            } else {
                self.read_binding(bid, state, report, span)?;
            }
        }
        let callee_place = if handled { None } else { callee };
        if let Some(cal) = callee_place {
            // Lowering forms the callee place before the arguments run, so
            // arguments must not move, mutate or drop that place's root. This
            // mirrors method receiver protection for `(s.f)(...)` and `(v[i])(...)`.
            let simple = self.simple_method_receiver(cal);
            let mut guard = self.reserve_receiver(cal, simple, state);
            for (i, a) in args.iter().enumerate() {
                let pt = cc.params.get(i).cloned().unwrap_or(Ty::Unit);
                if let Ty::Ref(_, pm) = pt {
                    self.check_ref_arg(a, pm, state, report, fn_name)?;
                } else {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
            }
            self.before_receiver_check(state, &mut guard);
            let mode = if cc.once { Mode::Value } else { Mode::NonMoving };
            let res = self.check_expr(cal, mode, state, report, fn_name);
            self.restore_own_reservation(state, &guard);
            self.release_receiver_guard(state, &guard);
            res?;
        } else {
            for (i, a) in args.iter().enumerate() {
                let pt = cc.params.get(i).cloned().unwrap_or(Ty::Unit);
                if let Ty::Ref(_, pm) = pt {
                    self.check_ref_arg(a, pm, state, report, fn_name)?;
                } else {
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                }
            }
        }
        state.pop_scope();
        Ok(())
    }

    fn check_closure_create(&self, e: &Expr, state: &mut State, report: bool) -> Result<(), CompileError> {
        let Some(&cid) = self.prog.expr_closure.get(&e.id) else { return Ok(()) };
        let info = self.prog.closures[cid as usize].clone();
        for cap in &info.captures {
            match cap.mode {
                CaptureMode::SharedBorrow => {
                    self.read_binding(cap.binding, state, report, e.span)?;
                    state.loans.push(Loan {
                        target: cap.binding,
                        mutable: false,
                        depth: state.scope_depth,
                        holders: HashSet::new(),
                        span: e.span,
                    });
                }
                CaptureMode::MutableBorrow => {
                    match &cap.ty {
                        Ty::Ref(_, ref_mut) => self.exclusive_ref(cap.binding, *ref_mut, state, report, e.span)?,
                        _ => self.mutate_binding(cap.binding, state, report, e.span)?,
                    }
                    state.loans.push(Loan {
                        target: cap.binding,
                        mutable: true,
                        depth: state.scope_depth,
                        holders: HashSet::new(),
                        span: e.span,
                    });
                }
                CaptureMode::Move => {
                    if self.is_copy(&cap.ty) {
                        self.read_binding(cap.binding, state, report, e.span)?;
                    } else {
                        self.move_binding(cap.binding, state, report, e.span)?;
                    }
                }
            }
        }
        Ok(())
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
            let access = match &self_pty {
                Ty::Ref(_, pm) => Some(if *pm { Access::Mutate } else { Access::Read }),
                _ => None,
            };
            let simple = self.simple_method_receiver(receiver);
            state.push_scope();
            // Owned receivers are captured by value when the call runs. Keep
            // a hard reservation on the receiver root while arguments are
            // checked so a later argument cannot mutate or move it before the
            // capture; reference receivers keep the soft/hard rule above.
            let mut guard = if access.is_some() {
                self.reserve_receiver(receiver, simple, state)
            } else {
                self.reserve_receiver(receiver, false, state)
            };
            for (i, a) in args.iter().enumerate() {
                let pt = inst.params.get(i + 1).map(|(_, t)| t.clone()).unwrap_or(Ty::Unit);
                if let Ty::Ref(_, pm) = pt {
                    self.check_ref_arg(a, pm, state, report, fn_name)?;
                } else {
                    let loan_start = state.loans.len();
                    self.check_expr(a, Mode::Value, state, report, fn_name)?;
                    self.transfer_arg_loans_to_receiver(receiver, a, loan_start, state);
                    if simple && access.is_some() {
                        self.prune(state, a.id);
                    }
                }
            }
            self.before_receiver_check(state, &mut guard);
            let res = match self_pty {
                Ty::Ref(_, pm) => self.check_receiver(
                    receiver,
                    if pm { Access::Mutate } else { Access::Read },
                    state,
                    report,
                    fn_name,
                ),
                _ => self.check_expr(receiver, Mode::Value, state, report, fn_name),
            };
            self.restore_own_reservation(state, &guard);
            self.release_receiver_guard(state, &guard);
            state.pop_scope();
            return res;
        }
        let CallKind::Method(m) = info.kind else { return Ok(()) };
        let access = match m {
            BuiltinMethod::Len | BuiltinMethod::ToString | BuiltinMethod::Capacity
            | BuiltinMethod::IsEmpty | BuiltinMethod::Get | BuiltinMethod::GetOr
            | BuiltinMethod::Contains | BuiltinMethod::KeysToVec | BuiltinMethod::ValuesToVec
            | BuiltinMethod::ToVec | BuiltinMethod::FrontOr | BuiltinMethod::BackOr
            | BuiltinMethod::PeekOr => Access::Read,
            BuiltinMethod::Push | BuiltinMethod::PushStr | BuiltinMethod::Clear
            | BuiltinMethod::Truncate | BuiltinMethod::Reserve | BuiltinMethod::ShrinkToFit
            | BuiltinMethod::PopOr | BuiltinMethod::InsertAt | BuiltinMethod::RemoveAt
            | BuiltinMethod::SwapRemove | BuiltinMethod::PushByte | BuiltinMethod::PushBack
            | BuiltinMethod::PushFront | BuiltinMethod::PopFrontOr | BuiltinMethod::PopBackOr
            | BuiltinMethod::MapInsert | BuiltinMethod::MapRemoveOr | BuiltinMethod::SetInsert
            | BuiltinMethod::SetRemove => Access::Mutate,
        };
        let simple = self.simple_method_receiver(receiver);
        let mut guard = self.reserve_receiver(receiver, simple, state);
        for a in args {
            let loan_start = state.loans.len();
            self.check_expr(a, Mode::Value, state, report, fn_name)?;
            self.transfer_arg_loans_to_receiver(receiver, a, loan_start, state);
            if simple {
                self.prune(state, a.id);
            }
        }
        self.before_receiver_check(state, &mut guard);
        let res = self.check_receiver(receiver, access, state, report, fn_name);
        self.restore_own_reservation(state, &guard);
        self.release_receiver_guard(state, &guard);
        res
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
                    self.prune(state, lhs.id);
                    let after_lhs = state.clone();
                    self.check_expr(rhs, Mode::Value, state, report, fn_name)?;
                    let mut merged = after_lhs.clone();
                    merged.moved.extend(state.moved.iter().copied());
                    let mut loans = after_lhs.loans;
                    Self::merge_loans(&mut loans, &state.loans);
                    merged.loans = loans;
                    self.prune(&mut merged, e.id);
                    *state = merged;
                    Ok(())
                } else {
                    self.check_expr(lhs, Mode::Value, state, report, fn_name)?;
                    self.prune(state, lhs.id);
                    self.check_expr(rhs, Mode::Value, state, report, fn_name)
                }
            }
            ExprKind::Assign { op, lhs, rhs } => {
                let reserved_root = if *op != AssignOp::Assign {
                    self.check_place(lhs, Access::Read, false, state, report, fn_name)?;
                    self.place_root(lhs).filter(|b| {
                        if state.reserved_hard.contains(b) {
                            false
                        } else {
                            state.reserved_hard.insert(*b);
                            true
                        }
                    })
                } else {
                    None
                };
                let rhs_res = self.check_expr(rhs, Mode::Value, state, report, fn_name);
                if let Some(b) = reserved_root {
                    state.reserved_hard.remove(&b);
                }
                rhs_res?;
                self.prune(state, rhs.id);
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
            ExprKind::CallValue { callee, args } => self.check_closure_call(e, Some(callee), args, state, report, fn_name),
            ExprKind::Closure { .. } => self.check_closure_create(e, state, report),
            ExprKind::MethodCall { receiver, args, .. } => self.check_method(e, receiver, args, state, report, fn_name),
            ExprKind::GpuCall { args, .. } => self.check_gpu(e, args, state, report, fn_name),
            ExprKind::SchedCall { args, .. } => self.check_sched(e, args, state, report, fn_name),
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                for (_, fe) in fields {
                    self.check_expr(fe, Mode::Value, state, report, fn_name)?;
                    self.prune(state, fe.id);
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
                        self.prune(state, a.id);
                    }
                    Ok(())
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_expr(scrutinee, Mode::Value, state, report, fn_name)?;
                let scrutinee_is_ref = matches!(self.ty(scrutinee), Ty::Ref(_, _));
                let scrutinee_holder = if scrutinee_is_ref { self.local_of(scrutinee) } else { None };
                if !scrutinee_is_ref {
                    self.prune(state, scrutinee.id);
                }
                let pinned_new = match scrutinee_holder {
                    Some(h) if !state.pinned.contains(&h) => {
                        state.pinned.insert(h);
                        Some(h)
                    }
                    _ => None,
                };
                let before = state.clone();
                let mut merged = before.clone();
                merged.moved.clear();
                let mut loans = Vec::new();
                for (ai, arm) in arms.iter().enumerate() {
                    let mut arm_state = before.clone();
                    arm_state.push_scope();
                    if let Some(map) = self.prog.pattern_bindings.get(&e.id).and_then(|v| v.get(ai)) {
                        for &bid in map.values() {
                            arm_state.moved.remove(&bid);
                        }
                    }
                    let arm_entry = arm.guard.as_ref().unwrap_or(&arm.body);
                    self.prune_before(&mut arm_state, arm_entry.id);
                    if let Some(g) = &arm.guard {
                        let saved_guard = arm_state.in_guard;
                        arm_state.in_guard = true;
                        self.check_expr(g, Mode::Value, &mut arm_state, report, fn_name)?;
                        arm_state.in_guard = saved_guard;
                        self.prune(&mut arm_state, g.id);
                    }
                    self.check_expr(&arm.body, Mode::Value, &mut arm_state, report, fn_name)?;
                    self.prune(&mut arm_state, arm.body.id);
                    arm_state.pop_scope();
                    merged.moved.extend(arm_state.moved.iter().copied());
                    Self::merge_loans(&mut loans, &arm_state.loans);
                }
                merged.loans = loans;
                if let Some(h) = pinned_new {
                    merged.pinned.remove(&h);
                }
                self.prune(&mut merged, e.id);
                *state = merged;
                Ok(())
            }
            ExprKind::ArrayLit(elems) => {
                for el in elems {
                    self.check_expr(el, Mode::Value, state, report, fn_name)?;
                    self.prune(state, el.id);
                }
                Ok(())
            }
            ExprKind::ArrayRepeat(v, _) => self.check_expr(v, Mode::Value, state, report, fn_name),
            ExprKind::Block(b) => self.check_block(b, state, report, fn_name),
            ExprKind::If { cond, then_block, else_branch } => {
                self.check_expr(cond, Mode::Value, state, report, fn_name)?;
                self.prune(state, cond.id);
                let before = state.clone();
                let mut then_state = before.clone();
                self.check_block(then_block, &mut then_state, report, fn_name)?;
                let mut else_state = before.clone();
                if let Some(eb) = else_branch {
                    self.check_expr(eb, Mode::Value, &mut else_state, report, fn_name)?;
                    self.prune(&mut else_state, eb.id);
                }
                let mut merged = before.clone();
                merged.moved.extend(then_state.moved.iter().copied());
                merged.moved.extend(else_state.moved.iter().copied());
                let mut loans = then_state.loans.clone();
                Self::merge_loans(&mut loans, &else_state.loans);
                merged.loans = loans;
                self.prune(&mut merged, e.id);
                *state = merged;
                Ok(())
            }
            ExprKind::While { cond, body } => {
                let before = state.clone();
                let mut loop_state = before.clone();
                for pass in 0..2 {
                    let mut s = loop_state.clone();
                    let rep = report && pass == 1;
                    if let Err(err) = self.check_expr(cond, Mode::Value, &mut s, rep, fn_name).and_then(|_| {
                        self.prune(&mut s, cond.id);
                        self.check_block(body, &mut s, rep, fn_name)
                    }) {
                        if rep {
                            return Err(err);
                        }
                    }
                    loop_state = s;
                }
                let mut merged = before;
                merged.moved.extend(loop_state.moved.iter().copied());
                self.prune(&mut merged, e.id);
                *state = merged;
                Ok(())
            }
            ExprKind::For { body, .. } => {
                let start = match &e.kind {
                    ExprKind::For { start, end, .. } => (start, end),
                    _ => unreachable!(),
                };
                self.check_expr(start.0, Mode::Value, state, report, fn_name)?;
                self.prune(state, start.0.id);
                self.check_expr(start.1, Mode::Value, state, report, fn_name)?;
                self.prune(state, start.1.id);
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
                self.prune(&mut merged, e.id);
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
                self.prune(&mut merged, e.id);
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
            ExprKind::Try(inner) => {
                self.check_expr(inner, Mode::Value, state, report, fn_name)?;
                self.prune(state, inner.id);
                Ok(())
            }
        }
    }
}
