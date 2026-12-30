// Included by sema.rs. Contains kernel checking, instantiation and the full
// type checker for expressions and statements.

impl Checker {
    // --------------------------------------------------------------- kernels

    fn check_kernels(&mut self) -> Result<(), CompileError> {
        let decls = self.kernel_decls.clone();
        let empty_env: HashMap<String, Ty> = HashMap::new();
        for decl in decls {
            let index = self.out.kernels.len();
            let mut params = Vec::new();
            let mut scope = HashMap::new();
            for p in &decl.params {
                let ty = match &p.ty.kind {
                    TypeExprKind::Ref(mutable, inner) => match &inner.kind {
                        TypeExprKind::Slice(elem_te) => {
                            let elem = self.resolve_type(elem_te, &empty_env, false)?;
                            if !is_gpu_elem(&elem) {
                                return Err(CompileError::new("GPU slice element type must be f32 or i32 (Metal does not support f64)", p.ty.span));
                            }
                            Ty::Slice(Box::new(elem), *mutable)
                        }
                        _ => return Err(CompileError::new("gpu kernel reference parameters must be slices (&[T] or &mut [T])", p.ty.span)),
                    },
                    _ => {
                        let t = self.resolve_type(&p.ty, &empty_env, false)?;
                        if !is_gpu_scalar(&t) {
                            return Err(CompileError::new("gpu kernel scalar parameters must be bool, i32, i64, u64, usize, or f32", p.ty.span));
                        }
                        t
                    }
                };
                let bid = self.alloc_binding(&p.name, ty.clone(), false, true, p.span);
                if scope.insert(p.name.clone(), bid).is_some() {
                    return Err(CompileError::new(format!("duplicate kernel parameter '{}'", p.name), p.span));
                }
                params.push(KernelParam { name: p.name.clone(), ty, binding: bid });
            }
            if let Some(r) = &decl.ret {
                let rt = self.resolve_type(r, &empty_env, false)?;
                if rt != Ty::Unit {
                    return Err(CompileError::new("gpu functions cannot return values", r.span));
                }
            }
            self.kernel_directives.clear();
            let mut ctx = FnCtx {
                scopes: vec![scope],
                ret: Ty::Unit,
                ret_known: true,
                inferred_ret: None,
                in_closure: false,
                unsafe_depth: 0,
                loop_depth: 0,
                in_kernel: true,
                type_env: HashMap::new(),
                module_path: Vec::new(),
            };
            let body_ty = self.check_block(&decl.body, Some(&Ty::Unit), &mut ctx)?;
            if !matches!(body_ty, Ty::Unit | Ty::Never) {
                return Err(CompileError::new(format!("gpu function '{}' must return unit", decl.name), decl.span));
            }
            let mut shared_bytes = 0u64;
            self.check_kernel_shared_total(&decl.body, &mut shared_bytes)?;
            let directives = std::mem::take(&mut self.kernel_directives);
            self.out.kernels_in_order.push(index);
            self.out.kernel_by_name.insert(decl.name.clone(), index);
            self.out.kernels.push(KernelInfo {
                name: decl.name.clone(),
                index,
                params,
                body: decl.body.clone(),
                directives,
                span: decl.span,
            });
        }
        Ok(())
    }

    fn check_kernel_shared_total(&self, block: &Block, total: &mut u64) -> Result<(), CompileError> {
        for stmt in &block.stmts {
            if let StmtKind::Let { .. } = &stmt.kind {
                if let Some(bid) = self.out.let_binding.get(&stmt.id) {
                    if let Ty::GpuShared(elem) = &self.out.bindings[*bid as usize].ty {
                        if let Some(len) = self.out.shared_binding_lens.get(bid) {
                            let elem_size = match elem.as_ref() { Ty::F32 | Ty::I32 => 4u64, _ => 4u64 };
                            let bytes = *len as u64 * elem_size;
                            if *total + bytes > 32768 {
                                return Err(CompileError::new("total threadgroup storage per kernel exceeds the 32768-byte device limit", stmt.span));
                            }
                            *total += bytes;
                        }
                    }
                }
            }
            match &stmt.kind {
                StmtKind::Let { init, .. } => self.check_kernel_shared_expr(init, total)?,
                StmtKind::Expr(e) => self.check_kernel_shared_expr(e, total)?,
            }
        }
        if let Some(tail) = &block.tail {
            self.check_kernel_shared_expr(tail, total)?;
        }
        Ok(())
    }

    fn check_kernel_shared_expr(&self, e: &Expr, total: &mut u64) -> Result<(), CompileError> {
        match &e.kind {
            ExprKind::If { cond, then_block, else_branch } => {
                self.check_kernel_shared_expr(cond, total)?;
                self.check_kernel_shared_total(then_block, total)?;
                if let Some(eb) = else_branch {
                    self.check_kernel_shared_expr(eb, total)?;
                }
            }
            ExprKind::While { cond, body } => {
                self.check_kernel_shared_expr(cond, total)?;
                self.check_kernel_shared_total(body, total)?;
            }
            ExprKind::For { start, end, body, .. } => {
                self.check_kernel_shared_expr(start, total)?;
                self.check_kernel_shared_expr(end, total)?;
                self.check_kernel_shared_total(body, total)?;
            }
            ExprKind::Block(b) => self.check_kernel_shared_total(b, total)?,
            _ => {}
        }
        Ok(())
    }

    // ----------------------------------------------------------- instantiation

    fn register_toplevel(&mut self) -> Result<(), CompileError> {
        let n = self.fn_templates.len();
        let env: HashMap<String, Ty> = HashMap::new();
        for idx in 0..n {
            let is_extern = self.fn_templates[idx].is_extern;
            let is_method = self.fn_templates[idx].is_method;
            let decl = self.fn_templates[idx].decl.clone();
            if !is_method && (is_extern || decl.type_params.is_empty()) {
                self.instantiate(idx, &env)?;
            }
        }
        Ok(())
    }

    fn instance_symbol(&self, decl: &FnDecl, is_extern: bool, env: &HashMap<String, Ty>) -> Result<String, CompileError> {
        if is_extern {
            return Ok(decl.name.clone());
        }
        if decl.name == "main" {
            if !decl.type_params.is_empty() {
                return Err(CompileError::new("'main' cannot be generic", decl.span));
            }
            return Ok("main".to_string());
        }
        let mut s = format!("flux_{}", decl.name);
        if !decl.type_params.is_empty() {
            let mut parts = Vec::new();
            for tp in &decl.type_params {
                let t = env.get(tp).ok_or_else(|| CompileError::new(format!("cannot infer type parameter '{tp}'; use turbofish"), decl.span))?;
                parts.push(mangle_ty(t));
            }
            s.push_str("__");
            s.push_str(&parts.join("_"));
        }
        Ok(s)
    }

    fn is_extern_abi(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::Unit | Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64 | Ty::Ptr(_, _)
        )
    }

    fn instantiate(&mut self, tidx: usize, env: &HashMap<String, Ty>) -> Result<usize, CompileError> {
        let tmpl = &self.fn_templates[tidx];
        let decl = tmpl.decl.clone();
        let is_extern = tmpl.is_extern;
        let is_generic = !decl.type_params.is_empty();
        let symbol = self.instance_symbol(&decl, is_extern, env)?;
        if let Some(&existing_idx) = self.out.fn_by_name.get(&symbol) {
            let ex = &self.out.functions[existing_idx];
            if ex.orig_name == decl.name && ex.is_generic == is_generic {
                return Ok(existing_idx);
            }
            return Err(CompileError::new(format!("generated function symbol '{symbol}' collides with another function"), decl.span));
        }
        let mut params = Vec::new();
        let mut param_bindings = Vec::new();
        let mut scope_names = HashSet::new();
        for p in &decl.params {
            if !scope_names.insert(p.name.clone()) {
                return Err(CompileError::new(format!("duplicate parameter '{}'", p.name), p.span));
            }
            let ty = self.resolve_type(&p.ty, env, false)?;
            if ty == Ty::Unit {
                return Err(CompileError::new("unit-typed parameters are not supported; remove the parameter", p.ty.span));
            }
            if ty == Ty::Never {
                return Err(CompileError::new("never type cannot be used as a parameter type", p.ty.span));
            }
            if !matches!(ty, Ty::Ref(_, _)) && ty.contains_ref_type() {
                return Err(CompileError::new("parameters cannot contain references inside another type in this version of FLUX", p.ty.span));
            }
            if is_extern && !Self::is_extern_abi(&ty) {
                return Err(CompileError::new(
                    format!("extern \"C\" functions support only scalar, pointer, and unit types (got {})", display_ty(&ty)),
                    p.ty.span,
                ));
            }
            let bid = self.alloc_binding(&p.name, ty.clone(), false, true, p.span);
            params.push((p.name.clone(), ty));
            param_bindings.push(bid);
        }
        let ret = match &decl.ret {
            Some(r) => self.resolve_type(r, env, false)?,
            None => Ty::Unit,
        };
        if ret.contains_ref_type() {
            return Err(CompileError::new("functions cannot return references in this version of FLUX; return an owned value or use unsafe raw pointers", decl.span));
        }
        if ret == Ty::Never {
            return Err(CompileError::new("the never type is only allowed for builtin exit", decl.span));
        }
        if decl.is_async {
            if is_extern {
                return Err(CompileError::new("extern functions cannot be async", decl.span));
            }
            let display_name = module_qualified_name(&decl.name, &decl.module_path);
            for ((pname, pty), p) in params.iter().zip(decl.params.iter()) {
                if !is_task_value_ty(pty, &self.out.structs, &self.out.enums) {
                    return Err(CompileError::new(
                        format!("async function '{}' parameter '{}' must be an owned value (got {})", display_name, pname, display_ty_with(pty, &self.out.structs, &self.out.enums)),
                        p.span,
                    ));
                }
            }
            if ret != Ty::Unit && !is_task_value_ty(&ret, &self.out.structs, &self.out.enums) {
                return Err(CompileError::new(
                    format!("async function '{}' must return an owned value or unit (got {})", display_name, display_ty_with(&ret, &self.out.structs, &self.out.enums)),
                    decl.span,
                ));
            }
        }
        if is_extern && !Self::is_extern_abi(&ret) {
            return Err(CompileError::new(
                format!("extern \"C\" functions support only scalar, pointer, and unit return types (got {})", display_ty(&ret)),
                decl.span,
            ));
        }
        if decl.name == "main" {
            if is_extern || is_generic || decl.is_async {
                return Err(CompileError::new("'main' must be a normal, non-generic function", decl.span));
            }
            if !params.is_empty() || ret != Ty::I32 {
                return Err(CompileError::new("'main' must have the signature fn main() -> i32", decl.span));
            }
        }
        let body_opt = if is_extern {
            None
        } else {
            let mut b = decl.body.clone();
            self.renumber_block(&mut b);
            Some(b)
        };
        let idx = self.out.functions.len();
        self.out.functions.push(FnInstance {
            name: symbol.clone(),
            orig_name: decl.name.clone(),
            is_async: decl.is_async,
            module_path: decl.module_path.clone(),
            is_generic,
            is_extern,
            params,
            param_bindings,
            ret,
            body: body_opt,
            type_env: env.clone(),
            span: decl.span,
        });
        self.out.fn_by_name.insert(symbol, idx);
        if !is_extern {
            self.pending.push(idx);
        }
        Ok(idx)
    }

    fn renumber_block(&mut self, b: &mut Block) {
        for s in &mut b.stmts {
            s.id = self.next_node;
            self.next_node += 1;
            match &mut s.kind {
                StmtKind::Let { init, .. } => self.renumber_expr(init),
                StmtKind::Expr(e) => self.renumber_expr(e),
            }
        }
        if let Some(t) = &mut b.tail {
            self.renumber_expr(t);
        }
    }

    fn renumber_expr(&mut self, e: &mut Expr) {
        e.id = self.next_node;
        self.next_node += 1;
        match &mut e.kind {
            ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::Var(_)
            | ExprKind::Break | ExprKind::Continue => {}
            ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } | ExprKind::Field { base: expr, .. }
            | ExprKind::Spawn(expr) | ExprKind::Try(expr) => self.renumber_expr(expr),
            ExprKind::CallValue { callee, args } => {
                self.renumber_expr(callee);
                for a in args { self.renumber_expr(a); }
            }
            ExprKind::Closure { body, .. } => self.renumber_block(body),
            ExprKind::Binary { lhs, rhs, .. } | ExprKind::Assign { lhs, rhs, .. }
            | ExprKind::Index { base: lhs, index: rhs } | ExprKind::ArrayRepeat(lhs, rhs) => {
                self.renumber_expr(lhs);
                self.renumber_expr(rhs);
            }
            ExprKind::Call { args, .. } | ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } | ExprKind::ArrayLit(args)
            | ExprKind::EnumTupleLit { args, .. } => {
                for a in args { self.renumber_expr(a); }
            }
            ExprKind::EnumPath { .. } => {}
            ExprKind::MethodCall { receiver, args, .. } => {
                self.renumber_expr(receiver);
                for a in args { self.renumber_expr(a); }
            }
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                for (_, v) in fields { self.renumber_expr(v); }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.renumber_expr(scrutinee);
                for arm in arms {
                    if let Some(g) = &mut arm.guard { self.renumber_expr(g); }
                    self.renumber_expr(&mut arm.body);
                }
            }
            ExprKind::Block(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => self.renumber_block(b),
            ExprKind::While { cond, body } => {
                self.renumber_expr(cond);
                self.renumber_block(body);
            }
            ExprKind::If { cond, then_block, else_branch } => {
                self.renumber_expr(cond);
                self.renumber_block(then_block);
                if let Some(eb) = else_branch { self.renumber_expr(eb); }
            }
            ExprKind::For { start, end, body, .. } => {
                self.renumber_expr(start);
                self.renumber_expr(end);
                self.renumber_block(body);
            }
            ExprKind::Return(v) => { if let Some(v) = v { self.renumber_expr(v); } }
        }
    }

    fn check_pending(&mut self) -> Result<(), CompileError> {
        while self.checked_cursor < self.pending.len() {
            let idx = self.pending[self.checked_cursor];
            self.checked_cursor += 1;
            self.check_fn_instance(idx)?;
        }
        Ok(())
    }

    fn ensure_main(&self) -> Result<(), CompileError> {
        let found = self
            .out
            .fn_by_name
            .get("main")
            .map(|&i| &self.out.functions[i])
            .filter(|f| f.orig_name == "main" && !f.is_extern);
        match found {
            Some(f) if f.params.is_empty() && f.ret == Ty::I32 => Ok(()),
            _ => Err(CompileError::new("program has no valid 'fn main() -> i32'", Span::new(1, 1))),
        }
    }

    fn check_fn_instance(&mut self, idx: usize) -> Result<(), CompileError> {
        let inst = self.out.functions[idx].clone();
        let Some(body) = inst.body.clone() else { return Ok(()) };
        let mut scope = HashMap::new();
        for ((name, _ty), bid) in inst.params.iter().zip(inst.param_bindings.iter()) {
            scope.insert(name.clone(), *bid);
        }
        let mut ctx = FnCtx {
            scopes: vec![scope],
            ret: inst.ret.clone(),
            ret_known: true,
            inferred_ret: None,
            in_closure: false,
            unsafe_depth: 0,
            loop_depth: 0,
            in_kernel: false,
            type_env: inst.type_env.clone(),
            module_path: inst.module_path.clone(),
        };
        let ty = self.check_block(&body, Some(&inst.ret), &mut ctx)?;
        if !self.types_match(&ty, &inst.ret) {
            return Err(CompileError::new(
                format!(
                    "function '{}' returns {} but its body has type {}",
                    inst.orig_name,
                    display_ty(&inst.ret),
                    display_ty(&ty)
                ),
                inst.span,
            ));
        }
        self.check_returned_closure_escape(&body)?;
        Ok(())
    }

    // ------------------------------------------------------------ statements

    fn check_block(&mut self, block: &Block, expected: Option<&Ty>, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        ctx.push_scope();
        let mut last = Ty::Unit;
        for stmt in &block.stmts {
            last = self.check_stmt(stmt, ctx)?;
        }
        let ty = if let Some(tail) = &block.tail {
            self.check_expr(tail, expected, false, ctx)?
        } else if last == Ty::Never {
            Ty::Never
        } else {
            Ty::Unit
        };
        ctx.pop_scope();
        Ok(ty)
    }

    fn check_stmt(&mut self, stmt: &Stmt, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        match &stmt.kind {
            StmtKind::Let { name, mutable, ty, init } => {
                let ann = match ty {
                    Some(te) => Some(self.resolve_type(te, &ctx.type_env, false)?),
                    None => None,
                };
                if ann.as_ref() == Some(&Ty::Unit) {
                    return Err(CompileError::new(
                        format!("cannot bind unit value to '{name}'"),
                        stmt.span,
                    ));
                }
                let init_ty = self.check_expr(init, ann.as_ref(), true, ctx)?;
                let final_ty = if let Some(a) = &ann {
                    if !self.types_match(&init_ty, a) {
                        return Err(CompileError::new(
                            format!("cannot initialize '{}' of type {} with value of type {}", name, display_ty(a), display_ty(&init_ty)),
                            init.span,
                        ));
                    }
                    a.clone()
                } else {
                    if init_ty == Ty::Never {
                        return Err(CompileError::new(format!("cannot infer the type of '{name}' from a never-returning expression; add a type annotation"), init.span));
                    }
                    if init_ty == Ty::Unit {
                        return Err(CompileError::new(format!("cannot bind unit value to '{name}'"), init.span));
                    }
                    init_ty.clone()
                };
                if ctx.in_kernel && !is_kernel_local_ty(&final_ty) {
                    return Err(CompileError::new(format!("gpu kernel local variables must have scalar types or threadgroup storage (got {})", display_ty(&final_ty)), stmt.span));
                }
                let shared_len = if let Ty::GpuShared(_) = &final_ty {
                    if !ctx.in_kernel {
                        return Err(CompileError::new("gpu.threadgroup storage is only available inside gpu functions", init.span));
                    }
                    let Some(len) = self.out.gpu_shared_lens.get(&init.id).copied() else {
                        return Err(CompileError::new("threadgroup storage must be initialized with gpu.threadgroup::<T>(len)", init.span));
                    };
                    Some(len)
                } else {
                    None
                };
                if matches!(final_ty, Ty::Task(_)) && ctx.unsafe_depth > 0 {
                    // allowed; no special rule
                }
                let bind_mut = *mutable && !matches!(final_ty, Ty::GpuShared(_));
                let risky_callable = self.risky_callable_expr(init);
                let bid = self.alloc_binding(name, final_ty, bind_mut, false, stmt.span);
                self.out.bindings[bid as usize].callable_borrow_risky = risky_callable;
                if let Some(len) = shared_len {
                    self.out.shared_binding_lens.insert(bid, len);
                }
                ctx.scopes.last_mut().unwrap().insert(name.clone(), bid);
                self.out.let_binding.insert(stmt.id, bid);
                Ok(Ty::Unit)
            }
            StmtKind::Expr(e) => self.check_expr(e, None, false, ctx),
        }
    }

    // ----------------------------------------------------------- expressions

    fn check_expr(&mut self, e: &Expr, expected: Option<&Ty>, allow_borrow: bool, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let span = e.span;
        if ctx.in_kernel {
            match &e.kind {
                ExprKind::Str(_) | ExprKind::StructLit { .. } | ExprKind::ArrayLit(_) | ExprKind::ArrayRepeat(_, _)
                | ExprKind::Field { .. } | ExprKind::Loop { .. } | ExprKind::Unsafe(_) | ExprKind::Spawn(_)
                | ExprKind::Try(_)
                | ExprKind::Block(_) | ExprKind::EnumPath { .. } | ExprKind::EnumTupleLit { .. }
                | ExprKind::EnumNamedLit { .. } | ExprKind::Match { .. } | ExprKind::Closure { .. }
                | ExprKind::CallValue { .. } => {
                    return Err(CompileError::new("this expression is not supported inside a gpu function yet", span));
                }
                ExprKind::Unary { op: UnOp::Borrow | UnOp::BorrowMut, .. } => {
                    return Err(CompileError::new("references and borrowing are not supported inside gpu functions", span));
                }
                _ => {}
            }
        }
        if let (Some(Ty::Fn(eps, _)), ExprKind::Var(name)) = (expected, &e.kind) {
            if let Some(bid) = ctx.lookup(name) {
                if let Ty::Closure(cid) = self.out.bindings[bid as usize].ty.clone() {
                    if !self.out.closures[cid as usize].finalized
                        && self.out.closures[cid as usize].ast_params.len() == eps.len()
                    {
                        let ptys = eps.clone();
                        self.finalize_closure(cid, &ptys)?;
                    }
                    let info = &self.out.closures[cid as usize];
                    if info.finalized {
                        if info.once {
                            return Err(CompileError::new(
                                "cannot use a closure that moves a captured value as a plain function value; call it only once directly or capture a Copy value",
                                span,
                            ));
                        }
                        if info.needs_mut {
                            return Err(CompileError::new(
                                "cannot use a closure that mutates captured variables as a plain function value; call it through a 'let mut' closure binding",
                                span,
                            ));
                        }
                    }
                }
            }
        }
        let ty: Ty = match &e.kind {
            ExprKind::Int(v, suffix) => {
                let t = if let Some(s) = suffix {
                    parse_int_type(s).ok_or_else(|| CompileError::new(format!("unknown integer suffix '{s}'"), span))?
                } else if let Some(ex) = expected {
                    if ex.is_int() { ex.clone() } else { return Err(CompileError::new(format!("integer literal does not match expected type {}", display_ty(ex)), span)); }
                } else {
                    Ty::I64
                };
                check_int_range(*v, &t, span)?;
                t
            }
            ExprKind::Float(v, suffix) => {
                let t = if let Some(s) = suffix {
                    match s.as_str() {
                        "f32" => Ty::F32,
                        "f64" => Ty::F64,
                        _ => return Err(CompileError::new(format!("unknown float suffix '{s}'"), span)),
                    }
                } else if let Some(ex) = expected {
                    if ex.is_float() { ex.clone() } else { return Err(CompileError::new(format!("float literal does not match expected type {}", display_ty(ex)), span)); }
                } else {
                    Ty::F64
                };
                if t == Ty::F32 && v.is_finite() && v.abs() > f32::MAX as f64 {
                    return Err(CompileError::new("float literal is out of range for f32", span));
                }
                t
            }
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Str(_) => Ty::Str,
            ExprKind::Var(name) => {
                if name == "gpu" {
                    return Err(CompileError::new("'gpu' is a namespace; use gpu.alloc, gpu.launch, or gpu.sync", span));
                }
                if name == "sched" {
                    return Err(CompileError::new("'sched' is a namespace; use sched.add_f32, sched.set_mode, or sched.available", span));
                }
                if let Some(bid) = ctx.lookup(name) {
                    self.out.var_res.insert(e.id, VarRes::Local(bid));
                    self.out.bindings[bid as usize].ty.clone()
                } else if let Some(cty) = self.out.const_types.get(name) {
                    self.out.var_res.insert(e.id, VarRes::Const(name.clone()));
                    cty.clone()
                } else {
                    return Err(CompileError::new(format!("unknown variable '{name}'"), span));
                }
            }
            ExprKind::Unary { op, expr: inner } => match op {
                UnOp::Neg => {
                    let t = self.check_expr(inner, expected, false, ctx)?;
                    if !(t.is_signed_int() || t.is_float()) {
                        return Err(CompileError::new(format!("cannot negate value of type {}", display_ty(&t)), span));
                    }
                    t
                }
                UnOp::Not => {
                    let t = self.check_expr(inner, expected, false, ctx)?;
                    if !(t == Ty::Bool || t.is_int()) {
                        return Err(CompileError::new(format!("'!' requires a bool or integer, found {}", display_ty(&t)), span));
                    }
                    t
                }
                UnOp::Borrow | UnOp::BorrowMut => {
                    if !allow_borrow {
                        return Err(CompileError::new("a borrow can only be used directly in a let initializer, a call argument, or a cast to a raw pointer", span));
                    }
                    if !matches!(inner.kind, ExprKind::Var(_) | ExprKind::Field { .. } | ExprKind::Index { .. }) {
                        return Err(CompileError::new("borrowing is only allowed on a variable, field, or indexed place", inner.span));
                    }
                    let inner_ty = self.check_expr(inner, None, false, ctx)?;
                    if matches!(self.out.var_res.get(&inner.id), Some(VarRes::Const(_))) {
                        return Err(CompileError::new("cannot borrow a constant", inner.span));
                    }
                    if matches!(inner_ty, Ty::Ref(_, _) | Ty::Ptr(_, _) | Ty::Slice(_, _)) {
                        return Err(CompileError::new("cannot borrow a reference, pointer, or slice; pass it directly or create a raw pointer with 'as'", inner.span));
                    }
                    let mutable = *op == UnOp::BorrowMut;
                    let rt = Ty::Ref(Box::new(inner_ty), mutable);
                    if let Some(ex) = expected {
                        if !self.types_match(&rt, ex) {
                            return Err(CompileError::new(format!("borrow has type {} but expected {}", display_ty(&rt), display_ty(ex)), span));
                        }
                    }
                    rt
                }
            },
            ExprKind::Binary { op, lhs, rhs } => self.check_binary(*op, lhs, rhs, span, ctx)?,
            ExprKind::Assign { op, lhs, rhs } => {
                if !matches!(lhs.kind, ExprKind::Var(_) | ExprKind::Field { .. } | ExprKind::Index { .. }) {
                    return Err(CompileError::new("invalid assignment target; expected a variable, field, or indexed place", lhs.span));
                }
                let lty = self.check_expr(lhs, None, false, ctx)?;
                if ctx.in_kernel {
                    if !self.kernel_place_is_mutable(lhs, ctx)? {
                        return Err(CompileError::new("cannot assign to an immutable gpu local or shared slice element", lhs.span));
                    }
                    if !matches!(lhs.kind, ExprKind::Var(_) | ExprKind::Index { .. }) {
                        return Err(CompileError::new("unsupported assignment target in gpu function", lhs.span));
                    }
                }
                if matches!(lty, Ty::Ref(_, _) | Ty::Slice(_, _)) {
                    return Err(CompileError::new("cannot assign to a reference or slice binding", lhs.span));
                }
                self.check_compound_assign(*op, &lty, rhs, span, ctx)?;
                let rty = self.check_expr(rhs, Some(&lty), false, ctx)?;
                if !self.types_match(&rty, &lty) {
                    return Err(CompileError::new(format!("cannot assign value of type {} to place of type {}", display_ty(&rty), display_ty(&lty)), rhs.span));
                }
                Ty::Unit
            }
            ExprKind::Cast { expr: inner, ty: target_te } => {
                let target = self.resolve_type(target_te, &ctx.type_env, false)?;
                let allow = matches!(target, Ty::Ptr(_, _));
                let src = self.check_expr(inner, None, allow, ctx)?;
                self.check_cast(&src, &target, span)?;
                target
            }
            ExprKind::Call { name, type_args, args } => self.check_call(e, name, type_args, args, expected, ctx)?,
            ExprKind::CallValue { callee, args } => self.check_call_value(e, callee, args, ctx)?,
            ExprKind::Closure { is_move, params, ret, body } => {
                self.check_closure_expr(e, *is_move, params, ret.as_ref(), body, expected, ctx)?
            }
            ExprKind::MethodCall { receiver, name, type_args, args } => {
                self.check_method_call(e, receiver, name, type_args, args, ctx)?
            }
            ExprKind::GpuCall { name, type_args, args } => self.check_gpu_call(e, name, type_args, args, expected, ctx)?,
            ExprKind::SchedCall { name, type_args, args } => self.check_sched_call(e, name, type_args, args, ctx)?,
            ExprKind::Field { base, name } => {
                let base_ty = self.check_expr(base, None, false, ctx)?;
                let mut peeled = base_ty.clone();
                while let Ty::Ref(inner, _) = peeled {
                    peeled = *inner;
                }
                let Ty::Struct(sid) = peeled else {
                    return Err(CompileError::new(format!("field access on type {}; only structs have fields", display_ty(&base_ty)), span));
                };
                let (fidx, fty, field_pub, owner_path, owner_name) = {
                    let inst = &self.out.structs[sid as usize];
                    let Some((fidx, (_, fty))) = inst.fields.iter().enumerate().find(|(_, (n, _))| n == name) else {
                        return Err(CompileError::new(format!("struct '{}' has no field '{name}'", inst.name), span));
                    };
                    let owner_name = module_qualified_name(&self.struct_templates[inst.template].name, &inst.module_path);
                    (fidx, fty.clone(), inst.field_pub[fidx], inst.module_path.clone(), owner_name)
                };
                if !field_pub && !ctx.module_path.starts_with(&owner_path) {
                    return Err(CompileError::new(format!("field '{name}' of struct '{owner_name}' is private"), span));
                }
                self.out.field_index.insert(e.id, fidx);
                fty
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.check_expr(base, None, false, ctx)?;
                let mut peeled = base_ty.clone();
                while let Ty::Ref(inner, _) = peeled {
                    peeled = *inner;
                }
                let elem = match &peeled {
                    Ty::Vec(elem) => (**elem).clone(),
                    Ty::Array(elem, _) => (**elem).clone(),
                    Ty::Slice(elem, _) => {
                        if !ctx.in_kernel {
                            return Err(CompileError::new("slices can only be indexed inside gpu functions", span));
                        }
                        (**elem).clone()
                    }
                    Ty::GpuShared(elem) => {
                        if !ctx.in_kernel {
                            return Err(CompileError::new("threadgroup storage can only be indexed inside gpu functions", span));
                        }
                        (**elem).clone()
                    }
                    _ => return Err(CompileError::new(format!("cannot index value of type {}", display_ty(&base_ty)), span)),
                };
                let ity = self.check_expr(index, None, false, ctx)?;
                if !ity.is_int() {
                    return Err(CompileError::new(format!("index must be an integer, found {}", display_ty(&ity)), span));
                }
                elem
            }
            ExprKind::StructLit { name, type_args, fields } => {
                let self_sid = if name == "Self" {
                    match ctx.type_env.get("Self").cloned() {
                        Some(Ty::Struct(id)) => Some(id),
                        Some(_) => return Err(CompileError::new("'Self' is not a struct in this context", span)),
                        None => return Err(CompileError::new("'Self' is only available inside an impl or trait definition", span)),
                    }
                } else {
                    None
                };
                let tidx = if let Some(sid0) = self_sid {
                    if !type_args.is_empty() {
                        return Err(CompileError::new("'Self' does not take type arguments", span));
                    }
                    self.out.structs[sid0 as usize].template
                } else if let Some(&tidx) = self.struct_by_name.get(name) {
                    tidx
                } else {
                    return Err(CompileError::new(format!("unknown struct '{name}'"), span));
                };
                let tmpl = self.struct_templates[tidx].clone();
                let sid: u32 = if let Some(sid0) = self_sid {
                    sid0
                } else if !type_args.is_empty() {
                    let targs = self.resolve_type_args(type_args, ctx)?;
                    let id = self.instantiate_struct(tidx, targs, span)?;
                    if let Some(Ty::Struct(expected_id)) = expected {
                        if *expected_id != id {
                            return Err(CompileError::new("struct literal type does not match expected struct type", span));
                        }
                    }
                    id
                } else if let Some(Ty::Struct(expected_id)) = expected {
                    let ei = &self.out.structs[*expected_id as usize];
                    if ei.template != tidx {
                        return Err(CompileError::new(format!("expected struct '{}' but found literal for '{}'", ei.name, tmpl.name), span));
                    }
                    *expected_id
                } else if tmpl.type_params.is_empty() {
                    self.instantiate_struct(tidx, vec![], span)?
                } else {
                    return Err(CompileError::new(format!("struct '{}' needs type arguments; add a turbofish like {}::<...> or a type annotation", name, name), span));
                };
                let inst = self.out.structs[sid as usize].clone();
                let owner_display = module_qualified_name(&self.struct_templates[inst.template].name, &inst.module_path);
                let mut seen = HashSet::new();
                for (fname, fexpr) in fields {
                    if !seen.insert(fname.clone()) {
                        return Err(CompileError::new(format!("field '{fname}' is initialized more than once"), fexpr.span));
                    }
                    let Some((fidx, (_, fty))) = inst.fields.iter().enumerate().find(|(_, (n, _))| n == fname) else {
                        return Err(CompileError::new(format!("struct '{}' has no field '{fname}'", inst.name), fexpr.span));
                    };
                    if !inst.field_pub[fidx] && !ctx.module_path.starts_with(&inst.module_path) {
                        return Err(CompileError::new(format!("field '{fname}' of struct '{owner_display}' is private"), fexpr.span));
                    }
                    let aty = self.check_expr(fexpr, Some(fty), false, ctx)?;
                    if !self.types_match(&aty, fty) {
                        return Err(CompileError::new(format!("field '{fname}' expects {} but got {}", display_ty(fty), display_ty(&aty)), fexpr.span));
                    }
                }
                if seen.len() != inst.fields.len() {
                    if !ctx.module_path.starts_with(&inst.module_path) {
                        for (fidx, (fname, _)) in inst.fields.iter().enumerate() {
                            if !seen.contains(fname) && !inst.field_pub[fidx] {
                                return Err(CompileError::new(format!("field '{fname}' of struct '{owner_display}' is private"), span));
                            }
                        }
                    }
                    for (fname, _) in &inst.fields {
                        if !seen.contains(fname) {
                            return Err(CompileError::new(format!("missing field '{fname}' in literal for '{}'", inst.name), span));
                        }
                    }
                }
                self.out.struct_lit_ty.insert(e.id, sid);
                Ty::Struct(sid)
            }
            ExprKind::EnumPath { enum_name, type_args, variant } => {
                if enum_name == "Self" && matches!(ctx.type_env.get("Self"), Some(Ty::Enum(_))) {
                    let Some(Ty::Enum(eid)) = ctx.type_env.get("Self").cloned() else { unreachable!() };
                    if !type_args.is_empty() {
                        return Err(CompileError::new("'Self' does not take type arguments", span));
                    }
                    let inst = self.out.enums[eid as usize].clone();
                    if let Some(v) = inst.variants.iter().find(|v| v.name == *variant) {
                        if v.shape != VariantShape::Unit {
                            return Err(CompileError::new(format!("variant '{}::{}' expects payload values", inst.name, variant), span));
                        }
                        Ty::Enum(eid)
                    } else if let Some(ret) = self.try_check_associated_call(e, enum_name, type_args, variant, &[], expected, ctx, span)? {
                        ret
                    } else {
                        return Err(CompileError::new(format!("enum '{}' has no variant '{}'", inst.name, variant), span));
                    }
                } else if let Some(&tidx) = self.enum_by_name.get(enum_name) {
                    let tmpl = self.enum_templates[tidx].clone();
                    if tmpl.variants.iter().any(|v| v.name == *variant) {
                        let eid = self.resolve_enum_for_expr(enum_name, type_args, expected, ctx, span)?;
                        let inst = self.out.enums[eid as usize].clone();
                        let v = inst.variants.iter().find(|v| v.name == *variant).unwrap();
                        if v.shape != VariantShape::Unit {
                            return Err(CompileError::new(format!("variant '{}::{}' expects payload values", inst.name, variant), span));
                        }
                        Ty::Enum(eid)
                    } else if let Some(ret) = self.try_check_associated_call(e, enum_name, type_args, variant, &[], expected, ctx, span)? {
                        ret
                    } else {
                        return Err(CompileError::new(format!("enum '{}' has no variant '{}'", tmpl.name, variant), span));
                    }
                } else if let Some(ret) = self.try_check_associated_call(e, enum_name, type_args, variant, &[], expected, ctx, span)? {
                    ret
                } else if self.struct_by_name.contains_key(enum_name) || is_primitive_type_name(enum_name) {
                    return Err(CompileError::new(format!("type '{enum_name}' has no associated function '{variant}'"), span));
                } else {
                    return Err(CompileError::new(format!("unknown enum or type '{enum_name}'"), span));
                }
            }
            ExprKind::EnumTupleLit { enum_name, type_args, variant, args } => {
                if enum_name == "Self" && matches!(ctx.type_env.get("Self"), Some(Ty::Enum(_))) {
                    let Some(Ty::Enum(eid)) = ctx.type_env.get("Self").cloned() else { unreachable!() };
                    if !type_args.is_empty() {
                        return Err(CompileError::new("'Self' does not take type arguments", span));
                    }
                    let inst = self.out.enums[eid as usize].clone();
                    if let Some(v) = inst.variants.iter().find(|v| v.name == *variant) {
                        if v.shape != VariantShape::Tuple {
                            return Err(CompileError::new(format!("variant '{}::{}' is not a tuple variant", inst.name, variant), span));
                        }
                        if v.fields.len() != args.len() {
                            return Err(CompileError::new(format!("variant '{}::{}' expects {} values, got {}", inst.name, variant, v.fields.len(), args.len()), span));
                        }
                        for (i, (arg, (_, fty))) in args.iter().zip(v.fields.iter()).enumerate() {
                            let aty = self.check_expr(arg, Some(fty), false, ctx)?;
                            if !self.types_match(&aty, fty) {
                                return Err(CompileError::new(format!("variant '{}::{}' field {} expects {} but got {}", inst.name, variant, i, display_ty(fty), display_ty(&aty)), arg.span));
                            }
                        }
                        Ty::Enum(eid)
                    } else if let Some(ret) = self.try_check_associated_call(e, enum_name, type_args, variant, args, expected, ctx, span)? {
                        ret
                    } else {
                        return Err(CompileError::new(format!("enum '{}' has no variant '{}'", inst.name, variant), span));
                    }
                } else if let Some(&tidx) = self.enum_by_name.get(enum_name) {
                    let tmpl = self.enum_templates[tidx].clone();
                    if tmpl.variants.iter().any(|v| v.name == *variant) {
                        self.check_enum_tuple_lit(enum_name, type_args, variant, args, expected, ctx, span)?
                    } else if let Some(ret) = self.try_check_associated_call(e, enum_name, type_args, variant, args, expected, ctx, span)? {
                        ret
                    } else {
                        return Err(CompileError::new(format!("enum '{}' has no variant '{}'", tmpl.name, variant), span));
                    }
                } else if let Some(ret) = self.try_check_associated_call(e, enum_name, type_args, variant, args, expected, ctx, span)? {
                    ret
                } else if self.struct_by_name.contains_key(enum_name) || is_primitive_type_name(enum_name) {
                    return Err(CompileError::new(format!("type '{enum_name}' has no associated function '{variant}'"), span));
                } else {
                    return Err(CompileError::new(format!("unknown enum or type '{enum_name}'"), span));
                }
            }
            ExprKind::EnumNamedLit { enum_name, type_args, variant, fields } => {
                let eid = if enum_name == "Self" {
                    let Some(Ty::Enum(eid)) = ctx.type_env.get("Self").cloned() else {
                        return Err(CompileError::new("'Self::...' is only available for enum impls and traits implemented for enums", span));
                    };
                    if !type_args.is_empty() {
                        return Err(CompileError::new("'Self' does not take type arguments", span));
                    }
                    eid
                } else {
                    self.resolve_enum_for_expr(enum_name, type_args, expected, ctx, span)?
                };
                let inst = self.out.enums[eid as usize].clone();
                let Some(v) = inst.variants.iter().find(|v| v.name == *variant) else {
                    return Err(CompileError::new(format!("enum '{}' has no variant '{}'", inst.name, variant), span));
                };
                if v.shape != VariantShape::Named {
                    return Err(CompileError::new(format!("variant '{}::{}' is not a struct-like variant", inst.name, variant), span));
                }
                let mut seen = HashSet::new();
                for (fname, fexpr) in fields {
                    if !seen.insert(fname.clone()) {
                        return Err(CompileError::new(format!("field '{fname}' is initialized more than once"), fexpr.span));
                    }
                    let Some((_, fty)) = v.fields.iter().find(|(n, _)| n == fname) else {
                        return Err(CompileError::new(format!("variant '{}::{}' has no field '{fname}'", inst.name, variant), fexpr.span));
                    };
                    let aty = self.check_expr(fexpr, Some(fty), false, ctx)?;
                    if !self.types_match(&aty, fty) {
                        return Err(CompileError::new(format!("field '{fname}' expects {} but got {}", display_ty(fty), display_ty(&aty)), fexpr.span));
                    }
                }
                if seen.len() != v.fields.len() {
                    for (fname, _) in &v.fields {
                        if !seen.contains(fname) {
                            return Err(CompileError::new(format!("missing field '{fname}' in literal for '{}::{}'", inst.name, variant), span));
                        }
                    }
                }
                Ty::Enum(eid)
            }
            ExprKind::Match { scrutinee, arms } => self.check_match_expr(e, scrutinee, arms, expected, ctx)?,
            ExprKind::ArrayLit(elems) => {
                let expected_elem = match expected {
                    Some(Ty::Array(e, _)) => Some((**e).clone()),
                    Some(other) => return Err(CompileError::new(format!("array literal does not match expected type {}", display_ty(other)), span)),
                    None => None,
                };
                let (elem_ty, n) = if elems.is_empty() {
                    match expected_elem {
                        Some(e) => (e, 0),
                        None => return Err(CompileError::new("cannot infer the element type of an empty array; add a type annotation", span)),
                    }
                } else {
                    let mut ty_opt = expected_elem.clone();
                    for (i, el) in elems.iter().enumerate() {
                        let t = self.check_expr(el, ty_opt.as_ref(), false, ctx)?;
                        if let Some(et) = &ty_opt {
                            if !self.types_match(&t, et) {
                                return Err(CompileError::new(format!("array element {} has type {}, expected {}", i, display_ty(&t), display_ty(et)), el.span));
                            }
                        } else {
                            ty_opt = Some(t);
                        }
                    }
                    (ty_opt.unwrap(), elems.len())
                };
                if type_contains_ref(&elem_ty) {
                    return Err(CompileError::new("arrays cannot store references in this version of FLUX", span));
                }
                if matches!(elem_ty, Ty::Unit | Ty::Never) {
                    return Err(CompileError::new("array element type must be sized and non-unit", span));
                }
                let at = Ty::Array(Box::new(elem_ty), n);
                if let Some(ex) = expected {
                    if !self.types_match(&at, ex) {
                        return Err(CompileError::new(format!("array literal has type {} but expected {}", display_ty(&at), display_ty(ex)), span));
                    }
                }
                at
            }
            ExprKind::ArrayRepeat(value, count) => {
                let expected_elem = match expected {
                    Some(Ty::Array(e, _)) => Some((**e).clone()),
                    Some(other) => return Err(CompileError::new(format!("array literal does not match expected type {}", display_ty(other)), span)),
                    None => None,
                };
                let vty = self.check_expr(value, expected_elem.as_ref(), false, ctx)?;
                if type_contains_ref(&vty) {
                    return Err(CompileError::new("arrays cannot store references in this version of FLUX", span));
                }
                if matches!(vty, Ty::Unit | Ty::Never) {
                    return Err(CompileError::new("array element type must be sized and non-unit", span));
                }
                if !is_copy_ty(&vty, &self.out.structs, &self.out.enums) {
                    return Err(CompileError::new(
                        format!(
                            "array repeat [value; N] requires a Copy element type in this version of FLUX (got {}); use an array literal for owned elements",
                            display_ty(&vty)
                        ),
                        value.span,
                    ));
                }
                let cv = eval_const_expr(count, &self.out.const_vals, &self.comptime_fns)?;
                let n = match cv {
                    ConstVal::Int(i) if i >= 0 && i <= 1_000_000_000 => i as usize,
                    _ => return Err(CompileError::new("array repeat count must be a non-negative compile-time integer", count.span)),
                };
                let at = Ty::Array(Box::new(vty), n);
                if let Some(ex) = expected {
                    if !self.types_match(&at, ex) {
                        return Err(CompileError::new(format!("array literal has type {} but expected {}", display_ty(&at), display_ty(ex)), span));
                    }
                }
                at
            }
            ExprKind::Block(b) => {
                let t = self.check_block(b, expected, ctx)?;
                if type_contains_ref(&t) {
                    return Err(CompileError::new("references cannot be produced by a block expression", span));
                }
                t
            }
            ExprKind::If { cond, then_block, else_branch } => {
                let cty = self.check_expr(cond, Some(&Ty::Bool), false, ctx)?;
                if cty != Ty::Bool {
                    return Err(CompileError::new(format!("if condition must be bool, found {}", display_ty(&cty)), cond.span));
                }
                let tty = self.check_block(then_block, expected, ctx)?;
                let result = if let Some(eb) = else_branch {
                    let ety = if ctx.in_kernel {
                        if let ExprKind::Block(b) = &eb.kind {
                            self.check_block(b, expected, ctx)?
                        } else {
                            self.check_expr(eb, expected, false, ctx)?
                        }
                    } else {
                        self.check_expr(eb, expected, false, ctx)?
                    };
                    if tty == Ty::Never {
                        ety
                    } else if ety == Ty::Never {
                        tty
                    } else if self.types_match(&tty, &ety) {
                        tty
                    } else {
                        return Err(CompileError::new(format!("if branches have different types: {} and {}", display_ty(&tty), display_ty(&ety)), span));
                    }
                } else {
                    if !matches!(tty, Ty::Unit | Ty::Never) {
                        return Err(CompileError::new(format!("if without else must have unit type, found {}", display_ty(&tty)), then_block.span));
                    }
                    Ty::Unit
                };
                if type_contains_ref(&result) {
                    return Err(CompileError::new("references cannot be produced by an if expression", span));
                }
                result
            }
            ExprKind::While { cond, body } => {
                let cty = self.check_expr(cond, Some(&Ty::Bool), false, ctx)?;
                if cty != Ty::Bool {
                    return Err(CompileError::new(format!("while condition must be bool, found {}", display_ty(&cty)), cond.span));
                }
                ctx.loop_depth += 1;
                let bty = self.check_block(body, None, ctx)?;
                ctx.loop_depth -= 1;
                if !matches!(bty, Ty::Unit | Ty::Never) {
                    return Err(CompileError::new(format!("while body must have unit type, found {}", display_ty(&bty)), body.span));
                }
                Ty::Unit
            }
            ExprKind::For { var, start, end, body } => {
                let ety = self.check_expr(end, None, false, ctx)?;
                if !ety.is_int() {
                    return Err(CompileError::new("for range bounds must be integers", end.span));
                }
                let sty = if matches!(&start.kind, ExprKind::Int(_, _)) {
                    self.check_expr(start, Some(&ety), false, ctx)?
                } else {
                    self.check_expr(start, None, false, ctx)?
                };
                if !sty.is_int() {
                    return Err(CompileError::new("for range bounds must be integers", start.span));
                }
                if sty != ety {
                    return Err(CompileError::new(format!("for range bounds have different types: {} and {}", display_ty(&sty), display_ty(&ety)), start.span));
                }
                let bid = self.alloc_binding(var, sty, false, false, span);
                self.out.for_binding.insert(e.id, bid);
                ctx.push_scope();
                ctx.scopes.last_mut().unwrap().insert(var.clone(), bid);
                ctx.loop_depth += 1;
                let bty = self.check_block(body, None, ctx)?;
                ctx.loop_depth -= 1;
                ctx.pop_scope();
                if !matches!(bty, Ty::Unit | Ty::Never) {
                    return Err(CompileError::new(format!("for body must have unit type, found {}", display_ty(&bty)), body.span));
                }
                if !ctx.in_kernel {
                    if let Some(info) = self.detect_par_loop(bid, start, end, body) {
                        self.out.par_loops.insert(e.id, info);
                    }
                }
                Ty::Unit
            }
            ExprKind::Loop { body } => {
                ctx.loop_depth += 1;
                let bty = self.check_block(body, None, ctx)?;
                ctx.loop_depth -= 1;
                if !matches!(bty, Ty::Unit | Ty::Never) {
                    return Err(CompileError::new(format!("loop body must have unit type, found {}", display_ty(&bty)), body.span));
                }
                Ty::Unit
            }
            ExprKind::Unsafe(b) => {
                ctx.unsafe_depth += 1;
                let t = self.check_block(b, expected, ctx)?;
                ctx.unsafe_depth -= 1;
                if type_contains_ref(&t) {
                    return Err(CompileError::new("references cannot escape an unsafe block", span));
                }
                t
            }
            ExprKind::Return(value) => {
                if ctx.in_kernel {
                    if let Some(v) = value {
                        return Err(CompileError::new("gpu functions cannot return a value", v.span));
                    }
                    Ty::Never
                } else if !ctx.ret_known {
                    let vt = if let Some(v) = value {
                        let t = self.check_expr(v, None, false, ctx)?;
                        if type_contains_ref(&t) && !self.is_callable_ty(&t) {
                            return Err(CompileError::new("closures cannot return references", v.span));
                        }
                        if self.risky_callable_expr(v) {
                            return Err(CompileError::new("cannot return a closure that borrows local variables; use 'move' so the closure owns its captures", v.span));
                        }
                        t
                    } else {
                        Ty::Unit
                    };
                    if let Some(prev) = &ctx.inferred_ret {
                        if !self.types_match(&vt, prev) && !self.types_match(prev, &vt) {
                            return Err(CompileError::new(format!("closure return values have different types: {} and {}", display_ty(prev), display_ty(&vt)), span));
                        }
                    } else {
                        ctx.inferred_ret = Some(vt);
                    }
                    Ty::Never
                } else if ctx.ret == Ty::Unit {
                    if let Some(v) = value {
                        return Err(CompileError::new("return value in a function that returns unit", v.span));
                    }
                    Ty::Never
                } else {
                    let Some(v) = value else {
                        return Err(CompileError::new(format!("missing return value of type {}", display_ty(&ctx.ret)), span));
                    };
                    let vt = self.check_expr(v, Some(&ctx.ret.clone()), false, ctx)?;
                    if !self.types_match(&vt, &ctx.ret) {
                        return Err(CompileError::new(format!("return value has type {} but function returns {}", display_ty(&vt), display_ty(&ctx.ret)), v.span));
                    }
                    if self.risky_callable_expr(v) {
                        return Err(CompileError::new("cannot return a closure that borrows local variables; use 'move' so the closure owns its captures", v.span));
                    }
                    Ty::Never
                }
            }
            ExprKind::Break => {
                if ctx.loop_depth == 0 {
                    return Err(CompileError::new("'break' is only allowed inside a loop", span));
                }
                Ty::Never
            }
            ExprKind::Continue => {
                if ctx.loop_depth == 0 {
                    return Err(CompileError::new("'continue' is only allowed inside a loop", span));
                }
                Ty::Never
            }
            ExprKind::Spawn(inner) => self.check_spawn(e, inner, ctx)?,
            ExprKind::Try(inner) => self.check_try(e, inner, ctx)?,
        };
        if ctx.in_kernel && matches!(e.kind, ExprKind::If { .. }) && !matches!(ty, Ty::Unit | Ty::Never) {
            return Err(CompileError::new("if expressions inside gpu functions must produce unit; use if as a statement", span));
        }
        if self.ty_may_hold_callable(&ty) {
            let call_risk = match &e.kind {
                ExprKind::Call { args, .. } | ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } => {
                    args.iter().any(|a| self.risky_callable_expr(a))
                }
                ExprKind::CallValue { callee, args } => {
                    self.risky_callable_expr(callee) || args.iter().any(|a| self.risky_callable_expr(a))
                }
                ExprKind::MethodCall { receiver, args, .. } => {
                    self.risky_callable_expr(receiver) || args.iter().any(|a| self.risky_callable_expr(a))
                }
                ExprKind::Block(b) | ExprKind::Unsafe(b) => {
                    b.tail.as_ref().map(|t| self.risky_callable_expr(t)).unwrap_or(false)
                }
                ExprKind::If { then_block, else_branch, .. } => {
                    then_block
                        .tail
                        .as_ref()
                        .map(|t| self.risky_callable_expr(t))
                        .unwrap_or(false)
                        || else_branch
                            .as_ref()
                            .map(|eb| self.risky_callable_expr(eb))
                            .unwrap_or(false)
                }
                ExprKind::Match { arms, .. } => arms.iter().any(|a| self.risky_callable_expr(&a.body)),
                _ => false,
            };
            if call_risk {
                let block_result = matches!(
                    e.kind,
                    ExprKind::Block(_) | ExprKind::Unsafe(_) | ExprKind::If { .. } | ExprKind::Match { .. }
                );
                let msg = if block_result {
                    "cannot let a closure that borrows local variables escape a block; use 'move' so the closure owns its captures"
                } else {
                    "cannot use a closure that borrows local variables in a call that returns a value which may hold callables"
                };
                return Err(CompileError::new(msg, span));
            }
        }
        match &e.kind {
            ExprKind::Assign { lhs, rhs, .. } => {
                let _ = lhs;
                if self.risky_callable_expr(rhs) {
                    return Err(CompileError::new(
                        "cannot assign a closure that borrows local variables; use 'move' so the closure owns its captures",
                        span,
                    ));
                }
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                if args.iter().any(|a| self.risky_callable_expr(a)) {
                    self.mark_risky_root(receiver);
                }
            }
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                if fields.iter().any(|(_, v)| self.risky_callable_expr(v)) {
                    return Err(CompileError::new(
                        "cannot store a closure that borrows local variables in a struct or enum; use 'move' so the closure owns its captures",
                        span,
                    ));
                }
            }
            ExprKind::EnumTupleLit { args, .. } | ExprKind::ArrayLit(args) => {
                if args.iter().any(|a| self.risky_callable_expr(a)) {
                    return Err(CompileError::new(
                        "cannot store a closure that borrows local variables in an enum or array; use 'move' so the closure owns its captures",
                        span,
                    ));
                }
            }
            ExprKind::ArrayRepeat(v, _) => {
                if self.risky_callable_expr(v) {
                    return Err(CompileError::new(
                        "cannot store a closure that borrows local variables in an array; use 'move' so the closure owns its captures",
                        span,
                    ));
                }
            }
            _ => {}
        }
        if let Some(ex) = expected {
            if !self.types_match(&ty, ex) {
                return Err(CompileError::new(format!("expected {} but found expression of type {}", display_ty(ex), display_ty(&ty)), span));
            }
        }
        self.out.expr_ty.insert(e.id, ty.clone());
        Ok(ty)
    }

    // -------------------------------------------------------- expression parts

    fn check_binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, span: Span, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        use BinOp::*;
        match op {
            And | Or => {
                let lt = self.check_expr(lhs, Some(&Ty::Bool), false, ctx)?;
                let rt = self.check_expr(rhs, Some(&Ty::Bool), false, ctx)?;
                if lt != Ty::Bool || rt != Ty::Bool {
                    return Err(CompileError::new("logical operators require bool operands", span));
                }
                Ok(Ty::Bool)
            }
            Add | Sub | Mul | Div | Rem => {
                let lt = self.check_expr(lhs, None, false, ctx)?;
                if !lt.is_numeric() {
                    return Err(CompileError::new(format!("arithmetic requires numeric operands, found {}", display_ty(&lt)), lhs.span));
                }
                let rt = self.check_expr(rhs, Some(&lt), false, ctx)?;
                if rt != lt {
                    return Err(CompileError::new(format!("arithmetic operands must have the same type, found {} and {}", display_ty(&lt), display_ty(&rt)), span));
                }
                if ctx.in_kernel && op == Rem && matches!(lt, Ty::F32) {
                    return Err(CompileError::new("float remainder ('%') is not supported in gpu functions", span));
                }
                Ok(lt)
            }
            BitAnd | BitOr | BitXor => {
                let lt = self.check_expr(lhs, None, false, ctx)?;
                if !lt.is_int() {
                    return Err(CompileError::new(format!("bitwise operators require integer operands, found {}", display_ty(&lt)), lhs.span));
                }
                let rt = self.check_expr(rhs, Some(&lt), false, ctx)?;
                if rt != lt {
                    return Err(CompileError::new(format!("bitwise operands must have the same type, found {} and {}", display_ty(&lt), display_ty(&rt)), span));
                }
                Ok(lt)
            }
            Shl | Shr => {
                let lt = self.check_expr(lhs, None, false, ctx)?;
                if !lt.is_int() {
                    return Err(CompileError::new("shift operators require integer operands", lhs.span));
                }
                let rt = self.check_expr(rhs, Some(&lt), false, ctx)?;
                if rt != lt {
                    return Err(CompileError::new("shift operands must have the same integer type", span));
                }
                Ok(lt)
            }
            Eq | Ne | Lt | Le | Gt | Ge => {
                let lt = self.check_expr(lhs, None, false, ctx)?;
                let rt = self.check_expr(rhs, Some(&lt), false, ctx)?;
                if rt != lt {
                    return Err(CompileError::new(format!("comparison operands have different types: {} and {}", display_ty(&lt), display_ty(&rt)), span));
                }
                let ok = if matches!(op, Eq | Ne) {
                    lt.is_numeric() || lt == Ty::Bool || matches!(lt, Ty::Ptr(_, _))
                } else {
                    lt.is_numeric()
                };
                if !ok {
                    return Err(CompileError::new(format!("type {} does not support this comparison", display_ty(&lt)), span));
                }
                Ok(Ty::Bool)
            }
        }
    }

    fn check_compound_assign(&mut self, op: AssignOp, lty: &Ty, rhs: &Expr, span: Span, ctx: &mut FnCtx) -> Result<(), CompileError> {
        if op == AssignOp::Assign {
            return Ok(());
        }
        let ok = match op {
            AssignOp::AddAssign | AssignOp::SubAssign | AssignOp::MulAssign | AssignOp::DivAssign | AssignOp::RemAssign => lty.is_numeric(),
            AssignOp::BitAndAssign | AssignOp::BitOrAssign | AssignOp::BitXorAssign | AssignOp::ShlAssign | AssignOp::ShrAssign => lty.is_int(),
            AssignOp::Assign => true,
        };
        if !ok {
            return Err(CompileError::new(format!("compound assignment is not valid for type {}", display_ty(lty)), span));
        }
        if ctx.in_kernel && op == AssignOp::RemAssign && matches!(lty, Ty::F32) {
            return Err(CompileError::new("float remainder ('%') is not supported in gpu functions", span));
        }
        let rty = self.check_expr(rhs, Some(lty), false, ctx)?;
        if rty != *lty {
            return Err(CompileError::new(format!("compound assignment operand has type {}, expected {}", display_ty(&rty), display_ty(lty)), rhs.span));
        }
        Ok(())
    }

    fn check_cast(&self, src: &Ty, target: &Ty, span: Span) -> Result<(), CompileError> {
        let ok = if src == target && (src.is_numeric() || src == &Ty::Bool || matches!(src, Ty::Ptr(_, _) | Ty::Ref(_, _))) {
            true
        } else if src.is_numeric() && target.is_numeric() {
            true
        } else if src == &Ty::Bool && (target.is_int() || target == &Ty::Bool) {
            true
        } else if src.is_int() && target == &Ty::Bool {
            true
        } else if let (Ty::Ref(inner, m), Ty::Ptr(target_inner, tm)) = (src, target) {
            inner == target_inner && (!*tm || *m)
        } else if let (Ty::Ptr(inner, sm), Ty::Ptr(target_inner, tm)) = (src, target) {
            inner == target_inner && (!*tm || *sm)
        } else {
            false
        };
        if !ok {
            return Err(CompileError::new(format!("cannot cast {} to {}", display_ty(src), display_ty(target)), span));
        }
        Ok(())
    }

    fn kernel_place_is_mutable(&self, target: &Expr, ctx: &FnCtx) -> Result<bool, CompileError> {
        match &target.kind {
            ExprKind::Var(name) => {
                let bid = ctx.lookup(name).ok_or_else(|| CompileError::new(format!("unknown variable '{name}'"), target.span))?;
                Ok(self.out.bindings[bid as usize].mutable)
            }
            ExprKind::Index { base, .. } => {
                let bt = self.out.expr_ty.get(&base.id).cloned().unwrap_or(Ty::Unit);
                Ok(matches!(bt, Ty::Slice(_, true) | Ty::GpuShared(_)))
            }
            _ => Ok(false),
        }
    }

    fn printable_ty_label(&self, ty: &Ty) -> String {
        display_ty_with(ty, &self.out.structs, &self.out.enums)
    }

    fn is_printable_ty(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64 | Ty::Str | Ty::String => true,
            Ty::Struct(id) => self.out.structs[*id as usize].fields.iter().all(|(_, t)| self.is_printable_ty(t)),
            Ty::Enum(id) => self.out.enums[*id as usize]
                .variants
                .iter()
                .all(|v| v.fields.iter().all(|(_, t)| self.is_printable_ty(t))),
            _ => false,
        }
    }

    fn expect_text_arg(
        &mut self,
        args: &[Expr],
        idx: usize,
        ctx: &mut FnCtx,
        name: &str,
    ) -> Result<Ty, CompileError> {
        let at = self.check_expr(&args[idx], None, false, ctx)?;
        if !matches!(at, Ty::Str | Ty::String) {
            return Err(CompileError::new(
                format!("{name} argument {} must be str or String, found {}", idx + 1, display_ty_with(&at, &self.out.structs, &self.out.enums)),
                args[idx].span,
            ));
        }
        Ok(at)
    }

    fn check_call(&mut self, e: &Expr, name: &str, type_args: &[TypeExpr], args: &[Expr], expected: Option<&Ty>, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let span = e.span;
        if ctx.in_kernel {
            return Err(CompileError::new("calls are not supported inside gpu functions yet (only gpu.thread_id and method .len)", span));
        }
        // A local closure/function value shadows a function of the same name.
        if let Some(bid) = ctx.lookup(name) {
            let bty = self.out.bindings[bid as usize].ty.clone();
            if self.is_callable_ty(&bty) {
                if !type_args.is_empty() {
                    return Err(CompileError::new(format!("callable value '{name}' does not take type arguments"), span));
                }
                return self.check_callable_common(e, bty, Some(bid), args, ctx);
            }
        }
        // Builtins first.
        match name {
            "vec_new" => {
                let elem = self.generic_elem(type_args, expected, ctx, "vec_new", span)?;
                if !args.is_empty() {
                    return Err(CompileError::new("vec_new expects no arguments", span));
                }
                let ret = Ty::Vec(Box::new(elem));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::VecNew), ret: ret.clone() });
                return Ok(ret);
            }
            "vec_with_capacity" => {
                let elem = self.generic_elem(type_args, expected, ctx, "vec_with_capacity", span)?;
                if args.len() != 1 {
                    return Err(CompileError::new("vec_with_capacity expects one argument", span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                let ret = Ty::Vec(Box::new(elem));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::VecWithCapacity), ret: ret.clone() });
                return Ok(ret);
            }
            "string_new" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("string_new expects no arguments or type arguments", span));
                }
                let ret = Ty::String;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::StringNew), ret: ret.clone() });
                return Ok(ret);
            }
            "string_from" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("string_from expects one argument of type str", span));
                }
                self.expect_arg(args, 0, &Ty::Str, ctx)?;
                let ret = Ty::String;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::StringFrom), ret: ret.clone() });
                return Ok(ret);
            }
            "print" | "println" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new(format!("{name} expects exactly one argument (use format for mixed values)"), span));
                }
                let at = self.check_expr(&args[0], None, false, ctx)?;
                if !self.is_printable_ty(&at) {
                    return Err(CompileError::new(format!("{name} does not support values of type {} (supported: bool, integers, floats, str, String, and structs/enums with printable fields)", self.printable_ty_label(&at)), args[0].span));
                }
                let kind = if name == "print" { Builtin::Print } else { Builtin::Println };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(kind), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "format" => {
                if !type_args.is_empty() || args.is_empty() {
                    return Err(CompileError::new("format expects a format string and zero or more values", span));
                }
                self.expect_text_arg(args, 0, ctx, "format")?;
                for arg in args.iter().skip(1) {
                    let at = self.check_expr(arg, None, false, ctx)?;
                    if !self.is_printable_ty(&at) {
                        return Err(CompileError::new(format!(
                            "format does not support values of type {} (supported: bool, integers, floats, str, String, and structs/enums with printable fields)",
                            self.printable_ty_label(&at)
                        ), arg.span));
                    }
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Format), ret: Ty::String });
                return Ok(Ty::String);
            }
            "read_file" | "write_file" => {
                let want = if name == "read_file" { 1 } else { 2 };
                if !type_args.is_empty() || args.len() != want {
                    return Err(CompileError::new(format!("{name} expects {want} text argument(s)"), span));
                }
                for i in 0..want {
                    self.expect_text_arg(args, i, ctx, name)?;
                }
                let (kind, ret) = if name == "read_file" {
                    (Builtin::ReadFile, Ty::String)
                } else {
                    (Builtin::WriteFile, Ty::Unit)
                };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(kind), ret: ret.clone() });
                return Ok(ret);
            }
            "args" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("args expects no arguments or type arguments", span));
                }
                let ret = Ty::Vec(Box::new(Ty::String));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Args), ret: ret.clone() });
                return Ok(ret);
            }
            "env_var" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("env_var expects one variable name argument", span));
                }
                self.expect_text_arg(args, 0, ctx, "env_var")?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::EnvVar), ret: Ty::String });
                return Ok(Ty::String);
            }
            "env_or" => {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new("env_or expects a variable name and a default value", span));
                }
                self.expect_text_arg(args, 0, ctx, "env_or")?;
                self.expect_text_arg(args, 1, ctx, "env_or")?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::EnvOr), ret: Ty::String });
                return Ok(Ty::String);
            }
            "env_has" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("env_has expects one variable name argument", span));
                }
                self.expect_text_arg(args, 0, ctx, "env_has")?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::EnvHas), ret: Ty::Bool });
                return Ok(Ty::Bool);
            }
            "set_env" => {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new("set_env expects a variable name and a value", span));
                }
                self.expect_text_arg(args, 0, ctx, "set_env")?;
                self.expect_text_arg(args, 1, ctx, "set_env")?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::SetEnv), ret: Ty::Bool });
                return Ok(Ty::Bool);
            }
            "parse_i64" | "parse_u64" | "parse_f64" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new(format!("{name} expects one text argument"), span));
                }
                self.expect_text_arg(args, 0, ctx, name)?;
                let (kind, ret) = match name {
                    "parse_i64" => (Builtin::ParseI64, Ty::I64),
                    "parse_u64" => (Builtin::ParseU64, Ty::U64),
                    _ => (Builtin::ParseF64, Ty::F64),
                };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(kind), ret: ret.clone() });
                return Ok(ret);
            }
            "ptr_read" => {
                if args.len() != 1 {
                    return Err(CompileError::new("ptr_read expects one raw pointer argument", span));
                }
                if ctx.unsafe_depth == 0 {
                    return Err(CompileError::new("ptr_read is unsafe; call it inside an unsafe { ... } block", span));
                }
                let at = self.check_expr(&args[0], None, false, ctx)?;
                let Ty::Ptr(inner, _) = at else {
                    return Err(CompileError::new(format!("ptr_read expects a raw pointer, found {}", display_ty(&at)), args[0].span));
                };
                let t = if type_args.len() == 1 {
                    let t = self.resolve_type(&type_args[0], &ctx.type_env, false)?;
                    if *inner != t {
                        return Err(CompileError::new(format!("raw pointer points to {} but ptr_read type argument is {}", display_ty(&inner), display_ty(&t)), span));
                    }
                    t
                } else if type_args.is_empty() {
                    (*inner).clone()
                } else {
                    return Err(CompileError::new("ptr_read takes at most one type argument", span));
                };
                if !is_ptr_scalar(&t) {
                    return Err(CompileError::new("ptr_read supports only primitive numeric and bool pointees", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::PtrRead), ret: t.clone() });
                return Ok(t);
            }
            "ptr_write" => {
                if args.len() != 2 {
                    return Err(CompileError::new("ptr_write expects a raw mutable pointer and a value", span));
                }
                if ctx.unsafe_depth == 0 {
                    return Err(CompileError::new("ptr_write is unsafe; call it inside an unsafe { ... } block", span));
                }
                let at = self.check_expr(&args[0], None, false, ctx)?;
                let Ty::Ptr(inner, mutable) = at else {
                    return Err(CompileError::new(format!("ptr_write expects a raw pointer, found {}", display_ty(&at)), args[0].span));
                };
                if !mutable {
                    return Err(CompileError::new("ptr_write requires a *mut T pointer, not *T", args[0].span));
                }
                let t = if type_args.len() == 1 {
                    let t = self.resolve_type(&type_args[0], &ctx.type_env, false)?;
                    if *inner != t {
                        return Err(CompileError::new("ptr_write type argument does not match the pointer pointee type", span));
                    }
                    t
                } else if type_args.is_empty() {
                    (*inner).clone()
                } else {
                    return Err(CompileError::new("ptr_write takes at most one type argument", span));
                };
                if !is_ptr_scalar(&t) {
                    return Err(CompileError::new("ptr_write supports only primitive numeric and bool pointees", span));
                }
                let vt = self.check_expr(&args[1], Some(&t), false, ctx)?;
                if !self.types_match(&vt, &t) {
                    return Err(CompileError::new(format!("ptr_write value has type {}, expected {}", display_ty(&vt), display_ty(&t)), args[1].span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::PtrWrite), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "exit" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("exit expects one i32 status argument", span));
                }
                self.expect_arg(args, 0, &Ty::I32, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Exit), ret: Ty::Never });
                return Ok(Ty::Never);
            }
            "join" | "await" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("join and .await expect one Task<T> argument", span));
                }
                let at = self.check_expr(&args[0], None, false, ctx)?;
                let Ty::Task(inner) = at else {
                    return Err(CompileError::new(format!("join and .await expect a Task<T>, found {}", display_ty(&at)), args[0].span));
                };
                let ret = (*inner).clone();
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Join), ret: ret.clone() });
                return Ok(ret);
            }
            "cancel" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("cancel expects one Task<T> argument", span));
                }
                let at = self.check_expr(&args[0], None, false, ctx)?;
                if !matches!(at, Ty::Task(_)) {
                    return Err(CompileError::new(format!("cancel expects a Task<T>, found {}", display_ty(&at)), args[0].span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Cancel), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "time_ns" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("time_ns expects no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::TimeNs), ret: Ty::I64 });
                return Ok(Ty::I64);
            }
            "threads" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("threads expects no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Threads), ret: Ty::Usize });
                return Ok(Ty::Usize);
            }
            "shutdown_threads" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("shutdown_threads expects no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ShutdownThreads), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "par_sum" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("par_sum expects one collection reference: par_sum(&v)", span));
                }
                let elem = self.check_par_collection(&args[0], false, ctx, "par_sum")?;
                if !elem.is_int() {
                    return Err(CompileError::new("par_sum requires integer elements (i32, i64, u64, usize)", args[0].span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ParSum), ret: elem.clone() });
                return Ok(elem);
            }
            "par_scale" => {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new("par_scale expects two arguments: par_scale(&mut v, factor)", span));
                }
                let elem = self.check_par_collection(&args[0], true, ctx, "par_scale")?;
                let vt = self.check_expr(&args[1], Some(&elem), false, ctx)?;
                if vt != elem {
                    return Err(CompileError::new(format!("par_scale factor has type {}, expected {}", display_ty(&vt), display_ty(&elem)), args[1].span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ParScale), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "par_fill" => {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new("par_fill expects two arguments: par_fill(&mut v, value)", span));
                }
                let elem = self.check_par_collection(&args[0], true, ctx, "par_fill")?;
                let vt = self.check_expr(&args[1], Some(&elem), false, ctx)?;
                if vt != elem {
                    return Err(CompileError::new(format!("par_fill value has type {}, expected {}", display_ty(&vt), display_ty(&elem)), args[1].span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ParFill), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "par_add" => {
                if !type_args.is_empty() || args.len() != 3 {
                    return Err(CompileError::new("par_add expects three collection references: par_add(&mut dst, &a, &b)", span));
                }
                let elem = self.check_par_collection(&args[0], true, ctx, "par_add")?;
                let ae = self.check_par_collection(&args[1], false, ctx, "par_add")?;
                let be = self.check_par_collection(&args[2], false, ctx, "par_add")?;
                if ae != elem || be != elem {
                    return Err(CompileError::new("par_add collections must have the same element type", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ParAdd), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "par_matmul" => {
                if !type_args.is_empty() || args.len() != 4 {
                    return Err(CompileError::new("par_matmul expects four arguments: par_matmul(&mut c, &a, &b, n)", span));
                }
                let ce = self.check_par_collection(&args[0], true, ctx, "par_matmul")?;
                let ae = self.check_par_collection(&args[1], false, ctx, "par_matmul")?;
                let be = self.check_par_collection(&args[2], false, ctx, "par_matmul")?;
                if ce != Ty::F64 || ae != Ty::F64 || be != Ty::F64 {
                    return Err(CompileError::new("par_matmul requires f64 matrices", span));
                }
                let nt = self.check_expr(&args[3], None, false, ctx)?;
                if !nt.is_int() {
                    return Err(CompileError::new(format!("par_matmul dimension must be an integer, found {}", display_ty(&nt)), args[3].span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ParMatmul), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "hash_map_new" => {
                if !args.is_empty() {
                    return Err(CompileError::new("hash_map_new expects no arguments", span));
                }
                let (k, v) = self.two_type_args(type_args, expected, ctx, "hash_map_new", span)?;
                if !k.is_hash_map_key() { return Err(CompileError::new("HashMap key type must be bool, an integer, str, or String", span)); }
                if !is_collection_owned_value(&v, &self.out.structs, &self.out.enums) { return Err(CompileError::new("HashMap value type must be a non-zero-sized Copy scalar, str, String, Vec, or a struct/enum of supported owned values", span)); }
                let ret = Ty::HashMap(Box::new(k), Box::new(v));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::HashMapNew), ret: ret.clone() });
                return Ok(ret);
            }
            "hash_map_with_capacity" => {
                if args.len() != 1 { return Err(CompileError::new("hash_map_with_capacity expects one capacity argument", span)); }
                let (k, v) = self.two_type_args(type_args, expected, ctx, "hash_map_with_capacity", span)?;
                if !k.is_hash_map_key() { return Err(CompileError::new("HashMap key type must be bool, an integer, str, or String", span)); }
                if !is_collection_owned_value(&v, &self.out.structs, &self.out.enums) { return Err(CompileError::new("HashMap value type must be a non-zero-sized Copy scalar, str, String, Vec, or a struct/enum of supported owned values", span)); }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                let ret = Ty::HashMap(Box::new(k), Box::new(v));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::HashMapWithCapacity), ret: ret.clone() });
                return Ok(ret);
            }
            "hash_set_new" => {
                if !args.is_empty() { return Err(CompileError::new("hash_set_new expects no arguments", span)); }
                let k = self.one_type_arg(type_args, expected, ctx, "hash_set_new", "HashSet", span)?;
                if !k.is_hash_key() { return Err(CompileError::new("HashSet key type must be bool, an integer, or str", span)); }
                let ret = Ty::HashSet(Box::new(k));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::HashSetNew), ret: ret.clone() });
                return Ok(ret);
            }
            "hash_set_with_capacity" => {
                if args.len() != 1 { return Err(CompileError::new("hash_set_with_capacity expects one capacity argument", span)); }
                let k = self.one_type_arg(type_args, expected, ctx, "hash_set_with_capacity", "HashSet", span)?;
                if !k.is_hash_key() { return Err(CompileError::new("HashSet key type must be bool, an integer, or str", span)); }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                let ret = Ty::HashSet(Box::new(k));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::HashSetWithCapacity), ret: ret.clone() });
                return Ok(ret);
            }
            "deque_new" | "deque_with_capacity" | "queue_new" | "queue_with_capacity" | "linked_list_new" | "priority_queue_new" => {
                let with_cap = name.ends_with("with_capacity");
                if args.len() != if with_cap { 1 } else { 0 } {
                    return Err(CompileError::new(format!("{name} expects {} argument(s)", if with_cap { "one capacity" } else { "no" }), span));
                }
                let (family, builtin) = match name {
                    "deque_new" => ("Deque", Builtin::DequeNew),
                    "deque_with_capacity" => ("Deque", Builtin::DequeWithCapacity),
                    "queue_new" => ("Queue", Builtin::QueueNew),
                    "queue_with_capacity" => ("Queue", Builtin::QueueWithCapacity),
                    "linked_list_new" => ("LinkedList", Builtin::LinkedListNew),
                    _ => ("PriorityQueue", Builtin::PriorityQueueNew),
                };
                let elem = self.one_type_arg(type_args, expected, ctx, name, family, span)?;
                let ret = match family {
                    "Deque" => { if !is_collection_owned_value(&elem, &self.out.structs, &self.out.enums) { return Err(CompileError::new("Deque element type must be a non-zero-sized Copy scalar, str, String, Vec, or a struct/enum of supported owned values", span)); } Ty::Deque(Box::new(elem)) }
                    "Queue" => { if !elem.is_std_value() { return Err(CompileError::new("Queue element type must be a Copy scalar or str", span)); } Ty::Queue(Box::new(elem)) }
                    "LinkedList" => { if !is_collection_owned_value(&elem, &self.out.structs, &self.out.enums) { return Err(CompileError::new("LinkedList element type must be a non-zero-sized Copy scalar, str, String, Vec, or a struct/enum of supported owned values", span)); } Ty::LinkedList(Box::new(elem)) }
                    _ => { if !elem.is_numeric() { return Err(CompileError::new("PriorityQueue element type must be numeric", span)); } Ty::PriorityQueue(Box::new(elem)) }
                };
                if with_cap { self.expect_arg(args, 0, &Ty::Usize, ctx)?; }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(builtin), ret: ret.clone() });
                return Ok(ret);
            }
            "bytes_new" => {
                if !type_args.is_empty() || !args.is_empty() { return Err(CompileError::new("bytes_new expects no arguments or type arguments", span)); }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::BytesNew), ret: Ty::Bytes });
                return Ok(Ty::Bytes);
            }
            "bytes_with_capacity" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new("bytes_with_capacity expects one capacity argument", span)); }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::BytesWithCapacity), ret: Ty::Bytes });
                return Ok(Ty::Bytes);
            }
            "bytes_from_str" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new("bytes_from_str expects one str argument", span)); }
                let at = self.check_expr(&args[0], Some(&Ty::Str), false, ctx)?;
                if at != Ty::Str { return Err(CompileError::new(format!("bytes_from_str expects str, found {}", display_ty(&at)), args[0].span)); }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::BytesFromStr), ret: Ty::Bytes });
                return Ok(Ty::Bytes);
            }
            "sort" | "sort_unstable" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new(format!("{name} expects one mutable collection reference: {name}(&mut v)"), span)); }
                self.check_collection_ref(&args[0], true, ctx, name, true)?;
                let b = if name == "sort" { Builtin::Sort } else { Builtin::SortUnstable };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(b), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "binary_search" => {
                if !type_args.is_empty() || args.len() != 2 { return Err(CompileError::new("binary_search expects a shared collection reference and a value", span)); }
                let elem = self.check_collection_ref(&args[0], false, ctx, "binary_search", true)?;
                let vt = self.check_expr(&args[1], Some(&elem), false, ctx)?;
                if !self.types_match(&vt, &elem) { return Err(CompileError::new(format!("binary_search value has type {}, expected {}", display_ty(&vt), display_ty(&elem)), args[1].span)); }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::BinarySearch), ret: Ty::I64 });
                return Ok(Ty::I64);
            }
            "dedup" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new("dedup expects one mutable Vec reference: dedup(&mut v)", span)); }
                let elem = self.check_collection_ref(&args[0], true, ctx, "dedup", false)?;
                let arg_ty = self.out.expr_ty.get(&args[0].id).cloned().unwrap_or(Ty::Unit);
                if !matches!(&arg_ty, Ty::Ref(inner, _) if matches!(&**inner, Ty::Vec(_))) {
                    return Err(CompileError::new(format!("dedup requires &mut Vec<T>, found {}", display_ty(&arg_ty)), args[0].span));
                }
                let _ = elem;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Dedup), ret: Ty::Usize });
                return Ok(Ty::Usize);
            }
            "hash_i64" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new("hash_i64 expects one i64 argument", span)); }
                self.expect_arg(args, 0, &Ty::I64, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::HashI64), ret: Ty::U64 });
                return Ok(Ty::U64);
            }
            "hash_str" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new("hash_str expects one str argument", span)); }
                self.expect_arg(args, 0, &Ty::Str, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::HashStr), ret: Ty::U64 });
                return Ok(Ty::U64);
            }
            "sum_f64" | "sum_f32" | "mean_f64" | "variance_f64" | "stddev_f64" | "min_f64" | "max_f64" | "par_sum_f64" | "par_sum_f32" | "par_min_f64" | "par_max_f64" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new(format!("{name} expects one shared collection reference"), span)); }
                let want = if name.contains("f32") { Ty::F32 } else { Ty::F64 };
                let elem = self.check_collection_ref(&args[0], false, ctx, name, true)?;
                if elem != want { return Err(CompileError::new(format!("{name} requires {} elements, found {}", display_ty(&want), display_ty(&elem)), args[0].span)); }
                let (b, ret) = match name {
                    "sum_f64" => (Builtin::SumF64, Ty::F64),
                    "sum_f32" => (Builtin::SumF32, Ty::F32),
                    "mean_f64" => (Builtin::MeanF64, Ty::F64),
                    "variance_f64" => (Builtin::VarianceF64, Ty::F64),
                    "stddev_f64" => (Builtin::StddevF64, Ty::F64),
                    "min_f64" => (Builtin::MinF64, Ty::F64),
                    "max_f64" => (Builtin::MaxF64, Ty::F64),
                    "par_sum_f64" => (Builtin::ParSumF64, Ty::F64),
                    "par_sum_f32" => (Builtin::ParSumF32, Ty::F32),
                    "par_min_f64" => (Builtin::ParMinF64, Ty::F64),
                    _ => (Builtin::ParMaxF64, Ty::F64),
                };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(b), ret: ret.clone() });
                return Ok(ret);
            }
            "dot_f64" | "dot_f32" | "par_dot_f64" | "par_dot_f32" => {
                if !type_args.is_empty() || args.len() != 2 { return Err(CompileError::new(format!("{name} expects two shared collection references"), span)); }
                let want = if name.contains("f32") { Ty::F32 } else { Ty::F64 };
                let ea = self.check_collection_ref(&args[0], false, ctx, name, true)?;
                let eb = self.check_collection_ref(&args[1], false, ctx, name, true)?;
                if ea != want || eb != want { return Err(CompileError::new(format!("{name} requires {} elements", display_ty(&want)), span)); }
                let (b, ret) = match name {
                    "dot_f64" => (Builtin::DotF64, Ty::F64),
                    "dot_f32" => (Builtin::DotF32, Ty::F32),
                    "par_dot_f64" => (Builtin::ParDotF64, Ty::F64),
                    _ => (Builtin::ParDotF32, Ty::F32),
                };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(b), ret: ret.clone() });
                return Ok(ret);
            }
            "matmul_f64" | "matmul_f32" => {
                if !type_args.is_empty() || args.len() != 4 { return Err(CompileError::new(format!("{name} expects four arguments: {name}(&mut c, &a, &b, n)"), span)); }
                let want = if name == "matmul_f64" { Ty::F64 } else { Ty::F32 };
                let ce = self.check_collection_ref(&args[0], true, ctx, name, true)?;
                let ae = self.check_collection_ref(&args[1], false, ctx, name, true)?;
                let be = self.check_collection_ref(&args[2], false, ctx, name, true)?;
                if ce != want || ae != want || be != want { return Err(CompileError::new(format!("{name} requires {} matrices", display_ty(&want)), span)); }
                let nt = self.check_expr(&args[3], None, false, ctx)?;
                if !nt.is_int() { return Err(CompileError::new(format!("{name} dimension must be an integer, found {}", display_ty(&nt)), args[3].span)); }
                let b = if name == "matmul_f64" { Builtin::MatmulF64 } else { Builtin::MatmulF32 };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(b), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "rle_encode" | "rle_decode" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new(format!("{name} expects one &Bytes reference"), span)); }
                self.check_bytes_ref(&args[0], ctx, name)?;
                let b = if name == "rle_encode" { Builtin::RleEncode } else { Builtin::RleDecode };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(b), ret: Ty::Bytes });
                return Ok(Ty::Bytes);
            }
            "crc32" => {
                if !type_args.is_empty() || args.len() != 1 { return Err(CompileError::new("crc32 expects one &Bytes reference", span)); }
                self.check_bytes_ref(&args[0], ctx, "crc32")?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::Crc32), ret: Ty::I64 });
                return Ok(Ty::I64);
            }
            "channel_new" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("channel_new expects one capacity argument", span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ChannelNew), ret: Ty::Usize });
                return Ok(Ty::Usize);
            }
            "channel_send" => {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new("channel_send expects a channel handle and an i64 value", span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                self.expect_arg(args, 1, &Ty::I64, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ChannelSend), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "channel_recv" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("channel_recv expects one channel handle", span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ChannelRecv), ret: Ty::I64 });
                return Ok(Ty::I64);
            }
            "channel_close" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("channel_close expects one channel handle", span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Builtin(Builtin::ChannelClose), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            _ => {}
        }

        if self.out.kernel_by_name.contains_key(name) {
            return Err(CompileError::new(format!("'{name}' is a gpu function; launch it with gpu.launch({name}, ...)"), span));
        }
        let Some(&tidx) = self.fn_template_by_name.get(name) else {
            return Err(CompileError::new(format!("unknown function '{name}'"), span));
        };
        let decl = self.fn_templates[tidx].decl.clone();
        if decl.type_params.is_empty() {
            if !type_args.is_empty() {
                return Err(CompileError::new(format!("function '{name}' is not generic"), span));
            }
            let env = HashMap::new();
            let inst_idx = self.instantiate(tidx, &env)?;
            let inst = self.out.functions[inst_idx].clone();
            if args.len() != inst.params.len() {
                return Err(CompileError::new(format!("function '{name}' expects {} arguments, got {}", inst.params.len(), args.len()), span));
            }
            for (i, a) in args.iter().enumerate() {
                let pt = &inst.params[i].1;
                let at = self.check_expr(a, Some(pt), true, ctx)?;
                if !self.types_match(&at, pt) {
                    return Err(CompileError::new(format!("argument {} to '{name}' has type {}, expected {}", i + 1, display_ty(&at), display_ty(pt)), a.span));
                }
            }
            if inst.is_async {
                return self.check_async_call(e, &inst);
            }
            let kind = if inst.is_extern { CallKind::Extern(inst.name.clone()) } else { CallKind::Fn(inst.name.clone()) };
            if inst.is_extern && ctx.unsafe_depth == 0 {
                return Err(CompileError::new(format!("calling extern \"C\" function '{name}' is unsafe; wrap the call in unsafe {{ ... }}"), span));
            }
            let ret = inst.ret.clone();
            self.out.call_info.insert(e.id, CallInfo { kind, ret: ret.clone() });
            return Ok(ret);
        }
        // Generic function.
        let mut fenv: HashMap<String, Ty> = HashMap::new();
        let mut arg_tys: Vec<Ty> = Vec::new();
        if !type_args.is_empty() {
            if type_args.len() != decl.type_params.len() {
                return Err(CompileError::new(format!("function '{name}' expects {} type arguments, got {}", decl.type_params.len(), type_args.len()), span));
            }
            let resolved = self.resolve_type_args(type_args, ctx)?;
            for (p, t) in decl.type_params.iter().zip(resolved.iter()) {
                fenv.insert(p.clone(), t.clone());
            }
        } else {
            if args.len() != decl.params.len() {
                return Err(CompileError::new(format!("function '{name}' expects {} arguments, got {}", decl.params.len(), args.len()), span));
            }
            for a in args {
                arg_tys.push(self.check_expr(a, None, true, ctx)?);
            }
            let tp_index: HashMap<String, usize> = decl.type_params.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
            let mut binds: Vec<Option<Ty>> = vec![None; decl.type_params.len()];
            for (i, p) in decl.params.iter().enumerate() {
                let at = arg_tys[i].clone();
                let te = p.ty.clone();
                self.infer_pattern(&te, &at, &tp_index, &mut binds, span)?;
            }
            for (i, tp) in decl.type_params.iter().enumerate() {
                match &binds[i] {
                    Some(t) => {
                        fenv.insert(tp.clone(), t.clone());
                    }
                    None => return Err(CompileError::new(format!("cannot infer type parameter '{tp}' for '{name}'; use a turbofish like {name}::<...>(...)"), span)),
                }
            }
        }
        self.validate_trait_bounds(&decl, &fenv, span)?;
        let inst_idx = self.instantiate(tidx, &fenv)?;
        let inst = self.out.functions[inst_idx].clone();
        if args.len() != inst.params.len() {
            return Err(CompileError::new(format!("function '{name}' expects {} arguments, got {}", inst.params.len(), args.len()), span));
        }
        for (i, a) in args.iter().enumerate() {
            let pt = &inst.params[i].1;
            let at = if type_args.is_empty() {
                arg_tys[i].clone()
            } else {
                self.check_expr(a, Some(pt), true, ctx)?
            };
            if !self.types_match(&at, pt) {
                return Err(CompileError::new(format!("argument {} to '{name}' has type {}, expected {}", i + 1, display_ty(&at), display_ty(pt)), a.span));
            }
        }
        if inst.is_async {
            return self.check_async_call(e, &inst);
        }
        let kind = if inst.is_extern { CallKind::Extern(inst.name.clone()) } else { CallKind::Fn(inst.name.clone()) };
        let ret = inst.ret.clone();
        self.out.call_info.insert(e.id, CallInfo { kind, ret: ret.clone() });
        Ok(ret)
    }

    fn check_async_call(&mut self, e: &Expr, inst: &FnInstance) -> Result<Ty, CompileError> {
        let arg_tys: Vec<Ty> = inst.params.iter().map(|(_, ty)| ty.clone()).collect();
        let outline_name = format!("flux_async_outline_{}", e.id);
        self.out.spawn_info.insert(
            e.id,
            SpawnInfo { outline_name, target_fn: inst.name.clone(), arg_tys, ret_ty: inst.ret.clone() },
        );
        let ret = Ty::Task(Box::new(inst.ret.clone()));
        self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Fn(inst.name.clone()), ret: ret.clone() });
        Ok(ret)
    }

    fn expect_arg(&mut self, args: &[Expr], i: usize, ty: &Ty, ctx: &mut FnCtx) -> Result<(), CompileError> {
        let at = self.check_expr(&args[i], Some(ty), false, ctx)?;
        if !self.types_match(&at, ty) {
            return Err(CompileError::new(format!("argument {} has type {}, expected {}", i + 1, display_ty(&at), display_ty(ty)), args[i].span));
        }
        Ok(())
    }

    fn generic_elem(&mut self, type_args: &[TypeExpr], expected: Option<&Ty>, ctx: &mut FnCtx, what: &str, span: Span) -> Result<Ty, CompileError> {
        if type_args.len() == 1 {
            return self.resolve_type(&type_args[0], &ctx.type_env, false);
        }
        if !type_args.is_empty() {
            return Err(CompileError::new(format!("{what} expects one type argument"), span));
        }
        if let Some(Ty::Vec(elem)) = expected {
            return Ok((**elem).clone());
        }
        Err(CompileError::new(format!("cannot infer the element type for {what}; write {what}::<T>() or add a type annotation"), span))
    }

    fn infer_pattern(&mut self, te: &TypeExpr, actual: &Ty, tp: &HashMap<String, usize>, binds: &mut Vec<Option<Ty>>, span: Span) -> Result<(), CompileError> {
        match &te.kind {
            TypeExprKind::Named(n, args) => {
                if args.is_empty() {
                    if let Some(&i) = tp.get(n) {
                        if let Some(prev) = &binds[i] {
                            if prev != actual {
                                return Err(CompileError::new(format!("conflicting types for '{n}': {} and {}", display_ty(prev), display_ty(actual)), span));
                            }
                        } else {
                            binds[i] = Some(actual.clone());
                        }
                        return Ok(());
                    }
                }
                match n.as_str() {
                    "Vec" if args.len() == 1 => {
                        if let Ty::Vec(inner) = actual {
                            return self.infer_pattern(&args[0], inner, tp, binds, span);
                        }
                    }
                    "GpuBuf" if args.len() == 1 => {
                        if let Ty::GpuBuf(inner) = actual {
                            return self.infer_pattern(&args[0], inner, tp, binds, span);
                        }
                    }
                    "Task" if args.len() == 1 => {
                        if let Ty::Task(inner) = actual {
                            return self.infer_pattern(&args[0], inner, tp, binds, span);
                        }
                    }
                    _ => {
                        if let Some(&tidx) = self.struct_by_name.get(n) {
                            if let Ty::Struct(sid) = actual {
                                let inst = self.out.structs[*sid as usize].clone();
                                let tmpl = self.struct_templates[tidx].clone();
                                if inst.template == tidx && inst.type_args.len() == args.len() && args.len() == tmpl.type_params.len() {
                                    for (a, act) in args.iter().zip(inst.type_args.iter()) {
                                        self.infer_pattern(a, act, tp, binds, span)?;
                                    }
                                }
                            }
                        } else if let Some(&tidx) = self.enum_by_name.get(n) {
                            if let Ty::Enum(eid) = actual {
                                let inst = self.out.enums[*eid as usize].clone();
                                let tmpl = self.enum_templates[tidx].clone();
                                if inst.template == tidx && inst.type_args.len() == args.len() && args.len() == tmpl.type_params.len() {
                                    for (a, act) in args.iter().zip(inst.type_args.iter()) {
                                        self.infer_pattern(a, act, tp, binds, span)?;
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(())
            }
            TypeExprKind::Ref(m, inner) => {
                if let Ty::Ref(actual_inner, am) = actual {
                    if m == am {
                        return self.infer_pattern(inner, actual_inner, tp, binds, span);
                    }
                }
                Ok(())
            }
            TypeExprKind::Ptr(m, inner) => {
                if let Ty::Ptr(actual_inner, am) = actual {
                    if m == am {
                        return self.infer_pattern(inner, actual_inner, tp, binds, span);
                    }
                }
                Ok(())
            }
            TypeExprKind::Array(inner, len_expr) => {
                if let Ty::Array(actual_elem, n) = actual {
                    let cv = eval_const_expr(len_expr, &self.out.const_vals, &self.comptime_fns)?;
                    if let ConstVal::Int(i) = cv {
                        if i >= 0 && i as usize == *n {
                            return self.infer_pattern(inner, actual_elem, tp, binds, span);
                        }
                    }
                }
                Ok(())
            }
            TypeExprKind::Slice(_) => Ok(()),
            TypeExprKind::Fn { params, ret } => {
                if let Ty::Fn(actual_params, actual_ret) = actual {
                    if params.len() == actual_params.len() {
                        for (p, a) in params.iter().zip(actual_params.iter()) {
                            self.infer_pattern(p, a, tp, binds, span)?;
                        }
                        self.infer_pattern(ret, actual_ret, tp, binds, span)?;
                    }
                }
                Ok(())
            }
        }
    }

    /// Formats a method owner type with its defining module for diagnostics.
    fn method_owner_display(&self, owner_name: &str) -> String {
        if let Some(&tidx) = self.struct_by_name.get(owner_name) {
            let tmpl = &self.struct_templates[tidx];
            module_qualified_name(&tmpl.name, &tmpl.module_path)
        } else if let Some(&tidx) = self.enum_by_name.get(owner_name) {
            let tmpl = &self.enum_templates[tidx];
            module_qualified_name(&tmpl.name, &tmpl.module_path)
        } else {
            owner_name.to_string()
        }
    }

    fn check_method_access(
        &self,
        kind: &str,
        name: &str,
        owner_name: &str,
        entry: &MethodEntry,
        ctx: &FnCtx,
        span: Span,
    ) -> Result<(), CompileError> {
        if entry.is_pub || ctx.module_path.starts_with(&entry.module_path) {
            return Ok(());
        }
        let owner = self.method_owner_display(owner_name);
        let message = match &entry.private_trait {
            Some(trait_name) => {
                format!("{kind} '{name}' of type '{owner}' is private because trait '{trait_name}' is private")
            }
            None => format!("{kind} '{name}' of type '{owner}' is private"),
        };
        Err(CompileError::new(message, span))
    }

    fn owner_name_of_ty(&self, ty: &Ty) -> Option<String> {
        Some(match ty {
            Ty::Struct(id) => {
                let inst = &self.out.structs[*id as usize];
                self.struct_templates[inst.template].name.clone()
            }
            Ty::Enum(id) => {
                let inst = &self.out.enums[*id as usize];
                self.enum_templates[inst.template].name.clone()
            }
            Ty::Bool => "bool".to_string(),
            Ty::I32 => "i32".to_string(),
            Ty::I64 => "i64".to_string(),
            Ty::U64 => "u64".to_string(),
            Ty::Usize => "usize".to_string(),
            Ty::F32 => "f32".to_string(),
            Ty::F64 => "f64".to_string(),
            Ty::Str => "str".to_string(),
            Ty::String => "String".to_string(),
            Ty::Bytes => "Bytes".to_string(),
            _ => return None,
        })
    }

    fn target_te_matches_ty(&self, te: &TypeExpr, impl_params: &[String], ty: &Ty, binds: &mut HashMap<String, Ty>) -> bool {
        match &te.kind {
            TypeExprKind::Named(n, args) => {
                if args.is_empty() && impl_params.iter().any(|p| p == n) {
                    if let Some(prev) = binds.get(n) {
                        return prev == ty;
                    }
                    binds.insert(n.clone(), ty.clone());
                    return true;
                }
                if args.is_empty() {
                    let prim = match n.as_str() {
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
                        "Bytes" => Some(Ty::Bytes),
                        _ => None,
                    };
                    if let Some(p) = prim {
                        return *ty == p;
                    }
                }
                match ty {
                    Ty::Vec(inner) if n == "Vec" && args.len() == 1 => self.target_te_matches_ty(&args[0], impl_params, inner, binds),
                    Ty::GpuBuf(inner) if n == "GpuBuf" && args.len() == 1 => self.target_te_matches_ty(&args[0], impl_params, inner, binds),
                    Ty::Task(inner) if n == "Task" && args.len() == 1 => self.target_te_matches_ty(&args[0], impl_params, inner, binds),
                    Ty::Struct(id) => {
                        let inst = self.out.structs[*id as usize].clone();
                        let tmpl = self.struct_templates[inst.template].clone();
                        tmpl.name == *n && inst.type_args.len() == args.len()
                            && args.iter().zip(inst.type_args.iter()).all(|(a, t)| self.target_te_matches_ty(a, impl_params, t, binds))
                    }
                    Ty::Enum(id) => {
                        let inst = self.out.enums[*id as usize].clone();
                        let tmpl = self.enum_templates[inst.template].clone();
                        tmpl.name == *n && inst.type_args.len() == args.len()
                            && args.iter().zip(inst.type_args.iter()).all(|(a, t)| self.target_te_matches_ty(a, impl_params, t, binds))
                    }
                    _ => false,
                }
            }
            TypeExprKind::Ref(m, inner) => match ty {
                Ty::Ref(t, tm) => m == tm && self.target_te_matches_ty(inner, impl_params, t, binds),
                _ => false,
            },
            TypeExprKind::Ptr(m, inner) => match ty {
                Ty::Ptr(t, tm) => m == tm && self.target_te_matches_ty(inner, impl_params, t, binds),
                _ => false,
            },
            TypeExprKind::Slice(inner) => match ty {
                Ty::Slice(t, _) => self.target_te_matches_ty(inner, impl_params, t, binds),
                _ => false,
            },
            TypeExprKind::Array(inner, len_expr) => match ty {
                Ty::Array(t, n) => {
                    let cv = match eval_const_expr(len_expr, &self.out.const_vals, &self.comptime_fns) {
                        Ok(v) => v,
                        Err(_) => return false,
                    };
                    matches!(cv, ConstVal::Int(i) if i >= 0 && i as usize == *n)
                        && self.target_te_matches_ty(inner, impl_params, t, binds)
                }
                _ => false,
            },
            TypeExprKind::Fn { params, ret } => match ty {
                Ty::Fn(tparams, tret) => params.len() == tparams.len()
                    && params.iter().zip(tparams.iter()).all(|(a, t)| self.target_te_matches_ty(a, impl_params, t, binds))
                    && self.target_te_matches_ty(ret, impl_params, tret, binds),
                _ => false,
            },
        }
    }

    fn find_method(&self, owner: &str, name: &str, owner_ty: &Ty) -> Option<MethodEntry> {
        let list = self.methods.get(&(owner.to_string(), name.to_string()))?;
        for e in list {
            let mut binds: HashMap<String, Ty> = HashMap::new();
            if self.target_te_matches_ty(&e.target_te, &e.impl_params, owner_ty, &mut binds)
                && e.impl_params.iter().all(|p| binds.contains_key(p))
            {
                return Some(e.clone());
            }
        }
        None
    }

    fn trait_impl_exists_for_ty(&self, trait_name: &str, ty: &Ty) -> bool {
        let Some(owner) = self.owner_name_of_ty(ty) else { return false };
        self.trait_impls.iter().any(|ti| {
            ti.trait_name == trait_name && ti.owner == owner && {
                let mut binds: HashMap<String, Ty> = HashMap::new();
                self.target_te_matches_ty(&ti.target_te, &ti.impl_params, ty, &mut binds)
                    && ti.impl_params.iter().all(|p| binds.contains_key(p))
            }
        })
    }

    fn resolve_impl_env(&mut self, entry: &MethodEntry, owner_ty: &Ty, span: Span) -> Result<HashMap<String, Ty>, CompileError> {
        let tp_index: HashMap<String, usize> = entry.impl_params.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
        let mut binds: Vec<Option<Ty>> = vec![None; entry.impl_params.len()];
        self.infer_pattern(&entry.target_te, owner_ty, &tp_index, &mut binds, span)?;
        let mut fenv = HashMap::new();
        for (i, tp) in entry.impl_params.iter().enumerate() {
            match &binds[i] {
                Some(t) => { fenv.insert(tp.clone(), t.clone()); }
                None => return Err(CompileError::new(format!("cannot infer impl type parameter '{tp}' from {}", self.describe_ty(owner_ty)), span)),
            }
        }
        fenv.insert("Self".to_string(), owner_ty.clone());
        let resolved = self.resolve_type(&entry.target_te, &fenv, false)?;
        if &resolved != owner_ty {
            return Err(CompileError::new(format!("method target type does not match {}", self.describe_ty(owner_ty)), span));
        }
        Ok(fenv)
    }

    fn describe_ty(&self, ty: &Ty) -> String {
        match ty {
            Ty::Struct(id) => self.out.structs[*id as usize].name.clone(),
            Ty::Enum(id) => self.out.enums[*id as usize].name.clone(),
            Ty::Ref(inner, mutable) => format!("&{}{}", if *mutable { "mut " } else { "" }, self.describe_ty(inner)),
            Ty::Ptr(inner, mutable) => format!("*{}{}", if *mutable { "mut " } else { "const " }, self.describe_ty(inner)),
            _ => display_ty(ty),
        }
    }

    fn validate_trait_bounds(&self, decl: &FnDecl, fenv: &HashMap<String, Ty>, span: Span) -> Result<(), CompileError> {
        for (tp, bounds) in decl.type_params.iter().zip(decl.type_bounds.iter()) {
            if bounds.is_empty() {
                continue;
            }
            let Some(ty) = fenv.get(tp) else {
                return Err(CompileError::new(format!("missing type argument for '{tp}'"), span));
            };
            for tr in bounds {
                if !self.trait_decls.contains_key(tr) {
                    return Err(CompileError::new(format!("unknown trait '{tr}' in trait bound"), span));
                }
                if !self.trait_impl_exists_for_ty(tr, ty) {
                    return Err(CompileError::new(format!("type {} does not implement trait '{}'", self.describe_ty(ty), tr), span));
                }
            }
        }
        Ok(())
    }

    fn resolve_owner_ty_for_name(&mut self, name: &str, type_args: &[TypeExpr], expected: Option<&Ty>, ctx: &mut FnCtx, span: Span) -> Result<Option<Ty>, CompileError> {
        if let Some(&tidx) = self.struct_by_name.get(name) {
            let tmpl = self.struct_templates[tidx].clone();
            let sid = if !type_args.is_empty() {
                let targs = self.resolve_type_args(type_args, ctx)?;
                let id = self.instantiate_struct(tidx, targs, span)?;
                if let Some(Ty::Struct(eid)) = expected {
                    if *eid != id {
                        return Err(CompileError::new("associated function type arguments do not match the expected struct type", span));
                    }
                }
                id
            } else if let Some(Ty::Struct(eid)) = expected {
                if self.out.structs[*eid as usize].template == tidx {
                    *eid
                } else {
                    return Err(CompileError::new(format!("expected struct '{}' but found associated call on '{name}'", self.out.structs[*eid as usize].name), span));
                }
            } else if tmpl.type_params.is_empty() {
                self.instantiate_struct(tidx, vec![], span)?
            } else {
                return Err(CompileError::new(format!("type '{}' needs type arguments; write {}::<...>::... or add a type annotation", name, name), span));
            };
            return Ok(Some(Ty::Struct(sid)));
        }
        if let Some(&tidx) = self.enum_by_name.get(name) {
            let tmpl = self.enum_templates[tidx].clone();
            let eid = if !type_args.is_empty() {
                let targs = self.resolve_type_args(type_args, ctx)?;
                let id = self.instantiate_enum(tidx, targs, span)?;
                if let Some(Ty::Enum(eeid)) = expected {
                    if *eeid != id {
                        return Err(CompileError::new("associated function type arguments do not match the expected enum type", span));
                    }
                }
                id
            } else if let Some(Ty::Enum(eeid)) = expected {
                if self.out.enums[*eeid as usize].template == tidx {
                    *eeid
                } else {
                    return Err(CompileError::new(format!("expected enum '{}' but found associated call on '{name}'", self.out.enums[*eeid as usize].name), span));
                }
            } else if tmpl.type_params.is_empty() {
                self.instantiate_enum(tidx, vec![], span)?
            } else {
                return Err(CompileError::new(format!("type '{}' needs type arguments; write {}::<...>::... or add a type annotation", name, name), span));
            };
            return Ok(Some(Ty::Enum(eid)));
        }
        let prim = match name {
            "i64" => Some(Ty::I64),
            "i32" => Some(Ty::I32),
            "u64" => Some(Ty::U64),
            "usize" => Some(Ty::Usize),
            "bool" => Some(Ty::Bool),
            "f32" => Some(Ty::F32),
            "f64" => Some(Ty::F64),
            "str" => Some(Ty::Str),
            "String" => Some(Ty::String),
            "Bytes" => Some(Ty::Bytes),
            _ => None,
        };
        if let Some(t) = prim {
            if !type_args.is_empty() {
                return Err(CompileError::new(format!("type '{name}' does not take type arguments"), span));
            }
            return Ok(Some(t));
        }
        Ok(None)
    }

    fn check_user_method_call(&mut self, e: &Expr, recv_ty: &Ty, peeled: &Ty, name: &str, type_args: &[TypeExpr], args: &[Expr], ctx: &mut FnCtx) -> Result<Option<Ty>, CompileError> {
        let span = e.span;
        let Some(owner_name) = self.owner_name_of_ty(peeled) else { return Ok(None) };
        let Some(entry) = self.find_method(&owner_name, name, peeled) else {
            if self.methods.contains_key(&(owner_name.clone(), name.to_string())) {
                return Err(CompileError::new(format!("method '{}' is not implemented for type {}", name, self.describe_ty(peeled)), span));
            }
            return Ok(None);
        };
        self.check_method_access("method", name, &owner_name, &entry, ctx, span)?;
        if !entry.has_self {
            return Err(CompileError::new(format!("associated function '{}' must be called as {}::{}(...)", name, owner_name, name), span));
        }
        let decl = self.fn_templates[entry.fn_tidx].decl.clone();
        let n_impl = entry.impl_params.len();
        let method_tps = decl.type_params[n_impl..].to_vec();
        let mut fenv = self.resolve_impl_env(&entry, peeled, span)?;
        let mut arg_tys: Option<Vec<Ty>> = None;
        if !type_args.is_empty() {
            if type_args.len() != method_tps.len() {
                return Err(CompileError::new(format!("method '{name}' expects {} type arguments, got {}", method_tps.len(), type_args.len()), span));
            }
            let resolved = self.resolve_type_args(type_args, ctx)?;
            for (p, t) in method_tps.iter().zip(resolved.iter()) {
                fenv.insert(p.clone(), t.clone());
            }
        } else if !method_tps.is_empty() {
            if args.len() + 1 != decl.params.len() {
                return Err(CompileError::new(format!("method '{name}' expects {} arguments, got {}", decl.params.len() - 1, args.len()), span));
            }
            let tp_index: HashMap<String, usize> = method_tps.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
            let mut binds: Vec<Option<Ty>> = vec![None; method_tps.len()];
            let mut tys = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let at = self.check_expr(a, None, true, ctx)?;
                self.infer_pattern(&decl.params[i + 1].ty, &at, &tp_index, &mut binds, span)?;
                tys.push(at);
            }
            for (i, tp) in method_tps.iter().enumerate() {
                match &binds[i] {
                    Some(t) => { fenv.insert(tp.clone(), t.clone()); }
                    None => return Err(CompileError::new(format!("cannot infer type parameter '{tp}' for method '{name}'; use a turbofish like .{name}::<...>()"), span)),
                }
            }
            arg_tys = Some(tys);
        }
        self.validate_trait_bounds(&decl, &fenv, span)?;
        let inst_idx = self.instantiate(entry.fn_tidx, &fenv)?;
        let inst = self.out.functions[inst_idx].clone();
        if args.len() + 1 != inst.params.len() {
            return Err(CompileError::new(format!("method '{name}' expects {} arguments, got {}", inst.params.len() - 1, args.len()), span));
        }
        let self_pt = &inst.params[0].1;
        match self_pt {
            Ty::Ref(inner, want_mut) => match recv_ty {
                Ty::Ref(rinner, rm) => {
                    if rinner != inner {
                        return Err(CompileError::new(format!("method '{name}' receiver has type {}, expected {}", display_ty(recv_ty), display_ty(self_pt)), span));
                    }
                    if *want_mut && !*rm {
                        return Err(CompileError::new(format!("cannot call '&mut self' method '{name}' through a shared reference"), span));
                    }
                }
                other => {
                    if other != inner.as_ref() {
                        return Err(CompileError::new(format!("method '{name}' receiver has type {}, expected {}", display_ty(recv_ty), display_ty(self_pt)), span));
                    }
                }
            },
            other => {
                if matches!(recv_ty, Ty::Ref(_, _)) {
                    return Err(CompileError::new(format!("cannot call by-value method '{name}' on a reference; pass an owned value"), span));
                }
                if !self.types_match(recv_ty, other) {
                    return Err(CompileError::new(format!("method '{name}' receiver has type {}, expected {}", display_ty(recv_ty), display_ty(other)), span));
                }
            }
        }
        for (i, a) in args.iter().enumerate() {
            let pt = &inst.params[i + 1].1;
            let at = if let Some(ref tys) = arg_tys {
                tys[i].clone()
            } else {
                self.check_expr(a, Some(pt), true, ctx)?
            };
            if !self.types_match(&at, pt) {
                return Err(CompileError::new(format!("argument {} to method '{name}' has type {}, expected {}", i + 1, display_ty(&at), display_ty(pt)), a.span));
            }
        }
        if inst.is_async {
            return Ok(Some(self.check_async_call(e, &inst)?));
        }
        let ret = inst.ret.clone();
        self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Fn(inst.name.clone()), ret: ret.clone() });
        Ok(Some(ret))
    }

    fn try_check_associated_call(&mut self, e: &Expr, type_name: &str, type_args: &[TypeExpr], assoc_name: &str, args: &[Expr], expected: Option<&Ty>, ctx: &mut FnCtx, span: Span) -> Result<Option<Ty>, CompileError> {
        let owner_ty = if type_name == "Self" {
            let Some(t) = ctx.type_env.get("Self").cloned() else {
                return Err(CompileError::new("'Self' is only available inside an impl or trait definition", span));
            };
            if !type_args.is_empty() {
                return Err(CompileError::new("'Self' does not take type arguments", span));
            }
            t
        } else {
            let owner_res = self.resolve_owner_ty_for_name(type_name, type_args, expected, ctx, span);
            match owner_res {
                Ok(Some(t)) => t,
                Ok(None) => return Ok(None),
                Err(err) => {
                    let generic_owner = self.struct_by_name.get(type_name).map(|&i| !self.struct_templates[i].type_params.is_empty()).unwrap_or(false)
                        || self.enum_by_name.get(type_name).map(|&i| !self.enum_templates[i].type_params.is_empty()).unwrap_or(false);
                    if type_args.is_empty() && generic_owner {
                        if let Some(entries) = self.methods.get(&(type_name.to_string(), assoc_name.to_string())).cloned() {
                            let mut saw_self_method = false;
                            for entry in entries {
                                if entry.has_self {
                                    saw_self_method = true;
                                    continue;
                                }
                                let decl = self.fn_templates[entry.fn_tidx].decl.clone();
                                let n_impl = entry.impl_params.len();
                                let method_tps = decl.type_params[n_impl..].to_vec();
                                if !method_tps.is_empty() || args.len() != decl.params.len() {
                                    continue;
                                }
                                let tp_index: HashMap<String, usize> = entry.impl_params.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
                                let mut binds: Vec<Option<Ty>> = vec![None; entry.impl_params.len()];
                                let mut arg_tys = Vec::new();
                                let mut inferred_ok = true;
                                for (i, a) in args.iter().enumerate() {
                                    let at = self.check_expr(a, None, true, ctx)?;
                                    if self.infer_pattern(&decl.params[i].ty, &at, &tp_index, &mut binds, span).is_err() {
                                        inferred_ok = false;
                                        break;
                                    }
                                    arg_tys.push(at);
                                }
                                let mut fenv: HashMap<String, Ty> = HashMap::new();
                                if inferred_ok {
                                    for (i, tp) in entry.impl_params.iter().enumerate() {
                                        match &binds[i] {
                                            Some(t) => { fenv.insert(tp.clone(), t.clone()); }
                                            None => { inferred_ok = false; break; }
                                        }
                                    }
                                }
                                if inferred_ok {
                                    if let Ok(target) = self.resolve_type(&entry.target_te, &fenv, false) {
                                        let mut check_binds = HashMap::new();
                                        if !self.target_te_matches_ty(&entry.target_te, &entry.impl_params, &target, &mut check_binds) {
                                            continue;
                                        }
                                        self.check_method_access("associated function", assoc_name, type_name, &entry, ctx, span)?;
                                        fenv.insert("Self".to_string(), target.clone());
                                        self.validate_trait_bounds(&decl, &fenv, span)?;
                                        let inst_idx = self.instantiate(entry.fn_tidx, &fenv)?;
                                        let inst = self.out.functions[inst_idx].clone();
                                        if args.len() != inst.params.len() {
                                            return Err(CompileError::new(format!("associated function '{}::{}' expects {} arguments, got {}", type_name, assoc_name, inst.params.len(), args.len()), span));
                                        }
                                        for (i, a) in args.iter().enumerate() {
                                            let pt = &inst.params[i].1;
                                            if !self.types_match(&arg_tys[i], pt) {
                                                return Err(CompileError::new(format!("argument {} to '{}::{}' has type {}, expected {}", i + 1, type_name, assoc_name, self.describe_ty(&arg_tys[i]), self.describe_ty(pt)), a.span));
                                            }
                                        }
                                        if inst.is_async {
                                            return Ok(Some(self.check_async_call(e, &inst)?));
                                        }
                                        let ret = inst.ret.clone();
                                        self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Fn(inst.name.clone()), ret: ret.clone() });
                                        return Ok(Some(ret));
                                    }
                                }
                            }
                            if saw_self_method {
                                return Err(CompileError::new(format!("method '{assoc_name}' requires a receiver; call it as value.{assoc_name}(...)"), span));
                            }
                        }
                    }
                    return Err(err);
                }
            }
        };
        let owner_name = self.owner_name_of_ty(&owner_ty).unwrap_or_else(|| type_name.to_string());
        let Some(entry) = self.find_method(&owner_name, assoc_name, &owner_ty) else {
            if self.methods.contains_key(&(owner_name.clone(), assoc_name.to_string())) {
                return Err(CompileError::new(format!("associated function '{}::{}' is not implemented for type {}", type_name, assoc_name, self.describe_ty(&owner_ty)), span));
            }
            return Ok(None);
        };
        self.check_method_access("associated function", assoc_name, &owner_name, &entry, ctx, span)?;
        if entry.has_self {
            return Err(CompileError::new(format!("method '{assoc_name}' requires a receiver; call it as value.{assoc_name}(...)"), span));
        }
        let decl = self.fn_templates[entry.fn_tidx].decl.clone();
        let n_impl = entry.impl_params.len();
        let method_tps = decl.type_params[n_impl..].to_vec();
        let mut fenv = self.resolve_impl_env(&entry, &owner_ty, span)?;
        let mut arg_tys: Option<Vec<Ty>> = None;
        if !method_tps.is_empty() {
            if args.len() != decl.params.len() {
                return Err(CompileError::new(format!("associated function '{}::{}' expects {} arguments, got {}", type_name, assoc_name, decl.params.len(), args.len()), span));
            }
            let tp_index: HashMap<String, usize> = method_tps.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
            let mut binds: Vec<Option<Ty>> = vec![None; method_tps.len()];
            let mut tys = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let at = self.check_expr(a, None, true, ctx)?;
                self.infer_pattern(&decl.params[i].ty, &at, &tp_index, &mut binds, span)?;
                tys.push(at);
            }
            for (i, tp) in method_tps.iter().enumerate() {
                match &binds[i] {
                    Some(t) => { fenv.insert(tp.clone(), t.clone()); }
                    None => return Err(CompileError::new(format!("cannot infer type parameter '{tp}' for '{}::{}'", type_name, assoc_name), span)),
                }
            }
            arg_tys = Some(tys);
        }
        self.validate_trait_bounds(&decl, &fenv, span)?;
        let inst_idx = self.instantiate(entry.fn_tidx, &fenv)?;
        let inst = self.out.functions[inst_idx].clone();
        if args.len() != inst.params.len() {
            return Err(CompileError::new(format!("associated function '{}::{}' expects {} arguments, got {}", type_name, assoc_name, inst.params.len(), args.len()), span));
        }
        for (i, a) in args.iter().enumerate() {
            let pt = &inst.params[i].1;
            let at = if let Some(ref tys) = arg_tys {
                tys[i].clone()
            } else {
                self.check_expr(a, Some(pt), true, ctx)?
            };
            if !self.types_match(&at, pt) {
                return Err(CompileError::new(format!("argument {} to '{}::{}' has type {}, expected {}", i + 1, type_name, assoc_name, self.describe_ty(&at), self.describe_ty(pt)), a.span));
            }
        }
        if inst.is_async {
            return Ok(Some(self.check_async_call(e, &inst)?));
        }
        let ret = inst.ret.clone();
        self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Fn(inst.name.clone()), ret: ret.clone() });
        Ok(Some(ret))
    }

    fn check_method_call(&mut self, e: &Expr, receiver: &Expr, name: &str, type_args: &[TypeExpr], args: &[Expr], ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let span = e.span;
        let recv_ty = self.check_expr(receiver, None, false, ctx)?;
        let mut peeled = recv_ty.clone();
        while let Ty::Ref(inner, _) = peeled {
            peeled = *inner;
        }
        if ctx.in_kernel {
            if !type_args.is_empty() {
                return Err(CompileError::new("builtin methods do not take type arguments", span));
            }
            if name == "len" && args.is_empty() && matches!(peeled, Ty::Slice(_, _)) {
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Method(BuiltinMethod::Len), ret: Ty::Usize });
                return Ok(Ty::Usize);
            }
            return Err(CompileError::new("only slice.len() is supported as a method inside gpu functions", span));
        }
        if let Some(ret) = self.check_user_method_call(e, &recv_ty, &peeled, name, type_args, args, ctx)? {
            return Ok(ret);
        }
        if !type_args.is_empty() {
            return Err(CompileError::new("builtin methods do not take type arguments", span));
        }
        let set = |this: &mut Self, m: BuiltinMethod, ret: Ty| {
            this.out.call_info.insert(e.id, CallInfo { kind: CallKind::Method(m), ret: ret.clone() });
            ret
        };
        match name {
            "len" => {
                if !args.is_empty() { return Err(CompileError::new("len() takes no arguments", span)); }
                let ok = matches!(peeled, Ty::Vec(_) | Ty::String | Ty::Str | Ty::Array(_, _) | Ty::Bytes)
                    || peeled.is_collection_handle();
                if !ok {
                    return Err(CompileError::new(format!("len() is not available on type {}", display_ty(&recv_ty)), span));
                }
                Ok(set(self, BuiltinMethod::Len, Ty::Usize))
            }
            "is_empty" => {
                if !args.is_empty() { return Err(CompileError::new("is_empty() takes no arguments", span)); }
                let ok = matches!(peeled, Ty::Vec(_) | Ty::String | Ty::Str | Ty::Array(_, _) | Ty::Bytes)
                    || peeled.is_collection_handle();
                if !ok {
                    return Err(CompileError::new(format!("is_empty() is not available on type {}", display_ty(&recv_ty)), span));
                }
                Ok(set(self, BuiltinMethod::IsEmpty, Ty::Bool))
            }
            "capacity" => {
                if !args.is_empty() { return Err(CompileError::new("capacity() takes no arguments", span)); }
                if !matches!(peeled, Ty::Vec(_) | Ty::String | Ty::Bytes) {
                    return Err(CompileError::new(format!("capacity() is only available on Vec, String, and Bytes, found {}", display_ty(&recv_ty)), span));
                }
                Ok(set(self, BuiltinMethod::Capacity, Ty::Usize))
            }
            "clear" => {
                if !args.is_empty() { return Err(CompileError::new("clear() takes no arguments", span)); }
                let ok = matches!(peeled, Ty::Vec(_) | Ty::String | Ty::Bytes) || peeled.is_collection_handle();
                if !ok {
                    return Err(CompileError::new(format!("clear() is not available on type {}", display_ty(&recv_ty)), span));
                }
                if let Ty::Vec(elem) = &peeled {
                    if !elem.is_std_value() {
                        return Err(CompileError::new("clear() on Vec<T> requires a copyable element type in this milestone", span));
                    }
                }
                Ok(set(self, BuiltinMethod::Clear, Ty::Unit))
            }
            "truncate" => {
                if args.len() != 1 { return Err(CompileError::new("truncate() takes one usize length argument", span)); }
                if let Ty::Vec(elem) = &peeled {
                    if !elem.is_std_value() {
                        return Err(CompileError::new("truncate() on Vec<T> requires a copyable element type in this milestone", span));
                    }
                } else if peeled != Ty::Bytes {
                    return Err(CompileError::new(format!("truncate() is only available on Vec and Bytes, found {}", display_ty(&recv_ty)), span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                Ok(set(self, BuiltinMethod::Truncate, Ty::Unit))
            }
            "reserve" => {
                if args.len() != 1 { return Err(CompileError::new("reserve() takes one usize extra-capacity argument", span)); }
                let ok = matches!(peeled, Ty::Vec(_) | Ty::String | Ty::Bytes | Ty::HashMap(_, _) | Ty::HashSet(_));
                if !ok {
                    return Err(CompileError::new(format!("reserve() is not available on type {}", display_ty(&recv_ty)), span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                Ok(set(self, BuiltinMethod::Reserve, Ty::Unit))
            }
            "shrink_to_fit" => {
                if !args.is_empty() { return Err(CompileError::new("shrink_to_fit() takes no arguments", span)); }
                if !matches!(peeled, Ty::Vec(_) | Ty::String | Ty::Bytes) {
                    return Err(CompileError::new(format!("shrink_to_fit() is only available on Vec, String, and Bytes, found {}", display_ty(&recv_ty)), span));
                }
                Ok(set(self, BuiltinMethod::ShrinkToFit, Ty::Unit))
            }
            "push" => {
                if args.len() != 1 { return Err(CompileError::new("push() takes one argument", span)); }
                let elem = match &peeled {
                    Ty::Vec(elem) | Ty::PriorityQueue(elem) => (**elem).clone(),
                    _ => return Err(CompileError::new(format!("push() is only available on Vec<T> and PriorityQueue<T>, found {}", display_ty(&recv_ty)), span)),
                };
                let at = self.check_expr(&args[0], Some(&elem), false, ctx)?;
                if !self.types_match(&at, &elem) {
                    return Err(CompileError::new(format!("push() value has type {}, expected {}", display_ty(&at), display_ty(&elem)), args[0].span));
                }
                Ok(set(self, BuiltinMethod::Push, Ty::Unit))
            }
            "push_str" => {
                if args.len() != 1 { return Err(CompileError::new("push_str() takes one argument", span)); }
                if !matches!(peeled, Ty::String | Ty::Bytes) {
                    return Err(CompileError::new(format!("push_str() is only available on String and Bytes, found {}", display_ty(&recv_ty)), span));
                }
                let at = self.check_expr(&args[0], Some(&Ty::Str), false, ctx)?;
                if at != Ty::Str {
                    return Err(CompileError::new(format!("push_str() expects str, found {}", display_ty(&at)), args[0].span));
                }
                Ok(set(self, BuiltinMethod::PushStr, Ty::Unit))
            }
            "push_byte" => {
                if args.len() != 1 { return Err(CompileError::new("push_byte() takes one i64 argument", span)); }
                if peeled != Ty::Bytes {
                    return Err(CompileError::new(format!("push_byte() is only available on Bytes, found {}", display_ty(&recv_ty)), span));
                }
                self.expect_arg(args, 0, &Ty::I64, ctx)?;
                Ok(set(self, BuiltinMethod::PushByte, Ty::Unit))
            }
            "to_string" => {
                if !args.is_empty() { return Err(CompileError::new("to_string() takes no arguments", span)); }
                if !matches!(peeled, Ty::Str | Ty::Bytes) {
                    return Err(CompileError::new(format!("to_string() is only available on str and Bytes, found {}", display_ty(&recv_ty)), span));
                }
                Ok(set(self, BuiltinMethod::ToString, Ty::String))
            }
            "pop_or" => {
                if args.len() != 1 { return Err(CompileError::new("pop_or(default) takes one argument", span)); }
                let elem = match &peeled {
                    Ty::Vec(elem) | Ty::PriorityQueue(elem) => (**elem).clone(),
                    _ => return Err(CompileError::new(format!("pop_or() is only available on Vec<T> and PriorityQueue<T>, found {}", display_ty(&recv_ty)), span)),
                };
                if let Ty::Vec(_) = &peeled {
                    if !elem.is_std_value() {
                        return Err(CompileError::new("pop_or() on Vec<T> requires a copyable element type in this milestone", span));
                    }
                }
                let at = self.check_expr(&args[0], Some(&elem), false, ctx)?;
                if !self.types_match(&at, &elem) {
                    return Err(CompileError::new(format!("pop_or() default has type {}, expected {}", display_ty(&at), display_ty(&elem)), args[0].span));
                }
                Ok(set(self, BuiltinMethod::PopOr, elem))
            }
            "insert" => match &peeled {
                Ty::Vec(elem) => {
                    if args.len() != 2 { return Err(CompileError::new("Vec::insert(index, value) takes two arguments", span)); }
                    if !elem.is_std_value() {
                        return Err(CompileError::new("insert() on Vec<T> requires a copyable element type in this milestone", span));
                    }
                    self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                    let at = self.check_expr(&args[1], Some(elem), false, ctx)?;
                    if !self.types_match(&at, elem) {
                        return Err(CompileError::new(format!("insert() value has type {}, expected {}", display_ty(&at), display_ty(elem)), args[1].span));
                    }
                    Ok(set(self, BuiltinMethod::InsertAt, Ty::Unit))
                }
                Ty::HashMap(k, v) => {
                    if args.len() != 2 { return Err(CompileError::new("HashMap::insert(key, value) takes two arguments", span)); }
                    let kt = self.check_expr(&args[0], Some(k), false, ctx)?;
                    if !self.types_match(&kt, k) {
                        return Err(CompileError::new(format!("insert() key has type {}, expected {}", display_ty(&kt), display_ty(k)), args[0].span));
                    }
                    let vt = self.check_expr(&args[1], Some(v), false, ctx)?;
                    if !self.types_match(&vt, v) {
                        return Err(CompileError::new(format!("insert() value has type {}, expected {}", display_ty(&vt), display_ty(v)), args[1].span));
                    }
                    Ok(set(self, BuiltinMethod::MapInsert, Ty::Bool))
                }
                Ty::HashSet(k) => {
                    if args.len() != 1 { return Err(CompileError::new("HashSet::insert(key) takes one argument", span)); }
                    let kt = self.check_expr(&args[0], Some(k), false, ctx)?;
                    if !self.types_match(&kt, k) {
                        return Err(CompileError::new(format!("insert() key has type {}, expected {}", display_ty(&kt), display_ty(k)), args[0].span));
                    }
                    Ok(set(self, BuiltinMethod::SetInsert, Ty::Bool))
                }
                _ => Err(CompileError::new(format!("insert() is not available on type {}", display_ty(&recv_ty)), span)),
            },
            "remove" => match &peeled {
                Ty::Vec(elem) => {
                    if args.len() != 1 { return Err(CompileError::new("Vec::remove(index) takes one argument", span)); }
                    if !elem.is_std_value() {
                        return Err(CompileError::new("remove() on Vec<T> requires a copyable element type in this milestone", span));
                    }
                    self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                    let ret = (**elem).clone();
                    Ok(set(self, BuiltinMethod::RemoveAt, ret))
                }
                Ty::HashSet(k) => {
                    if args.len() != 1 { return Err(CompileError::new("HashSet::remove(key) takes one argument", span)); }
                    let kt = self.check_expr(&args[0], Some(k), false, ctx)?;
                    if !self.types_match(&kt, k) {
                        return Err(CompileError::new(format!("remove() key has type {}, expected {}", display_ty(&kt), display_ty(k)), args[0].span));
                    }
                    Ok(set(self, BuiltinMethod::SetRemove, Ty::Bool))
                }
                _ => Err(CompileError::new(format!("remove() is not available on type {}", display_ty(&recv_ty)), span)),
            },
            "swap_remove" => {
                if args.len() != 1 { return Err(CompileError::new("swap_remove(index) takes one argument", span)); }
                let Ty::Vec(elem) = &peeled else {
                    return Err(CompileError::new(format!("swap_remove() is only available on Vec<T>, found {}", display_ty(&recv_ty)), span));
                };
                if !elem.is_std_value() {
                    return Err(CompileError::new("swap_remove() on Vec<T> requires a copyable element type in this milestone", span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                let ret = (**elem).clone();
                Ok(set(self, BuiltinMethod::SwapRemove, ret))
            }
            "get" => {
                if args.len() != 1 { return Err(CompileError::new("get(index) takes one argument", span)); }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                match &peeled {
                    Ty::Deque(elem) => { let ret = (**elem).clone(); Ok(set(self, BuiltinMethod::Get, ret)) }
                    Ty::Bytes => Ok(set(self, BuiltinMethod::Get, Ty::I64)),
                    _ => Err(CompileError::new(format!("get() is only available on Deque<T> and Bytes, found {}", display_ty(&recv_ty)), span)),
                }
            }
            "get_or" | "remove_or" => {
                if args.len() != 2 { return Err(CompileError::new(format!("{name}(key, default) takes two arguments"), span)); }
                let Ty::HashMap(k, v) = &peeled else {
                    return Err(CompileError::new(format!("{name}() is only available on HashMap<K, V>, found {}", display_ty(&recv_ty)), span));
                };
                let kt = self.check_expr(&args[0], Some(k), false, ctx)?;
                if !self.types_match(&kt, k) {
                    return Err(CompileError::new(format!("{name}() key has type {}, expected {}", display_ty(&kt), display_ty(k)), args[0].span));
                }
                let vt = self.check_expr(&args[1], Some(v), false, ctx)?;
                if !self.types_match(&vt, v) {
                    return Err(CompileError::new(format!("{name}() default has type {}, expected {}", display_ty(&vt), display_ty(v)), args[1].span));
                }
                let ret = (**v).clone();
                if name == "get_or" { Ok(set(self, BuiltinMethod::GetOr, ret)) } else { Ok(set(self, BuiltinMethod::MapRemoveOr, ret)) }
            }
            "contains" => {
                if args.len() != 1 { return Err(CompileError::new("contains(key) takes one argument", span)); }
                let k = match &peeled {
                    Ty::HashMap(k, _) | Ty::HashSet(k) => k,
                    _ => return Err(CompileError::new(format!("contains() is only available on HashMap and HashSet, found {}", display_ty(&recv_ty)), span)),
                };
                let kt = self.check_expr(&args[0], Some(k), false, ctx)?;
                if !self.types_match(&kt, k) {
                    return Err(CompileError::new(format!("contains() key has type {}, expected {}", display_ty(&kt), display_ty(k)), args[0].span));
                }
                Ok(set(self, BuiltinMethod::Contains, Ty::Bool))
            }
            "keys_to_vec" | "values_to_vec" => {
                if !args.is_empty() { return Err(CompileError::new(format!("{name}() takes no arguments"), span)); }
                let Ty::HashMap(k, v) = &peeled else {
                    return Err(CompileError::new(format!("{name}() is only available on HashMap<K, V>, found {}", display_ty(&recv_ty)), span));
                };
                let ret = Ty::Vec(Box::new(if name == "keys_to_vec" { (**k).clone() } else { (**v).clone() }));
                let m = if name == "keys_to_vec" { BuiltinMethod::KeysToVec } else { BuiltinMethod::ValuesToVec };
                Ok(set(self, m, ret))
            }
            "to_vec" => {
                if !args.is_empty() { return Err(CompileError::new("to_vec() takes no arguments", span)); }
                let elem = match &peeled {
                    Ty::HashSet(k) | Ty::Deque(k) | Ty::Queue(k) | Ty::PriorityQueue(k) | Ty::LinkedList(k) => (**k).clone(),
                    _ => return Err(CompileError::new(format!("to_vec() is not available on type {}", display_ty(&recv_ty)), span)),
                };
                Ok(set(self, BuiltinMethod::ToVec, Ty::Vec(Box::new(elem))))
            }
            "push_back" | "push_front" | "enqueue" => {
                if args.len() != 1 { return Err(CompileError::new(format!("{name}(value) takes one argument"), span)); }
                let elem = match &peeled {
                    Ty::Deque(t) | Ty::LinkedList(t) if name != "enqueue" => (**t).clone(),
                    Ty::Queue(t) if name == "enqueue" => (**t).clone(),
                    _ => return Err(CompileError::new(format!("{name}() is not available on type {}", display_ty(&recv_ty)), span)),
                };
                let at = self.check_expr(&args[0], Some(&elem), false, ctx)?;
                if !self.types_match(&at, &elem) {
                    return Err(CompileError::new(format!("{name}() value has type {}, expected {}", display_ty(&at), display_ty(&elem)), args[0].span));
                }
                let m = if name == "push_front" { BuiltinMethod::PushFront } else { BuiltinMethod::PushBack };
                Ok(set(self, m, Ty::Unit))
            }
            "pop_front_or" | "dequeue_or" | "pop_back_or" | "front_or" | "back_or" | "peek_or" => {
                if args.len() != 1 { return Err(CompileError::new(format!("{name}(default) takes one argument"), span)); }
                let (elem, m) = match (&peeled, name) {
                    (Ty::Deque(t) | Ty::LinkedList(t), "pop_front_or") => ((**t).clone(), BuiltinMethod::PopFrontOr),
                    (Ty::Deque(t) | Ty::LinkedList(t), "pop_back_or") => ((**t).clone(), BuiltinMethod::PopBackOr),
                    (Ty::Deque(t) | Ty::LinkedList(t) | Ty::Queue(t), "front_or") => ((**t).clone(), BuiltinMethod::FrontOr),
                    (Ty::Deque(t) | Ty::LinkedList(t), "back_or") => ((**t).clone(), BuiltinMethod::BackOr),
                    (Ty::Queue(t), "dequeue_or") => ((**t).clone(), BuiltinMethod::PopFrontOr),
                    (Ty::PriorityQueue(t), "peek_or") => ((**t).clone(), BuiltinMethod::PeekOr),
                    _ => return Err(CompileError::new(format!("{name}() is not available on type {}", display_ty(&recv_ty)), span)),
                };
                let at = self.check_expr(&args[0], Some(&elem), false, ctx)?;
                if !self.types_match(&at, &elem) {
                    return Err(CompileError::new(format!("{name}() default has type {}, expected {}", display_ty(&at), display_ty(&elem)), args[0].span));
                }
                Ok(set(self, m, elem))
            }
            _ => Err(CompileError::new(format!("unknown method '{name}' on type {}", display_ty(&recv_ty)), span)),
        }
    }

    fn check_gpu_call(&mut self, e: &Expr, name: &str, type_args: &[TypeExpr], args: &[Expr], expected: Option<&Ty>, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let span = e.span;
        if ctx.in_kernel {
            let no_arg_builtin = match name {
                "thread_id" => Some((GpuBuiltin::ThreadId, Ty::Usize)),
                "local_id" => Some((GpuBuiltin::LocalId, Ty::Usize)),
                "group_id" => Some((GpuBuiltin::GroupId, Ty::Usize)),
                "group_size" => Some((GpuBuiltin::GroupSize, Ty::Usize)),
                "subgroup_size" => Some((GpuBuiltin::SubgroupSize, Ty::Usize)),
                "lane_id" => Some((GpuBuiltin::LaneId, Ty::Usize)),
                "barrier" => Some((GpuBuiltin::Barrier, Ty::Unit)),
                _ => None,
            };
            if let Some((builtin, ret)) = no_arg_builtin {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new(format!("gpu.{name}() takes no arguments"), span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(builtin), ret: ret.clone() });
                return Ok(ret);
            }
            if name == "shuffle_i32" || name == "shuffle_f32" {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new(format!("gpu.{name}(value, lane) expects two arguments"), span));
                }
                let want = if name == "shuffle_i32" { Ty::I32 } else { Ty::F32 };
                self.expect_arg(args, 0, &want, ctx)?;
                self.expect_arg(args, 1, &Ty::Usize, ctx)?;
                let builtin = if name == "shuffle_i32" { GpuBuiltin::ShuffleI32 } else { GpuBuiltin::ShuffleF32 };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(builtin), ret: want.clone() });
                return Ok(want);
            }
            if name == "directive" {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new("gpu.directive(\"name\", value) expects a string name and an integer value", span));
                }
                let dname = match &args[0].kind {
                    ExprKind::Str(s) => s.clone(),
                    _ => return Err(CompileError::new("gpu.directive name must be a string literal", args[0].span)),
                };
                let value = match &args[1].kind {
                    ExprKind::Int(v, _) => *v as i64,
                    _ => return Err(CompileError::new("gpu.directive value must be an integer literal", args[1].span)),
                };
                validate_gpu_directive(&dname, value, args[1].span)?;
                if self.kernel_directives.iter().any(|d| d.name == dname) {
                    return Err(CompileError::new(format!("duplicate gpu directive '{dname}'"), span));
                }
                self.kernel_directives.push(KernelDirective { name: dname, value, span });
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Directive), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            if name == "threadgroup" {
                if type_args.len() != 1 {
                    return Err(CompileError::new("gpu.threadgroup needs one type argument: gpu.threadgroup::<f32>(len)", span));
                }
                let elem = self.resolve_type(&type_args[0], &ctx.type_env, false)?;
                if !is_gpu_elem(&elem) {
                    return Err(CompileError::new("threadgroup storage element type must be f32 or i32", span));
                }
                if args.len() != 1 {
                    return Err(CompileError::new("gpu.threadgroup(len) expects one length argument", span));
                }
                let cv = eval_const_expr(&args[0], &self.out.const_vals, &self.comptime_fns)?;
                let len = match cv {
                    ConstVal::Int(i) if i >= 1 && i <= 8192 => i as usize,
                    _ => return Err(CompileError::new("threadgroup storage length must be a compile-time integer between 1 and 8192 (32 KB maximum per array)", args[0].span)),
                };
                self.out.gpu_shared_lens.insert(e.id, len);
                let ret = Ty::GpuShared(Box::new(elem));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Threadgroup), ret: ret.clone() });
                return Ok(ret);
            }
            return Err(CompileError::new("unsupported gpu operation inside a gpu function (available: thread_id, local_id, group_id, group_size, subgroup_size, lane_id, shuffle_i32, shuffle_f32, barrier, threadgroup, directive)", span));
        }
        match name {
            "alloc" => {
                let elem = if type_args.len() == 1 {
                    self.resolve_type(&type_args[0], &ctx.type_env, false)?
                } else if type_args.is_empty() {
                    match expected {
                        Some(Ty::GpuBuf(inner)) => (**inner).clone(),
                        _ => return Err(CompileError::new("gpu.alloc needs a type: use gpu.alloc::<f32>(len, fill) or a type annotation", span)),
                    }
                } else {
                    return Err(CompileError::new("gpu.alloc takes one type argument", span));
                };
                if !is_gpu_elem(&elem) {
                    return Err(CompileError::new("gpu.alloc supports f32 and i32 element types in this milestone (Metal has no f64)", span));
                }
                if args.len() != 2 {
                    return Err(CompileError::new("gpu.alloc(len, fill) expects two arguments", span));
                }
                self.expect_arg(args, 0, &Ty::Usize, ctx)?;
                self.expect_arg(args, 1, &elem, ctx)?;
                let ret = Ty::GpuBuf(Box::new(elem));
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Alloc), ret: ret.clone() });
                Ok(ret)
            }
            "read" => {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new("gpu.read(buffer, index) expects two arguments and no type arguments", span));
                }
                let bt = self.check_expr(&args[0], None, false, ctx)?;
                let Ty::GpuBuf(elem) = bt else {
                    return Err(CompileError::new(format!("gpu.read expects a GpuBuf<T> as its first argument, found {}", display_ty(&bt)), args[0].span));
                };
                self.expect_arg(args, 1, &Ty::Usize, ctx)?;
                let ret = (*elem).clone();
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Read), ret: ret.clone() });
                Ok(ret)
            }
            "write" => {
                if !type_args.is_empty() || args.len() != 3 {
                    return Err(CompileError::new("gpu.write(buffer, index, value) expects three arguments", span));
                }
                let bt = self.check_expr(&args[0], None, false, ctx)?;
                let Ty::GpuBuf(elem) = bt else {
                    return Err(CompileError::new(format!("gpu.write expects a GpuBuf<T> as its first argument, found {}", display_ty(&bt)), args[0].span));
                };
                self.expect_arg(args, 1, &Ty::Usize, ctx)?;
                self.expect_arg(args, 2, &elem, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Write), ret: Ty::Unit });
                Ok(Ty::Unit)
            }
            "upload" | "download" => {
                if !type_args.is_empty() || args.len() != 2 {
                    return Err(CompileError::new(format!("gpu.{name}(buffer, collection) expects two arguments and no type arguments"), span));
                }
                let bt = self.check_expr(&args[0], None, false, ctx)?;
                let Ty::GpuBuf(elem) = bt else {
                    return Err(CompileError::new(format!("gpu.{name} expects a GpuBuf<T> as its first argument, found {}", display_ty(&bt)), args[0].span));
                };
                if !is_gpu_elem(&elem) {
                    return Err(CompileError::new("gpu.upload/gpu.download supports f32 and i32 buffers only", args[0].span));
                }
                let at = self.check_expr(&args[1], None, true, ctx)?;
                let Ty::Ref(inner, mutable) = at else {
                    return Err(CompileError::new(format!("gpu.{name} expects a collection reference as its second argument"), args[1].span));
                };
                if name == "upload" && mutable {
                    return Err(CompileError::new("gpu.upload requires a shared CPU collection reference (&v)", args[1].span));
                }
                if name == "download" && !mutable {
                    return Err(CompileError::new("gpu.download requires a mutable CPU collection reference (&mut v)", args[1].span));
                }
                let cpu_elem = match &*inner {
                    Ty::Vec(t) | Ty::Array(t, _) => (**t).clone(),
                    _ => return Err(CompileError::new(format!("gpu.{name} expects a reference to a Vec or array"), args[1].span)),
                };
                if cpu_elem != *elem {
                    return Err(CompileError::new(format!("gpu.{name} element type {} does not match buffer element type {}", display_ty(&cpu_elem), display_ty(&elem)), args[1].span));
                }
                let b = if name == "upload" { GpuBuiltin::Upload } else { GpuBuiltin::Download };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(b), ret: Ty::Unit });
                return Ok(Ty::Unit);
            }
            "sync" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("gpu.sync() takes no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Sync), ret: Ty::Unit });
                Ok(Ty::Unit)
            }
            "available" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("gpu.available() takes no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Available), ret: Ty::Bool });
                Ok(Ty::Bool)
            }
            "last_gpu_ns" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("gpu.last_gpu_ns() takes no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::LastGpuNs), ret: Ty::I64 });
                Ok(Ty::I64)
            }
            "submit" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("gpu.submit() takes no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Submit), ret: Ty::I64 });
                Ok(Ty::I64)
            }
            "backend" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("gpu.backend() takes no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Backend), ret: Ty::I32 });
                Ok(Ty::I32)
            }
            "device_count" | "device_index" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new(format!("gpu.{name}() takes no arguments"), span));
                }
                let builtin = if name == "device_count" { GpuBuiltin::DeviceCount } else { GpuBuiltin::DeviceIndex };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(builtin), ret: Ty::I64 });
                Ok(Ty::I64)
            }
            "select_device" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new("gpu.select_device(index) expects one integer argument", span));
                }
                self.expect_arg(args, 0, &Ty::I64, ctx)?;
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::SelectDevice), ret: Ty::Bool });
                Ok(Ty::Bool)
            }
            "cap_unified_memory" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("gpu.cap_unified_memory() takes no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::CapUnifiedMemory), ret: Ty::Bool });
                Ok(Ty::Bool)
            }
            "cap_max_threads" | "cap_shared_bytes" | "cap_subgroup_size" | "cap_global_bytes" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new(format!("gpu.{name}() takes no arguments"), span));
                }
                let builtin = match name {
                    "cap_max_threads" => GpuBuiltin::CapMaxThreads,
                    "cap_shared_bytes" => GpuBuiltin::CapSharedBytes,
                    "cap_subgroup_size" => GpuBuiltin::CapSubgroupSize,
                    _ => GpuBuiltin::CapGlobalBytes,
                };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(builtin), ret: Ty::I64 });
                Ok(Ty::I64)
            }
            "cleanup" => {
                if !type_args.is_empty() || !args.is_empty() {
                    return Err(CompileError::new("gpu.cleanup() takes no arguments", span));
                }
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(GpuBuiltin::Cleanup), ret: Ty::Unit });
                Ok(Ty::Unit)
            }
            "wait" | "done" | "future_gpu_ns" => {
                if !type_args.is_empty() || args.len() != 1 {
                    return Err(CompileError::new(format!("gpu.{name}(future) expects one i64 future token"), span));
                }
                self.expect_arg(args, 0, &Ty::I64, ctx)?;
                let (builtin, ret) = match name {
                    "wait" => (GpuBuiltin::Wait, Ty::Bool),
                    "done" => (GpuBuiltin::Done, Ty::Bool),
                    _ => (GpuBuiltin::FutureGpuNs, Ty::I64),
                };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(builtin), ret: ret.clone() });
                Ok(ret)
            }
            "launch" | "launch_threads" | "launch_async" | "launch_async_threads" => {
                let explicit = name == "launch_threads" || name == "launch_async_threads";
                let async_launch = name == "launch_async" || name == "launch_async_threads";
                let offset = if explicit { 3 } else { 1 };
                let opname = if explicit {
                    if async_launch { "gpu.launch_async_threads(kernel, grid, group, args...)" } else { "gpu.launch_threads(kernel, grid, group, args...)" }
                } else if async_launch {
                    "gpu.launch_async(kernel, args...)"
                } else {
                    "gpu.launch(kernel, args...)"
                };
                if !type_args.is_empty() || args.len() < offset {
                    return Err(CompileError::new(format!("{opname} expects a kernel name and its arguments"), span));
                }
                if explicit {
                    self.expect_arg(args, 1, &Ty::Usize, ctx)?;
                    self.expect_arg(args, 2, &Ty::Usize, ctx)?;
                }
                let kname = match &args[0].kind {
                    ExprKind::Var(n) => n.clone(),
                    _ => return Err(CompileError::new("the first argument of gpu.launch must be a gpu function name", args[0].span)),
                };
                let Some(&kid) = self.out.kernel_by_name.get(&kname) else {
                    return Err(CompileError::new(format!("unknown gpu kernel '{kname}'"), args[0].span));
                };
                let kernel = self.out.kernels[kid].clone();
                if args.len() - offset != kernel.params.len() {
                    return Err(CompileError::new(format!("gpu kernel '{kname}' expects {} arguments, got {}", kernel.params.len(), args.len() - offset), span));
                }
                let mut buffer_args = Vec::new();
                let mut scalar_args = Vec::new();
                let mut buffer_vars: Vec<(usize, String, bool)> = Vec::new();
                for (i, param) in kernel.params.iter().enumerate() {
                    let actual = &args[offset + i];
                    match &param.ty {
                        Ty::Slice(elem, mutable) => {
                            let expected_ty = Ty::GpuBuf(elem.clone());
                            let at = self.check_expr(actual, Some(&expected_ty), false, ctx)?;
                            if at != expected_ty {
                                return Err(CompileError::new(format!("kernel argument '{}' expects GpuBuf<{}>, found {}", param.name, display_ty(elem), display_ty(&at)), actual.span));
                            }
                            let vname = match &actual.kind {
                                ExprKind::Var(n) => n.clone(),
                                _ => return Err(CompileError::new("gpu.launch buffer arguments must be named GpuBuf variables", actual.span)),
                            };
                            buffer_vars.push((i, vname.clone(), *mutable));
                            buffer_args.push(i);
                        }
                        scalar => {
                            let at = self.check_expr(actual, Some(scalar), false, ctx)?;
                            if !self.types_match(&at, scalar) {
                                return Err(CompileError::new(format!("kernel argument '{}' expects {}, found {}", param.name, display_ty(scalar), display_ty(&at)), actual.span));
                            }
                            scalar_args.push(i);
                        }
                    }
                }
                // Aliasing check: a mutable slice argument must not share its
                // buffer variable with any other kernel argument.
                for (i, a, m) in &buffer_vars {
                    if *m {
                        for (j, b, _) in &buffer_vars {
                            if i != j && a == b {
                                return Err(CompileError::new(format!("gpu.launch passes buffer '{a}' more than once while one parameter is mutable"), args[offset + i].span));
                            }
                        }
                    }
                }
                self.out.gpu_launch_info.insert(e.id, GpuLaunchInfo { kernel: kid, buffer_args, scalar_args, explicit_config: explicit, async_launch });
                let variant = if async_launch {
                    if explicit { GpuBuiltin::LaunchAsyncThreads } else { GpuBuiltin::LaunchAsync }
                } else if explicit {
                    GpuBuiltin::LaunchThreads
                } else {
                    GpuBuiltin::Launch
                };
                let ret = if async_launch { Ty::I64 } else { Ty::Unit };
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Gpu(variant), ret: ret.clone() });
                Ok(ret)
            }
            _ => Err(CompileError::new(format!("unknown gpu operation 'gpu.{name}'"), span)),
        }
    }

    fn check_sched_buf(&mut self, arg: &Expr, elem: Ty, ctx: &mut FnCtx, what: &str) -> Result<(), CompileError> {
        let expected = Ty::GpuBuf(Box::new(elem));
        let at = self.check_expr(arg, Some(&expected), false, ctx)?;
        if at != expected {
            return Err(CompileError::new(format!("{what} expects {}, found {}", display_ty(&expected), display_ty(&at)), arg.span));
        }
        if !matches!(arg.kind, ExprKind::Var(_)) {
            return Err(CompileError::new(format!("{what} buffer arguments must be named GpuBuf variables"), arg.span));
        }
        Ok(())
    }

    fn check_sched_call(&mut self, e: &Expr, name: &str, type_args: &[TypeExpr], args: &[Expr], ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let span = e.span;
        if ctx.in_kernel {
            return Err(CompileError::new("sched calls are only available in host functions", span));
        }
        if !type_args.is_empty() {
            return Err(CompileError::new(format!("sched.{name} takes no type arguments"), span));
        }
        let mut simple = |builtin: SchedBuiltin, ret: Ty| -> Result<Ty, CompileError> {
            if !args.is_empty() {
                return Err(CompileError::new(format!("sched.{name}() takes no arguments"), span));
            }
            self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Sched(builtin), ret: ret.clone() });
            Ok(ret)
        };
        match name {
            "mode_auto" => return simple(SchedBuiltin::ModeAuto, Ty::I32),
            "mode_cpu" => return simple(SchedBuiltin::ModeCpu, Ty::I32),
            "mode_gpu" => return simple(SchedBuiltin::ModeGpu, Ty::I32),
            "mode_hybrid" => return simple(SchedBuiltin::ModeHybrid, Ty::I32),
            "get_mode" => return simple(SchedBuiltin::GetMode, Ty::I32),
            "available" => return simple(SchedBuiltin::Available, Ty::Bool),
            "calibrate" => return simple(SchedBuiltin::Calibrate, Ty::Unit),
            "memory_pressure" => return simple(SchedBuiltin::MemoryPressure, Ty::Bool),
            "latency_mode" => return simple(SchedBuiltin::LatencyMode, Ty::Bool),
            "last_target" => return simple(SchedBuiltin::LastTarget, Ty::I32),
            "last_cpu_elems" => return simple(SchedBuiltin::LastCpuElems, Ty::I64),
            "last_gpu_elems" => return simple(SchedBuiltin::LastGpuElems, Ty::I64),
            "last_cpu_ns" => return simple(SchedBuiltin::LastCpuNs, Ty::I64),
            "last_gpu_ns" => return simple(SchedBuiltin::LastGpuNs, Ty::I64),
            "last_sync_ns" => return simple(SchedBuiltin::LastSyncNs, Ty::I64),
            "last_transfer_bytes" => return simple(SchedBuiltin::LastTransferBytes, Ty::I64),
            "stats_reset" => return simple(SchedBuiltin::StatsReset, Ty::Unit),
            "stats_cpu_jobs" => return simple(SchedBuiltin::StatsCpuJobs, Ty::I64),
            "stats_gpu_jobs" => return simple(SchedBuiltin::StatsGpuJobs, Ty::I64),
            "stats_hybrid_jobs" => return simple(SchedBuiltin::StatsHybridJobs, Ty::I64),
            "stats_skipped_gpu" => return simple(SchedBuiltin::StatsSkippedGpu, Ty::I64),
            "stats_copies_bytes" => return simple(SchedBuiltin::StatsCopiesBytes, Ty::I64),
            "stats_syncs" => return simple(SchedBuiltin::StatsSyncs, Ty::I64),
            "stats_sync_ns" => return simple(SchedBuiltin::StatsSyncNs, Ty::I64),
            "cpu_bandwidth_mbps" => return simple(SchedBuiltin::CpuBandwidthMbps, Ty::I64),
            "gpu_bandwidth_mbps" => return simple(SchedBuiltin::GpuBandwidthMbps, Ty::I64),
            "gpu_launch_ns" => return simple(SchedBuiltin::GpuLaunchNs, Ty::I64),
            _ => {}
        }
        if name == "set_mode" {
            if args.len() != 1 { return Err(CompileError::new("sched.set_mode(mode) expects one i32 mode", span)); }
            self.expect_arg(args, 0, &Ty::I32, ctx)?;
            self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Sched(SchedBuiltin::SetMode), ret: Ty::Unit });
            return Ok(Ty::Unit);
        }
        if name == "set_memory_budget" {
            if args.len() != 1 { return Err(CompileError::new("sched.set_memory_budget(bytes) expects one i64 byte budget (<= 0 restores automatic detection)", span)); }
            self.expect_arg(args, 0, &Ty::I64, ctx)?;
            self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Sched(SchedBuiltin::SetMemoryBudget), ret: Ty::Unit });
            return Ok(Ty::Unit);
        }
        if name == "set_latency_mode" {
            if args.len() != 1 { return Err(CompileError::new("sched.set_latency_mode(on) expects one bool", span)); }
            self.expect_arg(args, 0, &Ty::Bool, ctx)?;
            self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Sched(SchedBuiltin::SetLatencyMode), ret: Ty::Unit });
            return Ok(Ty::Unit);
        }
        if matches!(name, "wait" | "done" | "task_target" | "task_gpu_ns") {
            if args.len() != 1 { return Err(CompileError::new(format!("sched.{name}(task) expects one i64 task token"), span)); }
            self.expect_arg(args, 0, &Ty::I64, ctx)?;
            let (builtin, ret) = match name {
                "wait" => (SchedBuiltin::Wait, Ty::Bool),
                "done" => (SchedBuiltin::Done, Ty::Bool),
                "task_target" => (SchedBuiltin::TaskTarget, Ty::I32),
                _ => (SchedBuiltin::TaskGpuNs, Ty::I64),
            };
            self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Sched(builtin), ret: ret.clone() });
            return Ok(ret);
        }
        let async_op = name.ends_with("_async");
        let base = if async_op { &name[..name.len() - 6] } else { name };
        let result = match base {
            "add_f32" => {
                if args.len() != 3 { return Err(CompileError::new("sched.add_f32(out, a, b) expects three GpuBuf<f32> arguments", span)); }
                for (i, what) in ["sched.add_f32 output", "sched.add_f32 input a", "sched.add_f32 input b"].iter().enumerate() {
                    self.check_sched_buf(&args[i], Ty::F32, ctx, what)?;
                }
                if async_op { (SchedBuiltin::AddF32Async, Ty::I64) } else { (SchedBuiltin::AddF32, Ty::Unit) }
            }
            "scale_f32" => {
                if args.len() != 3 { return Err(CompileError::new("sched.scale_f32(out, a, alpha) expects two GpuBuf<f32> arguments and an f32 alpha", span)); }
                self.check_sched_buf(&args[0], Ty::F32, ctx, "sched.scale_f32 output")?;
                self.check_sched_buf(&args[1], Ty::F32, ctx, "sched.scale_f32 input")?;
                self.expect_arg(args, 2, &Ty::F32, ctx)?;
                if async_op { (SchedBuiltin::ScaleF32Async, Ty::I64) } else { (SchedBuiltin::ScaleF32, Ty::Unit) }
            }
            "reduce_i32" => {
                if args.len() != 1 { return Err(CompileError::new("sched.reduce_i32(a) expects one GpuBuf<i32> argument", span)); }
                self.check_sched_buf(&args[0], Ty::I32, ctx, "sched.reduce_i32 input")?;
                (SchedBuiltin::ReduceI32, Ty::I64)
            }
            "stencil_i32" => {
                if args.len() != 4 { return Err(CompileError::new("sched.stencil_i32(out, input, width, height) expects two GpuBuf<i32> arguments and two usize dimensions", span)); }
                self.check_sched_buf(&args[0], Ty::I32, ctx, "sched.stencil_i32 output")?;
                self.check_sched_buf(&args[1], Ty::I32, ctx, "sched.stencil_i32 input")?;
                self.expect_arg(args, 2, &Ty::Usize, ctx)?;
                self.expect_arg(args, 3, &Ty::Usize, ctx)?;
                if async_op { (SchedBuiltin::StencilI32Async, Ty::I64) } else { (SchedBuiltin::StencilI32, Ty::Unit) }
            }
            "matmul_f32" => {
                if args.len() != 4 { return Err(CompileError::new("sched.matmul_f32(out, a, b, n) expects three GpuBuf<f32> arguments and a usize n", span)); }
                self.check_sched_buf(&args[0], Ty::F32, ctx, "sched.matmul_f32 output")?;
                self.check_sched_buf(&args[1], Ty::F32, ctx, "sched.matmul_f32 input a")?;
                self.check_sched_buf(&args[2], Ty::F32, ctx, "sched.matmul_f32 input b")?;
                self.expect_arg(args, 3, &Ty::Usize, ctx)?;
                if async_op { (SchedBuiltin::MatmulF32Async, Ty::I64) } else { (SchedBuiltin::MatmulF32, Ty::Unit) }
            }
            _ => return Err(CompileError::new(format!("unknown sched operation 'sched.{name}'"), span)),
        };
        self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Sched(result.0), ret: result.1.clone() });
        Ok(result.1)
    }

    fn check_par_collection(&mut self, arg: &Expr, want_mut: bool, ctx: &mut FnCtx, what: &str) -> Result<Ty, CompileError> {
        let at = self.check_expr(arg, None, true, ctx)?;
        let Ty::Ref(inner, mutable) = at else {
            return Err(CompileError::new(format!("{what} expects a reference to a Vec or array (for example &v)"), arg.span));
        };
        if mutable != want_mut {
            return Err(CompileError::new(
                if want_mut {
                    format!("{what} requires a mutable collection reference (&mut)")
                } else {
                    format!("{what} requires a shared collection reference (&)")
                },
                arg.span,
            ));
        }
        let elem = match &*inner {
            Ty::Vec(e) => (**e).clone(),
            Ty::Array(e, _) => (**e).clone(),
            _ => return Err(CompileError::new(format!("{what} expects a Vec or array, found {}", display_ty(&inner)), arg.span)),
        };
        if !par_numeric_elem(&elem) {
            return Err(CompileError::new(format!("{what} requires numeric elements, found {}", display_ty(&elem)), arg.span));
        }
        Ok(elem)
    }


    fn check_collection_ref(&mut self, arg: &Expr, want_mut: bool, ctx: &mut FnCtx, what: &str, numeric_only: bool) -> Result<Ty, CompileError> {
        let at = self.check_expr(arg, None, true, ctx)?;
        let Ty::Ref(inner, mutable) = at else {
            return Err(CompileError::new(format!("{what} expects a reference to a Vec or array (for example &v)"), arg.span));
        };
        if mutable != want_mut {
            return Err(CompileError::new(
                if want_mut {
                    format!("{what} requires a mutable collection reference (&mut)")
                } else {
                    format!("{what} requires a shared collection reference (&)")
                },
                arg.span,
            ));
        }
        let elem = match &*inner {
            Ty::Vec(e) => (**e).clone(),
            Ty::Array(e, _) => (**e).clone(),
            _ => return Err(CompileError::new(format!("{what} expects a Vec or array, found {}", display_ty(&inner)), arg.span)),
        };
        if numeric_only && !par_numeric_elem(&elem) {
            return Err(CompileError::new(format!("{what} requires numeric elements, found {}", display_ty(&elem)), arg.span));
        }
        if !numeric_only && !elem.is_std_value() {
            return Err(CompileError::new(format!("{what} requires copyable scalar or str elements, found {}", display_ty(&elem)), arg.span));
        }
        Ok(elem)
    }

    fn check_bytes_ref(&mut self, arg: &Expr, ctx: &mut FnCtx, what: &str) -> Result<(), CompileError> {
        let at = self.check_expr(arg, None, true, ctx)?;
        let Ty::Ref(inner, mutable) = at else {
            return Err(CompileError::new(format!("{what} expects a &Bytes reference (for example &b)"), arg.span));
        };
        if mutable {
            return Err(CompileError::new(format!("{what} requires a shared Bytes reference (&)"), arg.span));
        }
        if *inner != Ty::Bytes {
            return Err(CompileError::new(format!("{what} expects &Bytes, found {}", display_ty(&inner)), arg.span));
        }
        Ok(())
    }

    fn two_type_args(&mut self, type_args: &[TypeExpr], expected: Option<&Ty>, ctx: &mut FnCtx, what: &str, span: Span) -> Result<(Ty, Ty), CompileError> {
        if type_args.len() == 2 {
            let k = self.resolve_type(&type_args[0], &ctx.type_env, false)?;
            let v = self.resolve_type(&type_args[1], &ctx.type_env, false)?;
            return Ok((k, v));
        }
        if type_args.is_empty() {
            if let Some(Ty::HashMap(k, v)) = expected {
                return Ok(((**k).clone(), (**v).clone()));
            }
        }
        Err(CompileError::new(format!("cannot infer type arguments for {what}; write {what}::<K, V>() or add a type annotation"), span))
    }

    fn one_type_arg(&mut self, type_args: &[TypeExpr], expected: Option<&Ty>, ctx: &mut FnCtx, what: &str, kind: &str, span: Span) -> Result<Ty, CompileError> {
        if type_args.len() == 1 {
            return self.resolve_type(&type_args[0], &ctx.type_env, false);
        }
        if !type_args.is_empty() {
            return Err(CompileError::new(format!("{what} expects one type argument"), span));
        }
        let inferred = match (kind, expected) {
            ("HashSet", Some(Ty::HashSet(k))) => Some((**k).clone()),
            ("Deque", Some(Ty::Deque(t))) => Some((**t).clone()),
            ("Queue", Some(Ty::Queue(t))) => Some((**t).clone()),
            ("PriorityQueue", Some(Ty::PriorityQueue(t))) => Some((**t).clone()),
            ("LinkedList", Some(Ty::LinkedList(t))) => Some((**t).clone()),
            _ => None,
        };
        inferred.ok_or_else(|| CompileError::new(format!("cannot infer the element type for {what}; write {what}::<T>() or add a type annotation"), span))
    }

    fn par_loop_index_is(&self, e: &Expr, loop_bid: BindingId) -> bool {
        matches!(e.kind, ExprKind::Var(_))
            && matches!(self.out.var_res.get(&e.id), Some(VarRes::Local(b)) if *b == loop_bid)
    }

    fn par_array_index(&self, e: &Expr, loop_bid: BindingId) -> Option<(BindingId, Ty)> {
        let ExprKind::Index { base, index } = &e.kind else { return None };
        if !self.par_loop_index_is(index, loop_bid) {
            return None;
        }
        if !matches!(base.kind, ExprKind::Var(_)) {
            return None;
        }
        let Some(VarRes::Local(bid)) = self.out.var_res.get(&base.id) else { return None };
        if *bid == loop_bid {
            return None;
        }
        // Indexing peels references, so loops over &Vec, &mut Vec and array
        // reference parameters are eligible just like owned bindings.
        let mut ty = &self.out.bindings[*bid as usize].ty;
        while let Ty::Ref(inner, _) = ty {
            ty = inner;
        }
        let elem = match ty {
            Ty::Vec(e) => (**e).clone(),
            Ty::Array(e, _) => (**e).clone(),
            _ => return None,
        };
        if !par_numeric_elem(&elem) {
            return None;
        }
        Some((*bid, elem))
    }

    fn par_scalar_expr_ok(&self, e: &Expr, loop_bid: BindingId, elem_ty: &Ty) -> bool {
        let Some(ty) = self.out.expr_ty.get(&e.id) else { return false };
        if ty != elem_ty || !ty.is_numeric() {
            return false;
        }
        match &e.kind {
            ExprKind::Int(_, _) | ExprKind::Float(_, _) => true,
            ExprKind::Var(_) => match self.out.var_res.get(&e.id) {
                Some(VarRes::Local(b)) => *b != loop_bid && self.out.bindings[*b as usize].ty == *ty,
                Some(VarRes::Const(_)) => true,
                None => false,
            },
            _ => false,
        }
    }

    fn par_repeat_ignore_stmt(&self, stmt: &Stmt, loop_bid: BindingId) -> bool {
        let StmtKind::Let { name, init, .. } = &stmt.kind else { return false; };
        if name != "_" { return false; }
        if !matches!(init.kind, ExprKind::Var(_)) { return false; }
        matches!(self.out.var_res.get(&init.id), Some(VarRes::Local(b)) if *b == loop_bid)
    }

    fn par_repeat_bound_simple(&self, e: &Expr, loop_bid: BindingId) -> bool {
        match &e.kind {
            ExprKind::Int(_, _) => true,
            ExprKind::Var(_) => match self.out.var_res.get(&e.id) {
                Some(VarRes::Local(b)) => *b != loop_bid,
                Some(VarRes::Const(_)) => true,
                None => false,
            },
            _ => false,
        }
    }

    fn par_repeat_bound_eq(&self, a: &Expr, b: &Expr) -> bool {
        match (&a.kind, &b.kind) {
            (ExprKind::Int(x, _), ExprKind::Int(y, _)) => x == y,
            (ExprKind::Var(_), ExprKind::Var(_)) => match (self.out.var_res.get(&a.id), self.out.var_res.get(&b.id)) {
                (Some(VarRes::Local(x)), Some(VarRes::Local(y))) => x == y,
                (Some(VarRes::Const(x)), Some(VarRes::Const(y))) => x == y,
                _ => false,
            },
            _ => false,
        }
    }

    fn par_scalar_repeat_safe(&self, e: &Expr, loop_bid: BindingId) -> bool {
        if let ExprKind::Var(_) = &e.kind {
            match self.out.var_res.get(&e.id) {
                Some(VarRes::Local(b)) => *b != loop_bid,
                Some(VarRes::Const(_)) => true,
                None => false,
            }
        } else {
            true
        }
    }

    fn detect_repeat_par_loop(&self, loop_bid: BindingId, start: &Expr, body: &Block) -> Option<ParLoopInfo> {
        enum RepeatItem<'a> {
            Let(&'a Stmt),
            Expr(&'a Expr),
        }
        if !matches!(start.kind, ExprKind::Int(0, _)) {
            return None;
        }
        let mut items: Vec<RepeatItem> = Vec::new();
        for st in &body.stmts {
            if self.par_repeat_ignore_stmt(st, loop_bid) {
                continue;
            }
            match &st.kind {
                StmtKind::Let { .. } => items.push(RepeatItem::Let(st)),
                StmtKind::Expr(e) => items.push(RepeatItem::Expr(e)),
            }
        }
        if let Some(tail) = &body.tail {
            items.push(RepeatItem::Expr(tail));
        }
        if items.is_empty() {
            return None;
        }
        if items.iter().all(|it| matches!(it, RepeatItem::Expr(e) if matches!(e.kind, ExprKind::For { .. }))) {
            let mut ops: Vec<ParLoopKind> = Vec::new();
            let mut bounds: Option<(Expr, Expr)> = None;
            let mut elem_ty: Option<Ty> = None;
            for it in &items {
                let RepeatItem::Expr(e) = it else { return None; };
                let ExprKind::For { start: is, end: ie, .. } = &e.kind else { return None; };
                if !self.par_repeat_bound_simple(is, loop_bid) || !self.par_repeat_bound_simple(ie, loop_bid) {
                    return None;
                }
                match &bounds {
                    None => bounds = Some(((**is).clone(), (**ie).clone())),
                    Some((bs, be)) => {
                        if !self.par_repeat_bound_eq(is, bs) || !self.par_repeat_bound_eq(ie, be) {
                            return None;
                        }
                    }
                }
                let info = self.out.par_loops.get(&e.id)?;
                let op_elem = match &info.kind {
                    ParLoopKind::MapScalar { elem_ty, scalar, .. } => {
                        if !self.par_scalar_repeat_safe(scalar, loop_bid) { return None; }
                        elem_ty.clone()
                    }
                    ParLoopKind::Map2 { elem_ty, .. } => elem_ty.clone(),
                    _ => return None,
                };
                if let Some(et) = &elem_ty {
                    if *et != op_elem { return None; }
                } else {
                    elem_ty = Some(op_elem);
                }
                ops.push(info.kind.clone());
                if ops.len() > 2 {
                    return None;
                }
            }
            if !ops.is_empty() {
                let (inner_start, inner_end) = bounds?;
                return Some(ParLoopInfo {
                    var: loop_bid,
                    kind: ParLoopKind::MapRepeat { ops, inner_start, inner_end },
                });
            }
        }
        if items.len() != 3 {
            return None;
        }
        let RepeatItem::Let(s_stmt) = &items[0] else { return None; };
        let StmtKind::Let { name, init, .. } = &s_stmt.kind else { return None; };
        if name == "_" || !matches!(init.kind, ExprKind::Int(0, _)) {
            return None;
        }
        let s_bid = *self.out.let_binding.get(&s_stmt.id)?;
        let RepeatItem::Expr(for_e) = &items[1] else { return None; };
        let ExprKind::For { start: is, end: ie, .. } = &for_e.kind else { return None; };
        let info = self.out.par_loops.get(&for_e.id)?;
        let ParLoopKind::Sum { acc, array, elem_ty } = &info.kind else { return None; };
        if *acc != s_bid || !par_int_elem(elem_ty) {
            return None;
        }
        let RepeatItem::Expr(assign_e) = &items[2] else { return None; };
        let ExprKind::Assign { op: AssignOp::AddAssign, lhs, rhs } = &assign_e.kind else { return None; };
        if !matches!(lhs.kind, ExprKind::Var(_)) || !matches!(rhs.kind, ExprKind::Var(_)) {
            return None;
        }
        let Some(VarRes::Local(total_bid)) = self.out.var_res.get(&lhs.id) else { return None; };
        let Some(VarRes::Local(rhs_bid)) = self.out.var_res.get(&rhs.id) else { return None; };
        if *rhs_bid != s_bid || *total_bid == loop_bid || *total_bid == s_bid {
            return None;
        }
        if self.out.bindings[*total_bid as usize].ty != *elem_ty
            || self.out.bindings[s_bid as usize].ty != *elem_ty
        {
            return None;
        }
        if !self.par_repeat_bound_simple(is, loop_bid) || !self.par_repeat_bound_simple(ie, loop_bid) {
            return None;
        }
        let bound_uses = |e: &Expr, bid: BindingId| {
            matches!(e.kind, ExprKind::Var(_))
                && matches!(self.out.var_res.get(&e.id), Some(VarRes::Local(b)) if *b == bid)
        };
        if bound_uses(is, *total_bid) || bound_uses(ie, *total_bid)
            || bound_uses(is, s_bid) || bound_uses(ie, s_bid)
        {
            return None;
        }
        Some(ParLoopInfo {
            var: loop_bid,
            kind: ParLoopKind::SumRepeat {
                acc_total: *total_bid,
                array: *array,
                elem_ty: elem_ty.clone(),
                inner_start: (**is).clone(),
                inner_end: (**ie).clone(),
            },
        })
    }

    fn detect_par_loop(&self, loop_bid: BindingId, start: &Expr, _end: &Expr, body: &Block) -> Option<ParLoopInfo> {
        if let Some(info) = self.detect_repeat_par_loop(loop_bid, start, body) {
            return Some(info);
        }
        if body.stmts.len() != 1 || body.tail.is_some() {
            return None;
        }
        let StmtKind::Expr(assign_expr) = &body.stmts[0].kind else { return None };
        let ExprKind::Assign { op, lhs, rhs } = &assign_expr.kind else { return None };
        if *op == AssignOp::AddAssign && matches!(lhs.kind, ExprKind::Var(_)) {
            let Some(VarRes::Local(acc)) = self.out.var_res.get(&lhs.id) else { return None };
            if *acc == loop_bid || !par_int_elem(&self.out.bindings[*acc as usize].ty) {
                return None;
            }
            let acc_ty = self.out.bindings[*acc as usize].ty.clone();
            let (array, elem) = self.par_array_index(rhs, loop_bid)?;
            if elem == acc_ty && array != *acc {
                return Some(ParLoopInfo {
                    var: loop_bid,
                    kind: ParLoopKind::Sum { acc: *acc, array, elem_ty: elem },
                });
            }
            return None;
        }
        let (dst, elem_ty) = self.par_array_index(lhs, loop_bid)?;
        if *op != AssignOp::Assign {
            let code = match op {
                AssignOp::AddAssign => 0,
                AssignOp::SubAssign => 1,
                AssignOp::MulAssign => 2,
                AssignOp::BitAndAssign => 3,
                AssignOp::BitOrAssign => 4,
                AssignOp::BitXorAssign => 5,
                _ => return None,
            };
            if code >= 3 && !elem_ty.is_int() {
                return None;
            }
            if !self.par_scalar_expr_ok(rhs, loop_bid, &elem_ty) {
                return None;
            }
            return Some(ParLoopInfo {
                var: loop_bid,
                kind: ParLoopKind::MapScalar { dst, src: dst, elem_ty, op: code, scalar: (**rhs).clone() },
            });
        }
        if self.par_scalar_expr_ok(rhs, loop_bid, &elem_ty) {
            return Some(ParLoopInfo {
                var: loop_bid,
                kind: ParLoopKind::MapScalar { dst, src: dst, elem_ty, op: 6, scalar: (**rhs).clone() },
            });
        }
        let ExprKind::Binary { op: bop, lhs: bl, rhs: br } = &rhs.kind else { return None };
        let code = match bop {
            BinOp::Add => 0,
            BinOp::Sub => 1,
            BinOp::Mul => 2,
            BinOp::BitAnd if elem_ty.is_int() => 3,
            BinOp::BitOr if elem_ty.is_int() => 4,
            BinOp::BitXor if elem_ty.is_int() => 5,
            _ => return None,
        };
        let left = self.par_array_index(bl, loop_bid);
        let right = self.par_array_index(br, loop_bid);
        match (left, right) {
            (Some((a, ae)), Some((b, be))) if ae == elem_ty && be == elem_ty => Some(ParLoopInfo {
                var: loop_bid,
                kind: ParLoopKind::Map2 { dst, a, b, elem_ty, op: code },
            }),
            (Some((a, ae)), None) if ae == elem_ty && self.par_scalar_expr_ok(br, loop_bid, &elem_ty) => Some(ParLoopInfo {
                var: loop_bid,
                kind: ParLoopKind::MapScalar { dst, src: a, elem_ty, op: code, scalar: (**br).clone() },
            }),
            _ => None,
        }
    }

    fn check_enum_tuple_lit(&mut self, enum_name: &str, type_args: &[TypeExpr], variant: &str, args: &[Expr], expected: Option<&Ty>, ctx: &mut FnCtx, span: Span) -> Result<Ty, CompileError> {
        let infer = type_args.is_empty() && !matches!(expected, Some(Ty::Enum(_)));
        if infer {
            if let Some(&tidx) = self.enum_by_name.get(enum_name) {
                let tmpl = self.enum_templates[tidx].clone();
                if !tmpl.type_params.is_empty() {
                    let arg_tys = args
                        .iter()
                        .map(|a| self.check_expr(a, None, false, ctx))
                        .collect::<Result<Vec<_>, _>>()?;
                    let Some(vd) = tmpl.variants.iter().find(|v| v.name == variant) else {
                        return Err(CompileError::new(format!("enum '{}' has no variant '{}'", tmpl.name, variant), span));
                    };
                    let VariantPayloadDecl::Tuple(tes) = &vd.payload else {
                        return Err(CompileError::new(format!("variant '{}::{}' is not a tuple variant", tmpl.name, variant), span));
                    };
                    let mut tenv: HashMap<String, Ty> = HashMap::new();
                    let params: HashSet<String> = tmpl.type_params.iter().cloned().collect();
                    for (te, at) in tes.iter().zip(arg_tys.iter()) {
                        infer_type_params(te, at, &params, &mut tenv, span)?;
                    }
                    let mut resolved = Vec::new();
                    for p in &tmpl.type_params {
                        let Some(t) = tenv.get(p) else {
                            return Err(CompileError::new(format!("cannot infer type parameter '{p}' for enum '{}'; add a type annotation or turbofish", tmpl.name), span));
                        };
                        resolved.push(t.clone());
                    }
                    let eid = self.instantiate_enum(tidx, resolved, span)?;
                    let inst = self.out.enums[eid as usize].clone();
                    let v = inst.variants.iter().find(|v| v.name == variant).unwrap();
                    if v.fields.len() != args.len() {
                        return Err(CompileError::new(format!("variant '{}::{}' expects {} values, got {}", inst.name, variant, v.fields.len(), args.len()), span));
                    }
                    for (i, (aty, (_, fty))) in arg_tys.iter().zip(v.fields.iter()).enumerate() {
                        if !self.types_match(aty, fty) {
                            return Err(CompileError::new(format!("variant '{}::{}' field {} expects {} but got {}", inst.name, variant, i, display_ty(fty), display_ty(aty)), args[i].span));
                        }
                    }
                    return Ok(Ty::Enum(eid));
                }
            }
        }
        let eid = self.resolve_enum_for_expr(enum_name, type_args, expected, ctx, span)?;
        let inst = self.out.enums[eid as usize].clone();
        let Some(v) = inst.variants.iter().find(|v| v.name == variant) else {
            return Err(CompileError::new(format!("enum '{}' has no variant '{}'", inst.name, variant), span));
        };
        if v.shape != VariantShape::Tuple {
            return Err(CompileError::new(format!("variant '{}::{}' is not a tuple variant", inst.name, variant), span));
        }
        if v.fields.len() != args.len() {
            return Err(CompileError::new(format!("variant '{}::{}' expects {} values, got {}", inst.name, variant, v.fields.len(), args.len()), span));
        }
        for (i, (arg, (_, fty))) in args.iter().zip(v.fields.iter()).enumerate() {
            let aty = self.check_expr(arg, Some(fty), false, ctx)?;
            if !self.types_match(&aty, fty) {
                return Err(CompileError::new(format!("variant '{}::{}' field {} expects {} but got {}", inst.name, variant, i, display_ty(fty), display_ty(&aty)), arg.span));
            }
        }
        Ok(Ty::Enum(eid))
    }

    fn resolve_enum_for_expr(&mut self, enum_name: &str, type_args: &[TypeExpr], expected: Option<&Ty>, ctx: &FnCtx, span: Span) -> Result<u32, CompileError> {
        let Some(&tidx) = self.enum_by_name.get(enum_name) else {
            return Err(CompileError::new(format!("unknown enum '{enum_name}'"), span));
        };
        let tmpl = self.enum_templates[tidx].clone();
        if !type_args.is_empty() {
            let targs = self.resolve_type_args(type_args, ctx)?;
            let id = self.instantiate_enum(tidx, targs, span)?;
            if let Some(Ty::Enum(expected_id)) = expected {
                if *expected_id != id {
                    return Err(CompileError::new("enum literal type does not match expected enum type", span));
                }
            }
            return Ok(id);
        }
        if let Some(Ty::Enum(expected_id)) = expected {
            let ei = &self.out.enums[*expected_id as usize];
            if ei.template != tidx {
                return Err(CompileError::new(format!("expected enum '{}' but found literal for '{}'", ei.name, tmpl.name), span));
            }
            return Ok(*expected_id);
        }
        if tmpl.type_params.is_empty() {
            self.instantiate_enum(tidx, vec![], span)
        } else {
            Err(CompileError::new(format!("enum '{}' needs type arguments; add a turbofish like {}::<...> or a type annotation", enum_name, enum_name), span))
        }
    }

    fn check_pattern(&mut self, pat: &Pattern, expected: &Ty, borrowed: bool, ctx: &mut FnCtx, out: &mut HashMap<String, BindingId>) -> Result<(), CompileError> {
        let span = pat.span();
        match pat {
            Pattern::Wildcard { .. } => Ok(()),
            Pattern::Unit { .. } => {
                if *expected != Ty::Unit {
                    return Err(CompileError::new(format!("unit pattern '()' cannot match value of type {}", display_ty(expected)), span));
                }
                Ok(())
            }
            Pattern::Binding { name, .. } => {
                if *expected == Ty::Unit {
                    return Err(CompileError::new(format!("cannot bind unit value to '{name}' in a pattern; use '()' or '_'"), span));
                }
                if out.contains_key(name) {
                    return Err(CompileError::new(format!("identifier '{name}' is bound more than once in this pattern"), span));
                }
                if borrowed && !is_copy_ty(expected, &self.out.structs, &self.out.enums) {
                    return Err(CompileError::new(format!("cannot copy non-Copy value of type {} out of a borrowed match; match an owned value or use '_'", display_ty(expected)), span));
                }
                let bid = self.alloc_binding(name, expected.clone(), false, false, span);
                ctx.scopes.last_mut().unwrap().insert(name.clone(), bid);
                out.insert(name.clone(), bid);
                Ok(())
            }
            Pattern::Bool { value, .. } => {
                if *expected != Ty::Bool {
                    return Err(CompileError::new(format!("boolean pattern cannot match value of type {}", display_ty(expected)), span));
                }
                let _ = value;
                Ok(())
            }
            Pattern::Int { value, .. } => {
                if !expected.is_int() {
                    return Err(CompileError::new(format!("integer pattern cannot match value of type {}", display_ty(expected)), span));
                }
                check_int_range(*value, expected, span)?;
                Ok(())
            }
            Pattern::Path { enum_name, type_args, variant, fields, .. } => {
                let Ty::Enum(eid) = expected else {
                    return Err(CompileError::new(format!("enum pattern cannot match value of type {}", display_ty(expected)), span));
                };
                let inst = self.out.enums[*eid as usize].clone();
                if let Some(en) = enum_name {
                    if en == "Self" {
                        if !type_args.is_empty() {
                            return Err(CompileError::new("'Self' does not take type arguments", span));
                        }
                    } else {
                        let Some(&tidx) = self.enum_by_name.get(en) else {
                            return Err(CompileError::new(format!("unknown enum '{en}' in pattern"), span));
                        };
                        if inst.template != tidx {
                            return Err(CompileError::new(format!("pattern for enum '{}' does not match matched value of type {}", en, inst.name), span));
                        }
                        if !type_args.is_empty() {
                            let targs = self.resolve_type_args(type_args, ctx)?;
                            let pid = self.instantiate_enum(tidx, targs, span)?;
                            if pid != *eid {
                                return Err(CompileError::new("enum pattern type arguments do not match matched value type", span));
                            }
                        }
                    }
                }
                let Some(v) = inst.variants.iter().find(|v| v.name == *variant) else {
                    return Err(CompileError::new(format!("enum '{}' has no variant '{}'", inst.name, variant), span));
                };
                match (&v.shape, fields) {
                    (VariantShape::Unit, PatternFields::Unit) => Ok(()),
                    (VariantShape::Tuple, PatternFields::Tuple(pats)) => {
                        if pats.len() != v.fields.len() {
                            return Err(CompileError::new(format!("variant '{}::{}' expects {} pattern fields, got {}", inst.name, variant, v.fields.len(), pats.len()), span));
                        }
                        for (p, (_, fty)) in pats.iter().zip(v.fields.iter()) {
                            self.check_pattern(p, fty, borrowed, ctx, out)?;
                        }
                        Ok(())
                    }
                    (VariantShape::Named, PatternFields::Named(pats)) => {
                        let mut seen = HashSet::new();
                        for (fname, p) in pats {
                            if !seen.insert(fname.clone()) {
                                return Err(CompileError::new(format!("field '{fname}' appears more than once in pattern"), p.span()));
                            }
                            let Some((_, fty)) = v.fields.iter().find(|(n, _)| n == fname) else {
                                return Err(CompileError::new(format!("variant '{}::{}' has no field '{fname}'", inst.name, variant), p.span()));
                            };
                            self.check_pattern(p, fty, borrowed, ctx, out)?;
                        }
                        if seen.len() != v.fields.len() {
                            for (fname, _) in &v.fields {
                                if !seen.contains(fname) {
                                    return Err(CompileError::new(format!("pattern for '{}::{}' is missing field '{fname}'", inst.name, variant), span));
                                }
                            }
                        }
                        Ok(())
                    }
                    (VariantShape::Unit, _) => Err(CompileError::new(format!("unit variant '{}::{}' takes no pattern fields", inst.name, variant), span)),
                    (VariantShape::Tuple, _) => Err(CompileError::new(format!("variant '{}::{}' requires a tuple pattern with parentheses", inst.name, variant), span)),
                    (VariantShape::Named, _) => Err(CompileError::new(format!("variant '{}::{}' requires a named-field pattern with braces", inst.name, variant), span)),
                }
            }
        }
    }

    fn check_match_expr(&mut self, e: &Expr, scrutinee: &Expr, arms: &[MatchArm], expected: Option<&Ty>, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let raw_sty = self.check_expr(scrutinee, None, false, ctx)?;
        let mut sty = raw_sty.clone();
        let mut borrowed = false;
        while let Ty::Ref(inner, _) = sty {
            borrowed = true;
            sty = *inner;
        }
        if type_contains_ref(&sty) {
            return Err(CompileError::new("cannot match on a reference value; match the referenced value instead", scrutinee.span));
        }
        if !(sty == Ty::Bool || sty.is_int() || matches!(sty, Ty::Enum(_))) {
            return Err(CompileError::new(format!("cannot match on value of type {}; supported: integers, bool, and enums", display_ty(&raw_sty)), scrutinee.span));
        }
        if arms.is_empty() {
            return Err(CompileError::new("match expression must have at least one arm", e.span));
        }
        let scrutinee_copy = is_copy_ty(&sty, &self.out.structs, &self.out.enums);
        let mut arm_maps: Vec<HashMap<String, BindingId>> = Vec::new();
        let mut result_ty: Option<Ty> = None;
        for arm in arms {
            if arm.guard.is_some() && !borrowed && !scrutinee_copy {
                return Err(CompileError::new(
                    "match guards on a non-Copy enum value are not supported yet; match Copy values or borrow the value with match &value",
                    arm.span,
                ));
            }
            ctx.push_scope();
            let mut bindings = HashMap::new();
            self.check_pattern(&arm.pattern, &sty, borrowed, ctx, &mut bindings)?;
            if let Some(g) = &arm.guard {
                let gt = self.check_expr(g, Some(&Ty::Bool), false, ctx)?;
                if gt != Ty::Bool {
                    return Err(CompileError::new(format!("match guard must be bool, found {}", display_ty(&gt)), g.span));
                }
            }
            let bty = self.check_expr(&arm.body, expected, false, ctx)?;
            ctx.pop_scope();
            result_ty = Some(match result_ty {
                None => bty,
                Some(rt) => {
                    if rt == Ty::Never {
                        bty
                    } else if bty == Ty::Never || self.types_match(&bty, &rt) {
                        rt
                    } else if self.types_match(&rt, &bty) {
                        bty
                    } else {
                        return Err(CompileError::new(format!("match arms have different types: {} and {}", display_ty(&rt), display_ty(&bty)), arm.span));
                    }
                }
            });
            arm_maps.push(bindings);
        }
        let result = result_ty.unwrap_or(Ty::Unit);
        if type_contains_ref(&result) {
            return Err(CompileError::new("references cannot be produced by a match expression", e.span));
        }
        check_match_coverage(&sty, arms, &self.out.enums, e.span)?;
        self.out.pattern_bindings.insert(e.id, arm_maps);
        Ok(result)
    }

    fn literal_uses_expected(expr: &Expr, expected: &Ty) -> bool {
        match &expr.kind {
            ExprKind::Int(_, None) => expected.is_int(),
            ExprKind::Float(_, None) => expected.is_float(),
            ExprKind::Unary { op: UnOp::Neg, expr } => Self::literal_uses_expected(expr, expected),
            _ => false,
        }
    }

    // Check an unannotated standard Option/Result constructor operand of `?`
    // using the enclosing return type to fill type information the payload
    // cannot supply (and to type unsuffixed numeric payload literals), while
    // still allowing the payload to determine a different success type.
    fn check_try_direct_std_ctor(
        &mut self,
        inner: &Expr,
        ret: &Ty,
        ctx: &mut FnCtx,
    ) -> Result<Option<Ty>, CompileError> {
        let Ty::Enum(ret_eid) = ret else { return Ok(None); };
        let ret_inst = self.out.enums[*ret_eid as usize].clone();
        let ret_tmpl = ret_inst.template;
        let span = inner.span;
        match &inner.kind {
            ExprKind::EnumPath { enum_name, type_args, variant } if type_args.is_empty() => {
                if ret_tmpl == STD_OPTION_TEMPLATE
                    && variant == "None"
                    && self.enum_by_name.get(enum_name).copied() == Some(STD_OPTION_TEMPLATE)
                {
                    return Ok(Some(self.check_expr(inner, Some(ret), false, ctx)?));
                }
                Ok(None)
            }
            ExprKind::EnumTupleLit { enum_name, type_args, variant, args }
                if type_args.is_empty() && args.len() == 1 =>
            {
                let Some(&tidx) = self.enum_by_name.get(enum_name) else { return Ok(None); };
                if tidx == STD_OPTION_TEMPLATE && ret_tmpl == STD_OPTION_TEMPLATE && variant == "Some" {
                    let ret_ok = &ret_inst.type_args[0];
                    let expected = if Self::literal_uses_expected(&args[0], ret_ok) {
                        Some(ret)
                    } else {
                        None
                    };
                    return Ok(Some(self.check_expr(inner, expected, false, ctx)?));
                }
                if tidx == STD_RESULT_TEMPLATE
                    && ret_tmpl == STD_RESULT_TEMPLATE
                    && (variant == "Ok" || variant == "Err")
                {
                    let ret_ok = ret_inst.type_args[0].clone();
                    let ret_err = ret_inst.type_args[1].clone();
                    let is_ok = variant == "Ok";
                    let hint = if is_ok { &ret_ok } else { &ret_err };
                    if Self::literal_uses_expected(&args[0], hint) {
                        return Ok(Some(self.check_expr(inner, Some(ret), false, ctx)?));
                    }
                    let arg_ty = self.check_expr(&args[0], None, false, ctx)?;
                    if self.risky_callable_expr(&args[0]) {
                        return Err(CompileError::new(
                            "cannot store a closure that borrows local variables in an enum or array; use 'move' so the closure owns its captures",
                            span,
                        ));
                    }
                    let (ok_ty, err_ty) = if is_ok {
                        (arg_ty, ret_err)
                    } else {
                        (ret_ok, arg_ty)
                    };
                    let eid = self.instantiate_enum(tidx, vec![ok_ty, err_ty], span)?;
                    let ty = Ty::Enum(eid);
                    self.out.expr_ty.insert(inner.id, ty.clone());
                    return Ok(Some(ty));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn check_try(&mut self, e: &Expr, inner: &Expr, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let span = e.span;
        if !ctx.ret_known {
            return Err(CompileError::new(
                "cannot use '?' in a closure without a known return type; give the closure a return type or call it where its return type is known",
                span,
            ));
        }
        let ret = ctx.ret.clone();
        let inner_ty = match self.check_try_direct_std_ctor(inner, &ret, ctx)? {
            Some(ty) => ty,
            None => self.check_expr(inner, None, false, ctx)?,
        };
        if inner_ty == Ty::Never {
            return Ok(Ty::Never);
        }
        let Ty::Enum(inner_eid) = inner_ty.clone() else {
            return Err(CompileError::new(
                format!("'?' can only be applied to Option<T> or Result<T, E>, found {}", self.printable_ty_label(&inner_ty)),
                span,
            ));
        };
        let inner_inst = self.out.enums[inner_eid as usize].clone();
        if inner_inst.template == STD_OPTION_TEMPLATE {
            let ok_ty = inner_inst.type_args[0].clone();
            let inner_label = self.printable_ty_label(&inner_ty);
            let ret_label = self.printable_ty_label(&ret);
            let ok_label = self.printable_ty_label(&ok_ty);
            let Ty::Enum(ret_eid) = &ret else {
                return Err(CompileError::new(
                    format!(
                        "cannot use '?' on {} in a function or closure that returns {}; the enclosing return type must be Option<{}>",
                        inner_label, ret_label, ok_label
                    ),
                    span,
                ));
            };
            let ret_inst = self.out.enums[*ret_eid as usize].clone();
            if ret_inst.template != STD_OPTION_TEMPLATE {
                return Err(CompileError::new(
                    format!(
                        "cannot use '?' on {} in a function or closure that returns {}; the enclosing return type must be Option<{}>",
                        inner_label, ret_label, ok_label
                    ),
                    span,
                ));
            }
            return Ok(ok_ty);
        }
        if inner_inst.template == STD_RESULT_TEMPLATE {
            let ok_ty = inner_inst.type_args[0].clone();
            let err_ty = inner_inst.type_args[1].clone();
            let inner_label = self.printable_ty_label(&inner_ty);
            let ret_label = self.printable_ty_label(&ret);
            let ok_label = self.printable_ty_label(&ok_ty);
            let err_label = self.printable_ty_label(&err_ty);
            let Ty::Enum(ret_eid) = &ret else {
                return Err(CompileError::new(
                    format!(
                        "cannot use '?' on {} in a function or closure that returns {}; the enclosing return type must be Result<{}, {}>",
                        inner_label, ret_label, ok_label, err_label
                    ),
                    span,
                ));
            };
            let ret_inst = self.out.enums[*ret_eid as usize].clone();
            if ret_inst.template != STD_RESULT_TEMPLATE {
                return Err(CompileError::new(
                    format!(
                        "cannot use '?' on {} in a function or closure that returns {}; the enclosing return type must be Result<{}, {}>",
                        inner_label, ret_label, ok_label, err_label
                    ),
                    span,
                ));
            }
            let ret_err = ret_inst.type_args[1].clone();
            if err_ty != ret_err {
                let ret_err_label = self.printable_ty_label(&ret_err);
                return Err(CompileError::new(
                    format!(
                        "'?' on {} has error type {}, but enclosing return type {} expects error type {}; error conversion is not supported",
                        inner_label, err_label, ret_label, ret_err_label
                    ),
                    span,
                ));
            }
            return Ok(ok_ty);
        }
        Err(CompileError::new(
            format!("'?' can only be applied to Option<T> or Result<T, E>, found {}", self.printable_ty_label(&inner_ty)),
            span,
        ))
    }

    fn check_spawn(&mut self, e: &Expr, inner: &Expr, ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        if ctx.in_kernel || ctx.unsafe_depth > 0 {
            // spawning from unsafe is allowed; only kernels cannot spawn
        }
        if ctx.in_kernel {
            return Err(CompileError::new("spawn is not supported inside gpu functions", e.span));
        }
        let ExprKind::Call { args, .. } = &inner.kind else {
            return Err(CompileError::new("spawn must be followed by a call, for example: spawn work(42)", inner.span));
        };
        let ret = self.check_expr(inner, None, false, ctx)?;
        let info = self.out.call_info.get(&inner.id).cloned().ok_or_else(|| CompileError::new("spawn target must be a FLUX function", inner.span))?;
        let CallKind::Fn(target) = info.kind else {
            return Err(CompileError::new("spawn target must be a non-extern FLUX function", inner.span));
        };
        if target == "main" {
            return Err(CompileError::new("cannot spawn main", inner.span));
        }
        if self.out.fn_by_name.get(&target).map(|&i| self.out.functions[i].is_async).unwrap_or(false) {
            return Err(CompileError::new("spawn cannot target an async function; call it directly and await the returned Task", inner.span));
        }
        let fn_idx = *self.out.fn_by_name.get(&target).ok_or_else(|| CompileError::new("internal error: missing spawn target function", inner.span))?;
        let target_inst = self.out.functions[fn_idx].clone();
        if args.len() != target_inst.params.len() {
            return Err(CompileError::new("internal error: spawn argument count mismatch", inner.span));
        }
        let mut arg_tys = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let (pname, pty) = &target_inst.params[i];
            if !is_task_value_ty(pty, &self.out.structs, &self.out.enums) {
                return Err(CompileError::new(
                    format!("spawn target '{}' parameter '{}' must be an owned value (got {})", target_inst.orig_name, pname, display_ty_with(pty, &self.out.structs, &self.out.enums)),
                    a.span,
                ));
            }
            arg_tys.push(pty.clone());
        }
        if ret != Ty::Unit && !is_task_value_ty(&ret, &self.out.structs, &self.out.enums) {
            return Err(CompileError::new(
                format!("spawn target '{}' must return an owned value or unit (got {})", target_inst.orig_name, display_ty_with(&ret, &self.out.structs, &self.out.enums)),
                inner.span,
            ));
        }
        let outline_name = format!("flux_spawn_outline_{}", e.id);
        self.out.spawn_info.insert(
            e.id,
            SpawnInfo { outline_name, target_fn: target, arg_tys, ret_ty: ret.clone() },
        );
        Ok(Ty::Task(Box::new(ret)))
    }

    // ------------------------------------------------------------ closures

    fn is_callable_ty(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Fn(_, _) | Ty::Closure(_))
    }

    fn types_match(&self, actual: &Ty, expected: &Ty) -> bool {
        if actual == expected || actual == &Ty::Never {
            return true;
        }
        match (actual, expected) {
            (Ty::Closure(id), Ty::Fn(eps, eret)) => {
                let info = &self.out.closures[*id as usize];
                info.finalized
                    && !info.once
                    && !info.needs_mut
                    && info.params.len() == eps.len()
                    && info.params.iter().zip(eps.iter()).all(|((_, p), e)| self.types_match(p, e))
                    && self.types_match(&info.ret, eret)
            }
            (Ty::Fn(aps, ar), Ty::Fn(bps, br)) => {
                aps.len() == bps.len()
                    && aps.iter().zip(bps.iter()).all(|(a, b)| self.types_match(a, b))
                    && self.types_match(ar, br)
            }
            _ => false,
        }
    }

    fn ty_may_hold_callable(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Fn(_, _) | Ty::Closure(_) | Ty::Ref(_, _) => true,
            Ty::Struct(sid) => self.out.structs[*sid as usize].fields.iter().any(|(_, t)| self.ty_may_hold_callable(t)),
            Ty::Enum(eid) => self.out.enums[*eid as usize]
                .variants
                .iter()
                .any(|v| v.fields.iter().any(|(_, t)| self.ty_may_hold_callable(t))),
            Ty::Vec(e) | Ty::Array(e, _) | Ty::Deque(e) | Ty::Queue(e) | Ty::PriorityQueue(e)
            | Ty::LinkedList(e) | Ty::HashSet(e) | Ty::GpuBuf(e) | Ty::GpuShared(e) | Ty::Task(e) => {
                self.ty_may_hold_callable(e)
            }
            Ty::HashMap(k, v) => self.ty_may_hold_callable(k) || self.ty_may_hold_callable(v),
            _ => false,
        }
    }

    fn mark_risky_root(&mut self, e: &Expr) {
        let mut cur = e;
        loop {
            match &cur.kind {
                ExprKind::Var(_) => {
                    if let Some(VarRes::Local(bid)) = self.out.var_res.get(&cur.id) {
                        let bid = *bid;
                        self.out.bindings[bid as usize].callable_borrow_risky = true;
                    }
                    return;
                }
                ExprKind::Field { base, .. } | ExprKind::Index { base, .. } => cur = base,
                _ => return,
            }
        }
    }

    fn risky_callable_expr(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Closure { .. } => match self.out.expr_closure.get(&e.id) {
                Some(id) => !self.out.closures[*id as usize].escaping_safe,
                None => false,
            },
            ExprKind::Var(_) => match self.out.var_res.get(&e.id) {
                Some(VarRes::Local(bid)) => {
                    let b = &self.out.bindings[*bid as usize];
                    b.callable_borrow_risky
                        || matches!(b.ty, Ty::Closure(id) if !self.out.closures[id as usize].escaping_safe)
                }
                _ => false,
            },
            ExprKind::Field { base, .. } | ExprKind::Index { base, .. } => {
                let holds = self.out.expr_ty.get(&e.id).map(|t| self.ty_may_hold_callable(t)).unwrap_or(false);
                holds && self.risky_callable_expr(base)
            }
            ExprKind::Block(b) | ExprKind::Unsafe(b) => {
                b.tail.as_ref().map(|t| self.risky_callable_expr(t)).unwrap_or(false)
            }
            ExprKind::If { then_block, else_branch, .. } => {
                then_block.tail.as_ref().map(|t| self.risky_callable_expr(t)).unwrap_or(false)
                    || else_branch.as_ref().map(|e| self.risky_callable_expr(e)).unwrap_or(false)
            }
            ExprKind::Match { arms, .. } => arms.iter().any(|a| self.risky_callable_expr(&a.body)),
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                fields.iter().any(|(_, v)| self.risky_callable_expr(v))
            }
            ExprKind::EnumTupleLit { args, .. } | ExprKind::ArrayLit(args) => {
                args.iter().any(|a| self.risky_callable_expr(a))
            }
            ExprKind::ArrayRepeat(v, _) => self.risky_callable_expr(v),
            ExprKind::Try(inner) => self.risky_callable_expr(inner),
            ExprKind::Call { args, .. } | ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } => {
                let holds = self.out.expr_ty.get(&e.id).map(|t| self.ty_may_hold_callable(t)).unwrap_or(false);
                holds && args.iter().any(|a| self.risky_callable_expr(a))
            }
            ExprKind::CallValue { callee, args } => {
                let holds = self.out.expr_ty.get(&e.id).map(|t| self.ty_may_hold_callable(t)).unwrap_or(false);
                holds && (self.risky_callable_expr(callee) || args.iter().any(|a| self.risky_callable_expr(a)))
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                let holds = self.out.expr_ty.get(&e.id).map(|t| self.ty_may_hold_callable(t)).unwrap_or(false);
                holds && (self.risky_callable_expr(receiver) || args.iter().any(|a| self.risky_callable_expr(a)))
            }
            _ => false,
        }
    }

    fn check_returned_closure_escape(&self, body: &Block) -> Result<(), CompileError> {
        if let Some(tail) = &body.tail {
            if self.risky_callable_expr(tail) {
                return Err(CompileError::new(
                    "cannot return a closure that borrows local variables; use 'move' so the closure owns its captures",
                    tail.span,
                ));
            }
        }
        Ok(())
    }

    fn check_call_value(&mut self, e: &Expr, callee: &Expr, args: &[Expr], ctx: &mut FnCtx) -> Result<Ty, CompileError> {
        let cty = self.check_expr(callee, None, false, ctx)?;
        if !self.is_callable_ty(&cty) {
            return Err(CompileError::new(
                format!("cannot call value of type {}; only closure and function values are callable", display_ty(&cty)),
                e.span,
            ));
        }
        let cb = match &callee.kind {
            ExprKind::Var(_) => match self.out.var_res.get(&callee.id) {
                Some(VarRes::Local(b)) => Some(*b),
                _ => None,
            },
            _ => None,
        };
        self.check_callable_common(e, cty, cb, args, ctx)
    }

    fn check_callable_common(
        &mut self,
        e: &Expr,
        callee_ty: Ty,
        callee_binding: Option<BindingId>,
        args: &[Expr],
        ctx: &mut FnCtx,
    ) -> Result<Ty, CompileError> {
        let span = e.span;
        match callee_ty.clone() {
            Ty::Closure(id) => {
                let mut info = self.out.closures[id as usize].clone();
                if !info.finalized {
                    let mut ptypes: Vec<Option<Ty>> = Vec::new();
                    for p in &info.ast_params {
                        ptypes.push(match &p.ty {
                            Some(te) => Some(self.resolve_type(te, &info.type_env, false)?),
                            None => None,
                        });
                    }
                    if args.len() != ptypes.len() {
                        return Err(CompileError::new(
                            format!("closure takes {} argument(s) but {} were supplied", ptypes.len(), args.len()),
                            span,
                        ));
                    }
                    for (i, a) in args.iter().enumerate() {
                        let expected = ptypes[i].clone();
                        let aty = self.check_expr(a, expected.as_ref(), true, ctx)?;
                        if let Some(et) = &expected {
                            if !self.types_match(&aty, et) {
                                return Err(CompileError::new(
                                    format!("argument {} has type {}, expected {}", i + 1, display_ty(&aty), display_ty(et)),
                                    a.span,
                                ));
                            }
                        } else {
                            if matches!(aty, Ty::Unit | Ty::Never) {
                                return Err(CompileError::new(
                                    format!("closure parameter cannot have type {}", display_ty(&aty)),
                                    a.span,
                                ));
                            }
                            ptypes[i] = Some(aty);
                        }
                    }
                    let ptys: Vec<Ty> = ptypes.into_iter().map(|t| t.unwrap()).collect();
                    self.finalize_closure(id, &ptys)?;
                    info = self.out.closures[id as usize].clone();
                } else {
                    if args.len() != info.params.len() {
                        return Err(CompileError::new(
                            format!("closure takes {} argument(s) but {} were supplied", info.params.len(), args.len()),
                            span,
                        ));
                    }
                    for (i, a) in args.iter().enumerate() {
                        let pt = info.params[i].1.clone();
                        let aty = self.check_expr(a, Some(&pt), true, ctx)?;
                        if !self.types_match(&aty, &pt) {
                            return Err(CompileError::new(
                                format!("argument {} has type {}, expected {}", i + 1, display_ty(&aty), display_ty(&pt)),
                                a.span,
                            ));
                        }
                    }
                }
                if info.needs_mut {
                    if let Some(bid) = callee_binding {
                        let b = &self.out.bindings[bid as usize];
                        if !b.mutable {
                            return Err(CompileError::new(
                                format!("cannot call closure '{}' because it mutates captured variables; declare it with 'let mut {}'", b.name, b.name),
                                span,
                            ));
                        }
                    }
                }
                let params: Vec<Ty> = info.params.iter().map(|(_, t)| t.clone()).collect();
                let ret = info.ret.clone();
                self.out.closure_calls.insert(
                    e.id,
                    ClosureCallInfo {
                        callee_binding,
                        params: params.clone(),
                        ret: ret.clone(),
                        concrete_id: Some(id),
                        once: info.once,
                        needs_mut: info.needs_mut,
                        callee_expr_type: callee_ty,
                    },
                );
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Closure, ret: ret.clone() });
                Ok(ret)
            }
            Ty::Fn(params, ret) => {
                if args.len() != params.len() {
                    return Err(CompileError::new(
                        format!("callable value takes {} argument(s) but {} were supplied", params.len(), args.len()),
                        span,
                    ));
                }
                for (i, a) in args.iter().enumerate() {
                    let pt = params[i].clone();
                    let aty = self.check_expr(a, Some(&pt), true, ctx)?;
                    if !self.types_match(&aty, &pt) {
                        return Err(CompileError::new(
                            format!("argument {} has type {}, expected {}", i + 1, display_ty(&aty), display_ty(&pt)),
                            a.span,
                        ));
                    }
                }
                let ret = (*ret).clone();
                self.out.closure_calls.insert(
                    e.id,
                    ClosureCallInfo {
                        callee_binding,
                        params: params.clone(),
                        ret: ret.clone(),
                        concrete_id: None,
                        once: false,
                        needs_mut: false,
                        callee_expr_type: callee_ty,
                    },
                );
                self.out.call_info.insert(e.id, CallInfo { kind: CallKind::Closure, ret: ret.clone() });
                Ok(ret)
            }
            _ => Err(CompileError::new(
                format!("cannot call value of type {}; only closure and function values are callable", display_ty(&callee_ty)),
                span,
            )),
        }
    }

    fn check_closure_expr(
        &mut self,
        e: &Expr,
        is_move: bool,
        params: &[ClosureParam],
        ret: Option<&TypeExpr>,
        body: &Block,
        expected: Option<&Ty>,
        ctx: &mut FnCtx,
    ) -> Result<Ty, CompileError> {
        let span = e.span;
        if ctx.in_closure {
            return Err(CompileError::new("nested closures are not supported yet", span));
        }
        let mut outer_scope: HashMap<String, BindingId> = HashMap::new();
        for scope in &ctx.scopes {
            for (k, v) in scope {
                outer_scope.insert(k.clone(), *v);
            }
        }
        let mut seen: HashSet<String> = HashSet::new();
        for p in params {
            if !seen.insert(p.name.clone()) {
                return Err(CompileError::new(format!("duplicate closure parameter '{}'", p.name), p.span));
            }
        }
        let mut param_types: Vec<Option<Ty>> = Vec::new();
        for p in params {
            let t = match &p.ty {
                Some(te) => {
                    let t = self.resolve_type(te, &ctx.type_env, false)?;
                    if matches!(t, Ty::Unit | Ty::Never) {
                        return Err(CompileError::new(format!("closure parameter '{}' cannot have type {}", p.name, display_ty(&t)), p.span));
                    }
                    Some(t)
                }
                None => None,
            };
            param_types.push(t);
        }
        let mut expected_ret: Option<Ty> = None;
        if let Some(Ty::Fn(eps, eret)) = expected {
            if eps.len() != params.len() {
                return Err(CompileError::new(
                    format!("closure has {} parameter(s) but expected callable type takes {}", params.len(), eps.len()),
                    span,
                ));
            }
            for i in 0..params.len() {
                if let Some(t) = &param_types[i] {
                    if !self.types_match(t, &eps[i]) {
                        return Err(CompileError::new(
                            format!("closure parameter '{}' has type {}, expected {}", params[i].name, display_ty(t), display_ty(&eps[i])),
                            params[i].span,
                        ));
                    }
                } else {
                    param_types[i] = Some(eps[i].clone());
                }
            }
            expected_ret = Some((**eret).clone());
        }
        let mut ret_decl: Option<Ty> = None;
        if let Some(rte) = ret {
            let rt = self.resolve_type(rte, &ctx.type_env, false)?;
            if matches!(rt, Ty::Ref(_, _) | Ty::Slice(_, _)) {
                return Err(CompileError::new("closures cannot return references", rte.span));
            }
            if rt == Ty::Never {
                return Err(CompileError::new("closure return type cannot be never", rte.span));
            }
            if let Some(er) = &expected_ret {
                if !self.types_match(&rt, er) {
                    return Err(CompileError::new(
                        format!("closure return type {} does not match expected {}", display_ty(&rt), display_ty(er)),
                        rte.span,
                    ));
                }
            }
            ret_decl = Some(rt);
        }
        let effective_ret = ret_decl.or(expected_ret.clone());
        let id = self.out.closures.len() as u32;
        let info = ClosureInfo {
            id,
            symbol: format!("flux_closure_{id}"),
            params: Vec::new(),
            param_bindings: Vec::new(),
            ret: Ty::Unit,
            body: body.clone(),
            captures: Vec::new(),
            env_offsets: Vec::new(),
            flag_offsets: Vec::new(),
            env_size: 8,
            env_align: 8,
            is_move,
            needs_mut: false,
            once: false,
            escaping_safe: true,
            finalized: false,
            ast_params: params.to_vec(),
            explicit_ret: ret.cloned(),
            expected_ret: effective_ret.clone(),
            outer_scope: outer_scope.clone(),
            module_path: ctx.module_path.clone(),
            type_env: ctx.type_env.clone(),
            span,
        };
        self.out.closures.push(info);
        self.out.expr_closure.insert(e.id, id);
        if param_types.iter().all(|x| x.is_some()) {
            let ptys: Vec<Ty> = param_types.into_iter().map(|x| x.unwrap()).collect();
            self.finalize_closure(id, &ptys)?;
        } else {
            let mut hints = param_types;
            self.infer_closure_param_hints(params, body, &mut hints, &outer_scope);
            if hints.iter().all(|x| x.is_some()) {
                let ptys: Vec<Ty> = hints.into_iter().map(|x| x.unwrap()).collect();
                self.finalize_closure(id, &ptys)?;
            }
        }
        if let Some(ex) = expected {
            if matches!(ex, Ty::Fn(_, _)) {
                let info = &self.out.closures[id as usize];
                if info.finalized && info.once {
                    return Err(CompileError::new(
                        "cannot use a closure that moves a captured value as a plain function value; call it only once directly or capture a Copy value",
                        span,
                    ));
                }
                if info.finalized && info.needs_mut {
                    return Err(CompileError::new(
                        "cannot use a closure that mutates captured variables as a plain function value; call it through a 'let mut' closure binding",
                        span,
                    ));
                }
                return Ok(ex.clone());
            }
        }
        Ok(Ty::Closure(id))
    }

    fn finalize_closure(&mut self, id: u32, ptys: &[Ty]) -> Result<(), CompileError> {
        let info = self.out.closures[id as usize].clone();
        if info.finalized {
            if info.params.len() != ptys.len() {
                return Err(CompileError::new("closure argument count does not match its signature", info.span));
            }
            return Ok(());
        }
        if info.ast_params.len() != ptys.len() {
            return Err(CompileError::new("closure parameter count mismatch", info.span));
        }
        let mut params: Vec<(String, Ty)> = Vec::new();
        let mut pbindings: Vec<BindingId> = Vec::new();
        let mut pscope: HashMap<String, BindingId> = HashMap::new();
        for (p, t) in info.ast_params.iter().zip(ptys.iter()) {
            if matches!(t, Ty::Unit | Ty::Never) {
                return Err(CompileError::new(format!("closure parameter '{}' cannot have type {}", p.name, display_ty(t)), p.span));
            }
            let bid = self.alloc_binding(&p.name, t.clone(), false, true, p.span);
            pscope.insert(p.name.clone(), bid);
            params.push((p.name.clone(), t.clone()));
            pbindings.push(bid);
        }
        let expected_ret = info.expected_ret.clone();
        let scopes = vec![info.outer_scope.clone(), pscope];
        let mut ctx = FnCtx {
            scopes,
            ret: expected_ret.clone().unwrap_or(Ty::Unit),
            ret_known: expected_ret.is_some(),
            inferred_ret: None,
            in_closure: true,
            unsafe_depth: 0,
            loop_depth: 0,
            in_kernel: false,
            type_env: info.type_env.clone(),
            module_path: info.module_path.clone(),
        };
        let body_ty = self.check_block(&info.body, expected_ret.as_ref(), &mut ctx)?;
        let ret = if let Some(er) = expected_ret.clone() {
            if !self.types_match(&body_ty, &er) {
                return Err(CompileError::new(
                    format!("closure body has type {} but closure should return {}", display_ty(&body_ty), display_ty(&er)),
                    info.span,
                ));
            }
            er
        } else {
            let inferred = ctx.inferred_ret.take();
            let t = match (body_ty.clone(), inferred.clone()) {
                (Ty::Never, Some(x)) => x,
                (Ty::Never, None) => Ty::Unit,
                (Ty::Unit, Some(x)) if info.body.tail.is_none() => x,
                (t, Some(x)) => {
                    if !self.types_match(&t, &x) && !self.types_match(&x, &t) {
                        return Err(CompileError::new(
                            format!("closure return values have different types: {} and {}", display_ty(&t), display_ty(&x)),
                            info.span,
                        ));
                    }
                    t
                }
                (t, None) => t,
            };
            if t == Ty::Never {
                Ty::Unit
            } else {
                t
            }
        };
        if matches!(ret, Ty::Ref(_, _) | Ty::Slice(_, _)) {
            return Err(CompileError::new("closures cannot return references", info.span));
        }
        self.check_returned_closure_escape(&info.body)?;
        let usage = analyze_closure_captures(&self.out, &info.body, &info.outer_scope);
        let mut captures: Vec<ClosureCapture> = Vec::new();
        let mut needs_mut = false;
        let mut once = false;
        let mut escaping_safe = true;
        for (bid, u) in usage {
            let b = &self.out.bindings[bid as usize];
            let mode = if info.is_move || u.moved {
                CaptureMode::Move
            } else if u.mutate {
                CaptureMode::MutableBorrow
            } else {
                CaptureMode::SharedBorrow
            };
            if u.mutate {
                needs_mut = true;
                if matches!(&b.ty, Ty::Ref(_, false)) {
                    return Err(CompileError::new(
                        format!("closure cannot mutate through shared reference '{}'", b.name),
                        info.span,
                    ));
                }
                let through_mut_ref = matches!(&b.ty, Ty::Ref(_, true));
                if mode != CaptureMode::Move && !b.mutable && !through_mut_ref {
                    return Err(CompileError::new(
                        format!("closure mutates captured variable '{}', but '{}' is not declared mutable; use 'let mut {}'", b.name, b.name, b.name),
                        info.span,
                    ));
                }
            }
            if mode == CaptureMode::Move && u.moved && !is_copy_ty(&b.ty, &self.out.structs, &self.out.enums) {
                once = true;
            }
            let safe = match mode {
                CaptureMode::Move => self.ty_escaping_safe(&b.ty),
                _ => false,
            };
            if !safe {
                escaping_safe = false;
            }
            captures.push(ClosureCapture { binding: bid, name: b.name.clone(), mode, ty: b.ty.clone() });
        }
        let (env_offsets, flag_offsets, env_size, env_align) = compute_closure_env(&self.out, &captures);
        let ci = &mut self.out.closures[id as usize];
        ci.params = params;
        ci.param_bindings = pbindings;
        ci.ret = ret;
        ci.captures = captures;
        ci.needs_mut = needs_mut;
        ci.once = once;
        ci.escaping_safe = escaping_safe;
        ci.env_offsets = env_offsets;
        ci.flag_offsets = flag_offsets;
        ci.env_size = env_size;
        ci.env_align = env_align;
        ci.finalized = true;
        Ok(())
    }

    fn ty_escaping_safe(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Ref(_, _) | Ty::Slice(_, _) => false,
            Ty::Closure(id) => self.out.closures[*id as usize].escaping_safe,
            Ty::Fn(_, _) => true,
            Ty::Struct(sid) => self.out.structs[*sid as usize].fields.iter().all(|(_, t)| self.ty_escaping_safe(t)),
            Ty::Enum(eid) => self.out.enums[*eid as usize]
                .variants
                .iter()
                .all(|v| v.fields.iter().all(|(_, t)| self.ty_escaping_safe(t))),
            Ty::Vec(e) | Ty::Array(e, _) | Ty::Deque(e) | Ty::Queue(e) | Ty::PriorityQueue(e) | Ty::LinkedList(e) | Ty::HashSet(e) | Ty::GpuBuf(e) | Ty::GpuShared(e) | Ty::Task(e) => self.ty_escaping_safe(e),
            Ty::HashMap(k, v) => self.ty_escaping_safe(k) && self.ty_escaping_safe(v),
            _ => true,
        }
    }

    fn run_borrow_checks(&self) -> Result<(), CompileError> {
        for idx in 0..self.out.functions.len() {
            let f = &self.out.functions[idx];
            if f.is_extern || f.body.is_none() {
                continue;
            }
            crate::borrow::check_function(&self.out, idx)?;
        }
        for id in 0..self.out.closures.len() {
            if self.out.closures[id].finalized {
                crate::borrow::check_closure(&self.out, id)?;
            }
        }
        Ok(())
    }

    fn finalize_pending_closures(&mut self) -> Result<(), CompileError> {
        let n = self.out.closures.len();
        for id in 0..n {
            if self.out.closures[id].finalized {
                continue;
            }
            let info = self.out.closures[id].clone();
            let mut hints: Vec<Option<Ty>> = Vec::new();
            for p in &info.ast_params {
                hints.push(match &p.ty {
                    Some(te) => Some(self.resolve_type(te, &info.type_env, false)?),
                    None => None,
                });
            }
            self.infer_closure_param_hints(&info.ast_params, &info.body, &mut hints, &info.outer_scope);
            if hints.iter().all(|x| x.is_some()) {
                let ptys: Vec<Ty> = hints.into_iter().map(|x| x.unwrap()).collect();
                self.finalize_closure(id as u32, &ptys)?;
            } else {
                let missing = info.ast_params.iter().enumerate()
                    .find(|(i, _)| hints[*i].is_none())
                    .map(|(_, p)| p.name.clone())
                    .unwrap_or_else(|| "x".to_string());
                return Err(CompileError::new(
                    format!("cannot infer the type of closure parameter '{missing}'; add a type annotation or call the closure with a typed argument"),
                    info.span,
                ));
            }
        }
        Ok(())
    }

    fn infer_closure_param_hints(&mut self, params: &[ClosureParam], body: &Block, hints: &mut Vec<Option<Ty>>, outer_scope: &HashMap<String, BindingId>) {
        let mut pidx: HashMap<String, usize> = HashMap::new();
        for (i, p) in params.iter().enumerate() {
            if hints[i].is_none() {
                pidx.insert(p.name.clone(), i);
            }
        }
        let shadowed: HashSet<String> = HashSet::new();
        self.hint_outer = outer_scope
            .iter()
            .map(|(n, bid)| (n.clone(), self.out.bindings[*bid as usize].ty.clone()))
            .collect();
        self.hint_block(body, &pidx, hints, &shadowed);
        self.hint_outer.clear();
    }

    fn hint_block(&self, b: &Block, pidx: &HashMap<String, usize>, hints: &mut Vec<Option<Ty>>, shadowed: &HashSet<String>) {
        let mut shadow: HashSet<String> = shadowed.clone();
        for stmt in &b.stmts {
            match &stmt.kind {
                StmtKind::Let { name, init, .. } => {
                    self.hint_expr(init, pidx, hints, &shadow);
                    if let Some(t) = self.hint_expr_ty(init, pidx, hints, &shadow) {
                        if let Some(i) = pidx.get(name) {
                            hints[*i] = Some(t);
                        }
                    }
                    if pidx.contains_key(name) {
                        shadow.insert(name.clone());
                    }
                }
                StmtKind::Expr(e) => self.hint_expr(e, pidx, hints, &shadow),
            }
        }
        if let Some(t) = &b.tail {
            self.hint_expr(t, pidx, hints, &shadow);
        }
    }

    fn hint_expr_ty(&self, e: &Expr, pidx: &HashMap<String, usize>, hints: &Vec<Option<Ty>>, shadowed: &HashSet<String>) -> Option<Ty> {
        let unary = |inner: &Expr| -> Option<Ty> { self.hint_expr_ty(inner, pidx, hints, shadowed) };
        match &e.kind {
            ExprKind::Int(_, Some(_)) => None,
            ExprKind::Int(_, None) => Some(Ty::I64),
            ExprKind::Float(_, Some(_)) => None,
            ExprKind::Float(_, None) => Some(Ty::F64),
            ExprKind::Bool(_) => Some(Ty::Bool),
            ExprKind::Str(_) => Some(Ty::Str),
            ExprKind::Var(name) => {
                if shadowed.contains(name) { return None; }
                if let Some(i) = pidx.get(name) {
                    return hints[*i].clone();
                }
                self.hint_outer.get(name).cloned()
            }
            ExprKind::Unary { op, expr } => match op {
                UnOp::Neg => Some(Ty::I64),
                UnOp::Not => unary(expr).filter(|t| t == &Ty::Bool).or(Some(Ty::Bool)),
                _ => None,
            },
            ExprKind::Cast { .. } => None,
            ExprKind::Binary { op, .. } => match op {
                BinOp::And | BinOp::Or | BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => Some(Ty::Bool),
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => None,
            },
            _ => None,
        }
    }

    fn hint_set_if_param(&self, e: &Expr, ty: Ty, pidx: &HashMap<String, usize>, hints: &mut Vec<Option<Ty>>, shadowed: &HashSet<String>) {
        if let ExprKind::Var(name) = &e.kind {
            if !shadowed.contains(name) {
                if let Some(i) = pidx.get(name) {
                    if hints[*i].is_none() {
                        hints[*i] = Some(ty);
                    }
                }
            }
        }
    }

    fn hint_expr(&self, e: &Expr, pidx: &HashMap<String, usize>, hints: &mut Vec<Option<Ty>>, shadowed: &HashSet<String>) {
        match &e.kind {
            ExprKind::Binary { op, lhs, rhs } => {
                let lt = self.hint_expr_ty(lhs, pidx, hints, shadowed);
                let rt = self.hint_expr_ty(rhs, pidx, hints, shadowed);
                match op {
                    BinOp::And | BinOp::Or => {
                        self.hint_set_if_param(lhs, Ty::Bool, pidx, hints, shadowed);
                        self.hint_set_if_param(rhs, Ty::Bool, pidx, hints, shadowed);
                    }
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        if let Some(t) = &lt { if !matches!(t, Ty::Bool) || matches!(op, BinOp::Eq | BinOp::Ne) { self.hint_set_if_param(rhs, t.clone(), pidx, hints, shadowed); } }
                        if let Some(t) = &rt { if !matches!(t, Ty::Bool) || matches!(op, BinOp::Eq | BinOp::Ne) { self.hint_set_if_param(lhs, t.clone(), pidx, hints, shadowed); } }
                    }
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                        if let Some(t) = lt.clone().or(rt.clone()) {
                            if t.is_numeric() {
                                self.hint_set_if_param(lhs, t.clone(), pidx, hints, shadowed);
                                self.hint_set_if_param(rhs, t, pidx, hints, shadowed);
                            }
                        } else if let (ExprKind::Var(a), ExprKind::Var(b)) = (&lhs.kind, &rhs.kind) {
                            if pidx.contains_key(a) && pidx.contains_key(b) {
                                self.hint_set_if_param(lhs, Ty::I64, pidx, hints, shadowed);
                                self.hint_set_if_param(rhs, Ty::I64, pidx, hints, shadowed);
                            }
                        }
                    }
                }
                self.hint_expr(lhs, pidx, hints, shadowed);
                self.hint_expr(rhs, pidx, hints, shadowed);
            }
            ExprKind::Unary { op, expr } => {
                match op {
                    UnOp::Neg => self.hint_set_if_param(expr, Ty::I64, pidx, hints, shadowed),
                    UnOp::Not => self.hint_set_if_param(expr, Ty::Bool, pidx, hints, shadowed),
                    _ => {}
                }
                self.hint_expr(expr, pidx, hints, shadowed);
            }
            ExprKind::Assign { op, lhs, rhs } => {
                if matches!(op, AssignOp::Assign) {
                    if let Some(t) = self.hint_expr_ty(rhs, pidx, hints, shadowed) {
                        self.hint_set_if_param(lhs, t, pidx, hints, shadowed);
                    }
                } else {
                    self.hint_set_if_param(lhs, Ty::I64, pidx, hints, shadowed);
                }
                self.hint_expr(lhs, pidx, hints, shadowed);
                self.hint_expr(rhs, pidx, hints, shadowed);
            }
            ExprKind::While { cond, body } => {
                self.hint_set_if_param(cond, Ty::Bool, pidx, hints, shadowed);
                self.hint_expr(cond, pidx, hints, shadowed);
                self.hint_block(body, pidx, hints, shadowed);
            }
            ExprKind::If { cond, then_block, else_branch } => {
                self.hint_set_if_param(cond, Ty::Bool, pidx, hints, shadowed);
                self.hint_expr(cond, pidx, hints, shadowed);
                self.hint_block(then_block, pidx, hints, shadowed);
                if let Some(eb) = else_branch { self.hint_expr(eb, pidx, hints, shadowed); }
            }
            ExprKind::For { start, end, body, .. } => {
                self.hint_expr(start, pidx, hints, shadowed);
                self.hint_expr(end, pidx, hints, shadowed);
                self.hint_block(body, pidx, hints, shadowed);
            }
            ExprKind::Index { base, index } => { self.hint_expr(base, pidx, hints, shadowed); self.hint_expr(index, pidx, hints, shadowed); }
            ExprKind::Field { base, .. } | ExprKind::Cast { expr: base, .. } | ExprKind::Spawn(base) | ExprKind::Try(base) => self.hint_expr(base, pidx, hints, shadowed),
            ExprKind::Call { args, .. } | ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } | ExprKind::ArrayLit(args) | ExprKind::EnumTupleLit { args, .. } => {
                for a in args { self.hint_expr(a, pidx, hints, shadowed); }
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                self.hint_expr(receiver, pidx, hints, shadowed);
                for a in args { self.hint_expr(a, pidx, hints, shadowed); }
            }
            ExprKind::CallValue { callee, args } => {
                self.hint_expr(callee, pidx, hints, shadowed);
                for a in args { self.hint_expr(a, pidx, hints, shadowed); }
            }
            ExprKind::Closure { body, .. } => self.hint_block(body, pidx, hints, shadowed),
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                for (_, v) in fields { self.hint_expr(v, pidx, hints, shadowed); }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.hint_expr(scrutinee, pidx, hints, shadowed);
                for arm in arms {
                    if let Some(g) = &arm.guard { self.hint_expr(g, pidx, hints, shadowed); }
                    self.hint_expr(&arm.body, pidx, hints, shadowed);
                }
            }
            ExprKind::ArrayRepeat(a, b) => { self.hint_expr(a, pidx, hints, shadowed); self.hint_expr(b, pidx, hints, shadowed); }
            ExprKind::Return(v) => { if let Some(v) = v { self.hint_expr(v, pidx, hints, shadowed); } }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct CaptureUse {
    read: bool,
    mutate: bool,
    moved: bool,
}

struct CaptureScanner<'a> {
    prog: &'a CheckedProgram,
    outer: HashMap<BindingId, String>,
    uses: HashMap<BindingId, CaptureUse>,
    order: Vec<BindingId>,
}

impl<'a> CaptureScanner<'a> {
    fn new(prog: &'a CheckedProgram, outer_scope: &'a HashMap<String, BindingId>) -> Self {
        let mut outer = HashMap::new();
        for (name, bid) in outer_scope {
            outer.insert(*bid, name.clone());
        }
        Self { prog, outer, uses: HashMap::new(), order: Vec::new() }
    }

    fn entry(&mut self, bid: BindingId) -> &mut CaptureUse {
        if !self.uses.contains_key(&bid) {
            self.order.push(bid);
            self.uses.insert(bid, CaptureUse::default());
        }
        self.uses.get_mut(&bid).unwrap()
    }

    fn outer_bid_of(&self, e: &Expr) -> Option<BindingId> {
        match self.prog.var_res.get(&e.id) {
            Some(VarRes::Local(b)) if self.outer.contains_key(b) => Some(*b),
            _ => None,
        }
    }

    fn place_outer_bid_of(&self, e: &Expr) -> Option<BindingId> {
        match &e.kind {
            ExprKind::Var(_) => self.outer_bid_of(e),
            ExprKind::Field { base, .. } => self.place_outer_bid_of(base),
            ExprKind::Index { base, .. } => self.place_outer_bid_of(base),
            _ => None,
        }
    }

    fn mark_place(&mut self, e: &Expr, mutate: bool) {
        match &e.kind {
            ExprKind::Var(_) => {
                if let Some(b) = self.outer_bid_of(e) {
                    let ent = self.entry(b);
                    if mutate { ent.mutate = true; } else { ent.read = true; }
                }
            }
            ExprKind::Field { base, .. } => self.mark_place(base, mutate),
            ExprKind::Index { base, index } => {
                self.scan_expr(index, true);
                self.mark_place(base, mutate);
            }
            _ => self.scan_expr(e, true),
        }
    }

    fn scan_block(&mut self, b: &Block) {
        for stmt in &b.stmts {
            match &stmt.kind {
                StmtKind::Let { init, .. } => self.scan_expr(init, true),
                StmtKind::Expr(e) => self.scan_expr(e, true),
            }
        }
        if let Some(t) = &b.tail {
            self.scan_expr(t, true);
        }
    }

    fn scan_arg_list(&mut self, args: &[Expr], params: &[Ty]) {
        for (i, a) in args.iter().enumerate() {
            let by_ref = matches!(&a.kind, ExprKind::Unary { op: UnOp::Borrow | UnOp::BorrowMut, .. })
                || params.get(i).map(|p| matches!(p, Ty::Ref(_, _) | Ty::Slice(_, _))).unwrap_or(false);
            self.scan_expr(a, !by_ref);
        }
    }

    fn scan_receiver(&mut self, receiver: &Expr, mutate: bool) {
        if self.place_outer_bid_of(receiver).is_some() {
            self.mark_place(receiver, mutate);
        } else {
            self.scan_expr(receiver, false);
        }
    }

    fn scan_expr(&mut self, e: &Expr, consume: bool) {
        match &e.kind {
            ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) | ExprKind::Str(_)
            | ExprKind::Break | ExprKind::Continue | ExprKind::EnumPath { .. } => {}
            ExprKind::Var(_) => {
                if let Some(b) = self.outer_bid_of(e) {
                    let ty = self.prog.bindings[b as usize].ty.clone();
                    let copy = is_copy_ty(&ty, &self.prog.structs, &self.prog.enums);
                    let ent = self.entry(b);
                    if consume && !copy {
                        ent.moved = true;
                    } else {
                        ent.read = true;
                    }
                }
            }
            ExprKind::Field { base, .. } => {
                if self.place_outer_bid_of(base).is_some() {
                    self.mark_place(base, false);
                } else {
                    self.scan_expr(base, false);
                }
            }
            ExprKind::Index { base, index } => {
                self.scan_expr(index, true);
                if self.place_outer_bid_of(base).is_some() {
                    self.mark_place(base, false);
                } else {
                    self.scan_expr(base, false);
                }
            }
            ExprKind::Unary { op, expr } => match op {
                UnOp::Borrow => self.mark_place(expr, false),
                UnOp::BorrowMut => self.mark_place(expr, true),
                _ => self.scan_expr(expr, true),
            },
            ExprKind::Cast { expr, .. } => self.scan_expr(expr, false),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.scan_expr(lhs, true);
                self.scan_expr(rhs, true);
            }
            ExprKind::Assign { op, lhs, rhs } => {
                self.scan_expr(rhs, true);
                if !matches!(op, AssignOp::Assign) {
                    self.mark_place(lhs, false);
                }
                self.mark_place(lhs, true);
            }
            ExprKind::Call { name, args, .. } => {
                if matches!(
                    name.as_str(),
                    "print" | "println" | "format" | "read_file" | "write_file" | "env_var"
                        | "env_or" | "env_has" | "set_env" | "parse_i64" | "parse_u64" | "parse_f64"
                ) {
                    for a in args { self.scan_expr(a, false); }
                    return;
                }
                let call = self.prog.call_info.get(&e.id).cloned();
                match call.map(|c| c.kind) {
                    Some(CallKind::Fn(target)) | Some(CallKind::Extern(target)) => {
                        let params = self.prog.fn_by_name.get(&target)
                            .and_then(|i| self.prog.functions.get(*i))
                            .map(|f| f.params.iter().map(|p| p.1.clone()).collect::<Vec<_>>())
                            .unwrap_or_default();
                        self.scan_arg_list(args, &params);
                    }
                    Some(CallKind::Closure) => {
                        if let Some(cc) = self.prog.closure_calls.get(&e.id) {
                            if let Some(cb) = cc.callee_binding {
                                if self.outer.contains_key(&cb) {
                                    let ent = self.entry(cb);
                                    if cc.needs_mut { ent.mutate = true; } else { ent.read = true; }
                                }
                            }
                            let params = cc.params.clone();
                            self.scan_arg_list(args, &params);
                        } else {
                            for a in args { self.scan_expr(a, true); }
                        }
                    }
                    _ => {
                        for a in args { self.scan_expr(a, true); }
                    }
                }
            }
            ExprKind::CallValue { callee, args } => {
                let cc = self.prog.closure_calls.get(&e.id).cloned();
                if let Some(b) = self.outer_bid_of(callee) {
                    let ent = self.entry(b);
                    if cc.as_ref().map(|c| c.needs_mut).unwrap_or(false) { ent.mutate = true; } else { ent.read = true; }
                } else {
                    self.scan_expr(callee, false);
                }
                let params = cc.map(|c| c.params).unwrap_or_default();
                self.scan_arg_list(args, &params);
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                let call = self.prog.call_info.get(&e.id).cloned();
                match call.map(|c| c.kind) {
                    Some(CallKind::Method(m)) => {
                        let mutates = matches!(m,
                            BuiltinMethod::Push | BuiltinMethod::PushStr | BuiltinMethod::Clear
                            | BuiltinMethod::Truncate | BuiltinMethod::Reserve | BuiltinMethod::ShrinkToFit
                            | BuiltinMethod::PopOr | BuiltinMethod::InsertAt | BuiltinMethod::RemoveAt
                            | BuiltinMethod::SwapRemove | BuiltinMethod::PushByte | BuiltinMethod::PushBack
                            | BuiltinMethod::PushFront | BuiltinMethod::PopFrontOr | BuiltinMethod::PopBackOr
                            | BuiltinMethod::MapInsert | BuiltinMethod::MapRemoveOr | BuiltinMethod::SetInsert
                            | BuiltinMethod::SetRemove);
                        self.scan_receiver(receiver, mutates);
                        for a in args { self.scan_expr(a, true); }
                    }
                    Some(CallKind::Fn(target)) => {
                        let params: Vec<Ty> = self.prog.fn_by_name.get(&target)
                            .and_then(|i| self.prog.functions.get(*i))
                            .map(|f| f.params.iter().skip(1).map(|p| p.1.clone()).collect())
                            .unwrap_or_default();
                        let first = self.prog.fn_by_name.get(&target)
                            .and_then(|i| self.prog.functions.get(*i))
                            .and_then(|f| f.params.first())
                            .map(|p| p.1.clone());
                        let mutate = matches!(first, Some(Ty::Ref(_, true)));
                        if matches!(first, Some(Ty::Ref(_, _))) {
                            self.scan_receiver(receiver, mutate);
                        } else {
                            self.scan_expr(receiver, true);
                        }
                        self.scan_arg_list(args, &params);
                    }
                    _ => {
                        self.scan_receiver(receiver, false);
                        for a in args { self.scan_expr(a, true); }
                    }
                }
            }
            ExprKind::GpuCall { args, .. } | ExprKind::SchedCall { args, .. } => {
                for a in args { self.scan_expr(a, true); }
            }
            ExprKind::StructLit { fields, .. } | ExprKind::EnumNamedLit { fields, .. } => {
                for (_, v) in fields { self.scan_expr(v, true); }
            }
            ExprKind::ArrayLit(items) => {
                for a in items { self.scan_expr(a, true); }
            }
            ExprKind::ArrayRepeat(v, n) => {
                self.scan_expr(v, true);
                self.scan_expr(n, true);
            }
            ExprKind::EnumTupleLit { args, .. } => {
                if let Some(c) = self.prog.call_info.get(&e.id).cloned() {
                    if let CallKind::Fn(target) = c.kind {
                        let params: Vec<Ty> = self.prog.fn_by_name.get(&target)
                            .and_then(|i| self.prog.functions.get(*i))
                            .map(|f| f.params.iter().map(|p| p.1.clone()).collect())
                            .unwrap_or_default();
                        self.scan_arg_list(args, &params);
                        return;
                    }
                }
                for a in args { self.scan_expr(a, true); }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.scan_expr(scrutinee, true);
                for arm in arms {
                    if let Some(g) = &arm.guard { self.scan_expr(g, true); }
                    self.scan_expr(&arm.body, true);
                }
            }
            ExprKind::Block(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => self.scan_block(b),
            ExprKind::While { cond, body } => {
                self.scan_expr(cond, true);
                self.scan_block(body);
            }
            ExprKind::If { cond, then_block, else_branch } => {
                self.scan_expr(cond, true);
                self.scan_block(then_block);
                if let Some(eb) = else_branch { self.scan_expr(eb, true); }
            }
            ExprKind::For { start, end, body, .. } => {
                self.scan_expr(start, true);
                self.scan_expr(end, true);
                self.scan_block(body);
            }
            ExprKind::Return(v) => {
                if let Some(v) = v { self.scan_expr(v, true); }
            }
            ExprKind::Spawn(inner) | ExprKind::Try(inner) => self.scan_expr(inner, true),
            ExprKind::Closure { body, .. } => self.scan_block(body),
        }
    }
}

fn analyze_closure_captures(
    prog: &CheckedProgram,
    body: &Block,
    outer_scope: &HashMap<String, BindingId>,
) -> Vec<(BindingId, CaptureUse)> {
    let mut scanner = CaptureScanner::new(prog, outer_scope);
    scanner.scan_block(body);
    let mut out = Vec::new();
    let mut order: Vec<BindingId> = scanner.order.clone();
    order.sort_unstable();
    for bid in order {
        if let Some(u) = scanner.uses.get(&bid) {
            out.push((bid, *u));
        }
    }
    out
}

fn compute_closure_env(prog: &CheckedProgram, captures: &[ClosureCapture]) -> (Vec<u64>, Vec<Option<u64>>, u64, u64) {
    let mut flag_count = 0u64;
    for c in captures {
        if c.mode == CaptureMode::Move && crate::layout::needs_drop(&c.ty, &prog.structs, &prog.enums) {
            flag_count += 1;
        }
    }
    let mut offsets = Vec::with_capacity(captures.len());
    let mut flags = Vec::with_capacity(captures.len());
    let mut max_align = 8u64;
    let mut cur = 8 + flag_count * 8;
    let mut next_flag = 8u64;
    for c in captures {
        match c.mode {
            CaptureMode::Move => {
                let lay = crate::layout::layout(&c.ty, &prog.structs, &prog.enums);
                let a = lay.align.max(1);
                max_align = max_align.max(a);
                cur = align_up_u64(cur, a);
                offsets.push(cur);
                cur += lay.size.max(1);
                if crate::layout::needs_drop(&c.ty, &prog.structs, &prog.enums) {
                    flags.push(Some(next_flag));
                    next_flag += 8;
                } else {
                    flags.push(None);
                }
            }
            CaptureMode::SharedBorrow | CaptureMode::MutableBorrow => {
                cur = align_up_u64(cur, 8);
                offsets.push(cur);
                cur += 8;
                flags.push(None);
            }
        }
    }
    let size = align_up_u64(cur.max(8), max_align);
    (offsets, flags, size, max_align)
}

fn align_up_u64(n: u64, a: u64) -> u64 {
    if a <= 1 { n } else { (n + a - 1) / a * a }
}

fn infer_type_params(te: &TypeExpr, actual: &Ty, params: &HashSet<String>, env: &mut HashMap<String, Ty>, span: Span) -> Result<(), CompileError> {
    match &te.kind {
        TypeExprKind::Named(name, args) if args.is_empty() && params.contains(name) => {
            if let Some(prev) = env.get(name) {
                if prev != actual && actual != &Ty::Never && prev != &Ty::Never {
                    return Err(CompileError::new(format!("conflicting types for inferred type parameter '{name}': {} and {}", display_ty(prev), display_ty(actual)), span));
                }
            } else {
                env.insert(name.clone(), actual.clone());
            }
            Ok(())
        }
        TypeExprKind::Named(name, args) => {
            match (name.as_str(), actual) {
                ("Vec", Ty::Vec(inner)) if args.len() == 1 => infer_type_params(&args[0], inner, params, env, span),
                ("Array", Ty::Array(inner, _)) if args.len() == 1 => infer_type_params(&args[0], inner, params, env, span),
                ("Task", Ty::Task(inner)) if args.len() == 1 => infer_type_params(&args[0], inner, params, env, span),
                _ => Ok(()),
            }
        }
        _ => Ok(()),
    }
}

fn pat_unconditional(p: &Pattern) -> bool {
    matches!(p, Pattern::Wildcard { .. } | Pattern::Binding { .. } | Pattern::Unit { .. })
}

fn specialize_bool<'a>(rows: &[Vec<Option<&'a Pattern>>], want: bool) -> Vec<Vec<Option<&'a Pattern>>> {
    rows.iter()
        .filter_map(|row| {
            let covered = match row[0] {
                None => true,
                Some(p) if pat_unconditional(p) => true,
                Some(Pattern::Bool { value, .. }) => *value == want,
                _ => false,
            };
            if covered { Some(row[1..].to_vec()) } else { None }
        })
        .collect()
}

fn enum_pattern_subpatterns<'a>(p: Option<&'a Pattern>, v: &VariantInfo) -> Option<Vec<Option<&'a Pattern>>> {
    match p {
        None => Some(vec![None; v.fields.len()]),
        Some(p) if pat_unconditional(p) => Some(vec![None; v.fields.len()]),
        Some(Pattern::Path { variant, fields, .. }) if variant == &v.name => match (v.shape, fields) {
            (VariantShape::Unit, PatternFields::Unit) => Some(Vec::new()),
            (VariantShape::Tuple, PatternFields::Tuple(ps)) if ps.len() == v.fields.len() => {
                Some(ps.iter().map(Some).collect())
            }
            (VariantShape::Named, PatternFields::Named(fs)) => {
                let mut ordered = Vec::with_capacity(v.fields.len());
                for (fname, _) in &v.fields {
                    let (_, sp) = fs.iter().find(|(n, _)| n == fname)?;
                    ordered.push(Some(sp));
                }
                Some(ordered)
            }
            _ => None,
        },
        _ => None,
    }
}

fn specialize_enum<'a>(rows: &[Vec<Option<&'a Pattern>>], v: &VariantInfo) -> Vec<Vec<Option<&'a Pattern>>> {
    rows.iter()
        .filter_map(|row| {
            let mut nr = enum_pattern_subpatterns(row[0], v)?;
            nr.extend_from_slice(&row[1..]);
            Some(nr)
        })
        .collect()
}

fn usefulness(rows: &[Vec<Option<&Pattern>>], q: &[Option<&Pattern>], tys: &[Ty], enums: &[EnumInstance]) -> bool {
    if tys.is_empty() {
        return rows.is_empty();
    }
    let ty = tys[0].clone();
    let rest = &tys[1..];
    let q0 = q.first().copied().flatten();
    match &ty {
        Ty::Bool => {
            if let Some(Pattern::Bool { value, .. }) = q0 {
                let rc = specialize_bool(rows, *value);
                usefulness(&rc, &q[1..], rest, enums)
            } else {
                let rt = specialize_bool(rows, true);
                if usefulness(&rt, &q[1..], rest, enums) {
                    return true;
                }
                let rf = specialize_bool(rows, false);
                usefulness(&rf, &q[1..], rest, enums)
            }
        }
        Ty::Enum(eid) => {
            let inst = &enums[*eid as usize];
            if let Some(Pattern::Path { variant, .. }) = q0 {
                let Some(vi) = inst.variants.iter().position(|v| v.name == *variant) else { return false };
                let v = &inst.variants[vi];
                let Some(subs) = enum_pattern_subpatterns(q0, v) else { return false };
                let rc = specialize_enum(rows, v);
                let mut qnew = subs;
                qnew.extend_from_slice(&q[1..]);
                let mut ntys: Vec<Ty> = v.fields.iter().map(|(_, t)| t.clone()).collect();
                ntys.extend_from_slice(rest);
                usefulness(&rc, &qnew, &ntys, enums)
            } else {
                for v in &inst.variants {
                    let rc = specialize_enum(rows, v);
                    let mut qnew = vec![None; v.fields.len()];
                    qnew.extend_from_slice(&q[1..]);
                    let mut ntys: Vec<Ty> = v.fields.iter().map(|(_, t)| t.clone()).collect();
                    ntys.extend_from_slice(rest);
                    if usefulness(&rc, &qnew, &ntys, enums) {
                        return true;
                    }
                }
                false
            }
        }
        _ => {
            if q0.map(pat_unconditional).unwrap_or(true) {
                let default: Vec<Vec<Option<&Pattern>>> = rows
                    .iter()
                    .filter(|r| r[0].map(pat_unconditional).unwrap_or(true))
                    .map(|r| r[1..].to_vec())
                    .collect();
                usefulness(&default, &q[1..], rest, enums)
            } else {
                let Some(Pattern::Int { value, .. }) = q0 else { return false };
                let rc: Vec<Vec<Option<&Pattern>>> = rows
                    .iter()
                    .filter_map(|r| match r[0] {
                        None => Some(r[1..].to_vec()),
                        Some(p) if pat_unconditional(p) => Some(r[1..].to_vec()),
                        Some(Pattern::Int { value: v2, .. }) if v2 == value => Some(r[1..].to_vec()),
                        _ => None,
                    })
                    .collect();
                usefulness(&rc, &q[1..], rest, enums)
            }
        }
    }
}

fn matrix_exhaustive(rows: &[Vec<Option<&Pattern>>], tys: &[Ty], enums: &[EnumInstance]) -> bool {
    if rows.is_empty() {
        return false;
    }
    if tys.is_empty() {
        return true;
    }
    let ty = &tys[0];
    let rest_tys = &tys[1..];
    match ty {
        Ty::Bool => [true, false].iter().all(|want| {
            let mut new_rows: Vec<Vec<Option<&Pattern>>> = Vec::new();
            for row in rows {
                let first = row[0];
                let covered = match first {
                    None => true,
                    Some(p) if pat_unconditional(p) => true,
                    Some(Pattern::Bool { value, .. }) => value == want,
                    _ => false,
                };
                if covered {
                    new_rows.push(row[1..].to_vec());
                }
            }
            matrix_exhaustive(&new_rows, rest_tys, enums)
        }),
        Ty::Enum(eid) => {
            let inst = &enums[*eid as usize];
            inst.variants.iter().all(|v| {
                let mut new_rows: Vec<Vec<Option<&Pattern>>> = Vec::new();
                for row in rows {
                    let first = row[0];
                    let sub: Option<Vec<Option<&Pattern>>> = match first {
                        None => Some(vec![None; v.fields.len()]),
                        Some(p) if pat_unconditional(p) => Some(vec![None; v.fields.len()]),
                        Some(Pattern::Path { variant, fields, .. }) if variant == &v.name => match (v.shape, fields) {
                            (VariantShape::Unit, PatternFields::Unit) => Some(Vec::new()),
                            (VariantShape::Tuple, PatternFields::Tuple(ps)) if ps.len() == v.fields.len() => {
                                Some(ps.iter().map(Some).collect())
                            }
                            (VariantShape::Named, PatternFields::Named(fs)) => {
                                let mut ordered = Vec::with_capacity(v.fields.len());
                                let mut ok = true;
                                for (fname, _) in &v.fields {
                                    if let Some((_, sp)) = fs.iter().find(|(n, _)| n == fname) {
                                        ordered.push(Some(sp));
                                    } else {
                                        ok = false;
                                        break;
                                    }
                                }
                                if ok { Some(ordered) } else { None }
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(subs) = sub {
                        let mut nr = subs;
                        nr.extend_from_slice(&row[1..]);
                        new_rows.push(nr);
                    }
                }
                let mut ntys: Vec<Ty> = v.fields.iter().map(|(_, t)| t.clone()).collect();
                ntys.extend_from_slice(rest_tys);
                matrix_exhaustive(&new_rows, &ntys, enums)
            })
        }
        _ => {
            // Infinite integer domain: only wildcard/binding rows cover it.
            let new_rows: Vec<Vec<Option<&Pattern>>> = rows
                .iter()
                .filter_map(|row| {
                    let first = row[0];
                    if first.map(pat_unconditional).unwrap_or(true) {
                        Some(row[1..].to_vec())
                    } else {
                        None
                    }
                })
                .collect();
            matrix_exhaustive(&new_rows, rest_tys, enums)
        }
    }
}

fn patterns_exhaustive(ty: &Ty, pats: &[&Pattern], enums: &[EnumInstance]) -> bool {
    let rows: Vec<Vec<Option<&Pattern>>> = pats.iter().map(|p| vec![Some(*p)]).collect();
    matrix_exhaustive(&rows, std::slice::from_ref(ty), enums)
}

fn check_match_coverage(ty: &Ty, arms: &[MatchArm], enums: &[EnumInstance], span: Span) -> Result<(), CompileError> {
    let mut prior_unguarded: Vec<&Pattern> = Vec::new();
    for arm in arms {
        let rows: Vec<Vec<Option<&Pattern>>> = prior_unguarded.iter().map(|p| vec![Some(*p)]).collect();
        let q = vec![Some(&arm.pattern)];
        if !usefulness(&rows, &q, std::slice::from_ref(ty), enums) {
            return Err(CompileError::new("unreachable match arm: earlier patterns already cover this pattern", arm.span));
        }
        if arm.guard.is_none() {
            prior_unguarded.push(&arm.pattern);
        }
    }
    if !patterns_exhaustive(ty, &prior_unguarded, enums) {
        let detail = match ty {
            Ty::Bool => {
                let miss = [true, false]
                    .iter()
                    .copied()
                    .filter(|v| !prior_unguarded.iter().any(|p| matches!(p, Pattern::Bool { value, .. } if value == v)))
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("missing bool value(s): {miss}")
            }
            Ty::Enum(eid) => {
                let inst = &enums[*eid as usize];
                let missing: Vec<String> = inst
                    .variants
                    .iter()
                    .filter(|v| !prior_unguarded.iter().any(|p| matches!(p, Pattern::Path { variant, .. } if variant == &v.name)))
                    .map(|v| format!("{}::{}", inst.name, v.name))
                    .collect();
                if missing.is_empty() {
                    "variant payloads are not exhaustively covered; bind or add a wildcard".to_string()
                } else {
                    format!("missing variant(s): {}", missing.join(", "))
                }
            }
            _ => "add a wildcard '_' arm".to_string(),
        };
        return Err(CompileError::new(format!("non-exhaustive match: {detail}"), span));
    }
    Ok(())
}

fn parse_int_type(s: &str) -> Option<Ty> {
    match s {
        "i32" => Some(Ty::I32),
        "i64" => Some(Ty::I64),
        "u64" => Some(Ty::U64),
        "usize" => Some(Ty::Usize),
        _ => None,
    }
}

fn check_int_range(v: i128, ty: &Ty, span: Span) -> Result<(), CompileError> {
    let ok = match ty {
        Ty::I32 => v >= i32::MIN as i128 && v <= i32::MAX as i128,
        Ty::I64 => v >= i64::MIN as i128 && v <= i64::MAX as i128,
        Ty::U64 | Ty::Usize => v >= 0 && v <= u64::MAX as i128,
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(CompileError::new(format!("integer literal {v} is out of range for {}", display_ty(ty)), span))
    }
}

fn par_numeric_elem(ty: &Ty) -> bool {
    matches!(ty, Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64)
}

fn par_int_elem(ty: &Ty) -> bool {
    matches!(ty, Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize)
}

fn is_ptr_scalar(ty: &Ty) -> bool {
    matches!(ty, Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32 | Ty::F64)
}

fn validate_gpu_directive(name: &str, value: i64, span: Span) -> Result<(), CompileError> {
    let range = match name {
        "cuda.max_threads_per_block" | "rocm.max_threads_per_block" | "metal.max_total_threads_per_threadgroup" => Some((1, 1024)),
        "cuda.min_blocks_per_sm" | "rocm.min_warps_per_eu" => Some((1, 32)),
        "vulkan.local_size_x" | "vulkan.local_size_y" => Some((1, 1024)),
        "vulkan.local_size_z" => Some((1, 64)),
        _ => return Err(CompileError::new(format!("unknown gpu directive '{name}'"), span)),
    };
    if let Some((lo, hi)) = range {
        if value < lo || value > hi {
            return Err(CompileError::new(format!("gpu directive '{name}' value {value} is outside {lo}..{hi}"), span));
        }
    }
    Ok(())
}

fn is_gpu_scalar(ty: &Ty) -> bool {
    matches!(ty, Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32)
}

fn is_kernel_local_ty(ty: &Ty) -> bool {
    is_gpu_scalar(ty) || matches!(ty, Ty::GpuShared(_))
}

impl Ty {
    fn contains_ref_type(&self) -> bool {
        type_contains_ref(self)
    }
}
