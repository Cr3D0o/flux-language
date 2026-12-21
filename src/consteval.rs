use std::collections::HashMap;

use crate::ast::*;
use crate::diag::{CompileError, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum ConstVal {
    Unit,
    Int(i128),
    Float(f64),
    Bool(bool),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CacheVal {
    Unit,
    Int(i128),
    Float(u64),
    Bool(bool),
}

impl CacheVal {
    fn from_val(v: &ConstVal) -> Self {
        match v {
            ConstVal::Unit => CacheVal::Unit,
            ConstVal::Int(i) => CacheVal::Int(*i),
            ConstVal::Float(f) => CacheVal::Float(f.to_bits()),
            ConstVal::Bool(b) => CacheVal::Bool(*b),
        }
    }
}

// Comptime functions are pure over their arguments and the constant table, so a
// per-evaluation memo table removes repeated recursive work (for example the
// overlapping subtrees of fib(n)) without changing results.
type ComptimeCache = HashMap<(String, Vec<CacheVal>), ConstVal>;

#[derive(Clone, Debug)]
enum Flow {
    Value(ConstVal),
    Return(ConstVal),
    Break,
    Continue,
}

type ConstScopes = Vec<HashMap<String, ConstVal>>;

const STEP_LIMIT: u64 = 4_000_000;
const DEPTH_LIMIT: u32 = 256;

fn lookup(scopes: &ConstScopes, name: &str) -> Option<ConstVal> {
    for scope in scopes.iter().rev() {
        if let Some(v) = scope.get(name) {
            return Some(v.clone());
        }
    }
    None
}

fn assign(scopes: &mut ConstScopes, name: &str, value: ConstVal) -> Option<ConstVal> {
    for scope in scopes.iter_mut().rev() {
        if scope.contains_key(name) {
            let out = value.clone();
            scope.insert(name.to_string(), value);
            return Some(out);
        }
    }
    None
}

fn tick(fuel: &mut u64, span: Span) -> Result<(), CompileError> {
    if *fuel == 0 {
        return Err(CompileError::new(
            "compile-time evaluation step limit exceeded",
            span,
        ));
    }
    *fuel -= 1;
    Ok(())
}

fn as_int(v: &ConstVal, span: Span) -> Result<i128, CompileError> {
    match v {
        ConstVal::Int(i) => Ok(*i),
        _ => Err(CompileError::new("expected an integer in compile-time expression", span)),
    }
}

fn as_bool(v: &ConstVal, span: Span) -> Result<bool, CompileError> {
    match v {
        ConstVal::Bool(b) => Ok(*b),
        _ => Err(CompileError::new("expected a boolean in compile-time expression", span)),
    }
}

fn as_float(v: &ConstVal, span: Span) -> Result<f64, CompileError> {
    match v {
        ConstVal::Float(f) => Ok(*f),
        _ => Err(CompileError::new("expected a float in compile-time expression", span)),
    }
}

fn fold_binary(op: BinOp, a: ConstVal, b: ConstVal, span: Span) -> Result<ConstVal, CompileError> {
    Ok(match (op, a, b) {
        (BinOp::And, ConstVal::Bool(x), ConstVal::Bool(y)) => ConstVal::Bool(x && y),
        (BinOp::Or, ConstVal::Bool(x), ConstVal::Bool(y)) => ConstVal::Bool(x || y),
        (BinOp::Add, ConstVal::Int(x), ConstVal::Int(y)) => {
            ConstVal::Int(x.checked_add(y).ok_or_else(|| CompileError::new("integer overflow in compile-time expression", span))?)
        }
        (BinOp::Sub, ConstVal::Int(x), ConstVal::Int(y)) => {
            ConstVal::Int(x.checked_sub(y).ok_or_else(|| CompileError::new("integer overflow in compile-time expression", span))?)
        }
        (BinOp::Mul, ConstVal::Int(x), ConstVal::Int(y)) => {
            ConstVal::Int(x.checked_mul(y).ok_or_else(|| CompileError::new("integer overflow in compile-time expression", span))?)
        }
        (BinOp::Div, ConstVal::Int(x), ConstVal::Int(y)) => {
            if y == 0 {
                return Err(CompileError::new("division by zero in compile-time expression", span));
            }
            ConstVal::Int(x.checked_div(y).ok_or_else(|| CompileError::new("integer overflow in compile-time expression", span))?)
        }
        (BinOp::Rem, ConstVal::Int(x), ConstVal::Int(y)) => {
            if y == 0 {
                return Err(CompileError::new("remainder by zero in compile-time expression", span));
            }
            ConstVal::Int(x.checked_rem(y).ok_or_else(|| CompileError::new("integer overflow in compile-time expression", span))?)
        }
        (BinOp::BitAnd, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Int(x & y),
        (BinOp::BitOr, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Int(x | y),
        (BinOp::BitXor, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Int(x ^ y),
        (BinOp::Shl, ConstVal::Int(x), ConstVal::Int(y)) => {
            if !(0..128).contains(&y) {
                return Err(CompileError::new("shift amount out of range", span));
            }
            ConstVal::Int(x.wrapping_shl(y as u32))
        }
        (BinOp::Shr, ConstVal::Int(x), ConstVal::Int(y)) => {
            if !(0..128).contains(&y) {
                return Err(CompileError::new("shift amount out of range", span));
            }
            ConstVal::Int(x.wrapping_shr(y as u32))
        }
        (BinOp::Add, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Float(x + y),
        (BinOp::Sub, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Float(x - y),
        (BinOp::Mul, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Float(x * y),
        (BinOp::Div, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Float(x / y),
        (BinOp::Eq, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Bool(x == y),
        (BinOp::Ne, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Bool(x != y),
        (BinOp::Lt, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Bool(x < y),
        (BinOp::Le, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Bool(x <= y),
        (BinOp::Gt, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Bool(x > y),
        (BinOp::Ge, ConstVal::Int(x), ConstVal::Int(y)) => ConstVal::Bool(x >= y),
        (BinOp::Eq, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Bool(x == y),
        (BinOp::Ne, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Bool(x != y),
        (BinOp::Lt, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Bool(x < y),
        (BinOp::Le, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Bool(x <= y),
        (BinOp::Gt, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Bool(x > y),
        (BinOp::Ge, ConstVal::Float(x), ConstVal::Float(y)) => ConstVal::Bool(x >= y),
        (BinOp::Eq, ConstVal::Bool(x), ConstVal::Bool(y)) => ConstVal::Bool(x == y),
        (BinOp::Ne, ConstVal::Bool(x), ConstVal::Bool(y)) => ConstVal::Bool(x != y),
        _ => return Err(CompileError::new("unsupported operand types in compile-time expression", span)),
    })
}

fn const_cast_op(v: ConstVal, target: &str, span: Span) -> Result<ConstVal, CompileError> {
    Ok(match target {
        "i32" | "i64" => ConstVal::Int(match v {
            ConstVal::Int(x) => {
                let bits = if target == "i32" { 32 } else { 64 };
                let mask = if bits == 32 { 0xffff_ffffu128 } else { 0xffff_ffff_ffff_ffffu128 };
                let mut y = (x as i128 as u128) & mask;
                if y & (1u128 << (bits - 1)) != 0 {
                    y |= !mask;
                }
                y as i128 as i64 as i128
            }
            ConstVal::Bool(b) => if b { 1 } else { 0 },
            _ => return Err(CompileError::new("invalid compile-time cast", span)),
        }),
        "u64" | "usize" => ConstVal::Int(match v {
            ConstVal::Int(x) => (x as u64 as u128) as i128,
            ConstVal::Bool(b) => if b { 1 } else { 0 },
            _ => return Err(CompileError::new("invalid compile-time cast", span)),
        }),
        "f32" | "f64" => ConstVal::Float(match v {
            ConstVal::Float(f) => f,
            ConstVal::Int(i) => i as f64,
            _ => return Err(CompileError::new("invalid compile-time cast", span)),
        }),
        "bool" => ConstVal::Bool(match v {
            ConstVal::Bool(b) => b,
            ConstVal::Int(i) => i != 0,
            _ => return Err(CompileError::new("invalid compile-time cast", span)),
        }),
        _ => return Err(CompileError::new("unsupported compile-time cast target", span)),
    })
}

fn eval_binary(op: BinOp, lhs: &Expr, rhs: &Expr, scopes: &mut ConstScopes, consts: &HashMap<String, ConstVal>, fns: &HashMap<String, FnDecl>, cache: &mut ComptimeCache, fuel: &mut u64, depth: u32) -> Result<Flow, CompileError> {
    if op == BinOp::And || op == BinOp::Or {
        let lv = eval_expr(lhs, scopes, consts, fns, cache, fuel, depth)?;
        let lb = match lv {
            Flow::Value(v) => as_bool(&v, lhs.span)?,
            Flow::Return(v) => return Ok(Flow::Return(v)),
            Flow::Break => return Ok(Flow::Break),
            Flow::Continue => return Ok(Flow::Continue),
        };
        if op == BinOp::And && !lb {
            return Ok(Flow::Value(ConstVal::Bool(false)));
        }
        if op == BinOp::Or && lb {
            return Ok(Flow::Value(ConstVal::Bool(true)));
        }
        let rv = eval_expr(rhs, scopes, consts, fns, cache, fuel, depth)?;
        let rb = match rv {
            Flow::Value(v) => as_bool(&v, rhs.span)?,
            Flow::Return(v) => return Ok(Flow::Return(v)),
            Flow::Break => return Ok(Flow::Break),
            Flow::Continue => return Ok(Flow::Continue),
        };
        return Ok(Flow::Value(ConstVal::Bool(rb)));
    }
    let a = match eval_expr(lhs, scopes, consts, fns, cache, fuel, depth)? {
        Flow::Value(v) => v,
        other => return Ok(other),
    };
    let b = match eval_expr(rhs, scopes, consts, fns, cache, fuel, depth)? {
        Flow::Value(v) => v,
        other => return Ok(other),
    };
    Ok(Flow::Value(fold_binary(op, a, b, lhs.span)?))
}

fn eval_block(block: &Block, scopes: &mut ConstScopes, consts: &HashMap<String, ConstVal>, fns: &HashMap<String, FnDecl>, cache: &mut ComptimeCache, fuel: &mut u64, depth: u32) -> Result<Flow, CompileError> {
    scopes.push(HashMap::new());
    let mut result = Flow::Value(ConstVal::Unit);
    for stmt in &block.stmts {
        tick(fuel, stmt.span)?;
        match &stmt.kind {
            StmtKind::Let { name, init, .. } => {
                let v = eval_expr(init, scopes, consts, fns, cache, fuel, depth)?;
                match v {
                    Flow::Value(val) => {
                        scopes.last_mut().unwrap().insert(name.clone(), val);
                    }
                    Flow::Return(v) => {
                        result = Flow::Return(v);
                        scopes.pop();
                        return Ok(result);
                    }
                    Flow::Break => {
                        scopes.pop();
                        return Ok(Flow::Break);
                    }
                    Flow::Continue => {
                        scopes.pop();
                        return Ok(Flow::Continue);
                    }
                }
            }
            StmtKind::Expr(e) => match eval_expr(e, scopes, consts, fns, cache, fuel, depth)? {
                Flow::Value(_) => {}
                other => {
                    result = other;
                    scopes.pop();
                    return Ok(result);
                }
            },
        }
    }
    if let Some(tail) = &block.tail {
        result = eval_expr(tail, scopes, consts, fns, cache, fuel, depth)?;
    }
    scopes.pop();
    Ok(result)
}

fn eval_call(call: &Expr, name: &str, args: &[Expr], scopes: &mut ConstScopes, consts: &HashMap<String, ConstVal>, fns: &HashMap<String, FnDecl>, cache: &mut ComptimeCache, fuel: &mut u64, depth: u32, span: Span) -> Result<Flow, CompileError> {
    let f = fns
        .get(name)
        .ok_or_else(|| CompileError::new(format!("'{name}' is not a comptime function"), span))?;
    if f.type_params.len() > 0 {
        return Err(CompileError::new("generic comptime functions are not supported yet", span));
    }
    if args.len() != f.params.len() {
        return Err(CompileError::new(
            format!("comptime function '{name}' expects {} arguments, got {}", f.params.len(), args.len()),
            span,
        ));
    }
    if depth >= DEPTH_LIMIT {
        return Err(CompileError::new("comptime recursion limit exceeded", span));
    }
    let mut vals = Vec::new();
    for a in args {
        match eval_expr(a, scopes, consts, fns, cache, fuel, depth)? {
            Flow::Value(v) => vals.push(v),
            other => return Ok(other),
        }
    }
    let key = (f.name.clone(), vals.iter().map(CacheVal::from_val).collect::<Vec<_>>());
    if let Some(v) = cache.get(&key) {
        return Ok(Flow::Value(v.clone()));
    }
    let mut local: ConstScopes = vec![HashMap::new()];
    for (p, v) in f.params.iter().zip(vals.into_iter()) {
        local[0].insert(p.name.clone(), v);
    }
    let body_res = eval_block(&f.body, &mut local, consts, fns, cache, fuel, depth + 1)?;
    let _ = call;
    let value = match body_res {
        Flow::Value(v) | Flow::Return(v) => v,
        Flow::Break => return Err(CompileError::new("'break' outside a loop in comptime function", span)),
        Flow::Continue => return Err(CompileError::new("'continue' outside a loop in comptime function", span)),
    };
    cache.insert(key, value.clone());
    Ok(Flow::Value(value))
}

fn eval_expr(expr: &Expr, scopes: &mut ConstScopes, consts: &HashMap<String, ConstVal>, fns: &HashMap<String, FnDecl>, cache: &mut ComptimeCache, fuel: &mut u64, depth: u32) -> Result<Flow, CompileError> {
    tick(fuel, expr.span)?;
    let span = expr.span;
    let val = match &expr.kind {
        ExprKind::Int(v, suffix) => {
            if let Some(s) = suffix {
                match s.as_str() {
                    "i32" => {
                        if *v < i32::MIN as i128 || *v > i32::MAX as i128 {
                            return Err(CompileError::new("integer literal out of range for i32", span));
                        }
                    }
                    "u64" | "usize" => {
                        if *v < 0 || *v > u64::MAX as i128 {
                            return Err(CompileError::new("integer literal out of range", span));
                        }
                    }
                    _ => {}
                }
            }
            Flow::Value(ConstVal::Int(*v))
        }
        ExprKind::Float(v, _) => Flow::Value(ConstVal::Float(*v)),
        ExprKind::Bool(b) => Flow::Value(ConstVal::Bool(*b)),
        ExprKind::Var(name) => {
            if let Some(v) = lookup(scopes, name) {
                Flow::Value(v)
            } else if let Some(v) = consts.get(name) {
                Flow::Value(v.clone())
            } else {
                return Err(CompileError::new(format!("unknown compile-time name '{name}'"), span));
            }
        }
        ExprKind::Unary { op, expr: inner } => {
            let v = match eval_expr(inner, scopes, consts, fns, cache, fuel, depth)? {
                Flow::Value(v) => v,
                other => return Ok(other),
            };
            match op {
                UnOp::Neg => match v {
                    ConstVal::Int(i) => Flow::Value(ConstVal::Int(i.checked_neg().ok_or_else(|| CompileError::new("integer overflow", span))?)),
                    ConstVal::Float(f) => Flow::Value(ConstVal::Float(-f)),
                    _ => return Err(CompileError::new("cannot negate this value at compile time", span)),
                },
                UnOp::Not => match v {
                    ConstVal::Bool(b) => Flow::Value(ConstVal::Bool(!b)),
                    ConstVal::Int(i) => Flow::Value(ConstVal::Int(!i)),
                    _ => return Err(CompileError::new("cannot apply '!' to this value at compile time", span)),
                },
                _ => return Err(CompileError::new("borrowing is not allowed in compile-time expressions", span)),
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            return eval_binary(*op, lhs, rhs, scopes, consts, fns, cache, fuel, depth);
        }
        ExprKind::Assign { op, lhs, rhs } => {
            let name = match &lhs.kind {
                ExprKind::Var(n) => n.clone(),
                _ => return Err(CompileError::new("only local variables can be assigned in compile-time expressions", span)),
            };
            let rv = match eval_expr(rhs, scopes, consts, fns, cache, fuel, depth)? {
                Flow::Value(v) => v,
                other => return Ok(other),
            };
            let newv = if *op == AssignOp::Assign {
                rv
            } else {
                let old = lookup(scopes, &name).ok_or_else(|| CompileError::new(format!("unknown compile-time variable '{name}'"), span))?;
                let bop = match op {
                    AssignOp::AddAssign => BinOp::Add,
                    AssignOp::SubAssign => BinOp::Sub,
                    AssignOp::MulAssign => BinOp::Mul,
                    AssignOp::DivAssign => BinOp::Div,
                    AssignOp::RemAssign => BinOp::Rem,
                    AssignOp::BitAndAssign => BinOp::BitAnd,
                    AssignOp::BitOrAssign => BinOp::BitOr,
                    AssignOp::BitXorAssign => BinOp::BitXor,
                    AssignOp::ShlAssign => BinOp::Shl,
                    AssignOp::ShrAssign => BinOp::Shr,
                    AssignOp::Assign => unreachable!(),
                };
                fold_binary(bop, old, rv, span)?
            };
            if assign(scopes, &name, newv).is_none() {
                return Err(CompileError::new(format!("unknown compile-time variable '{name}'"), span));
            }
            Flow::Value(ConstVal::Unit)
        }
        ExprKind::Cast { expr: inner, ty } => {
            let v = match eval_expr(inner, scopes, consts, fns, cache, fuel, depth)? {
                Flow::Value(v) => v,
                other => return Ok(other),
            };
            let target = match &ty.kind {
                TypeExprKind::Named(n, a) if a.is_empty() => n.as_str(),
                _ => return Err(CompileError::new("unsupported cast in compile-time expression", span)),
            };
            Flow::Value(const_cast_op(v, target, span)?)
        }
        ExprKind::Call { name, args, .. } => {
            return eval_call(expr, name, args, scopes, consts, fns, cache, fuel, depth, span);
        }
        ExprKind::Block(b) => {
            return eval_block(b, scopes, consts, fns, cache, fuel, depth);
        }
        ExprKind::If { cond, then_block, else_branch } => {
            let c = match eval_expr(cond, scopes, consts, fns, cache, fuel, depth)? {
                Flow::Value(v) => as_bool(&v, cond.span)?,
                other => return Ok(other),
            };
            if c {
                return eval_block(then_block, scopes, consts, fns, cache, fuel, depth);
            } else if let Some(eb) = else_branch {
                return eval_expr(eb, scopes, consts, fns, cache, fuel, depth);
            } else {
                Flow::Value(ConstVal::Unit)
            }
        }
        ExprKind::While { cond, body } => {
            loop {
                tick(fuel, span)?;
                let c = match eval_expr(cond, scopes, consts, fns, cache, fuel, depth)? {
                    Flow::Value(v) => as_bool(&v, cond.span)?,
                    Flow::Return(v) => return Ok(Flow::Return(v)),
                    Flow::Break => break,
                    Flow::Continue => continue,
                };
                if !c {
                    break;
                }
                match eval_block(body, scopes, consts, fns, cache, fuel, depth)? {
                    Flow::Value(_) => {}
                    Flow::Return(v) => return Ok(Flow::Return(v)),
                    Flow::Break => break,
                    Flow::Continue => continue,
                }
            }
            Flow::Value(ConstVal::Unit)
        }
        ExprKind::For { var, start, end, body } => {
            let s = match eval_expr(start, scopes, consts, fns, cache, fuel, depth)? {
                Flow::Value(v) => as_int(&v, start.span)?,
                other => return Ok(other),
            };
            let e = match eval_expr(end, scopes, consts, fns, cache, fuel, depth)? {
                Flow::Value(v) => as_int(&v, end.span)?,
                other => return Ok(other),
            };
            let mut i = s;
            while i < e {
                tick(fuel, span)?;
                scopes.push(HashMap::new());
                scopes.last_mut().unwrap().insert(var.clone(), ConstVal::Int(i));
                let r = eval_block(body, scopes, consts, fns, cache, fuel, depth)?;
                scopes.pop();
                match r {
                    Flow::Value(_) => {}
                    Flow::Return(v) => return Ok(Flow::Return(v)),
                    Flow::Break => break,
                    Flow::Continue => {}
                }
                i += 1;
            }
            Flow::Value(ConstVal::Unit)
        }
        ExprKind::Loop { body } => {
            loop {
                tick(fuel, span)?;
                match eval_block(body, scopes, consts, fns, cache, fuel, depth)? {
                    Flow::Value(_) => {}
                    Flow::Return(v) => return Ok(Flow::Return(v)),
                    Flow::Break => break,
                    Flow::Continue => continue,
                }
            }
            Flow::Value(ConstVal::Unit)
        }
        ExprKind::Return(v) => {
            let rv = if let Some(e) = v {
                match eval_expr(e, scopes, consts, fns, cache, fuel, depth)? {
                    Flow::Value(v) => v,
                    other => return Ok(other),
                }
            } else {
                ConstVal::Unit
            };
            return Ok(Flow::Return(rv));
        }
        ExprKind::Break => return Ok(Flow::Break),
        ExprKind::Continue => return Ok(Flow::Continue),
        _ => return Err(CompileError::new("expression is not supported in compile-time evaluation", span)),
    };
    let _ = as_float;
    Ok(val)
}

pub fn eval_const_expr(
    expr: &Expr,
    consts: &HashMap<String, ConstVal>,
    fns: &HashMap<String, FnDecl>,
) -> Result<ConstVal, CompileError> {
    let mut scopes: ConstScopes = vec![HashMap::new()];
    let mut cache = ComptimeCache::new();
    let mut fuel = STEP_LIMIT;
    match eval_expr(expr, &mut scopes, consts, fns, &mut cache, &mut fuel, 0)? {
        Flow::Value(v) => Ok(v),
        Flow::Return(v) => Ok(v),
        Flow::Break => Err(CompileError::new("'break' outside a loop in compile-time expression", expr.span)),
        Flow::Continue => Err(CompileError::new("'continue' outside a loop in compile-time expression", expr.span)),
    }
}
