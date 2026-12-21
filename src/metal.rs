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
}

/// True when the expression subtree contains any slice or threadgroup index.
fn expr_contains_index(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Index { .. } => true,
        ExprKind::Unary { expr, .. } => expr_contains_index(expr),
        ExprKind::Binary { lhs, rhs, .. } => expr_contains_index(lhs) || expr_contains_index(rhs),
        ExprKind::Cast { expr, .. } => expr_contains_index(expr),
        ExprKind::MethodCall { receiver, args, .. } => {
            expr_contains_index(receiver) || args.iter().any(expr_contains_index)
        }
        ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } => args.iter().any(expr_contains_index),
        _ => false,
    }
}

/// True when an index expression itself contains an indexed load. Guard
/// batching is disabled for those statements to preserve evaluation order.
fn expr_has_nested_index(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Index { base, index } => {
            expr_contains_index(index)
                || expr_has_nested_index(index)
                || expr_has_nested_index(base)
        }
        ExprKind::Unary { expr, .. } => expr_has_nested_index(expr),
        ExprKind::Binary { lhs, rhs, .. } => {
            expr_has_nested_index(lhs) || expr_has_nested_index(rhs)
        }
        ExprKind::Cast { expr, .. } => expr_has_nested_index(expr),
        ExprKind::MethodCall { receiver, args, .. } => {
            expr_has_nested_index(receiver) || args.iter().any(expr_has_nested_index)
        }
        ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } => args.iter().any(expr_has_nested_index),
        ExprKind::Assign { lhs, rhs, .. } => {
            expr_has_nested_index(lhs) || expr_has_nested_index(rhs)
        }
        _ => false,
    }
}

impl<'a> Msl<'a> {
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
        let mut s = std::mem::take(&mut self.prelude);
        self.idx_temps.clear();
        self.batch_guards = false;
        s
    }

    fn emit_pre_lines(&mut self, pre: &str) {
        for l in pre.lines() {
            self.line(l);
        }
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
        let t = if self.batch_guards {
            if let Some(existing) = self.idx_temps.get(&idx) {
                existing.clone()
            } else {
                let t = self.fresh();
                self.prelude.push_str(&format!("const ulong {} = (ulong)({});\n", t, idx));
                self.idx_temps.insert(idx.clone(), t.clone());
                t
            }
        } else {
            let t = self.fresh();
            self.prelude.push_str(&format!("const ulong {} = (ulong)({});\n", t, idx));
            t
        };
        let known = self
            .known_inbounds
            .iter()
            .any(|(key, tg)| key == &idx && *tg == target);
        if !known {
            let cond = match &target {
                GuardTarget::Slice(bid) => format!("{} >= vlen_{}", t, bid),
                GuardTarget::Shared(_, len) => format!("{} >= {}ULL", t, len),
            };
            if self.batch_guards {
                if !self.guard_conds.iter().any(|c| c == &cond) {
                    self.guard_conds.push(cond);
                }
            } else {
                self.prelude.push_str(&format!("if ({}) {{ return; }}\n", cond));
            }
        }
        Ok(format!("{}[{}]", base_name, t))
    }

    fn emit_block(&mut self, block: &Block) -> Result<(), CompileError> {
        for stmt in &block.stmts {
            self.emit_stmt(stmt)?;
        }
        if let Some(tail) = &block.tail {
            self.emit_expr_stmt(tail)?;
        }
        Ok(())
    }

    fn emit_stmt(&mut self, stmt: &Stmt) -> Result<(), CompileError> {
        match &stmt.kind {
            StmtKind::Let { mutable, init, .. } => {
                let bid = *self.p.let_binding.get(&stmt.id).ok_or_else(|| CompileError::new("gpu: missing let binding", stmt.span))?;
                let ty = self.p.bindings[bid as usize].ty.clone();
                if matches!(ty, Ty::GpuShared(_)) {
                    // Threadgroup storage is declared at the top of the kernel.
                    return Ok(());
                }
                self.begin_exprs(&[init]);
                let val = self.emit_expr(init)?;
                let pre = self.take_prelude();
                self.emit_pre_lines(&pre);
                let q = if *mutable { "" } else { "const " };
                self.line(&format!("{}{} v{} = {};", q, msl_ty(&ty), bid, val));
                Ok(())
            }
            StmtKind::Expr(e) => self.emit_expr_stmt(e),
        }
    }

    fn emit_expr_stmt(&mut self, e: &Expr) -> Result<(), CompileError> {
        match &e.kind {
            ExprKind::GpuCall { name, .. } if name == "directive" => Ok(()),
            ExprKind::Assign { op, lhs, rhs } => {
                self.begin_exprs(&[lhs, rhs]);
                let l = self.emit_lvalue(lhs)?;
                let r = self.emit_expr(rhs)?;
                let pre = self.take_prelude();
                self.emit_pre_lines(&pre);
                let lty = self.p.expr_ty.get(&lhs.id).cloned().unwrap_or(Ty::I64);
                if matches!(op, AssignOp::DivAssign | AssignOp::RemAssign) && lty.is_int() {
                    let t = self.fresh();
                    self.line(&format!("const {} {} = {};", msl_ty(&lty), t, r));
                    self.line(&format!("if ({} == 0) {{ return; }}", t));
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
                self.line("while (true) {");
                self.indent += 1;
                self.begin_exprs(&[cond]);
                let c = self.emit_expr(cond)?;
                let pre = self.take_prelude();
                self.indent += 1;
                self.emit_pre_lines(&pre);
                self.indent -= 1;
                self.line(&format!("if (!({})) {{ break; }}", c));
                let saved = self.known_inbounds.len();
                if let Some(fact) = self.detect_bound_fact(cond) {
                    self.known_inbounds.push(fact);
                }
                self.emit_block(body)?;
                self.known_inbounds.truncate(saved);
                self.indent -= 1;
                self.line("}");
                Ok(())
            }
            ExprKind::For { start, end, body, .. } => {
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
                let endtmp = self.fresh();
                self.line(&format!("const {} {} = {};", msl_ty(&ty), endtmp, en));
                self.line(&format!(
                    "for ({} v{} = {}; v{} < {}; ++v{}) {{",
                    msl_ty(&ty), bid, s, bid, endtmp, bid
                ));
                self.indent += 1;
                let saved = self.known_inbounds.len();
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
                self.emit_block(body)?;
                self.known_inbounds.truncate(saved);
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
                let pre = self.take_prelude();
                self.emit_pre_lines(&pre);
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
        let ExprKind::If { cond, then_block, else_branch } = &e.kind else { unreachable!() };
        self.begin_exprs(&[cond]);
        let c = self.emit_expr(cond)?;
        let pre = self.take_prelude();
        self.emit_pre_lines(&pre);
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
            match &eb.kind {
                ExprKind::Block(b) => self.emit_block(b)?,
                _ => self.emit_expr_stmt(eb)?,
            }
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
            ExprKind::Int(v, _) => Ok(match ty {
                Ty::I32 => format!("((int){})", *v as i32),
                Ty::I64 => format!("((long){}LL)", *v as i64),
                Ty::U64 | Ty::Usize => format!("((ulong){}ULL)", *v as u64),
                _ => format!("((long){}LL)", *v as i64),
            }),
            ExprKind::Float(v, _) => match ty {
                Ty::F32 => Ok(format!("{:?}f", *v as f32)),
                _ => Ok(format!("{:?}", *v)),
            },
            ExprKind::Bool(b) => Ok(if *b { "true".into() } else { "false".into() }),
            ExprKind::Var(_) => {
                match self.p.var_res.get(&e.id) {
                    Some(VarRes::Local(bid)) => Ok(format!("v{bid}")),
                    Some(VarRes::Const(name)) => {
                        let cv = self.p.const_vals.get(name).cloned().unwrap_or(ConstVal::Int(0));
                        match cv {
                            ConstVal::Int(i) => Ok(match ty {
                                Ty::I32 => format!("((int){})", i as i32),
                                Ty::I64 => format!("((long){}LL)", i as i64),
                                Ty::U64 | Ty::Usize => format!("((ulong){}ULL)", i as u64),
                                _ => format!("((long){}LL)", i as i64),
                            }),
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
                    // Materialising the operands reads memory, so all pending
                    // slice/shared guards for this statement must run first.
                    self.flush_guards();
                    let a = self.fresh();
                    let b = self.fresh();
                    self.prelude.push_str(&format!("const {} {} = {};\n", msl_ty(&lty), a, lv));
                    self.prelude.push_str(&format!("const {} {} = {};\n", msl_ty(&lty), b, rv));
                    self.prelude.push_str(&format!("if ({} == 0) {{ return; }}\n", b));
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
                    Ok(format!("(({})({}))", msl_ty(&ty), v))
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
    uses_local_id: bool,
    uses_group_id: bool,
    uses_group_size: bool,
    uses_lane_id: bool,
    uses_subgroup_size: bool,
}

fn scan_expr(e: &Expr, p: &CheckedProgram, scan: &mut KernelScan) {
    match &e.kind {
        ExprKind::GpuCall { name, args, .. } => {
            match name.as_str() {
                "local_id" => scan.uses_local_id = true,
                "group_id" => scan.uses_group_id = true,
                "group_size" => scan.uses_group_size = true,
                "lane_id" => scan.uses_lane_id = true,
                "subgroup_size" => scan.uses_subgroup_size = true,
                "directive" => return,
                _ => {}
            }
            for a in args {
                scan_expr(a, p, scan);
            }
        }
        ExprKind::If { cond, then_block, else_branch } => {
            scan_expr(cond, p, scan);
            scan_block(then_block, p, scan);
            if let Some(eb) = else_branch {
                scan_expr(eb, p, scan);
            }
        }
        ExprKind::While { cond, body } => {
            scan_expr(cond, p, scan);
            scan_block(body, p, scan);
        }
        ExprKind::For { start, end, body, .. } => {
            scan_expr(start, p, scan);
            scan_expr(end, p, scan);
            scan_block(body, p, scan);
        }
        ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } | ExprKind::Return(Some(expr)) => {
            scan_expr(expr, p, scan)
        }
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Assign { lhs, rhs, .. } => {
            scan_expr(lhs, p, scan);
            scan_expr(rhs, p, scan);
        }
        ExprKind::Index { base, index } => {
            scan_expr(base, p, scan);
            scan_expr(index, p, scan);
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            scan_expr(receiver, p, scan);
            for a in args {
                scan_expr(a, p, scan);
            }
        }
        ExprKind::Block(b) => scan_block(b, p, scan),
        _ => {}
    }
}

fn scan_block(b: &Block, p: &CheckedProgram, scan: &mut KernelScan) {
    for stmt in &b.stmts {
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                if let Some(bid) = p.let_binding.get(&stmt.id) {
                    if let Ty::GpuShared(elem) = &p.bindings[*bid as usize].ty {
                        if let Some(len) = p.shared_binding_lens.get(bid) {
                            if !scan.shared.iter().any(|(b, _, _)| b == bid) {
                                scan.shared.push((*bid, (**elem).clone(), *len));
                            }
                        }
                    }
                }
                scan_expr(init, p, scan);
            }
            StmtKind::Expr(e) => scan_expr(e, p, scan),
        }
    }
    if let Some(tail) = &b.tail {
        scan_expr(tail, p, scan);
    }
}

pub fn generate_msl(checked: &CheckedProgram) -> Result<Option<String>, CompileError> {
    if checked.kernels.is_empty() {
        return Ok(None);
    }
    let mut s = String::new();
    s.push_str("#include <metal_stdlib>\nusing namespace metal;\n\n");
    s.push_str("static inline float flux_slot_f32(ulong v) { return as_type<float>((uint)v); }\n\n");
    for (ki, kernel) in checked.kernels.iter().enumerate() {
        let mut scan = KernelScan::default();
        scan_block(&kernel.body, checked, &mut scan);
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
        if scan.uses_group_size {
            parts.push("uint flux_tpg_in [[threads_per_threadgroup]]".to_string());
        }
        if scan.uses_lane_id {
            parts.push("uint flux_lane_in [[thread_index_in_simdgroup]]".to_string());
        }
        if scan.uses_subgroup_size {
            parts.push("uint flux_simd_size_in [[threads_per_simdgroup]]".to_string());
        }
        let _ = writeln!(s, "    {}", parts.join(",\n    "));
        s.push_str(") {\n");
        s.push_str("    const ulong flux_gid = (ulong)flux_gid_in;\n");
        if scan.uses_local_id {
            s.push_str("    const ulong flux_lid = (ulong)flux_lid_in;\n");
        }
        if scan.uses_group_id {
            s.push_str("    const ulong flux_tgid = (ulong)flux_tgid_in;\n");
        }
        if scan.uses_group_size {
            s.push_str("    const ulong flux_tpg = (ulong)flux_tpg_in;\n");
        }
        if scan.uses_lane_id {
            s.push_str("    const ulong flux_lane = (ulong)flux_lane_in;\n");
        }
        if scan.uses_subgroup_size {
            s.push_str("    const ulong flux_simd_size = (ulong)flux_simd_size_in;\n");
        }
        for p in &kernel.params {
            match &p.ty {
                Ty::Slice(elem, mutable) => {
                    let q = if *mutable { "device" } else { "device const" };
                    let _ = writeln!(s, "    {} {}* v{} = a{};", q, msl_elem(elem), p.binding, p.binding);
                    let _ = writeln!(s, "    const ulong vlen_{} = l{};", p.binding, p.binding);
                }
                scalar => {
                    let b = p.binding;
                    let expr = match scalar {
                        Ty::Bool => format!("(s{} != 0UL)", b),
                        Ty::I32 => format!("((int)(long)s{})", b),
                        Ty::I64 => format!("((long)s{})", b),
                        Ty::U64 | Ty::Usize => format!("((ulong)s{})", b),
                        Ty::F32 => format!("flux_slot_f32(s{})", b),
                        Ty::F64 => format!("flux_slot_f64(s{})", b),
                        _ => format!("s{}", b),
                    };
                    let _ = writeln!(s, "    const {} v{} = {};", msl_ty(scalar), b, expr);
                }
            }
        }
        for (bid, elem, len) in &scan.shared {
            let _ = writeln!(s, "    threadgroup {} v{}[{}];", msl_elem(elem), bid, len);
        }
        let shared_bindings: HashMap<BindingId, (Ty, usize)> = scan
            .shared
            .iter()
            .map(|(bid, elem, len)| (*bid, (elem.clone(), *len)))
            .collect();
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
        };
        msl.emit_block(&kernel.body)?;
        s.push_str(&msl.out);
        s.push_str("}\n\n");
    }
    Ok(Some(s))
}
