use crate::ast::*;
use crate::diag::{CompileError, Span};
use crate::lexer::{lex, Token, TokenKind};

pub fn parse_program(src: &str) -> Result<Program, CompileError> {
    let tokens = lex(src)?;
    let mut p = Parser { tokens, pos: 0, next_id: 1, no_struct_lit: false };
    p.program()
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    next_id: NodeId,
    no_struct_lit: bool,
}

impl Parser {
    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }
    fn peek_at(&self, n: usize) -> &TokenKind {
        let idx = (self.pos + n).min(self.tokens.len() - 1);
        &self.tokens[idx].kind
    }
    fn span(&self) -> Span {
        self.tokens[self.pos].span
    }
    fn bump(&mut self) -> Token {
        let t = self.tokens[self.pos].clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        t
    }
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, CompileError> {
        Err(CompileError::new(msg, self.span()))
    }
    fn at(&self, k: &TokenKind) -> bool {
        std::mem::discriminant(self.peek()) == std::mem::discriminant(k)
    }
    fn eat(&mut self, k: &TokenKind) -> bool {
        if self.at(k) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, k: &TokenKind, what: &str) -> Result<Token, CompileError> {
        if self.at(k) {
            Ok(self.bump())
        } else {
            self.err(format!("expected {what}, found {:?}", self.peek()))
        }
    }
    fn ident(&mut self) -> Result<String, CompileError> {
        match self.peek().clone() {
            TokenKind::Ident(s) => {
                self.bump();
                Ok(s)
            }
            other => self.err(format!("expected identifier, found {other:?}")),
        }
    }
    fn fresh_id(&mut self) -> NodeId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn program(&mut self) -> Result<Program, CompileError> {
        let items = self.item_list(false)?;
        Ok(Program { items })
    }

    fn item_list(&mut self, in_braces: bool) -> Result<Vec<Item>, CompileError> {
        let mut items = Vec::new();
        while !self.at(&TokenKind::Eof) && !(in_braces && self.at(&TokenKind::RBrace)) {
            let mut is_pub = false;
            if self.eat(&TokenKind::Pub) {
                is_pub = true;
            }
            let item = match self.peek() {
                TokenKind::Fn => Item::Fn(self.fn_decl_with_pub(is_pub)?),
                TokenKind::Async => {
                    self.bump();
                    self.expect(&TokenKind::Fn, "'fn' after 'async'")?;
                    let mut f = self.fn_decl_after_keyword_pub(is_pub)?;
                    f.is_async = true;
                    Item::Fn(f)
                }
                TokenKind::Comptime => {
                    self.bump();
                    self.expect(&TokenKind::Fn, "'fn' after 'comptime'")?;
                    Item::ComptimeFn(self.fn_decl_after_keyword_pub(is_pub)?)
                }
                TokenKind::Gpu => {
                    self.bump();
                    self.expect(&TokenKind::Fn, "'fn' after 'gpu'")?;
                    Item::GpuFn(self.fn_decl_after_keyword_pub(is_pub)?)
                }
                TokenKind::Struct => Item::Struct(self.struct_decl(is_pub)?),
                TokenKind::Enum => Item::Enum(self.enum_decl(is_pub)?),
                TokenKind::Impl => Item::Impl(self.impl_decl(is_pub)?),
                TokenKind::Trait => Item::Trait(self.trait_decl(is_pub)?),
                TokenKind::Const => Item::Const(self.const_decl(is_pub)?),
                TokenKind::Extern => Item::ExternFn(self.extern_decl(is_pub)?),
                TokenKind::Mod => Item::Mod(self.mod_decl(is_pub)?),
                TokenKind::Use => Item::Use(self.use_decl(is_pub)?),
                _ => return self.err(format!("expected item, found {:?}", self.peek())),
            };
            items.push(item);
        }
        Ok(items)
    }

    fn mod_decl(&mut self, is_pub: bool) -> Result<ModDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Mod, "'mod'")?;
        let name = self.ident()?;
        if self.eat(&TokenKind::Semi) {
            return Ok(ModDecl { name, is_pub, inline: false, items: Vec::new(), span });
        }
        self.expect(&TokenKind::LBrace, "'{' or ';' after module name")?;
        let items = self.item_list(true)?;
        self.expect(&TokenKind::RBrace, "'}' after module")?;
        Ok(ModDecl { name, is_pub, inline: true, items, span })
    }

    fn use_decl(&mut self, is_pub: bool) -> Result<UseDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Use, "'use'")?;
        let tree = self.use_tree(Vec::new())?;
        self.expect(&TokenKind::Semi, "';' after use declaration")?;
        Ok(UseDecl { is_pub, tree, span })
    }

    fn use_tree(&mut self, prefix: Vec<String>) -> Result<UseTree, CompileError> {
        if self.eat(&TokenKind::Star) {
            return Ok(UseTree::Glob { prefix });
        }
        if self.eat(&TokenKind::LBrace) {
            let mut items = Vec::new();
            while !self.at(&TokenKind::RBrace) {
                items.push(self.use_tree(prefix.clone())?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBrace, "'}' in use group")?;
            return Ok(UseTree::Group { prefix, items });
        }
        let mut segments = prefix;
        segments.push(self.ident()?);
        while self.eat(&TokenKind::ColonColon) {
            if self.at(&TokenKind::LBrace) || self.at(&TokenKind::Star) {
                return self.use_tree(segments);
            }
            segments.push(self.ident()?);
        }
        let alias = if self.eat(&TokenKind::As) { Some(self.ident()?) } else { None };
        Ok(UseTree::Path { segments, alias })
    }

    fn fn_decl_with_pub(&mut self, is_pub: bool) -> Result<FnDecl, CompileError> {
        self.expect(&TokenKind::Fn, "'fn'")?;
        self.fn_decl_after_keyword_pub(is_pub)
    }

    fn fn_decl_after_keyword_pub(&mut self, is_pub: bool) -> Result<FnDecl, CompileError> {
        let span = self.span();
        let name = self.ident()?;
        let (type_params, type_bounds) = self.type_params_full()?;
        let params = self.param_list()?;
        let ret = if self.eat(&TokenKind::Arrow) { Some(self.type_expr()?) } else { None };
        let body = self.block()?;
        Ok(FnDecl { name, is_pub, is_async: false, module_path: Vec::new(), type_params, type_bounds, params, ret, body, span })
    }

    fn type_params_full(&mut self) -> Result<(Vec<String>, Vec<Vec<String>>), CompileError> {
        let mut names = Vec::new();
        let mut bounds = Vec::new();
        if self.eat(&TokenKind::Lt) {
            loop {
                names.push(self.ident()?);
                let mut bs = Vec::new();
                if self.eat(&TokenKind::Colon) {
                    loop {
                        bs.push(self.ident()?);
                        if self.eat(&TokenKind::Plus) {
                            continue;
                        }
                        break;
                    }
                }
                bounds.push(bs);
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::Gt) {
                        break;
                    }
                    continue;
                }
                break;
            }
            if !self.eat_gt() {
                return self.err("expected '>' after type parameters");
            }
        }
        Ok((names, bounds))
    }

    fn type_param_names(&mut self) -> Result<Vec<String>, CompileError> {
        Ok(self.type_params_full()?.0)
    }

    fn param_list(&mut self) -> Result<Vec<Param>, CompileError> {
        self.expect(&TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) {
            let span = self.span();
            if self.eat(&TokenKind::Amp) {
                let mutable = self.eat(&TokenKind::Mut);
                if matches!(self.peek(), TokenKind::Ident(s) if s == "self") {
                    self.bump();
                    let self_ty = TypeExpr { kind: TypeExprKind::Named("Self".to_string(), vec![]), span };
                    let ty = TypeExpr { kind: TypeExprKind::Ref(mutable, Box::new(self_ty)), span };
                    params.push(Param { name: "self".to_string(), ty, span });
                } else {
                    return self.err("expected 'self' after '&' in method receiver");
                }
            } else if matches!(self.peek(), TokenKind::Ident(s) if s == "self") {
                self.bump();
                let ty = if self.eat(&TokenKind::Colon) {
                    self.type_expr()?
                } else {
                    TypeExpr { kind: TypeExprKind::Named("Self".to_string(), vec![]), span }
                };
                params.push(Param { name: "self".to_string(), ty, span });
            } else {
                let name = self.ident()?;
                self.expect(&TokenKind::Colon, "':'")?;
                let ty = self.type_expr()?;
                params.push(Param { name, ty, span });
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(params)
    }

    fn trait_decl(&mut self, is_pub: bool) -> Result<TraitDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Trait, "'trait'")?;
        let name = self.ident()?;
        let (type_params, _bounds) = self.type_params_full()?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut methods = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            let mspan = self.span();
            let is_async = self.eat(&TokenKind::Async);
            self.expect(&TokenKind::Fn, "'fn' in trait")?;
            let mname = self.ident()?;
            let (mtparams, mtbounds) = self.type_params_full()?;
            let params = self.param_list()?;
            let ret = if self.eat(&TokenKind::Arrow) { Some(self.type_expr()?) } else { None };
            let (body, has_default) = if self.at(&TokenKind::LBrace) {
                (self.block()?, true)
            } else {
                self.expect(&TokenKind::Semi, "';' or method body in trait")?;
                (Block { stmts: vec![], tail: None, span: mspan }, false)
            };
            methods.push(TraitMethodDecl {
                decl: FnDecl { name: mname, is_pub: true, is_async, module_path: Vec::new(), type_params: mtparams, type_bounds: mtbounds, params, ret, body, span: mspan },
                has_default,
            });
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(TraitDecl { name, is_pub, module_path: Vec::new(), type_params, methods, span })
    }

    fn impl_decl(&mut self, is_pub: bool) -> Result<ImplDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Impl, "'impl'")?;
        let (type_params, type_bounds) = self.type_params_full()?;
        let first = self.type_expr()?;
        let (trait_name, target) = if self.eat(&TokenKind::For) {
            let TypeExprKind::Named(tname, targs) = &first.kind else {
                return self.err("trait name in impl must be a named trait");
            };
            if !targs.is_empty() {
                return self.err("generic trait implementations are not supported yet");
            }
            (Some(tname.clone()), self.type_expr()?)
        } else {
            (None, first)
        };
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut methods = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            let method_pub = self.eat(&TokenKind::Pub);
            let is_async = self.eat(&TokenKind::Async);
            self.expect(&TokenKind::Fn, "'fn' in impl block")?;
            let mut m = self.fn_decl_after_keyword_pub(method_pub)?;
            m.is_async = is_async;
            methods.push(m);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(ImplDecl { is_pub, type_params, type_bounds, trait_name, target, methods, span })
    }

    fn struct_decl(&mut self, is_pub: bool) -> Result<StructDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Struct, "'struct'")?;
        let name = self.ident()?;
        let type_params = self.type_param_names()?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut fields = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            let fspan = self.span();
            let field_pub = self.eat(&TokenKind::Pub);
            let fname = self.ident()?;
            self.expect(&TokenKind::Colon, "':'")?;
            let ty = self.type_expr()?;
            fields.push(FieldDecl { name: fname, ty, is_pub: field_pub, span: fspan });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        let _ = self.eat(&TokenKind::Semi);
        Ok(StructDecl { name, is_pub, module_path: Vec::new(), type_params, fields, span })
    }

    fn enum_decl(&mut self, is_pub: bool) -> Result<EnumDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Enum, "'enum'")?;
        let name = self.ident()?;
        let type_params = self.type_param_names()?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut variants = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            let vspan = self.span();
            let vname = self.ident()?;
            let payload = if self.eat(&TokenKind::LParen) {
                let mut tys = Vec::new();
                while !self.at(&TokenKind::RParen) {
                    tys.push(self.type_expr()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen, "')'")?;
                VariantPayloadDecl::Tuple(tys)
            } else if self.eat(&TokenKind::LBrace) {
                let mut fields = Vec::new();
                while !self.at(&TokenKind::RBrace) {
                    let fspan = self.span();
                    let field_pub = self.eat(&TokenKind::Pub);
                    let fname = self.ident()?;
                    self.expect(&TokenKind::Colon, "':'")?;
                    let ty = self.type_expr()?;
                    fields.push(FieldDecl { name: fname, ty, is_pub: field_pub, span: fspan });
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBrace, "'}'")?;
                VariantPayloadDecl::Named(fields)
            } else {
                VariantPayloadDecl::Unit
            };
            variants.push(EnumVariantDecl { name: vname, payload, span: vspan });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        let _ = self.eat(&TokenKind::Semi);
        Ok(EnumDecl { name, is_pub, module_path: Vec::new(), type_params, variants, span })
    }

    fn const_decl(&mut self, is_pub: bool) -> Result<ConstDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Const, "'const'")?;
        let name = self.ident()?;
        self.expect(&TokenKind::Colon, "':'")?;
        let ty = self.type_expr()?;
        self.expect(&TokenKind::Eq, "'='")?;
        let value = self.expr()?;
        self.expect(&TokenKind::Semi, "';'")?;
        Ok(ConstDecl { name, is_pub, ty, value, span })
    }

    fn extern_decl(&mut self, is_pub: bool) -> Result<ExternFnDecl, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Extern, "'extern'")?;
        match self.bump().kind {
            TokenKind::Str(s) if s == "C" => {}
            _ => return Err(CompileError::new("only extern \"C\" is supported", span)),
        }
        self.expect(&TokenKind::Fn, "'fn'")?;
        let name = self.ident()?;
        let params = self.param_list()?;
        let ret = if self.eat(&TokenKind::Arrow) { Some(self.type_expr()?) } else { None };
        self.expect(&TokenKind::Semi, "';'")?;
        Ok(ExternFnDecl { name, is_pub, params, ret, span })
    }

    // ----------------------------------------------------------------- types

    fn type_expr(&mut self) -> Result<TypeExpr, CompileError> {
        let span = self.span();
        if self.at(&TokenKind::Fn) {
            self.bump();
            return self.fn_type_after_name(span);
        }
        if matches!(self.peek(), TokenKind::Ident(n) if matches!(n.as_str(), "Fn" | "FnMut" | "FnOnce"))
            && matches!(self.peek_at(1), TokenKind::LParen)
        {
            self.bump();
            return self.fn_type_after_name(span);
        }
        if self.eat(&TokenKind::Amp) {
            let mutable = self.eat(&TokenKind::Mut);
            let inner = self.type_expr()?;
            return Ok(TypeExpr { kind: TypeExprKind::Ref(mutable, Box::new(inner)), span });
        }
        if self.eat(&TokenKind::Star) {
            let mutable = self.eat(&TokenKind::Mut);
            let inner = self.type_expr()?;
            return Ok(TypeExpr { kind: TypeExprKind::Ptr(mutable, Box::new(inner)), span });
        }
        if self.eat(&TokenKind::LBracket) {
            let inner = self.type_expr()?;
            if self.eat(&TokenKind::Semi) {
                let len = self.expr()?;
                self.expect(&TokenKind::RBracket, "']'")?;
                return Ok(TypeExpr { kind: TypeExprKind::Array(Box::new(inner), Box::new(len)), span });
            }
            self.expect(&TokenKind::RBracket, "']'")?;
            return Ok(TypeExpr { kind: TypeExprKind::Slice(Box::new(inner)), span });
        }
        if self.eat(&TokenKind::LParen) {
            self.expect(&TokenKind::RParen, "')' for the unit type")?;
            return Ok(TypeExpr { kind: TypeExprKind::Named("unit".to_string(), vec![]), span });
        }
        if self.eat(&TokenKind::Bang) {
            return Ok(TypeExpr { kind: TypeExprKind::Named("never".to_string(), vec![]), span });
        }
        let name = self.ident()?;
        let mut args = Vec::new();
        if self.eat(&TokenKind::Lt) {
            loop {
                args.push(self.type_expr()?);
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::Gt) {
                        break;
                    }
                    continue;
                }
                break;
            }
            if !self.eat_gt() {
                return self.err("expected '>' after generic arguments");
            }
        }
        Ok(TypeExpr { kind: TypeExprKind::Named(name, args), span })
    }

    fn fn_type_after_name(&mut self, span: Span) -> Result<TypeExpr, CompileError> {
        self.expect(&TokenKind::LParen, "'(' after fn type")?;
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) {
            params.push(self.type_expr()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')' after fn type parameters")?;
        let ret = if self.eat(&TokenKind::Arrow) {
            self.type_expr()?
        } else {
            TypeExpr { kind: TypeExprKind::Named("unit".to_string(), vec![]), span }
        };
        Ok(TypeExpr { kind: TypeExprKind::Fn { params, ret: Box::new(ret) }, span })
    }

    fn eat_gt(&mut self) -> bool {
        if self.at(&TokenKind::Gt) {
            self.bump();
            return true;
        }
        // `>>` closes two nested generic lists. Consume one `>` and leave one.
        if matches!(self.peek(), TokenKind::Shr) {
            self.tokens[self.pos].kind = TokenKind::Gt;
            return true;
        }
        false
    }

    fn generic_arg_list_after_lt(&mut self) -> Result<Vec<TypeExpr>, CompileError> {
        let mut args = Vec::new();
        loop {
            args.push(self.type_expr()?);
            if self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::Gt) {
                    break;
                }
                continue;
            }
            break;
        }
        if !self.eat_gt() {
            return self.err("expected '>' after type arguments");
        }
        Ok(args)
    }

    fn type_args_turbofish(&mut self) -> Result<Vec<TypeExpr>, CompileError> {
        let mut args = Vec::new();
        if self.at(&TokenKind::ColonColon) && matches!(self.peek_at(1), TokenKind::Lt) {
            self.bump();
            self.bump();
            args = self.generic_arg_list_after_lt()?;
        }
        Ok(args)
    }

    // --------------------------------------------------------------- blocks

    fn block(&mut self) -> Result<Block, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.at(&TokenKind::RBrace) {
            if self.at(&TokenKind::Eof) {
                return self.err("unterminated block");
            }
            if self.at(&TokenKind::Let) {
                stmts.push(self.let_stmt()?);
                continue;
            }
            let expr = self.expr()?;
            if self.eat(&TokenKind::Semi) {
                stmts.push(Stmt { id: self.fresh_id(), kind: StmtKind::Expr(expr), span });
            } else if self.at(&TokenKind::RBrace) {
                tail = Some(Box::new(expr));
                break;
            } else if is_block_like(&expr) {
                stmts.push(Stmt { id: self.fresh_id(), kind: StmtKind::Expr(expr), span });
            } else {
                return self.err("expected ';' or '}' after expression");
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(Block { stmts, tail, span })
    }

    fn let_stmt(&mut self) -> Result<Stmt, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Let, "'let'")?;
        let mutable = self.eat(&TokenKind::Mut);
        let name = self.ident()?;
        let ty = if self.eat(&TokenKind::Colon) { Some(self.type_expr()?) } else { None };
        self.expect(&TokenKind::Eq, "'='")?;
        let init = self.expr()?;
        self.expect(&TokenKind::Semi, "';'")?;
        let id = self.fresh_id();
        Ok(Stmt { id, kind: StmtKind::Let { name, mutable, ty, init }, span })
    }

    // ----------------------------------------------------------- expressions

    fn expr(&mut self) -> Result<Expr, CompileError> {
        self.assign_expr()
    }

    fn expr_no_struct(&mut self) -> Result<Expr, CompileError> {
        let saved = self.no_struct_lit;
        self.no_struct_lit = true;
        let r = self.expr();
        self.no_struct_lit = saved;
        r
    }

    fn assign_expr(&mut self) -> Result<Expr, CompileError> {
        let lhs = self.binary_expr(1)?;
        let op = match self.peek() {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::AddAssign),
            TokenKind::MinusEq => Some(AssignOp::SubAssign),
            TokenKind::StarEq => Some(AssignOp::MulAssign),
            TokenKind::SlashEq => Some(AssignOp::DivAssign),
            TokenKind::PercentEq => Some(AssignOp::RemAssign),
            TokenKind::AmpEq => Some(AssignOp::BitAndAssign),
            TokenKind::PipeEq => Some(AssignOp::BitOrAssign),
            TokenKind::CaretEq => Some(AssignOp::BitXorAssign),
            TokenKind::ShlEq => Some(AssignOp::ShlAssign),
            TokenKind::ShrEq => Some(AssignOp::ShrAssign),
            _ => None,
        };
        if let Some(op) = op {
            let span = lhs.span;
            self.bump();
            let rhs = self.assign_expr()?;
            Ok(Expr::new(self.fresh_id(), ExprKind::Assign { op, lhs: Box::new(lhs), rhs: Box::new(rhs) }, span))
        } else {
            Ok(lhs)
        }
    }

    fn binary_prec(k: &TokenKind) -> Option<(u8, BinOp)> {
        Some(match k {
            TokenKind::OrOr => (1, BinOp::Or),
            TokenKind::AndAnd => (2, BinOp::And),
            TokenKind::Pipe => (3, BinOp::BitOr),
            TokenKind::Caret => (4, BinOp::BitXor),
            TokenKind::Amp => (5, BinOp::BitAnd),
            TokenKind::EqEq => (6, BinOp::Eq),
            TokenKind::Ne => (6, BinOp::Ne),
            TokenKind::Lt => (7, BinOp::Lt),
            TokenKind::Le => (7, BinOp::Le),
            TokenKind::Gt => (7, BinOp::Gt),
            TokenKind::Ge => (7, BinOp::Ge),
            TokenKind::Shl => (8, BinOp::Shl),
            TokenKind::Shr => (8, BinOp::Shr),
            TokenKind::Plus => (9, BinOp::Add),
            TokenKind::Minus => (9, BinOp::Sub),
            TokenKind::Star => (10, BinOp::Mul),
            TokenKind::Slash => (10, BinOp::Div),
            TokenKind::Percent => (10, BinOp::Rem),
            _ => return None,
        })
    }

    fn binary_expr(&mut self, min_prec: u8) -> Result<Expr, CompileError> {
        let mut lhs = self.cast_expr()?;
        loop {
            let Some((prec, op)) = Self::binary_prec(self.peek()) else { break };
            if prec < min_prec {
                break;
            }
            let span = lhs.span;
            self.bump();
            let rhs = self.binary_expr(prec + 1)?;
            lhs = Expr::new(
                self.fresh_id(),
                ExprKind::Binary { op, lhs: Box::new(lhs), rhs: Box::new(rhs) },
                span,
            );
        }
        Ok(lhs)
    }

    fn cast_expr(&mut self) -> Result<Expr, CompileError> {
        let mut expr = self.unary_expr()?;
        while self.eat(&TokenKind::As) {
            let span = expr.span;
            let ty = self.type_expr()?;
            expr = Expr::new(self.fresh_id(), ExprKind::Cast { expr: Box::new(expr), ty }, span);
        }
        Ok(expr)
    }

    fn unary_expr(&mut self) -> Result<Expr, CompileError> {
        let span = self.span();
        match self.peek() {
            TokenKind::Minus => {
                self.bump();
                let e = self.unary_expr()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::Unary { op: UnOp::Neg, expr: Box::new(e) }, span))
            }
            TokenKind::Bang => {
                self.bump();
                let e = self.unary_expr()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::Unary { op: UnOp::Not, expr: Box::new(e) }, span))
            }
            TokenKind::Amp => {
                self.bump();
                let op = if self.eat(&TokenKind::Mut) { UnOp::BorrowMut } else { UnOp::Borrow };
                let e = self.unary_expr()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::Unary { op, expr: Box::new(e) }, span))
            }
            TokenKind::Star => {
                self.err("raw pointer dereference is explicit: use ptr_read/ptr_write inside an unsafe block")
            }
            _ => self.postfix_expr(),
        }
    }

    fn postfix_expr(&mut self) -> Result<Expr, CompileError> {
        let mut expr = self.primary_expr()?;
        loop {
            if self.at(&TokenKind::LParen) {
                let span = expr.span;
                self.bump();
                let args = self.call_args_after_lparen()?;
                expr = Expr::new(self.fresh_id(), ExprKind::CallValue { callee: Box::new(expr), args }, span);
            } else if self.eat(&TokenKind::Dot) {
                let span = expr.span;
                if self.eat(&TokenKind::Await) {
                    // `.await` is postfix lowering to the task join builtin.
                    // Use the keyword-only internal name "await" so a local
                    // closure named `join` cannot capture `.await` resolution.
                    expr = Expr::new(
                        self.fresh_id(),
                        ExprKind::Call { name: "await".to_string(), type_args: Vec::new(), args: vec![expr] },
                        span,
                    );
                    continue;
                }
                let name = self.ident()?;
                let type_args = self.type_args_turbofish()?;
                if self.eat(&TokenKind::LParen) {
                    let args = self.call_args_after_lparen()?;
                    if matches!(&expr.kind, ExprKind::Var(s) if s == "gpu") {
                        expr = Expr::new(self.fresh_id(), ExprKind::GpuCall { name, type_args, args }, span);
                    } else if matches!(&expr.kind, ExprKind::Var(s) if s == "sched") {
                        expr = Expr::new(self.fresh_id(), ExprKind::SchedCall { name, type_args, args }, span);
                    } else {
                        expr = Expr::new(
                            self.fresh_id(),
                            ExprKind::MethodCall { receiver: Box::new(expr), name, type_args, args },
                            span,
                        );
                    }
                } else if !type_args.is_empty() {
                    return self.err("expected '(' after method type arguments");
                } else if matches!(&expr.kind, ExprKind::Var(s) if s == "gpu") {
                    return self.err(format!("gpu.{name} must be called"));
                } else if matches!(&expr.kind, ExprKind::Var(s) if s == "sched") {
                    return self.err(format!("sched.{name} must be called"));
                } else {
                    expr = Expr::new(self.fresh_id(), ExprKind::Field { base: Box::new(expr), name }, span);
                }
            } else if self.eat(&TokenKind::Question) {
                let span = expr.span;
                expr = Expr::new(self.fresh_id(), ExprKind::Try(Box::new(expr)), span);
            } else if self.at(&TokenKind::LBracket) {
                let span = expr.span;
                self.bump();
                let index = self.expr()?;
                self.expect(&TokenKind::RBracket, "']'")?;
                expr = Expr::new(self.fresh_id(), ExprKind::Index { base: Box::new(expr), index: Box::new(index) }, span);
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn call_args_after_lparen(&mut self) -> Result<Vec<Expr>, CompileError> {
        let mut args = Vec::new();
        while !self.at(&TokenKind::RParen) {
            args.push(self.expr()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(args)
    }

    fn primary_expr(&mut self) -> Result<Expr, CompileError> {
        let span = self.span();
        match self.peek().clone() {
            TokenKind::Int(v, suffix) => {
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Int(v, suffix), span))
            }
            TokenKind::Float(v, suffix) => {
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Float(v, suffix), span))
            }
            TokenKind::True => {
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Bool(true), span))
            }
            TokenKind::Gpu => {
                // `gpu` is a keyword only as a builtin namespace receiver;
                // postfix_expr turns `gpu.name(...)` into ExprKind::GpuCall.
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Var("gpu".to_string()), span))
            }
            TokenKind::False => {
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Bool(false), span))
            }
            TokenKind::Str(s) => {
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Str(s), span))
            }
            TokenKind::Ident(name) => {
                if name == "move" && matches!(self.peek_at(1), TokenKind::Pipe | TokenKind::OrOr) {
                    self.bump();
                    return self.closure_expr(true, span);
                }
                self.bump();
                let mut segments = vec![name];
                let mut type_args = Vec::new();
                while self.at(&TokenKind::ColonColon) {
                    if matches!(self.peek_at(1), TokenKind::Lt) {
                        self.bump();
                        self.bump();
                        let ta = self.generic_arg_list_after_lt()?;
                        if !type_args.is_empty() {
                            return self.err("duplicate generic argument lists in path");
                        }
                        type_args = ta;
                    } else if matches!(self.peek_at(1), TokenKind::Ident(_)) {
                        self.bump();
                        let seg = self.ident()?;
                        segments.push(seg);
                    } else {
                        break;
                    }
                }
                if segments.len() > 1 {
                    let variant = segments.pop().unwrap();
                    let enum_name = segments.join("::");
                    return self.enum_variant_expr(enum_name, type_args, variant, span);
                }
                let name = segments.pop().unwrap();
                if self.at(&TokenKind::LParen) {
                    self.bump();
                    let args = self.call_args_after_lparen()?;
                    Ok(Expr::new(self.fresh_id(), ExprKind::Call { name, type_args, args }, span))
                } else if self.at(&TokenKind::LBrace) && !self.no_struct_lit {
                    self.bump();
                    let mut fields = Vec::new();
                    while !self.at(&TokenKind::RBrace) {
                        let fname = self.ident()?;
                        self.expect(&TokenKind::Colon, "':'")?;
                        let value = self.expr()?;
                        fields.push((fname, value));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RBrace, "'}'")?;
                    Ok(Expr::new(self.fresh_id(), ExprKind::StructLit { name, type_args, fields }, span))
                } else if !type_args.is_empty() {
                    self.err("generic arguments must be followed by a call or struct literal")
                } else {
                    Ok(Expr::new(self.fresh_id(), ExprKind::Var(name), span))
                }
            }
            TokenKind::LParen => {
                self.bump();
                if self.eat(&TokenKind::RParen) {
                    let b = Block { stmts: Vec::new(), tail: None, span };
                    return Ok(Expr::new(self.fresh_id(), ExprKind::Block(b), span));
                }
                let e = self.expr()?;
                self.expect(&TokenKind::RParen, "')'")?;
                Ok(e)
            }
            TokenKind::LBracket => {
                self.bump();
                if self.eat(&TokenKind::RBracket) {
                    return Ok(Expr::new(self.fresh_id(), ExprKind::ArrayLit(vec![]), span));
                }
                let first = self.expr()?;
                if self.eat(&TokenKind::Semi) {
                    let count = self.expr()?;
                    self.expect(&TokenKind::RBracket, "']'")?;
                    return Ok(Expr::new(
                        self.fresh_id(),
                        ExprKind::ArrayRepeat(Box::new(first), Box::new(count)),
                        span,
                    ));
                }
                let mut elems = vec![first];
                while self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RBracket) {
                        break;
                    }
                    elems.push(self.expr()?);
                }
                self.expect(&TokenKind::RBracket, "']'")?;
                Ok(Expr::new(self.fresh_id(), ExprKind::ArrayLit(elems), span))
            }
            TokenKind::LBrace => {
                let b = self.block()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::Block(b), span))
            }
            TokenKind::If => self.if_expr(),
            TokenKind::Match => self.match_expr(),
            TokenKind::While => {
                self.bump();
                let cond = self.expr_no_struct()?;
                let body = self.block()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::While { cond: Box::new(cond), body }, span))
            }
            TokenKind::For => {
                self.bump();
                let var = self.ident()?;
                self.expect(&TokenKind::In, "'in'")?;
                let start = self.expr_no_struct()?;
                self.expect(&TokenKind::DotDot, "'..'")?;
                let end = self.expr_no_struct()?;
                let body = self.block()?;
                Ok(Expr::new(
                    self.fresh_id(),
                    ExprKind::For { var, start: Box::new(start), end: Box::new(end), body },
                    span,
                ))
            }
            TokenKind::Loop => {
                self.bump();
                let body = self.block()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::Loop { body }, span))
            }
            TokenKind::Unsafe => {
                self.bump();
                let b = self.block()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::Unsafe(b), span))
            }
            TokenKind::Return => {
                self.bump();
                let value = if self.at(&TokenKind::Semi) || self.at(&TokenKind::RBrace) {
                    None
                } else {
                    Some(Box::new(self.expr()?))
                };
                Ok(Expr::new(self.fresh_id(), ExprKind::Return(value), span))
            }
            TokenKind::Break => {
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Break, span))
            }
            TokenKind::Continue => {
                self.bump();
                Ok(Expr::new(self.fresh_id(), ExprKind::Continue, span))
            }
            TokenKind::Spawn => {
                self.bump();
                let e = self.unary_expr()?;
                Ok(Expr::new(self.fresh_id(), ExprKind::Spawn(Box::new(e)), span))
            }
            TokenKind::Async => self.err("async blocks are not supported yet; define an async fn instead"),
            TokenKind::Pipe | TokenKind::OrOr => self.closure_expr(false, span),
            other => self.err(format!("expected expression, found {other:?}")),
        }
    }

    fn closure_expr(&mut self, is_move: bool, span: Span) -> Result<Expr, CompileError> {
        let mut params = Vec::new();
        if self.eat(&TokenKind::OrOr) {
            // Empty parameter list.
        } else {
            self.expect(&TokenKind::Pipe, "'|'")?;
            while !self.at(&TokenKind::Pipe) {
                let pspan = self.span();
                let name = self.ident()?;
                let ty = if self.eat(&TokenKind::Colon) { Some(self.type_expr()?) } else { None };
                params.push(ClosureParam { name, ty, span: pspan });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::Pipe, "'|' after closure parameters")?;
        }
        let ret = if self.eat(&TokenKind::Arrow) { Some(self.type_expr()?) } else { None };
        let body = if self.at(&TokenKind::LBrace) {
            self.block()?
        } else {
            let bspan = self.span();
            let tail = self.expr()?;
            Block { stmts: Vec::new(), tail: Some(Box::new(tail)), span: bspan }
        };
        Ok(Expr::new(
            self.fresh_id(),
            ExprKind::Closure { is_move, params, ret, body },
            span,
        ))
    }

    fn enum_variant_expr(&mut self, enum_name: String, mut type_args: Vec<TypeExpr>, variant: String, span: Span) -> Result<Expr, CompileError> {
        if self.at(&TokenKind::ColonColon) && matches!(self.peek_at(1), TokenKind::Lt) {
            self.bump();
            self.bump();
            let trailing = self.generic_arg_list_after_lt()?;
            if !type_args.is_empty() {
                return self.err("duplicate generic argument lists in path");
            }
            type_args = trailing;
        }
        if self.at(&TokenKind::LParen) {
            self.bump();
            let args = self.call_args_after_lparen()?;
            Ok(Expr::new(
                self.fresh_id(),
                ExprKind::EnumTupleLit { enum_name, type_args, variant, args },
                span,
            ))
        } else if self.at(&TokenKind::LBrace) && !self.no_struct_lit {
            self.bump();
            let mut fields = Vec::new();
            while !self.at(&TokenKind::RBrace) {
                let fname = self.ident()?;
                self.expect(&TokenKind::Colon, "':'")?;
                let value = self.expr()?;
                fields.push((fname, value));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBrace, "'}'")?;
            Ok(Expr::new(
                self.fresh_id(),
                ExprKind::EnumNamedLit { enum_name, type_args, variant, fields },
                span,
            ))
        } else {
            Ok(Expr::new(
                self.fresh_id(),
                ExprKind::EnumPath { enum_name, type_args, variant },
                span,
            ))
        }
    }

    fn match_expr(&mut self) -> Result<Expr, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::Match, "'match'")?;
        let scrutinee = self.expr_no_struct()?;
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut arms = Vec::new();
        while !self.at(&TokenKind::RBrace) {
            let aspan = self.span();
            let pattern = self.pattern()?;
            let guard = if self.eat(&TokenKind::If) { Some(self.expr_no_struct()?) } else { None };
            self.expect(&TokenKind::FatArrow, "'=>' after match pattern")?;
            let body = self.expr()?;
            arms.push(MatchArm { pattern, guard, body, span: aspan });
            if !self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::RBrace) {
                    break;
                }
                if !arms.last().map(|a| is_block_like(&a.body)).unwrap_or(false) {
                    return self.err("expected ',' or '}' after match arm");
                }
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(Expr::new(self.fresh_id(), ExprKind::Match { scrutinee: Box::new(scrutinee), arms }, span))
    }

    fn pattern(&mut self) -> Result<Pattern, CompileError> {
        let span = self.span();
        match self.peek().clone() {
            TokenKind::LParen => {
                self.bump();
                if self.eat(&TokenKind::RParen) {
                    return Ok(Pattern::Unit { span });
                }
                let p = self.pattern()?;
                self.expect(&TokenKind::RParen, "')' after grouped pattern")?;
                Ok(p)
            }
            TokenKind::True => {
                self.bump();
                Ok(Pattern::Bool { value: true, span })
            }
            TokenKind::False => {
                self.bump();
                Ok(Pattern::Bool { value: false, span })
            }
            TokenKind::Int(v, _) => {
                self.bump();
                Ok(Pattern::Int { value: v, span })
            }
            TokenKind::Minus => {
                self.bump();
                match self.peek().clone() {
                    TokenKind::Int(v, _) => {
                        self.bump();
                        Ok(Pattern::Int { value: -v, span })
                    }
                    _ => self.err("expected integer literal after '-' in pattern"),
                }
            }
            TokenKind::Ident(name) => {
                self.bump();
                if name == "_" {
                    return Ok(Pattern::Wildcard { span });
                }
                let mut segments = vec![name];
                let mut type_args = Vec::new();
                while self.at(&TokenKind::ColonColon) {
                    if matches!(self.peek_at(1), TokenKind::Lt) {
                        self.bump();
                        self.bump();
                        let args = self.generic_arg_list_after_lt()?;
                        if !type_args.is_empty() {
                            return self.err("duplicate generic argument lists in pattern path");
                        }
                        type_args = args;
                    } else if matches!(self.peek_at(1), TokenKind::Ident(_)) {
                        self.bump();
                        let seg = self.ident()?;
                        segments.push(seg);
                    } else {
                        break;
                    }
                }
                if segments.len() > 1 {
                    let variant = segments.pop().unwrap();
                    let enum_name = segments.join("::");
                    let fields = if self.eat(&TokenKind::LParen) {
                        let mut pats = Vec::new();
                        while !self.at(&TokenKind::RParen) {
                            pats.push(self.pattern()?);
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                        self.expect(&TokenKind::RParen, "')'")?;
                        PatternFields::Tuple(pats)
                    } else if self.eat(&TokenKind::LBrace) {
                        let mut fields = Vec::new();
                        while !self.at(&TokenKind::RBrace) {
                            let fname = self.ident()?;
                            let pat = if self.eat(&TokenKind::Colon) {
                                self.pattern()?
                            } else {
                                Pattern::Binding { name: fname.clone(), span: self.span() }
                            };
                            fields.push((fname, pat));
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                        self.expect(&TokenKind::RBrace, "'}'")?;
                        PatternFields::Named(fields)
                    } else {
                        PatternFields::Unit
                    };
                    return Ok(Pattern::Path {
                        enum_name: Some(enum_name),
                        type_args,
                        variant,
                        fields,
                        span,
                    });
                }
                Ok(Pattern::Binding { name: segments.pop().unwrap(), span })
            }
            other => self.err(format!("expected pattern, found {other:?}")),
        }
    }

    fn if_expr(&mut self) -> Result<Expr, CompileError> {
        let span = self.span();
        self.expect(&TokenKind::If, "'if'")?;
        let cond = self.expr_no_struct()?;
        let then_block = self.block()?;
        let else_branch = if self.eat(&TokenKind::Else) {
            if self.at(&TokenKind::If) {
                Some(Box::new(self.if_expr()?))
            } else {
                let bspan = self.span();
                let b = self.block()?;
                Some(Box::new(Expr::new(self.fresh_id(), ExprKind::Block(b), bspan)))
            }
        } else {
            None
        };
        Ok(Expr::new(
            self.fresh_id(),
            ExprKind::If { cond: Box::new(cond), then_block, else_branch },
            span,
        ))
    }
}

fn is_block_like(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::Block(_)
            | ExprKind::If { .. }
            | ExprKind::While { .. }
            | ExprKind::For { .. }
            | ExprKind::Loop { .. }
            | ExprKind::Unsafe(_)
            | ExprKind::Match { .. }
    )
}
