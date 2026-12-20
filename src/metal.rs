use std::fmt::Write as _;

use crate::ast::*;
use crate::consteval::ConstVal;
use crate::diag::CompileError;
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

struct Msl<'a> {
    p: &'a CheckedProgram,
    out: String,
    prelude: String,
    tmp: u32,
    indent: usize,
    slice_bindings: Vec<(BindingId, Ty)>,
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
                self.prelude.clear();
                let val = self.emit_expr(init)?;
                let pre = std::mem::take(&mut self.prelude);
                for l in pre.lines() {
                    self.line(l);
                }
                let q = if *mutable { "" } else { "const " };
                self.line(&format!("{}{} v{} = {};", q, msl_ty(&ty), bid, val));
                Ok(())
            }
            StmtKind::Expr(e) => self.emit_expr_stmt(e),
        }
    }

    fn emit_expr_stmt(&mut self, e: &Expr) -> Result<(), CompileError> {
        match &e.kind {
            ExprKind::Assign { op, lhs, rhs } => {
                self.prelude.clear();
                let l = self.emit_lvalue(lhs)?;
                let r = self.emit_expr(rhs)?;
                let pre = std::mem::take(&mut self.prelude);
                for lline in pre.lines() {
                    self.line(lline);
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
                self.prelude.clear();
                let c = self.emit_expr(cond)?;
                let pre = std::mem::take(&mut self.prelude);
                self.indent += 1;
                for l in pre.lines() {
                    self.line(l);
                }
                self.indent -= 1;
                self.line(&format!("if (!({})) {{ break; }}", c));
                self.emit_block(body)?;
                self.indent -= 1;
                self.line("}");
                Ok(())
            }
            ExprKind::For { start, end, body, .. } => {
                let bid = *self.p.for_binding.get(&e.id).ok_or_else(|| CompileError::new("gpu: missing for binding", e.span))?;
                let ty = self.p.bindings[bid as usize].ty.clone();
                self.prelude.clear();
                let s = self.emit_expr(start)?;
                let s_pre = std::mem::take(&mut self.prelude);
                let en = self.emit_expr(end)?;
                let e_pre = std::mem::take(&mut self.prelude);
                for l in s_pre.lines() {
                    self.line(l);
                }
                let endtmp = self.fresh();
                self.line(&format!("const {} {} = {};", msl_ty(&ty), endtmp, en));
                for l in e_pre.lines() {
                    self.line(l);
                }
                self.line(&format!(
                    "for ({} v{} = {}; v{} < {}; ++v{}) {{",
                    msl_ty(&ty), bid, s, bid, endtmp, bid
                ));
                self.indent += 1;
                self.emit_block(body)?;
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
            _ => {
                self.prelude.clear();
                let val = self.emit_expr(e)?;
                let pre = std::mem::take(&mut self.prelude);
                for l in pre.lines() {
                    self.line(l);
                }
                self.line(&format!("(void)({});", val));
                Ok(())
            }
        }
    }

    fn emit_if_stmt(&mut self, e: &Expr) -> Result<(), CompileError> {
        let ExprKind::If { cond, then_block, else_branch } = &e.kind else { unreachable!() };
        self.prelude.clear();
        let c = self.emit_expr(cond)?;
        let pre = std::mem::take(&mut self.prelude);
        for l in pre.lines() {
            self.line(l);
        }
        self.line(&format!("if ({}) {{", c));
        self.indent += 1;
        self.emit_block(then_block)?;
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
    /// bounds-check guards into `prelude`.
    fn emit_lvalue(&mut self, e: &Expr) -> Result<String, CompileError> {
        match &e.kind {
            ExprKind::Var(_) => {
                let bid = self.bind_of(e).ok_or_else(|| CompileError::new("gpu: assignment target is not a local", e.span))?;
                Ok(format!("v{bid}"))
            }
            ExprKind::Index { base, index } => {
                let (bid, elem) = self.slice_binding(base).ok_or_else(|| CompileError::new("gpu: indexing a non-slice value is not supported", e.span))?;
                let _ = elem;
                let idx = self.emit_expr(index)?;
                let t = self.fresh();
                self.prelude.push_str(&format!("const ulong {} = (ulong)({});\n", t, idx));
                self.prelude.push_str(&format!("if ({} >= vlen_{}) {{ return; }}\n", t, bid));
                Ok(format!("v{bid}[{}]", t))
            }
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
                    BinOp::Shr => {
                        if lty.is_signed_int() { ">>" } else { ">>" }
                    }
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
            ExprKind::Index { base, index } => {
                // Guarded slice indexing. Used for reads; lvalues go through
                // emit_lvalue.
                let (bid, _) = self.slice_binding(base).ok_or_else(|| CompileError::new("gpu: indexing a non-slice value is not supported", e.span))?;
                let idx = self.emit_expr(index)?;
                let t = self.fresh();
                self.prelude.push_str(&format!("const ulong {} = (ulong)({});\n", t, idx));
                self.prelude.push_str(&format!("if ({} >= vlen_{}) {{ return; }}\n", t, bid));
                Ok(format!("v{bid}[{}]", t))
            }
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
                } else {
                    Err(CompileError::new("gpu: unsupported gpu call in kernel", e.span))
                }
            }
            ExprKind::Call { .. } => Err(CompileError::new("function calls are not supported inside gpu functions yet", e.span)),
            ExprKind::If { .. } => Err(CompileError::new("if used as a value is not supported in gpu functions; use it as a statement", e.span)),
            _ => Err(CompileError::new("expression is not supported inside a gpu function yet", e.span)),
        }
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
        let _ = writeln!(s, "kernel void flux_kernel_{}( ", ki);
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
        let _ = writeln!(s, "    {}", parts.join(",\n    "));
        s.push_str(") {\n");
        s.push_str("    const ulong flux_gid = (ulong)flux_gid_in;\n");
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
        let mut msl = Msl { p: checked, out: String::new(), prelude: String::new(), tmp: 0, indent: 1, slice_bindings };
        msl.emit_block(&kernel.body)?;
        s.push_str(&msl.out);
        s.push_str("}\n\n");
    }
    Ok(Some(s))
}
