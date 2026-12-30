use std::collections::HashMap;
use std::fmt::Write as _;

use crate::ast::*;
use crate::consteval::ConstVal;
use crate::diag::{CompileError, Span};
use crate::sema::*;

fn msl_ty(ty: &Ty) -> &'static str {
    match ty {
        Ty::Bool => "bool",
        Ty::I32 => "int",
        Ty::I64 => "long",
        Ty::U64 | Ty::Usize => "ulong",
        Ty::F32 => "float",
        Ty::F64 => "double",
        _ => "ulong",
    }
}

fn msl_elem(ty: &Ty) -> &'static str {
    match ty {
        Ty::F32 => "float",
        Ty::F64 => "double",
        Ty::I32 => "int",
        _ => "float",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum GuardTarget {
    Slice(BindingId),
    Shared(BindingId, usize),
}

struct Msl<'a> {
    p: &'a CheckedProgram,
    out: String,
    prelude: String,
    tmp: u32,
    indent: usize,
    slice_bindings: Vec<(BindingId, Ty)>,
    shared_bindings: HashMap<BindingId, (Ty, usize)>,
    guard_conds: Vec<String>,
    idx_temps: HashMap<String, String>,
    batch_guards: bool,
    known_inbounds: Vec<(String, GuardTarget)>,
    nonzero_facts: Vec<String>,
    divmod_cache: Vec<((String, String), String)>,
    stmt_facts: Vec<(String, GuardTarget)>,
    stmt_nonzero: Vec<String>,
    const_lets: HashMap<BindingId, u64>,
    narrow: bool,
}

#[derive(Clone)]
struct HoistEntry {
    idx_key: String,
    target: GuardTarget,
    coef: String,
    coef_const: Option<u64>,
    base: String,
}

struct LinForm {
    coef: String,
    coef_const: Option<u64>,
    base: String,
    base_const: Option<u64>,
}

#[derive(Clone, Copy)]
struct ScopeSave {
    inbounds: usize,
    nonzero: usize,
    divmod: usize,
}

fn add_expr(a: &str, b: &str, zero: &str) -> String {
    if a == zero {
        b.to_string()
    } else if b == zero {
        a.to_string()
    } else {
        format!("(({}) + ({}))", a, b)
    }
}

fn mul_expr(a: &str, b: &str, zero: &str, one: &str) -> String {
    if a == one {
        b.to_string()
    } else if b == one {
        a.to_string()
    } else if a == zero || b == zero {
        zero.to_string()
    } else {
        format!("(({}) * ({}))", a, b)
    }
}

fn msl_int_lit(v: i128, ty: &Ty) -> String {
    match ty {
        Ty::I32 => format!("((int){})", v as i32),
        Ty::I64 => format!("((long){}LL)", v as i64),
        Ty::U64 | Ty::Usize => format!("((ulong){}ULL)", v as u64),
        _ => format!("((long){}LL)", v as i64),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitAction {
    /// Walk the node's children with the default order.
    Descend,
    /// Do not walk the node's children.
    SkipChildren,
    /// Stop the whole traversal.
    Stop,
}

/// Exhaustive AST traversal shared by the guard and hoist analyses. Every
/// `ExprKind` and `StmtKind` variant is matched without a wildcard, so a new
/// variant fails to compile here instead of silently skipping analysis.
trait AstVisitor<'a> {
    fn on_expr(&mut self, _e: &'a Expr) -> VisitAction {
        VisitAction::Descend
    }

    fn on_stmt(&mut self, _s: &'a Stmt) -> VisitAction {
        VisitAction::Descend
    }
}

fn walk_expr<'a, V: AstVisitor<'a> + ?Sized>(v: &mut V, e: &'a Expr) -> bool {
    match v.on_expr(e) {
        VisitAction::Stop => return false,
        VisitAction::SkipChildren => return true,
        VisitAction::Descend => {}
    }
    match &e.kind {
        ExprKind::Int(_, _)
        | ExprKind::Float(_, _)
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Var(_)
        | ExprKind::Break
        | ExprKind::Continue => true,
        ExprKind::Return(expr) => expr.as_deref().map(|x| walk_expr(v, x)).unwrap_or(true),
        ExprKind::Unary { expr, .. }
        | ExprKind::Cast { expr, .. }
        | ExprKind::Field { base: expr, .. }
        | ExprKind::Spawn(expr)
        | ExprKind::Try(expr) => walk_expr(v, expr),
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Assign { lhs, rhs, .. } => {
            walk_expr(v, lhs) && walk_expr(v, rhs)
        }
        ExprKind::Call { args, .. } | ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. }
        | ExprKind::EnumTupleLit { args, .. } => {
            walk_exprs(v, args)
        }
        ExprKind::CallValue { callee, args } => walk_expr(v, callee) && walk_exprs(v, args),
        ExprKind::Closure { body, .. } => walk_block(v, body),
        ExprKind::EnumPath { .. } => true,
        ExprKind::EnumNamedLit { fields, .. } => fields.iter().all(|(_, f)| walk_expr(v, f)),
        ExprKind::Match { scrutinee, arms } => {
            walk_expr(v, scrutinee)
                && arms.iter().all(|a| {
                    a.guard.as_ref().map(|g| walk_expr(v, g)).unwrap_or(true) && walk_expr(v, &a.body)
                })
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            walk_expr(v, receiver) && walk_exprs(v, args)
        }
        // Index operands are visited before bases to preserve hoist order.
        ExprKind::Index { base, index } => walk_expr(v, index) && walk_expr(v, base),
        ExprKind::StructLit { fields, .. } => fields.iter().all(|(_, f)| walk_expr(v, f)),
        ExprKind::ArrayLit(items) => walk_exprs(v, items),
        ExprKind::ArrayRepeat(a, b) => walk_expr(v, a) && walk_expr(v, b),
        ExprKind::Block(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => walk_block(v, b),
        ExprKind::If { cond, then_block, else_branch } => {
            walk_expr(v, cond)
                && walk_block(v, then_block)
                && else_branch.as_deref().map(|eb| walk_expr(v, eb)).unwrap_or(true)
        }
        ExprKind::While { cond, body } => walk_expr(v, cond) && walk_block(v, body),
        ExprKind::For { start, end, body, .. } => {
            walk_expr(v, start) && walk_expr(v, end) && walk_block(v, body)
        }
    }
}

fn walk_exprs<'a, V: AstVisitor<'a> + ?Sized>(v: &mut V, exprs: &'a [Expr]) -> bool {
    exprs.iter().all(|e| walk_expr(v, e))
}

fn walk_block<'a, V: AstVisitor<'a> + ?Sized>(v: &mut V, b: &'a Block) -> bool {
    for stmt in &b.stmts {
        if !walk_stmt(v, stmt) {
            return false;
        }
    }
    b.tail.as_deref().map(|t| walk_expr(v, t)).unwrap_or(true)
}

fn walk_stmt<'a, V: AstVisitor<'a> + ?Sized>(v: &mut V, s: &'a Stmt) -> bool {
    match v.on_stmt(s) {
        VisitAction::Stop => return false,
        VisitAction::SkipChildren => return true,
        VisitAction::Descend => {}
    }
    match &s.kind {
        StmtKind::Let { init, .. } => walk_expr(v, init),
        StmtKind::Expr(e) => walk_expr(v, e),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoistNode {
    /// Ordinary expression whose children are safe to inspect.
    Plain,
    /// Indexed access whose pair is collected before walking its children.
    Index,
    /// Control-flow or aggregate expression whose accesses are not hoisted.
    Skip,
    /// Early exit that ends the hoisted region.
    EarlyExit,
}

/// Exhaustive single owner of the expression rules used by loop-hoist
/// analysis. A new `ExprKind` variant fails to compile until classified.
fn hoist_node(kind: &ExprKind) -> HoistNode {
    match kind {
        ExprKind::Index { .. } => HoistNode::Index,
        ExprKind::Break | ExprKind::Continue | ExprKind::Return(_) | ExprKind::Try(_) => HoistNode::EarlyExit,
        ExprKind::Block(_)
        | ExprKind::If { .. }
        | ExprKind::While { .. }
        | ExprKind::For { .. }
        | ExprKind::Loop { .. }
        | ExprKind::Unsafe(_)
        | ExprKind::StructLit { .. }
        | ExprKind::EnumPath { .. }
        | ExprKind::EnumTupleLit { .. }
        | ExprKind::EnumNamedLit { .. }
        | ExprKind::Match { .. }
        | ExprKind::Closure { .. } => HoistNode::Skip,
        ExprKind::Int(_, _)
        | ExprKind::Float(_, _)
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Var(_)
        | ExprKind::Unary { .. }
        | ExprKind::Binary { .. }
        | ExprKind::Assign { .. }
        | ExprKind::Cast { .. }
        | ExprKind::Call { .. }
        | ExprKind::CallValue { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::GpuCall { .. }
        | ExprKind::SchedCall { .. }
        | ExprKind::Field { .. }
        | ExprKind::ArrayLit(_)
        | ExprKind::ArrayRepeat(_, _)
        | ExprKind::Spawn(_) => HoistNode::Plain,
    }
}

struct EarlyExit {
    found: bool,
}

impl<'a> AstVisitor<'a> for EarlyExit {
    fn on_expr(&mut self, e: &'a Expr) -> VisitAction {
        if hoist_node(&e.kind) == HoistNode::EarlyExit {
            self.found = true;
            VisitAction::Stop
        } else {
            VisitAction::Descend
        }
    }
}

fn block_has_early_exit(b: &Block) -> bool {
    let mut v = EarlyExit { found: false };
    walk_block(&mut v, b);
    v.found
}

struct AccessCollector<'e, 'o> {
    out: &'o mut Vec<(&'e Expr, &'e Expr)>,
}

impl<'e, 'o> AstVisitor<'e> for AccessCollector<'e, 'o> {
    fn on_expr(&mut self, e: &'e Expr) -> VisitAction {
        match hoist_node(&e.kind) {
            HoistNode::Index => {
                if let ExprKind::Index { base, index } = &e.kind {
                    self.out.push((base.as_ref(), index.as_ref()));
                }
                VisitAction::Descend
            }
            // Only accesses that run unconditionally in the loop body are
            // hoisted, so nested control flow and struct literals are skipped.
            HoistNode::Skip => VisitAction::SkipChildren,
            HoistNode::EarlyExit | HoistNode::Plain => VisitAction::Descend,
        }
    }
}

fn collect_accesses_in_expr<'a>(e: &'a Expr, out: &mut Vec<(&'a Expr, &'a Expr)>) {
    let mut v = AccessCollector { out };
    walk_expr(&mut v, e);
}

struct AssignCounter<'p> {
    p: &'p CheckedProgram,
    bid: BindingId,
    count: usize,
}

impl<'a, 'p> AstVisitor<'a> for AssignCounter<'p> {
    fn on_expr(&mut self, e: &'a Expr) -> VisitAction {
        if let ExprKind::Assign { lhs, .. } = &e.kind {
            if let ExprKind::Var(_) = &lhs.kind {
                if matches!(self.p.var_res.get(&lhs.id), Some(VarRes::Local(b)) if *b == self.bid) {
                    self.count += 1;
                }
            }
        }
        VisitAction::Descend
    }
}

fn count_assigns_in_expr(e: &Expr, p: &CheckedProgram, bid: BindingId) -> usize {
    let mut v = AssignCounter { p, bid, count: 0 };
    walk_expr(&mut v, e);
    v.count
}

struct ContainsIndex {
    found: bool,
}

impl<'a> AstVisitor<'a> for ContainsIndex {
    fn on_expr(&mut self, e: &'a Expr) -> VisitAction {
        if matches!(e.kind, ExprKind::Index { .. }) {
            self.found = true;
            VisitAction::Stop
        } else {
            VisitAction::Descend
        }
    }
}

/// True when the expression subtree contains any slice or threadgroup index.
fn expr_contains_index(e: &Expr) -> bool {
    let mut v = ContainsIndex { found: false };
    walk_expr(&mut v, e);
    v.found
}

struct NestedIndexFinder {
    found: bool,
}

impl<'a> AstVisitor<'a> for NestedIndexFinder {
    fn on_expr(&mut self, e: &'a Expr) -> VisitAction {
        if let ExprKind::Index { index, .. } = &e.kind {
            if expr_contains_index(index) {
                self.found = true;
                return VisitAction::Stop;
            }
        }
        VisitAction::Descend
    }
}

/// True when an index expression itself contains an indexed load. Guard
/// batching is disabled for those statements to preserve evaluation order.
fn expr_has_nested_index(e: &Expr) -> bool {
    let mut v = NestedIndexFinder { found: false };
    walk_expr(&mut v, e);
    v.found
}

impl<'a> Msl<'a> {
    fn ty_name(&self, ty: &Ty) -> &'static str {
        if self.narrow && matches!(ty, Ty::Usize | Ty::U64) {
            "uint"
        } else {
            msl_ty(ty)
        }
    }

    fn wide_int_ty(&self) -> &'static str {
        if self.narrow { "uint" } else { "ulong" }
    }

    fn zero_lit(&self) -> String {
        if self.narrow { "0U".into() } else { "0ULL".into() }
    }

    fn one_lit(&self) -> String {
        if self.narrow { "1U".into() } else { "1ULL".into() }
    }

    fn int_lit(&self, v: i128, ty: &Ty) -> String {
        if self.narrow && matches!(ty, Ty::Usize | Ty::U64) {
            format!("((uint){}U)", v as u64)
        } else {
            msl_int_lit(v, ty)
        }
    }

    fn ulen_lit(&self, n: usize) -> String {
        if self.narrow { format!("{}U", n) } else { format!("{}ULL", n) }
    }

    fn bind_of(&self, e: &Expr) -> Option<BindingId> {
        match self.p.var_res.get(&e.id) {
            Some(VarRes::Local(b)) => Some(*b),
            _ => None,
        }
    }

    fn slice_binding(&self, e: &Expr) -> Option<(BindingId, Ty)> {
        let b = self.bind_of(e)?;
        self.slice_bindings.iter().find(|(x, _)| *x == b).cloned()
    }

    fn shared_binding(&self, e: &Expr) -> Option<(BindingId, Ty, usize)> {
        let b = self.bind_of(e)?;
        self.shared_bindings.get(&b).map(|(t, n)| (b, t.clone(), *n))
    }

    fn fresh(&mut self) -> String {
        let n = self.tmp;
        self.tmp += 1;
        format!("flux_t{n}")
    }

    fn line(&mut self, s: &str) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn begin_exprs(&mut self, exprs: &[&Expr]) {
        self.prelude.clear();
        self.guard_conds.clear();
        self.idx_temps.clear();
        self.batch_guards = !exprs.iter().any(|e| expr_has_nested_index(e));
    }

    /// Flushes pending combined bounds guards into the prelude before any
    /// statement code that will actually load from memory (for example the
    /// operand temporaries of integer division/remainder).
    fn flush_guards(&mut self) {
        if !self.guard_conds.is_empty() {
            let conds = self.guard_conds.join(" || ");
            self.prelude.push_str(&format!("if ({}) {{ return; }}\n", conds));
            self.guard_conds.clear();
        }
    }

    fn take_prelude(&mut self) -> String {
        self.flush_guards();
        let s = std::mem::take(&mut self.prelude);
        self.idx_temps.clear();
        self.batch_guards = false;
        s
    }

    fn emit_pre_lines(&mut self, pre: &str) {
        for l in pre.lines() {
            self.line(l);
        }
    }

    fn clear_stmt_meta(&mut self) {
        self.stmt_facts.clear();
        self.stmt_nonzero.clear();
    }

    fn save_scope(&self) -> ScopeSave {
        ScopeSave {
            inbounds: self.known_inbounds.len(),
            nonzero: self.nonzero_facts.len(),
            divmod: self.divmod_cache.len(),
        }
    }

    fn restore_scope(&mut self, s: ScopeSave) {
        self.known_inbounds.truncate(s.inbounds);
        self.nonzero_facts.truncate(s.nonzero);
        self.divmod_cache.truncate(s.divmod);
    }

    fn commit_stmt_meta(&mut self) {
        let facts = std::mem::take(&mut self.stmt_facts);
        for (key, target) in facts {
            if !self.known_inbounds.iter().any(|(k, tg)| *k == key && *tg == target) {
                self.known_inbounds.push((key, target));
            }
        }
        for key in std::mem::take(&mut self.stmt_nonzero) {
            if !self.nonzero_facts.iter().any(|k| *k == key) {
                self.nonzero_facts.push(key);
            }
        }
    }

    fn emit_prelude_commit(&mut self) {
        let pre = self.take_prelude();
        self.emit_pre_lines(&pre);
        self.commit_stmt_meta();
    }

    fn const_u64(&self, e: &Expr) -> Option<u64> {
        let expr_ty = self.p.expr_ty.get(&e.id);
        match &e.kind {
            ExprKind::Int(v, _) if *v >= 0 => {
                let u = u64::try_from(*v).ok()?;
                match expr_ty {
                    Some(Ty::I32) if *v <= i32::MAX as i128 => Some(u),
                    Some(Ty::I64) if *v <= i64::MAX as i128 => Some(u),
                    Some(Ty::U64) | Some(Ty::Usize) => Some(u),
                    _ => None,
                }
            }
            ExprKind::Var(_) => {
                let u = match self.p.var_res.get(&e.id) {
                    Some(VarRes::Local(b)) => self.const_lets.get(b).copied()?,
                    Some(VarRes::Const(name)) => match self.p.const_vals.get(name) {
                        Some(ConstVal::Int(i)) if *i >= 0 => u64::try_from(*i).ok()?,
                        _ => return None,
                    },
                    _ => return None,
                };
                match expr_ty {
                    Some(Ty::I32) if u <= i32::MAX as u64 => Some(u),
                    Some(Ty::I64) if u <= i64::MAX as u64 => Some(u),
                    Some(Ty::U64) | Some(Ty::Usize) => Some(u),
                    _ => None,
                }
            }
            // Narrowing casts and signed wraparound can turn a nonzero value into zero.
            ExprKind::Cast { .. } => None,
            ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
                if !matches!(expr_ty, Some(Ty::U64) | Some(Ty::Usize)) {
                    return None;
                }
                Some(self.const_u64(lhs)?.checked_add(self.const_u64(rhs)?)?)
            }
            ExprKind::Binary { op: BinOp::Mul, lhs, rhs } => {
                if !matches!(expr_ty, Some(Ty::U64) | Some(Ty::Usize)) {
                    return None;
                }
                Some(self.const_u64(lhs)?.checked_mul(self.const_u64(rhs)?)?)
            }
            _ => None,
        }
    }

    fn const_nonzero(&self, e: &Expr) -> bool {
        self.const_u64(e).map(|v| v != 0).unwrap_or(false)
    }

    fn is_stable_expr(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) => true,
            ExprKind::Var(_) => match self.p.var_res.get(&e.id) {
                Some(VarRes::Local(b)) => !self.p.bindings[*b as usize].mutable,
                Some(VarRes::Const(_)) => true,
                None => false,
            },
            ExprKind::Unary { expr, .. } => self.is_stable_expr(expr),
            ExprKind::Binary { lhs, rhs, .. } => self.is_stable_expr(lhs) && self.is_stable_expr(rhs),
            ExprKind::Cast { expr, .. } => self.is_stable_expr(expr),
            ExprKind::MethodCall { receiver, name, args, .. } => {
                name == "len" && args.is_empty() && self.is_stable_expr(receiver)
            }
            ExprKind::GpuCall { name, args, .. } => {
                (args.is_empty()
                    && matches!(
                        name.as_str(),
                        "thread_id" | "local_id" | "group_id" | "group_size" | "subgroup_size" | "lane_id"
                    ))
                    || args.iter().all(|a| self.is_stable_expr(a))
            }
            ExprKind::Str(_)
            | ExprKind::Assign { .. }
            | ExprKind::Call { .. }
            | ExprKind::CallValue { .. }
            | ExprKind::Closure { .. }
            | ExprKind::SchedCall { .. }
            | ExprKind::Field { .. }
            | ExprKind::Index { .. }
            | ExprKind::StructLit { .. }
            | ExprKind::EnumPath { .. }
            | ExprKind::EnumTupleLit { .. }
            | ExprKind::EnumNamedLit { .. }
            | ExprKind::Match { .. }
            | ExprKind::ArrayLit(_)
            | ExprKind::ArrayRepeat(_, _)
            | ExprKind::Block(_)
            | ExprKind::If { .. }
            | ExprKind::While { .. }
            | ExprKind::For { .. }
            | ExprKind::Loop { .. }
            | ExprKind::Unsafe(_)
            | ExprKind::Return(_)
            | ExprKind::Break
            | ExprKind::Continue
            | ExprKind::Spawn(_)
            | ExprKind::Try(_) => false,
        }
    }

    fn render_pure_checked(&mut self, e: &Expr) -> Option<String> {
        if expr_contains_index(e) {
            return None;
        }
        let pre_len = self.prelude.len();
        let gc_len = self.guard_conds.len();
        let idx_temps = self.idx_temps.clone();
        let tmp = self.tmp;
        let batch = self.batch_guards;
        let scope = self.save_scope();
        let sf_len = self.stmt_facts.len();
        let sn_len = self.stmt_nonzero.len();
        let res = self.emit_expr(e);
        let clean = self.prelude.len() == pre_len
            && self.guard_conds.len() == gc_len
            && self.idx_temps == idx_temps;
        self.prelude.truncate(pre_len);
        self.guard_conds.truncate(gc_len);
        self.idx_temps = idx_temps;
        self.tmp = tmp;
        self.batch_guards = batch;
        self.restore_scope(scope);
        self.stmt_facts.truncate(sf_len);
        self.stmt_nonzero.truncate(sn_len);
        if clean { res.ok() } else { None }
    }

    fn expr_is_loop_var(&self, e: &Expr, loop_bid: BindingId) -> bool {
        matches!(e.kind, ExprKind::Var(_))
            && matches!(self.p.var_res.get(&e.id), Some(VarRes::Local(b)) if *b == loop_bid)
    }

    fn invariant_ok(&self, e: &Expr, loop_bid: BindingId) -> bool {
        let ty_ok = matches!(self.p.expr_ty.get(&e.id), Some(Ty::Usize) | Some(Ty::U64));
        match &e.kind {
            ExprKind::Int(v, _) => *v >= 0 && u64::try_from(*v).is_ok() && ty_ok,
            ExprKind::Var(_) => match self.p.var_res.get(&e.id) {
                Some(VarRes::Local(b)) => {
                    *b != loop_bid
                        && !self.p.bindings[*b as usize].mutable
                        && matches!(self.p.bindings[*b as usize].ty, Ty::Usize | Ty::U64)
                }
                Some(VarRes::Const(name)) => {
                    matches!(self.p.const_vals.get(name), Some(ConstVal::Int(i)) if *i >= 0)
                }
                None => false,
            },
            ExprKind::Binary { op: BinOp::Add | BinOp::Mul, lhs, rhs } => {
                self.invariant_ok(lhs, loop_bid) && self.invariant_ok(rhs, loop_bid)
            }
            ExprKind::GpuCall { name, args, .. } => {
                args.is_empty()
                    && matches!(
                        name.as_str(),
                        "thread_id" | "local_id" | "group_id" | "group_size" | "subgroup_size" | "lane_id"
                    )
            }
            ExprKind::Float(_, _)
            | ExprKind::Bool(_)
            | ExprKind::Str(_)
            | ExprKind::Unary { .. }
            | ExprKind::Binary { .. }
            | ExprKind::Assign { .. }
            | ExprKind::Cast { .. }
            | ExprKind::Call { .. }
            | ExprKind::CallValue { .. }
            | ExprKind::Closure { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::SchedCall { .. }
            | ExprKind::Field { .. }
            | ExprKind::Index { .. }
            | ExprKind::StructLit { .. }
            | ExprKind::EnumPath { .. }
            | ExprKind::EnumTupleLit { .. }
            | ExprKind::EnumNamedLit { .. }
            | ExprKind::Match { .. }
            | ExprKind::ArrayLit(_)
            | ExprKind::ArrayRepeat(_, _)
            | ExprKind::Block(_)
            | ExprKind::If { .. }
            | ExprKind::While { .. }
            | ExprKind::For { .. }
            | ExprKind::Loop { .. }
            | ExprKind::Unsafe(_)
            | ExprKind::Return(_)
            | ExprKind::Break
            | ExprKind::Continue
            | ExprKind::Spawn(_)
            | ExprKind::Try(_) => false,
        }
    }

    fn resolve_body_expr(&self, e: &Expr, defs: &HashMap<BindingId, &Expr>, depth: u32) -> Option<Expr> {
        if depth > 12 {
            return None;
        }
        match &e.kind {
            ExprKind::Var(_) => {
                if let Some(VarRes::Local(b)) = self.p.var_res.get(&e.id) {
                    if let Some(init) = defs.get(b) {
                        return self.resolve_body_expr(init, defs, depth + 1);
                    }
                }
                Some(e.clone())
            }
            ExprKind::Int(_, _) => Some(e.clone()),
            ExprKind::Binary { op: op @ (BinOp::Add | BinOp::Mul), lhs, rhs } => {
                let l = self.resolve_body_expr(lhs, defs, depth + 1)?;
                let r = self.resolve_body_expr(rhs, defs, depth + 1)?;
                Some(Expr {
                    id: e.id,
                    kind: ExprKind::Binary { op: *op, lhs: Box::new(l), rhs: Box::new(r) },
                    span: e.span,
                })
            }
            _ => None,
        }
    }

    fn linear_form(&mut self, e: &Expr, loop_bid: BindingId) -> Option<LinForm> {
        if self.expr_is_loop_var(e, loop_bid) {
            return Some(LinForm {
                coef: self.one_lit(),
                coef_const: Some(1),
                base: self.zero_lit(),
                base_const: Some(0),
            });
        }
        if self.invariant_ok(e, loop_bid) {
            let base = self.render_pure_checked(e)?;
            let base_const = self.const_u64(e);
            return Some(LinForm { coef: self.zero_lit(), coef_const: Some(0), base, base_const });
        }
        match &e.kind {
            ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
                let zero = self.zero_lit();
                let l = self.linear_form(lhs, loop_bid)?;
                let r = self.linear_form(rhs, loop_bid)?;
                let coef_const = match (l.coef_const, r.coef_const) {
                    (Some(a), Some(b)) => a.checked_add(b),
                    _ => None,
                };
                let base_const = match (l.base_const, r.base_const) {
                    (Some(a), Some(b)) => a.checked_add(b),
                    _ => None,
                };
                Some(LinForm {
                    coef: add_expr(&l.coef, &r.coef, &zero),
                    coef_const,
                    base: add_expr(&l.base, &r.base, &zero),
                    base_const,
                })
            }
            ExprKind::Binary { op: BinOp::Mul, lhs, rhs } => {
                let zero = self.zero_lit();
                let one = self.one_lit();
                let l = self.linear_form(lhs, loop_bid)?;
                let r = self.linear_form(rhs, loop_bid)?;
                match (l.coef != zero, r.coef != zero) {
                    (true, false) => Some(LinForm {
                        coef: mul_expr(&l.coef, &r.base, &zero, &one),
                        coef_const: match (l.coef_const, r.base_const) {
                            (Some(a), Some(b)) => a.checked_mul(b),
                            _ => None,
                        },
                        base: if l.base == zero { zero.clone() } else { mul_expr(&l.base, &r.base, &zero, &one) },
                        base_const: match (l.base_const, r.base_const) {
                            (Some(a), Some(b)) => a.checked_mul(b),
                            _ => None,
                        },
                    }),
                    (false, true) => Some(LinForm {
                        coef: mul_expr(&r.coef, &l.base, &zero, &one),
                        coef_const: match (r.coef_const, l.base_const) {
                            (Some(a), Some(b)) => a.checked_mul(b),
                            _ => None,
                        },
                        base: if r.base == zero { zero.clone() } else { mul_expr(&r.base, &l.base, &zero, &one) },
                        base_const: match (r.base_const, l.base_const) {
                            (Some(a), Some(b)) => a.checked_mul(b),
                            _ => None,
                        },
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn while_body_ok(&self, body: &Block, loop_bid: BindingId) -> bool {
        let mut count = 0usize;
        let mut last_is_assign = false;
        let n = body.stmts.len();
        for (i, stmt) in body.stmts.iter().enumerate() {
            match &stmt.kind {
                StmtKind::Let { init, .. } => count += count_assigns_in_expr(init, self.p, loop_bid),
                StmtKind::Expr(e) => {
                    count += count_assigns_in_expr(e, self.p, loop_bid);
                    if i + 1 == n {
                        if let ExprKind::Assign { lhs, .. } = &e.kind {
                            if let ExprKind::Var(_) = &lhs.kind {
                                if matches!(self.p.var_res.get(&lhs.id), Some(VarRes::Local(b)) if *b == loop_bid) {
                                    last_is_assign = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(t) = &body.tail {
            count += count_assigns_in_expr(t, self.p, loop_bid);
        }
        count == 0 || (count == 1 && last_is_assign)
    }

    fn plan_loop_hoist(&mut self, loop_bid: BindingId, body: &Block) -> Vec<HoistEntry> {
        let mut defs: HashMap<BindingId, &Expr> = HashMap::new();
        for stmt in &body.stmts {
            if let StmtKind::Let { mutable: false, init, .. } = &stmt.kind {
                if let Some(bid) = self.p.let_binding.get(&stmt.id) {
                    defs.insert(*bid, init);
                }
            }
        }
        let mut raw: Vec<(&Expr, &Expr)> = Vec::new();
        for stmt in &body.stmts {
            match &stmt.kind {
                StmtKind::Let { init, .. } => {
                    let is_shared = self
                        .p
                        .let_binding
                        .get(&stmt.id)
                        .map(|b| matches!(self.p.bindings[*b as usize].ty, Ty::GpuShared(_)))
                        .unwrap_or(false);
                    if !is_shared {
                        collect_accesses_in_expr(init, &mut raw);
                    }
                }
                StmtKind::Expr(e) => match hoist_node(&e.kind) {
                    HoistNode::EarlyExit => break,
                    HoistNode::Skip => {}
                    HoistNode::Index | HoistNode::Plain => collect_accesses_in_expr(e, &mut raw),
                },
            }
        }
        let mut entries: Vec<HoistEntry> = Vec::new();
        for (base, index) in raw {
            let target = if let Some((bid, _)) = self.slice_binding(base) {
                GuardTarget::Slice(bid)
            } else if let Some((bid, _, len)) = self.shared_binding(base) {
                GuardTarget::Shared(bid, len)
            } else {
                continue;
            };
            let Some(idx_key) = self.render_pure_checked(index) else { continue };
            if entries.iter().any(|e| e.idx_key == idx_key && e.target == target) {
                continue;
            }
            if self.known_inbounds.iter().any(|(k, tg)| *k == idx_key && *tg == target) {
                continue;
            }
            let Some(resolved) = self.resolve_body_expr(index, &defs, 0) else { continue };
            let Some(form) = self.linear_form(&resolved, loop_bid) else { continue };
            entries.push(HoistEntry {
                idx_key,
                target,
                coef: form.coef,
                coef_const: form.coef_const,
                base: form.base,
            });
        }
        entries
    }

    fn emit_hoist_guard(&mut self, entries: &[HoistEntry], hi: &str, entry_cond: &str) -> Vec<(String, GuardTarget)> {
        if entries.is_empty() {
            return Vec::new();
        }
        let ity = self.wide_int_ty().to_string();
        let zero = self.zero_lit();
        let one = self.one_lit();
        struct Group {
            target: GuardTarget,
            coef: String,
            coef_const: Option<u64>,
            bases: Vec<String>,
        }
        let mut groups: Vec<Group> = Vec::new();
        for e in entries {
            let b = self.fresh();
            self.line(&format!("const {} {} = ({})({});", ity, b, ity, e.base));
            if let Some(g) = groups
                .iter_mut()
                .find(|g| g.target == e.target && g.coef == e.coef && g.coef_const == e.coef_const)
            {
                g.bases.push(b);
            } else {
                groups.push(Group { target: e.target.clone(), coef: e.coef.clone(), coef_const: e.coef_const, bases: vec![b] });
            }
        }
        let mut bad: Vec<String> = Vec::new();
        for g in &groups {
            let b = if g.bases.len() == 1 {
                g.bases[0].clone()
            } else {
                let mx = self.fresh();
                let mut expr = g.bases[0].clone();
                for t in &g.bases[1..] {
                    expr = format!("max({}, {})", expr, t);
                }
                self.line(&format!("const {} {} = {};", ity, mx, expr));
                mx
            };
            let len = match &g.target {
                GuardTarget::Slice(bid) => format!("vlen_{}", bid),
                GuardTarget::Shared(_, n) => self.ulen_lit(*n),
            };
            match g.coef_const {
                Some(0) => bad.push(format!("({} >= {})", b, len)),
                Some(1) => bad.push(format!(
                    "({len} <= {b} || ({hi} - {one}) > ({len} - {one} - {b}))",
                    len = len, b = b, hi = hi, one = one
                )),
                Some(a) => bad.push(format!(
                    "({len} <= {b} || ({hi} - {one}) > (({len} - {one} - {b}) / {adiv}))",
                    len = len, b = b, hi = hi, one = one, adiv = self.ulen_lit(a as usize)
                )),
                None => {
                    let a = self.fresh();
                    self.line(&format!("const {} {} = ({})({});", ity, a, ity, g.coef));
                    bad.push(format!(
                        "(({a} == {zero}) ? ({b} >= {len}) : ({len} <= {b} || ({hi} - {one}) > (({len} - {one} - {b}) / {a})))",
                        a = a, b = b, len = len, hi = hi, one = one, zero = zero
                    ));
                }
            }
        }
        self.line(&format!("if ({}) {{", entry_cond));
        self.indent += 1;
        self.line(&format!("if ({}) {{ return; }}", bad.join(" || ")));
        self.indent -= 1;
        self.line("}");
        entries.iter().map(|e| (e.idx_key.clone(), e.target.clone())).collect()
    }

    /// Emits the index temp and bounds guard for one indexed access.
    fn emit_index_access(&mut self, base: &Expr, index: &Expr, span: Span) -> Result<String, CompileError> {
        let (target, base_name) = if let Some((bid, _)) = self.slice_binding(base) {
            (GuardTarget::Slice(bid), format!("v{bid}"))
        } else if let Some((bid, _, len)) = self.shared_binding(base) {
            (GuardTarget::Shared(bid, len), format!("v{bid}"))
        } else {
            return Err(CompileError::new("gpu: indexing a non-slice value is not supported", span));
        };
        let idx = self.emit_expr(index)?;
        let ity = self.wide_int_ty();
        let t = if self.batch_guards {
            if let Some(existing) = self.idx_temps.get(&idx) {
                existing.clone()
            } else {
                let t = self.fresh();
                self.prelude.push_str(&format!("const {} {} = ({})({});\n", ity, t, ity, idx));
                self.idx_temps.insert(idx.clone(), t.clone());
                t
            }
        } else {
            let t = self.fresh();
            self.prelude.push_str(&format!("const {} {} = ({})({});\n", ity, t, ity, idx));
            t
        };
        let known = self
            .known_inbounds
            .iter()
            .any(|(key, tg)| key == &idx && *tg == target);
        if !known {
            let cond = match &target {
                GuardTarget::Slice(bid) => format!("{} >= vlen_{}", t, bid),
                GuardTarget::Shared(_, len) => format!("{} >= {}", t, self.ulen_lit(*len)),
            };
            if self.batch_guards {
                if !self.guard_conds.iter().any(|c| c == &cond) {
                    self.guard_conds.push(cond);
                }
            } else {
                self.prelude.push_str(&format!("if ({}) {{ return; }}\n", cond));
            }
            if self.is_stable_expr(index) {
                self.stmt_facts.push((idx.clone(), target.clone()));
            }
        }
        Ok(format!("{}[{}]", base_name, t))
    }

    fn emit_block(&mut self, block: &Block) -> Result<(), CompileError> {
        let scope = self.save_scope();
        for stmt in &block.stmts {
            self.emit_stmt(stmt)?;
        }
        if let Some(tail) = &block.tail {
            self.emit_expr_stmt(tail)?;
        }
        self.restore_scope(scope);
        Ok(())
    }

    fn emit_stmt(&mut self, stmt: &Stmt) -> Result<(), CompileError> {
        self.clear_stmt_meta();
        match &stmt.kind {
            StmtKind::Let { mutable, init, .. } => {
                let bid = *self.p.let_binding.get(&stmt.id).ok_or_else(|| CompileError::new("gpu: missing let binding", stmt.span))?;
                let ty = self.p.bindings[bid as usize].ty.clone();
                if matches!(ty, Ty::GpuShared(_)) {
                    // Threadgroup storage is declared at the top of the kernel.
                    return Ok(());
                }
                if !*mutable && matches!(ty, Ty::Usize | Ty::U64) {
                    if let ExprKind::Int(v, _) = &init.kind {
                        if let Ok(u) = u64::try_from(*v) {
                            self.const_lets.insert(bid, u);
                        }
                    }
                }
                self.begin_exprs(&[init]);
                let val = self.emit_expr(init)?;
                self.emit_prelude_commit();
                let q = if *mutable { "" } else { "const " };
                self.line(&format!("{}{} v{} = {};", q, self.ty_name(&ty), bid, val));
                Ok(())
            }
            StmtKind::Expr(e) => self.emit_expr_stmt(e),
        }
    }

    fn emit_expr_stmt(&mut self, e: &Expr) -> Result<(), CompileError> {
        self.clear_stmt_meta();
        match &e.kind {
            ExprKind::GpuCall { name, .. } if name == "directive" => Ok(()),
            ExprKind::Assign { op, lhs, rhs } => {
                self.begin_exprs(&[lhs, rhs]);
                let l = self.emit_lvalue(lhs)?;
                let r = self.emit_expr(rhs)?;
                self.emit_prelude_commit();
                let lty = self.p.expr_ty.get(&lhs.id).cloned().unwrap_or(Ty::I64);
                if matches!(op, AssignOp::DivAssign | AssignOp::RemAssign) && lty.is_int() {
                    let const_nz = self.const_nonzero(rhs);
                    let t = self.fresh();
                    self.line(&format!("const {} {} = {};", self.ty_name(&lty), t, r));
                    if !const_nz {
                        self.line(&format!("if ({} == 0) {{ return; }}", t));
                    }
                    let ops = if *op == AssignOp::DivAssign { "/=" } else { "%=" };
                    self.line(&format!("{} {} {};", l, ops, t));
                    return Ok(());
                }
                let opstr = match op {
                    AssignOp::Assign => "=",
                    AssignOp::AddAssign => "+=",
                    AssignOp::SubAssign => "-=",
                    AssignOp::MulAssign => "*=",
                    AssignOp::DivAssign => "/=",
                    AssignOp::RemAssign => "%=",
                    AssignOp::BitAndAssign => "&=",
                    AssignOp::BitOrAssign => "|=",
                    AssignOp::BitXorAssign => "^=",
                    AssignOp::ShlAssign => "<<=",
                    AssignOp::ShrAssign => ">>=",
                };
                self.line(&format!("{} {} {};", l, opstr, r));
                Ok(())
            }
            ExprKind::If { .. } => self.emit_if_stmt(e),
            ExprKind::While { cond, body } => {
                self.clear_stmt_meta();
                let outer_scope = self.save_scope();
                let mut hoisted: Vec<(String, GuardTarget)> = Vec::new();
                if let ExprKind::Binary { op: BinOp::Lt, lhs, rhs } = &cond.kind {
                    if let ExprKind::Var(_) = &lhs.kind {
                        if let Some(&VarRes::Local(loop_bid)) = self.p.var_res.get(&lhs.id) {
                            let ty = self.p.bindings[loop_bid as usize].ty.clone();
                            if matches!(ty, Ty::Usize | Ty::U64)
                                && self.invariant_ok(rhs, loop_bid)
                                && self.while_body_ok(body, loop_bid)
                                && !block_has_early_exit(body)
                            {
                                if let Some(hi_render) = self.render_pure_checked(rhs) {
                                    let hi = self.fresh();
                                    let ity = self.wide_int_ty();
                                    self.line(&format!("const {} {} = ({})({});", ity, hi, ity, hi_render));
                                    let entries = self.plan_loop_hoist(loop_bid, body);
                                    let entry_cond = format!("(v{} < {})", loop_bid, hi);
                                    hoisted = self.emit_hoist_guard(&entries, &hi, &entry_cond);
                                }
                            }
                        }
                    }
                }
                self.line("while (true) {");
                self.indent += 1;
                self.begin_exprs(&[cond]);
                let c = self.emit_expr(cond)?;
                let pre = self.take_prelude();
                self.indent += 1;
                self.emit_pre_lines(&pre);
                self.commit_stmt_meta();
                self.indent -= 1;
                self.line(&format!("if (!({})) {{ break; }}", c));
                if let Some(fact) = self.detect_bound_fact(cond) {
                    self.known_inbounds.push(fact);
                }
                for fact in hoisted {
                    if !self.known_inbounds.iter().any(|(k, tg)| *k == fact.0 && *tg == fact.1) {
                        self.known_inbounds.push(fact);
                    }
                }
                self.emit_block(body)?;
                self.restore_scope(outer_scope);
                self.indent -= 1;
                self.line("}");
                Ok(())
            }
            ExprKind::For { start, end, body, .. } => {
                self.clear_stmt_meta();
                let bid = *self.p.for_binding.get(&e.id).ok_or_else(|| CompileError::new("gpu: missing for binding", e.span))?;
                let ty = self.p.bindings[bid as usize].ty.clone();
                self.begin_exprs(&[start]);
                let s = self.emit_expr(start)?;
                let s_pre = self.take_prelude();
                self.begin_exprs(&[end]);
                let en = self.emit_expr(end)?;
                let e_pre = self.take_prelude();
                self.emit_pre_lines(&s_pre);
                self.emit_pre_lines(&e_pre);
                self.commit_stmt_meta();
                let endtmp = self.fresh();
                self.line(&format!("const {} {} = {};", self.ty_name(&ty), endtmp, en));
                let mut hoisted: Vec<(String, GuardTarget)> = Vec::new();
                if matches!(ty, Ty::Usize | Ty::U64)
                    && self.is_stable_expr(start)
                    && !block_has_early_exit(body)
                {
                    if let Some(s_render) = self.render_pure_checked(start) {
                        let entries = self.plan_loop_hoist(bid, body);
                        let entry_cond = format!("({} > {})", endtmp, s_render);
                        hoisted = self.emit_hoist_guard(&entries, &endtmp, &entry_cond);
                    }
                }
                self.line(&format!(
                    "for ({} v{} = {}; v{} < {}; ++v{}) {{",
                    self.ty_name(&ty), bid, s, bid, endtmp, bid
                ));
                self.indent += 1;
                let saved_scope = self.save_scope();
                if let ExprKind::MethodCall { receiver, name, args, .. } = &end.kind {
                    if name == "len" && args.is_empty() {
                        if let Some((slice_bid, _)) = self.slice_binding(receiver) {
                            if !self.p.bindings[bid as usize].mutable {
                                self.known_inbounds
                                    .push((format!("v{}", bid), GuardTarget::Slice(slice_bid)));
                            }
                        }
                    }
                }
                for fact in hoisted {
                    if !self.known_inbounds.iter().any(|(k, tg)| *k == fact.0 && *tg == fact.1) {
                        self.known_inbounds.push(fact);
                    }
                }
                self.emit_block(body)?;
                self.restore_scope(saved_scope);
                self.indent -= 1;
                self.line("}");
                Ok(())
            }
            ExprKind::Break => {
                self.line("break;");
                Ok(())
            }
            ExprKind::Continue => {
                self.line("continue;");
                Ok(())
            }
            ExprKind::Return(_) => {
                self.line("return;");
                Ok(())
            }
            ExprKind::GpuCall { name, args, .. } if name == "barrier" && args.is_empty() => {
                self.line("threadgroup_barrier(mem_flags::mem_threadgroup);");
                Ok(())
            }
            _ => {
                self.begin_exprs(&[e]);
                let val = self.emit_expr(e)?;
                self.emit_prelude_commit();
                self.line(&format!("(void)({});", val));
                Ok(())
            }
        }
    }

    fn detect_bound_fact(&self, cond: &Expr) -> Option<(String, GuardTarget)> {
        let ExprKind::Binary { op: BinOp::Lt, lhs, rhs } = &cond.kind else { return None };
        let ExprKind::MethodCall { receiver, name, args, .. } = &rhs.kind else { return None };
        if name != "len" || !args.is_empty() {
            return None;
        }
        let (slice_bid, _) = self.slice_binding(receiver)?;
        let key = match &lhs.kind {
            ExprKind::Var(_) => {
                let bid = self.bind_of(lhs)?;
                if self.p.bindings[bid as usize].mutable {
                    return None;
                }
                format!("v{}", bid)
            }
            ExprKind::GpuCall { name, args, .. } if name == "thread_id" && args.is_empty() => {
                "flux_gid".to_string()
            }
            _ => return None,
        };
        Some((key, GuardTarget::Slice(slice_bid)))
    }

    fn emit_if_stmt(&mut self, e: &Expr) -> Result<(), CompileError> {
        self.clear_stmt_meta();
        let ExprKind::If { cond, then_block, else_branch } = &e.kind else { unreachable!() };
        self.begin_exprs(&[cond]);
        let c = self.emit_expr(cond)?;
        let pre = self.take_prelude();
        self.emit_pre_lines(&pre);
        self.commit_stmt_meta();
        self.line(&format!("if ({}) {{", c));
        self.indent += 1;
        let saved = self.known_inbounds.len();
        if let Some(fact) = self.detect_bound_fact(cond) {
            self.known_inbounds.push(fact);
        }
        self.emit_block(then_block)?;
        self.known_inbounds.truncate(saved);
        self.indent -= 1;
        if let Some(eb) = else_branch {
            self.line("} else {");
            self.indent += 1;
            let else_scope = self.save_scope();
            match &eb.kind {
                ExprKind::Block(b) => self.emit_block(b)?,
                _ => self.emit_expr_stmt(eb)?,
            }
            self.restore_scope(else_scope);
            self.indent -= 1;
        }
        self.line("}");
        Ok(())
    }

    /// Emits an assignable place. Calling this before `emit_expr(rhs)` places
    /// bounds-check guards into the statement prelude.
    fn emit_lvalue(&mut self, e: &Expr) -> Result<String, CompileError> {
        match &e.kind {
            ExprKind::Var(_) => {
                let bid = self.bind_of(e).ok_or_else(|| CompileError::new("gpu: assignment target is not a local", e.span))?;
                Ok(format!("v{bid}"))
            }
            ExprKind::Index { base, index } => self.emit_index_access(base, index, e.span),
            _ => Err(CompileError::new("unsupported assignment target in gpu function", e.span)),
        }
    }

    fn emit_expr(&mut self, e: &Expr) -> Result<String, CompileError> {
        let ty = self.p.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        match &e.kind {
            ExprKind::Int(v, _) => Ok(self.int_lit(*v, &ty)),
            ExprKind::Float(v, _) => match ty {
                Ty::F32 => Ok(format!("{:?}f", *v as f32)),
                _ => Ok(format!("{:?}", *v)),
            },
            ExprKind::Bool(b) => Ok(if *b { "true".into() } else { "false".into() }),
            ExprKind::Var(_) => {
                match self.p.var_res.get(&e.id) {
                    Some(VarRes::Local(bid)) => {
                        if let Some(v) = self.const_lets.get(bid) {
                            Ok(self.int_lit(*v as i128, &ty))
                        } else {
                            Ok(format!("v{bid}"))
                        }
                    }
                    Some(VarRes::Const(name)) => {
                        let cv = self.p.const_vals.get(name).cloned().unwrap_or(ConstVal::Int(0));
                        match cv {
                            ConstVal::Int(i) => Ok(self.int_lit(i, &ty)),
                            ConstVal::Float(f) => Ok(format!("{:?}", f)),
                            ConstVal::Bool(b) => Ok(if b { "true".into() } else { "false".into() }),
                            ConstVal::Unit => Ok("0".into()),
                        }
                    }
                    None => Err(CompileError::new("gpu: unresolved variable", e.span)),
                }
            }
            ExprKind::Unary { op, expr } => {
                let v = self.emit_expr(expr)?;
                match op {
                    UnOp::Neg => Ok(format!("(-({}))", v)),
                    UnOp::Not => {
                        let ity = self.p.expr_ty.get(&expr.id).cloned().unwrap_or(Ty::Bool);
                        if ity == Ty::Bool {
                            Ok(format!("(!({}))", v))
                        } else {
                            Ok(format!("(~({}))", v))
                        }
                    }
                    _ => Err(CompileError::new("borrowing is not supported in gpu functions", e.span)),
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let lty = self.p.expr_ty.get(&lhs.id).cloned().unwrap_or(Ty::I64);
                let lv = self.emit_expr(lhs)?;
                let rv = self.emit_expr(rhs)?;
                if matches!(op, BinOp::Div | BinOp::Rem) && lty.is_int() {
                    let unsigned = matches!(lty, Ty::Usize | Ty::U64);
                    let stable_l = self.is_stable_expr(lhs);
                    let stable_r = self.is_stable_expr(rhs);
                    if unsigned && stable_l && stable_r {
                        let key = (lv.clone(), rv.clone());
                        if let Some(q) = self
                            .divmod_cache
                            .iter()
                            .find(|((l, r), _)| *l == key.0 && *r == key.1)
                            .map(|(_, q)| q.clone())
                        {
                            return Ok(match op {
                                BinOp::Div => format!("({})", q),
                                _ => format!("(({}) - (({}) * ({})))", lv, q, rv),
                            });
                        }
                        self.flush_guards();
                        let const_nz = self.const_nonzero(rhs);
                        let zero_known = const_nz || self.nonzero_facts.iter().any(|n| *n == rv);
                        if !zero_known {
                            self.prelude.push_str(&format!("if ({} == 0) {{ return; }}\n", rv));
                            if !self.stmt_nonzero.contains(&rv) {
                                self.stmt_nonzero.push(rv.clone());
                            }
                        }
                        let q = self.fresh();
                        if self.narrow {
                            self.prelude.push_str(&format!(
                                "const {} {} = (({}) / ({}));\n",
                                self.ty_name(&lty),
                                q,
                                lv,
                                rv
                            ));
                        } else {
                            self.prelude.push_str(&format!(
                                "const {} {} = flux_udiv64(({}), ({}));\n",
                                self.ty_name(&lty),
                                q,
                                lv,
                                rv
                            ));
                        }
                        self.divmod_cache.push((key, q.clone()));
                        return Ok(match op {
                            BinOp::Div => format!("({})", q),
                            _ => format!("(({}) - (({}) * ({})))", lv, q, rv),
                        });
                    }
                    // Materialising the operands reads memory, so all pending
                    // slice/shared guards for this statement must run first.
                    self.flush_guards();
                    let a = self.fresh();
                    let b = self.fresh();
                    self.prelude.push_str(&format!("const {} {} = {};\n", self.ty_name(&lty), a, lv));
                    self.prelude.push_str(&format!("const {} {} = {};\n", self.ty_name(&lty), b, rv));
                    let const_nz = self.const_nonzero(rhs);
                    let zero_known = const_nz
                        || (stable_r && self.nonzero_facts.iter().any(|n| *n == rv));
                    if !zero_known {
                        self.prelude.push_str(&format!("if ({} == 0) {{ return; }}\n", b));
                        if stable_r && !self.stmt_nonzero.contains(&rv) {
                            self.stmt_nonzero.push(rv.clone());
                        }
                    }
                    if unsigned {
                        if self.narrow {
                            let ops = if *op == BinOp::Div { "/" } else { "%" };
                            return Ok(format!("(({}) {} ({}))", a, ops, b));
                        }
                        let func = if *op == BinOp::Div { "flux_udiv64" } else { "flux_urem64" };
                        return Ok(format!("{}(({}), ({}))", func, a, b));
                    }
                    let ops = if *op == BinOp::Div { "/" } else { "%" };
                    return Ok(format!("(({}) {} ({}))", a, ops, b));
                }
                let opstr = match op {
                    BinOp::Add => "+",
                    BinOp::Sub => "-",
                    BinOp::Mul => "*",
                    BinOp::Div => "/",
                    BinOp::Rem => "%",
                    BinOp::BitAnd => "&",
                    BinOp::BitOr => "|",
                    BinOp::BitXor => "^",
                    BinOp::Shl => "<<",
                    BinOp::Shr => ">>",
                    BinOp::And => "&&",
                    BinOp::Or => "||",
                    BinOp::Eq => "==",
                    BinOp::Ne => "!=",
                    BinOp::Lt => "<",
                    BinOp::Le => "<=",
                    BinOp::Gt => ">",
                    BinOp::Ge => ">=",
                };
                Ok(format!("(({}) {} ({}))", lv, opstr, rv))
            }
            ExprKind::Cast { expr, .. } => {
                let v = self.emit_expr(expr)?;
                if ty == Ty::Bool {
                    Ok(format!("(({}) != 0)", v))
                } else {
                    Ok(format!("(({})({}))", self.ty_name(&ty), v))
                }
            }
            ExprKind::Index { base, index } => self.emit_index_access(base, index, e.span),
            ExprKind::MethodCall { receiver, name, args, .. } => {
                if name == "len" && args.is_empty() {
                    let (bid, _) = self.slice_binding(receiver).ok_or_else(|| CompileError::new("gpu: only slice.len() is supported", e.span))?;
                    Ok(format!("vlen_{}", bid))
                } else {
                    Err(CompileError::new("gpu: unsupported method call", e.span))
                }
            }
            ExprKind::GpuCall { name, args, .. } => {
                if name == "thread_id" && args.is_empty() {
                    Ok("flux_gid".to_string())
                } else if name == "local_id" && args.is_empty() {
                    Ok("flux_lid".to_string())
                } else if name == "group_id" && args.is_empty() {
                    Ok("flux_tgid".to_string())
                } else if name == "group_size" && args.is_empty() {
                    Ok("flux_tpg".to_string())
                } else if name == "subgroup_size" && args.is_empty() {
                    Ok("flux_simd_size".to_string())
                } else if name == "lane_id" && args.is_empty() {
                    Ok("flux_lane".to_string())
                } else if (name == "shuffle_i32" || name == "shuffle_f32") && args.len() == 2 {
                    let v = self.emit_expr(&args[0])?;
                    let l = self.emit_expr(&args[1])?;
                    Ok(format!("simd_shuffle({}, ushort({}))", v, l))
                } else if name == "directive" {
                    Err(CompileError::new("gpu.directive must be used as a statement", e.span))
                } else if name == "barrier" && args.is_empty() {
                    Ok("threadgroup_barrier(mem_flags::mem_threadgroup)".to_string())
                } else if name == "threadgroup" {
                    Err(CompileError::new("gpu.threadgroup storage must be bound directly with let", e.span))
                } else {
                    Err(CompileError::new("gpu: unsupported gpu call in kernel", e.span))
                }
            }
            ExprKind::Call { .. } | ExprKind::SchedCall { .. } => Err(CompileError::new("function calls are not supported inside gpu functions yet", e.span)),
            ExprKind::If { .. } => Err(CompileError::new("if used as a value is not supported in gpu functions; use it as a statement", e.span)),
            _ => Err(CompileError::new("expression is not supported inside a gpu function yet", e.span)),
        }
    }
}

#[derive(Default)]
struct KernelScan {
    shared: Vec<(BindingId, Ty, usize)>,
    uses_thread_id: bool,
    uses_local_id: bool,
    uses_group_id: bool,
    uses_group_size: bool,
    uses_lane_id: bool,
    uses_subgroup_size: bool,
    has_barrier: bool,
}

struct KernelScanner<'p> {
    p: &'p CheckedProgram,
    scan: KernelScan,
}

impl<'a, 'p> AstVisitor<'a> for KernelScanner<'p> {
    fn on_expr(&mut self, e: &'a Expr) -> VisitAction {
        if let ExprKind::GpuCall { name, .. } = &e.kind {
            match name.as_str() {
                "thread_id" => self.scan.uses_thread_id = true,
                "local_id" => self.scan.uses_local_id = true,
                "group_id" => self.scan.uses_group_id = true,
                "group_size" => self.scan.uses_group_size = true,
                "lane_id" => self.scan.uses_lane_id = true,
                "subgroup_size" => self.scan.uses_subgroup_size = true,
                "barrier" => self.scan.has_barrier = true,
                "directive" => return VisitAction::SkipChildren,
                _ => {}
            }
        }
        VisitAction::Descend
    }

    fn on_stmt(&mut self, stmt: &'a Stmt) -> VisitAction {
        if let StmtKind::Let { .. } = &stmt.kind {
            if let Some(bid) = self.p.let_binding.get(&stmt.id) {
                if let Ty::GpuShared(elem) = &self.p.bindings[*bid as usize].ty {
                    if let Some(len) = self.p.shared_binding_lens.get(bid) {
                        if !self.scan.shared.iter().any(|(b, _, _)| b == bid) {
                            self.scan.shared.push((*bid, (**elem).clone(), *len));
                        }
                    }
                }
            }
        }
        VisitAction::Descend
    }
}

fn scan_block(b: &Block, p: &CheckedProgram) -> KernelScan {
    let mut v = KernelScanner { p, scan: KernelScan::default() };
    walk_block(&mut v, b);
    v.scan
}

const NARROW_SCALAR_CAP: u64 = 0x7FFF;
const NARROW_LEN_CAP: u64 = 0x3FFF_FFFF;
const NARROW_U32_MAX: u64 = 0xFFFF_FFFF;
const NARROW_SUB_MAX: u64 = NARROW_U32_MAX - NARROW_LEN_CAP - 1;
const NARROW_LID_CAP: u64 = 1024;
const NARROW_SIMD_CAP: u64 = 256;

#[derive(Clone, Copy)]
struct Bound {
    ub: u64,
    exact: Option<u64>,
}

impl Bound {
    fn upper(ub: u64) -> Self {
        Self { ub, exact: None }
    }

    fn exact(v: u64) -> Self {
        Self { ub: v, exact: Some(v) }
    }
}

struct NarrowCheck<'p> {
    p: &'p CheckedProgram,
    env: HashMap<BindingId, Bound>,
    slice_bids: &'p [BindingId],
    gid_cap: u64,
    tgid_cap: u64,
}

impl<'p> NarrowCheck<'p> {
    fn builtin_cap(&self, name: &str) -> Option<u64> {
        match name {
            "thread_id" => Some(self.gid_cap),
            "local_id" | "group_size" => Some(NARROW_LID_CAP),
            "group_id" => Some(self.tgid_cap),
            "subgroup_size" | "lane_id" => Some(NARROW_SIMD_CAP),
            _ => None,
        }
    }

    fn add_bounds(a: Bound, b: Bound) -> Result<Bound, ()> {
        let ub = a.ub.checked_add(b.ub).filter(|v| *v <= NARROW_U32_MAX).ok_or(())?;
        let exact = a.exact.zip(b.exact).and_then(|(x, y)| x.checked_add(y));
        Ok(Bound { ub, exact })
    }

    fn mul_bounds(a: Bound, b: Bound) -> Result<Bound, ()> {
        let ub = a.ub.checked_mul(b.ub).filter(|v| *v <= NARROW_U32_MAX).ok_or(())?;
        let exact = a.exact.zip(b.exact).and_then(|(x, y)| x.checked_mul(y));
        Ok(Bound { ub, exact })
    }

    fn div_bounds(a: Bound, b: Bound) -> Result<Bound, ()> {
        match b.exact {
            Some(0) => Err(()),
            Some(d) => {
                let ub = a.ub / d;
                let exact = a.exact.map(|x| x / d);
                Ok(Bound { ub, exact })
            }
            None => Ok(Bound { ub: a.ub, exact: None }),
        }
    }

    fn rem_bounds(a: Bound, b: Bound) -> Result<Bound, ()> {
        match b.exact {
            Some(0) => Err(()),
            Some(d) => {
                let ub = a.ub.min(d - 1);
                let exact = a.exact.map(|x| x % d);
                Ok(Bound { ub, exact })
            }
            None => {
                if b.ub == 0 {
                    return Err(());
                }
                Ok(Bound { ub: a.ub.min(b.ub - 1), exact: None })
            }
        }
    }

    fn check_block(&mut self, b: &Block) -> Result<(), ()> {
        let saved = self.env.clone();
        for stmt in &b.stmts {
            self.check_stmt(stmt)?;
        }
        if let Some(t) = &b.tail {
            self.check_expr_stmt(t)?;
        }
        self.env = saved;
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &Stmt) -> Result<(), ()> {
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                let bid = *self.p.let_binding.get(&stmt.id).ok_or(())?;
                let ty = self.p.bindings[bid as usize].ty.clone();
                if matches!(ty, Ty::GpuShared(_)) {
                    return Ok(());
                }
                let init_bound = self.check_expr(init, false)?;
                if matches!(ty, Ty::Usize | Ty::U64) {
                    let b = init_bound.ok_or(())?;
                    if b.ub > NARROW_U32_MAX {
                        return Err(());
                    }
                    self.env.insert(bid, b);
                }
                Ok(())
            }
            StmtKind::Expr(e) => self.check_expr_stmt(e),
        }
    }

    fn check_expr_stmt(&mut self, e: &Expr) -> Result<(), ()> {
        match &e.kind {
            ExprKind::Assign { op, lhs, rhs } => self.check_assign(op, lhs, rhs),
            ExprKind::If { cond, then_block, else_branch } => {
                self.check_expr(cond, false)?;
                self.check_block(then_block)?;
                if let Some(eb) = else_branch {
                    match &eb.kind {
                        ExprKind::Block(b) => self.check_block(b)?,
                        _ => self.check_expr_stmt(eb)?,
                    }
                }
                Ok(())
            }
            ExprKind::For { start, end, body, .. } => {
                let bid = *self.p.for_binding.get(&e.id).ok_or(())?;
                let ty = self.p.bindings[bid as usize].ty.clone();
                if !matches!(ty, Ty::Usize | Ty::U64) {
                    return Err(());
                }
                let sb = self.check_expr(start, false)?.ok_or(())?;
                let eb = self.check_expr(end, false)?.ok_or(())?;
                if sb.ub > NARROW_U32_MAX || eb.ub > NARROW_U32_MAX {
                    return Err(());
                }
                let saved = self.env.clone();
                self.env.insert(bid, Bound::upper(sb.ub.max(eb.ub)));
                self.check_block(body)?;
                self.env = saved;
                Ok(())
            }
            ExprKind::Block(b) => self.check_block(b),
            ExprKind::GpuCall { name, args, .. } if name == "directive" => {
                let _ = args;
                Ok(())
            }
            ExprKind::GpuCall { name, args, .. } if name == "barrier" && args.is_empty() => Ok(()),
            ExprKind::While { .. }
            | ExprKind::Loop { .. }
            | ExprKind::Unsafe(_)
            | ExprKind::Return(_)
            | ExprKind::Break
            | ExprKind::Continue
            | ExprKind::Spawn(_)
            | ExprKind::Try(_) => Err(()),
            _ => {
                self.check_expr(e, false)?;
                Ok(())
            }
        }
    }

    fn check_assign(&mut self, _op: &AssignOp, lhs: &Expr, rhs: &Expr) -> Result<(), ()> {
        let lty = self.p.expr_ty.get(&lhs.id).cloned().unwrap_or(Ty::Unit);
        match &lhs.kind {
            ExprKind::Var(_) => {
                if matches!(lty, Ty::Usize | Ty::U64) {
                    return Err(());
                }
            }
            ExprKind::Index { base, index } => {
                self.check_index_expr(index)?;
                self.check_expr(base, false)?;
            }
            _ => return Err(()),
        }
        self.check_expr(rhs, false)?;
        Ok(())
    }

    fn check_index_expr(&mut self, index: &Expr) -> Result<Bound, ()> {
        let ty = self.p.expr_ty.get(&index.id).cloned().unwrap_or(Ty::Unit);
        if !matches!(ty, Ty::Usize | Ty::U64) {
            return Err(());
        }
        match &index.kind {
            ExprKind::Binary { op: BinOp::Sub, lhs, rhs } => {
                let l = self.check_expr(lhs, false)?.ok_or(())?;
                let r = self.check_expr(rhs, false)?.ok_or(())?;
                if l.ub > NARROW_U32_MAX || r.ub > NARROW_SUB_MAX {
                    return Err(());
                }
                Ok(Bound { ub: l.ub, exact: None })
            }
            _ => self.check_expr(index, false)?.ok_or(()),
        }
    }

    fn check_expr(&mut self, e: &Expr, allow_sub_root: bool) -> Result<Option<Bound>, ()> {
        let ty = self.p.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        let narrow = matches!(ty, Ty::Usize | Ty::U64);
        match &e.kind {
            ExprKind::Int(v, _) => {
                if !narrow {
                    return Ok(None);
                }
                if *v < 0 {
                    return Err(());
                }
                let u = u64::try_from(*v).map_err(|_| ())?;
                if u > NARROW_U32_MAX {
                    return Err(());
                }
                Ok(Some(Bound::exact(u)))
            }
            ExprKind::Float(_, _) | ExprKind::Bool(_) => Ok(None),
            ExprKind::Str(_) => Err(()),
            ExprKind::Var(_) => {
                if !narrow {
                    return Ok(None);
                }
                match self.p.var_res.get(&e.id) {
                    Some(VarRes::Local(b)) => Ok(Some(*self.env.get(b).ok_or(())?)),
                    Some(VarRes::Const(name)) => match self.p.const_vals.get(name) {
                        Some(ConstVal::Int(i)) if *i >= 0 => {
                            let u = u64::try_from(*i).map_err(|_| ())?;
                            if u > NARROW_U32_MAX {
                                return Err(());
                            }
                            Ok(Some(Bound::exact(u)))
                        }
                        _ => Err(()),
                    },
                    None => Err(()),
                }
            }
            ExprKind::Unary { expr, .. } => {
                if narrow {
                    return Err(());
                }
                self.check_expr(expr, false)?;
                Ok(None)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                if matches!(
                    op,
                    BinOp::And
                        | BinOp::Or
                        | BinOp::Eq
                        | BinOp::Ne
                        | BinOp::Lt
                        | BinOp::Le
                        | BinOp::Gt
                        | BinOp::Ge
                ) {
                    self.check_expr(lhs, false)?;
                    self.check_expr(rhs, false)?;
                    if narrow {
                        return Err(());
                    }
                    return Ok(None);
                }
                if !narrow {
                    self.check_expr(lhs, false)?;
                    self.check_expr(rhs, false)?;
                    return Ok(None);
                }
                let l = self.check_expr(lhs, false)?.ok_or(())?;
                let r = self.check_expr(rhs, false)?.ok_or(())?;
                if l.ub > NARROW_U32_MAX || r.ub > NARROW_U32_MAX {
                    return Err(());
                }
                let b = match op {
                    BinOp::Add => Self::add_bounds(l, r)?,
                    BinOp::Mul => Self::mul_bounds(l, r)?,
                    BinOp::Div => Self::div_bounds(l, r)?,
                    BinOp::Rem => Self::rem_bounds(l, r)?,
                    BinOp::Sub => {
                        if !allow_sub_root || r.ub > NARROW_SUB_MAX {
                            return Err(());
                        }
                        Bound { ub: l.ub, exact: None }
                    }
                    BinOp::BitAnd
                    | BinOp::BitOr
                    | BinOp::BitXor
                    | BinOp::Shl
                    | BinOp::Shr
                    | BinOp::And
                    | BinOp::Or
                    | BinOp::Eq
                    | BinOp::Ne
                    | BinOp::Lt
                    | BinOp::Le
                    | BinOp::Gt
                    | BinOp::Ge => return Err(()),
                };
                Ok(Some(b))
            }
            ExprKind::Assign { op, lhs, rhs } => {
                if narrow {
                    return Err(());
                }
                self.check_assign(op, lhs, rhs)?;
                Ok(None)
            }
            ExprKind::Cast { expr, .. } => {
                let src_narrow = matches!(self.p.expr_ty.get(&expr.id), Some(Ty::Usize) | Some(Ty::U64));
                if narrow || src_narrow {
                    return Err(());
                }
                self.check_expr(expr, false)?;
                Ok(None)
            }
            ExprKind::MethodCall { receiver, name, args, .. } => {
                if narrow && name == "len" && args.is_empty() {
                    if let Some(VarRes::Local(b)) = self.p.var_res.get(&receiver.id) {
                        if self.slice_bids.contains(b) {
                            return Ok(Some(Bound::upper(NARROW_LEN_CAP)));
                        }
                    }
                }
                Err(())
            }
            ExprKind::GpuCall { name, args, .. } => {
                if args.is_empty() {
                    if let Some(cap) = self.builtin_cap(name) {
                        if cap > NARROW_U32_MAX {
                            return Err(());
                        }
                        if narrow {
                            return Ok(Some(Bound::upper(cap)));
                        }
                        return Ok(None);
                    }
                    if name == "barrier" || name == "directive" {
                        return Ok(None);
                    }
                }
                Err(())
            }
            ExprKind::Index { base, index } => {
                if narrow {
                    return Err(());
                }
                self.check_index_expr(index)?;
                self.check_expr(base, false)?;
                Ok(None)
            }
            ExprKind::Call { .. }
            | ExprKind::SchedCall { .. }
            | ExprKind::Field { .. }
            | ExprKind::StructLit { .. }
            | ExprKind::EnumPath { .. }
            | ExprKind::EnumTupleLit { .. }
            | ExprKind::EnumNamedLit { .. }
            | ExprKind::Match { .. }
            | ExprKind::ArrayLit(_)
            | ExprKind::ArrayRepeat(_, _)
            | ExprKind::Block(_)
            | ExprKind::If { .. }
            | ExprKind::While { .. }
            | ExprKind::For { .. }
            | ExprKind::Loop { .. }
            | ExprKind::Unsafe(_)
            | ExprKind::Return(_)
            | ExprKind::Break
            | ExprKind::Continue
            | ExprKind::CallValue { .. }
            | ExprKind::Closure { .. }
            | ExprKind::Spawn(_)
            | ExprKind::Try(_) => Err(()),
        }
    }
}

fn try_narrow_kernel(
    p: &CheckedProgram,
    kernel: &KernelInfo,
    slice_bids: &[BindingId],
    gid_cap: u64,
    tgid_cap: u64,
    requires_uniform_gid_cap: bool,
) -> bool {
    if requires_uniform_gid_cap && gid_cap != NARROW_U32_MAX {
        return false;
    }
    let mut env = HashMap::new();
    for param in &kernel.params {
        if matches!(param.ty, Ty::Usize | Ty::U64) {
            env.insert(param.binding, Bound::upper(NARROW_SCALAR_CAP));
        }
    }
    let mut c = NarrowCheck { p, env, slice_bids, gid_cap, tgid_cap };
    c.check_block(&kernel.body).is_ok()
}

fn find_narrow_caps(
    p: &CheckedProgram,
    kernel: &KernelInfo,
    slice_bids: &[BindingId],
    requires_uniform_gid_cap: bool,
) -> Option<(u64, u64)> {
    let cands: Vec<u64> = (1..=32).rev().map(|k| (1u64 << k) - 1).collect();
    let max = NARROW_U32_MAX;
    for c in &cands {
        if try_narrow_kernel(p, kernel, slice_bids, *c, max, requires_uniform_gid_cap) {
            return Some((*c, max));
        }
    }
    for c in &cands {
        if try_narrow_kernel(p, kernel, slice_bids, max, *c, requires_uniform_gid_cap) {
            return Some((max, *c));
        }
    }
    for c in &cands {
        if try_narrow_kernel(p, kernel, slice_bids, *c, *c, requires_uniform_gid_cap) {
            return Some((*c, *c));
        }
    }
    None
}

fn push_line(s: &mut String, indent: usize, line: &str) {
    for _ in 0..indent {
        s.push_str("    ");
    }
    s.push_str(line);
    s.push('\n');
}

fn scalar_init_expr(ty: &Ty, b: BindingId, narrow: bool) -> String {
    match ty {
        Ty::Bool => format!("(s{} != 0UL)", b),
        Ty::I32 => format!("((int)(long)s{})", b),
        Ty::I64 => format!("((long)s{})", b),
        Ty::U64 | Ty::Usize => {
            if narrow {
                format!("((uint)s{})", b)
            } else {
                format!("((ulong)s{})", b)
            }
        }
        Ty::F32 => format!("flux_slot_f32(s{})", b),
        Ty::F64 => format!("flux_slot_f64(s{})", b),
        _ => format!("s{}", b),
    }
}

fn emit_builtin_aliases(s: &mut String, scan: &KernelScan, narrow: bool, indent: usize) {
    let ity = if narrow { "uint" } else { "ulong" };
    let cast = |name: &str| {
        if narrow {
            format!("const {} {} = {}_in;", ity, name, name)
        } else {
            format!("const {} {} = (ulong){}_in;", ity, name, name)
        }
    };
    push_line(s, indent, &cast("flux_gid"));
    if scan.uses_local_id {
        push_line(s, indent, &cast("flux_lid"));
    }
    if scan.uses_group_id {
        push_line(s, indent, &cast("flux_tgid"));
    }
    if scan.uses_group_size {
        push_line(s, indent, &cast("flux_tpg"));
    }
    if scan.uses_lane_id {
        push_line(s, indent, &cast("flux_lane"));
    }
    if scan.uses_subgroup_size {
        push_line(s, indent, &cast("flux_simd_size"));
    }
}

pub fn generate_msl(checked: &CheckedProgram) -> Result<Option<String>, CompileError> {
    if checked.kernels.is_empty() {
        return Ok(None);
    }
    let mut s = String::new();
    s.push_str("#include <metal_stdlib>\nusing namespace metal;\n\n");
    s.push_str("static inline float flux_slot_f32(ulong v) { return as_type<float>((uint)v); }\n\n");
    s.push_str("static inline ulong flux_udiv64(ulong a, ulong b) {\n");
    s.push_str("    if ((a | b) <= 0xFFFFFFFFULL) { return (ulong)((uint)a / (uint)b); }\n");
    s.push_str("    return a / b;\n}\n");
    s.push_str("static inline ulong flux_urem64(ulong a, ulong b) {\n");
    s.push_str("    if ((a | b) <= 0xFFFFFFFFULL) { return (ulong)((uint)a % (uint)b); }\n");
    s.push_str("    return a % b;\n}\n\n");
    for (ki, kernel) in checked.kernels.iter().enumerate() {
        let scan = scan_block(&kernel.body, checked);
        if let Some(d) = kernel.directives.iter().find(|d| d.name == "metal.max_total_threads_per_threadgroup") {
            let _ = write!(s, "[[max_total_threads_per_threadgroup({})]] ", d.value);
        }
        let _ = writeln!(s, "kernel void flux_kernel_{}(", ki);
        let mut parts: Vec<String> = Vec::new();
        let mut slice_bindings: Vec<(BindingId, Ty)> = Vec::new();
        let mut nbuf = 0usize;
        let mut nscalars = 0usize;
        for p in &kernel.params {
            match &p.ty {
                Ty::Slice(elem, mutable) => {
                    let q = if *mutable { "device" } else { "device const" };
                    parts.push(format!("{} {}* a{} [[buffer({})]]", q, msl_elem(elem), p.binding, nbuf));
                    slice_bindings.push((p.binding, (**elem).clone()));
                    nbuf += 1;
                }
                _ => nscalars += 1,
            }
        }
        let mut scalar_idx = 0usize;
        for p in &kernel.params {
            if matches!(p.ty, Ty::Slice(_, _)) {
                continue;
            }
            parts.push(format!("constant ulong& s{} [[buffer({})]]", p.binding, nbuf + scalar_idx));
            scalar_idx += 1;
        }
        let mut sidx = 0usize;
        for p in &kernel.params {
            if matches!(p.ty, Ty::Slice(_, _)) {
                parts.push(format!("constant ulong& l{} [[buffer({})]]", p.binding, nbuf + nscalars + sidx));
                sidx += 1;
            }
        }
        parts.push("uint flux_gid_in [[thread_position_in_grid]]".to_string());
        if scan.uses_local_id {
            parts.push("uint flux_lid_in [[thread_position_in_threadgroup]]".to_string());
        }
        if scan.uses_group_id {
            parts.push("uint flux_tgid_in [[threadgroup_position_in_grid]]".to_string());
        }
        if scan.uses_group_size || (scan.has_barrier && scan.uses_local_id) {
            parts.push("uint flux_tpg_in [[threads_per_threadgroup]]".to_string());
        }
        if scan.uses_lane_id {
            parts.push("uint flux_lane_in [[thread_index_in_simdgroup]]".to_string());
        }
        if scan.uses_subgroup_size || (scan.has_barrier && scan.uses_lane_id) {
            parts.push("uint flux_simd_size_in [[threads_per_simdgroup]]".to_string());
        }
        let _ = writeln!(s, "    {}", parts.join(",\n    "));
        s.push_str(") {\n");
        let shared_bindings: HashMap<BindingId, (Ty, usize)> = scan
            .shared
            .iter()
            .map(|(bid, elem, len)| (*bid, (elem.clone(), *len)))
            .collect();
        let slice_bids: Vec<BindingId> = slice_bindings.iter().map(|(b, _)| *b).collect();
        let requires_uniform_gid_cap = scan.has_barrier && scan.uses_thread_id;
        let narrow_caps = find_narrow_caps(checked, kernel, &slice_bids, requires_uniform_gid_cap);
        if let Some((gid_cap, tgid_cap)) = narrow_caps {
            for p in &kernel.params {
                if let Ty::Slice(elem, mutable) = &p.ty {
                    let q = if *mutable { "device" } else { "device const" };
                    push_line(&mut s, 1, &format!("{} {}* v{} = a{};", q, msl_elem(elem), p.binding, p.binding));
                }
            }
            for (bid, elem, len) in &scan.shared {
                push_line(&mut s, 1, &format!("threadgroup {} v{}[{}];", msl_elem(elem), bid, len));
            }
            let mut checks: Vec<String> = Vec::new();
            for p in &kernel.params {
                match &p.ty {
                    Ty::Slice(_, _) => checks.push(format!("l{} <= {}ULL", p.binding, NARROW_LEN_CAP)),
                    Ty::Usize | Ty::U64 => checks.push(format!("s{} <= {}ULL", p.binding, NARROW_SCALAR_CAP)),
                    _ => {}
                }
            }
            let ulit = |cap: u64| format!("0x{:X}U", cap);
            if scan.uses_thread_id && gid_cap != NARROW_U32_MAX {
                checks.push(format!("flux_gid_in <= {}", ulit(gid_cap)));
            }
            if scan.uses_group_id && tgid_cap != NARROW_U32_MAX {
                checks.push(format!("flux_tgid_in <= {}", ulit(tgid_cap)));
            }
            if scan.has_barrier {
                // Barrier kernels must choose fast/fallback uniformly per
                // threadgroup. Use threadgroup-uniform bounds and derive the
                // local/lane caps from them.
                if scan.uses_local_id || scan.uses_group_size {
                    checks.push(format!("flux_tpg_in <= {}", ulit(NARROW_LID_CAP)));
                }
                if scan.uses_lane_id || scan.uses_subgroup_size {
                    checks.push(format!("flux_simd_size_in <= {}", ulit(NARROW_SIMD_CAP)));
                }
            } else {
                if scan.uses_local_id {
                    checks.push(format!("flux_lid_in <= {}", ulit(NARROW_LID_CAP)));
                }
                if scan.uses_group_size {
                    checks.push(format!("flux_tpg_in <= {}", ulit(NARROW_LID_CAP)));
                }
                if scan.uses_lane_id {
                    checks.push(format!("flux_lane_in <= {}", ulit(NARROW_SIMD_CAP)));
                }
                if scan.uses_subgroup_size {
                    checks.push(format!("flux_simd_size_in <= {}", ulit(NARROW_SIMD_CAP)));
                }
            }
            let cond = if checks.is_empty() { "true".to_string() } else { checks.join(" && ") };
            push_line(&mut s, 1, &format!("if ({}) {{", cond));
            for narrow in [true, false] {
                if !narrow {
                    push_line(&mut s, 1, "} else {");
                }
                emit_builtin_aliases(&mut s, &scan, narrow, 2);
                for p in &kernel.params {
                    match &p.ty {
                        Ty::Slice(elem, mutable) => {
                            let q = if *mutable { "device" } else { "device const" };
                            let _ = (q, elem);
                            if narrow {
                                push_line(&mut s, 2, &format!("const uint vlen_{} = (uint)l{};", p.binding, p.binding));
                            } else {
                                push_line(&mut s, 2, &format!("const ulong vlen_{} = l{};", p.binding, p.binding));
                            }
                        }
                        scalar => {
                            let b = p.binding;
                            let ty_str = if narrow && matches!(scalar, Ty::Usize | Ty::U64) { "uint" } else { msl_ty(scalar) };
                            let expr = scalar_init_expr(scalar, b, narrow);
                            push_line(&mut s, 2, &format!("const {} v{} = {};", ty_str, b, expr));
                        }
                    }
                }
                let mut msl = Msl {
                    p: checked,
                    out: String::new(),
                    prelude: String::new(),
                    tmp: 0,
                    indent: 2,
                    slice_bindings: slice_bindings.clone(),
                    shared_bindings: shared_bindings.clone(),
                    guard_conds: Vec::new(),
                    idx_temps: HashMap::new(),
                    batch_guards: false,
                    known_inbounds: Vec::new(),
                    nonzero_facts: Vec::new(),
                    divmod_cache: Vec::new(),
                    stmt_facts: Vec::new(),
                    stmt_nonzero: Vec::new(),
                    const_lets: HashMap::new(),
                    narrow,
                };
                msl.emit_block(&kernel.body)?;
                s.push_str(&msl.out);
            }
            push_line(&mut s, 1, "}");
        } else {
            emit_builtin_aliases(&mut s, &scan, false, 1);
            for p in &kernel.params {
                match &p.ty {
                    Ty::Slice(elem, mutable) => {
                        let q = if *mutable { "device" } else { "device const" };
                        let _ = writeln!(s, "    {} {}* v{} = a{};", q, msl_elem(elem), p.binding, p.binding);
                        let _ = writeln!(s, "    const ulong vlen_{} = l{};", p.binding, p.binding);
                    }
                    scalar => {
                        let b = p.binding;
                        let expr = scalar_init_expr(scalar, b, false);
                        let _ = writeln!(s, "    const {} v{} = {};", msl_ty(scalar), b, expr);
                    }
                }
            }
            for (bid, elem, len) in &scan.shared {
                let _ = writeln!(s, "    threadgroup {} v{}[{}];", msl_elem(elem), bid, len);
            }
            let mut msl = Msl {
                p: checked,
                out: String::new(),
                prelude: String::new(),
                tmp: 0,
                indent: 1,
                slice_bindings,
                shared_bindings,
                guard_conds: Vec::new(),
                idx_temps: HashMap::new(),
                batch_guards: false,
                known_inbounds: Vec::new(),
                nonzero_facts: Vec::new(),
                divmod_cache: Vec::new(),
                stmt_facts: Vec::new(),
                stmt_nonzero: Vec::new(),
                const_lets: HashMap::new(),
                narrow: false,
            };
            msl.emit_block(&kernel.body)?;
            s.push_str(&msl.out);
        }
        s.push_str("}\n\n");
    }
    Ok(Some(s))
}
