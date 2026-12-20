use std::collections::{HashMap, HashSet, VecDeque};

use crate::ir::*;

// ---------------------------------------------------------------------------
// CFG utilities (block ids are always equal to their index in `blocks`)
// ---------------------------------------------------------------------------

fn successors(term: &Term) -> Vec<usize> {
    match term {
        Term::Br(b) => vec![*b as usize],
        Term::CondBr { t, f, .. } => {
            if t == f {
                vec![*t as usize]
            } else {
                vec![*t as usize, *f as usize]
            }
        }
        Term::Return(_) | Term::Unreachable => vec![],
    }
}

fn preds_succs(func: &IrFunction) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let n = func.blocks.len();
    let mut succ = vec![Vec::new(); n];
    let mut pred = vec![Vec::new(); n];
    for (i, b) in func.blocks.iter().enumerate() {
        succ[i] = successors(&b.term);
        for s in &succ[i] {
            pred[*s].push(i);
        }
    }
    (pred, succ)
}

fn rpo(func: &IrFunction) -> Vec<usize> {
    let n = func.blocks.len();
    let mut seen = vec![false; n];
    let mut post = Vec::new();
    fn dfs(b: usize, func: &IrFunction, seen: &mut [bool], post: &mut Vec<usize>) {
        if b >= func.blocks.len() || seen[b] {
            return;
        }
        seen[b] = true;
        for s in successors(&func.blocks[b].term) {
            dfs(s, func, seen, post);
        }
        post.push(b);
    }
    dfs(0, func, &mut seen, &mut post);
    post.reverse();
    post
}

fn dominators(func: &IrFunction) -> Vec<HashSet<usize>> {
    let n = func.blocks.len();
    let (preds, _) = preds_succs(func);
    let all: HashSet<usize> = (0..n).collect();
    let mut dom: Vec<HashSet<usize>> = vec![all; n];
    dom[0] = HashSet::from([0]);
    let mut changed = true;
    while changed {
        changed = false;
        for b in 1..n {
            if preds[b].is_empty() {
                dom[b].clear();
                continue;
            }
            let mut it = preds[b].iter();
            let first = *it.next().unwrap();
            let mut newset = dom[first].clone();
            for p in it {
                newset.retain(|x| dom[*p].contains(x));
            }
            newset.insert(b);
            if newset != dom[b] {
                dom[b] = newset;
                changed = true;
            }
        }
    }
    dom
}

fn reachable_blocks(func: &IrFunction) -> Vec<bool> {
    let n = func.blocks.len();
    let mut vis = vec![false; n];
    let mut q = VecDeque::new();
    if n > 0 {
        vis[0] = true;
        q.push_back(0usize);
    }
    while let Some(b) = q.pop_front() {
        for s in successors(&func.blocks[b].term) {
            if s < n && !vis[s] {
                vis[s] = true;
                q.push_back(s);
            }
        }
    }
    vis
}

// ---------------------------------------------------------------------------
// Unreachable block removal
// ---------------------------------------------------------------------------

pub fn prune_unreachable(func: &mut IrFunction) -> bool {
    let n = func.blocks.len();
    let vis = reachable_blocks(func);
    if vis.iter().all(|x| *x) {
        // Still filter phi incoming values from non-predecessors.
        let (preds, _) = preds_succs(func);
        let mut changed = false;
        for b in 0..n {
            for inst in &mut func.blocks[b].insts {
                if let Inst::Phi { incoming, dst, .. } = inst {
                    let pred_set: HashSet<u32> = preds[b].iter().map(|p| *p as u32).collect();
                    let before = incoming.len();
                    incoming.retain(|(_, pb)| pred_set.contains(pb));
                    if incoming.len() != before {
                        changed = true;
                    }
                    let _ = dst;
                }
            }
        }
        return changed;
    }
    let mut map = vec![u32::MAX; n];
    let mut next = 0u32;
    for i in 0..n {
        if vis[i] {
            map[i] = next;
            next += 1;
        }
    }
    if map[0] != 0 {
        return false;
    }
    let mut new_blocks = Vec::with_capacity(next as usize);
    for old in 0..n {
        if !vis[old] {
            continue;
        }
        let mut b = func.blocks[old].clone();
        b.id = map[old];
        for inst in &mut b.insts {
            if let Inst::Phi { incoming, .. } = inst {
                incoming.retain(|(_, pb)| (*pb as usize) < n && vis[*pb as usize]);
                for (_, pb) in incoming.iter_mut() {
                    *pb = map[*pb as usize];
                }
            }
        }
        match &mut b.term {
            Term::Br(t) => *t = map[*t as usize],
            Term::CondBr { t, f, .. } => {
                *t = map[*t as usize];
                *f = map[*f as usize];
            }
            _ => {}
        }
        new_blocks.push(b);
    }
    func.blocks = new_blocks;
    func.entry = 0;
    true
}

// ---------------------------------------------------------------------------
// Operand replacement helpers
// ---------------------------------------------------------------------------

fn resolve_op(op: &Operand, map: &HashMap<Val, Operand>) -> Operand {
    let mut cur = op.clone();
    let mut guard = 0;
    while let Operand::Val(v) = cur {
        if guard > 10000 {
            break;
        }
        guard += 1;
        match map.get(&v) {
            Some(next) => cur = next.clone(),
            None => break,
        }
    }
    cur
}

fn replace_uses(func: &mut IrFunction, old: Val, new_op: &Operand, skip: Option<(usize, usize)>) {
    for (bi, b) in func.blocks.iter_mut().enumerate() {
        for (ii, inst) in b.insts.iter_mut().enumerate() {
            if skip == Some((bi, ii)) {
                continue;
            }
            inst.map_uses(|o| {
                if matches!(o, Operand::Val(v) if *v == old) {
                    *o = new_op.clone();
                }
            });
        }
        b.term.map_uses(|o| {
            if matches!(o, Operand::Val(v) if *v == old) {
                *o = new_op.clone();
            }
        });
    }
}

fn count_uses(func: &IrFunction) -> HashMap<Val, u32> {
    let mut counts: HashMap<Val, u32> = HashMap::new();
    for b in &func.blocks {
        for inst in &b.insts {
            inst.for_each_use(|v| *counts.entry(v).or_insert(0) += 1);
        }
        b.term.for_each_use(|v| *counts.entry(v).or_insert(0) += 1);
    }
    counts
}

// ---------------------------------------------------------------------------
// Constant folding and algebraic simplification
// ---------------------------------------------------------------------------

fn norm_int(v: i128, ty: IrTy) -> i128 {
    match ty {
        IrTy::I32 => (v as i32) as i128,
        _ => (v as i64) as i128,
    }
}

fn int_bits(ty: IrTy) -> u32 {
    match ty {
        IrTy::I32 => 32,
        _ => 64,
    }
}

fn as_u(v: i128, ty: IrTy) -> u128 {
    match ty {
        IrTy::I32 => (v as i32 as u32) as u128,
        _ => (v as i64 as u64) as u128,
    }
}

fn fold_bin(op: BinOp, a: &Operand, b: &Operand, ty: IrTy) -> Option<Operand> {
    match (a, b) {
        (Operand::Const(Const::Int(x)), Operand::Const(Const::Int(y))) => {
            let (x, y) = (*x, *y);
            let bits = int_bits(ty);
            let r = match op {
                BinOp::Add => norm_int(x.wrapping_add(y), ty),
                BinOp::Sub => norm_int(x.wrapping_sub(y), ty),
                BinOp::Mul => norm_int(x.wrapping_mul(y), ty),
                BinOp::And => norm_int(x & y, ty),
                BinOp::Or => norm_int(x | y, ty),
                BinOp::Xor => norm_int(x ^ y, ty),
                BinOp::Shl => {
                    if y < 0 || y >= bits as i128 { return None; }
                    norm_int(norm_int(x, ty).wrapping_shl(y as u32), ty)
                }
                BinOp::ShrS => {
                    if y < 0 || y >= bits as i128 { return None; }
                    let sx = norm_int(x, ty);
                    norm_int(sx >> (y as u32), ty)
                }
                BinOp::ShrU => {
                    if y < 0 || y >= bits as i128 { return None; }
                    let ux = as_u(x, ty);
                    norm_int((ux >> (y as u32)) as i128, ty)
                }
                BinOp::DivS | BinOp::RemS => {
                    let sx = norm_int(x, ty);
                    let sy = norm_int(y, ty);
                    if sy == 0 { return None; }
                    let min = if bits == 32 { i32::MIN as i128 } else { i64::MIN as i128 };
                    if sx == min && sy == -1 { return None; }
                    norm_int(if matches!(op, BinOp::DivS) { sx / sy } else { sx % sy }, ty)
                }
                BinOp::DivU | BinOp::RemU => {
                    let ux = as_u(x, ty);
                    let uy = as_u(y, ty);
                    if uy == 0 { return None; }
                    norm_int(if matches!(op, BinOp::DivU) { (ux / uy) as i128 } else { (ux % uy) as i128 }, ty)
                }
                _ => return None,
            };
            Some(Operand::Const(Const::Int(r)))
        }
        (Operand::Const(Const::Float(x)), Operand::Const(Const::Float(y))) => {
            let r = match op {
                BinOp::FAdd => x + y,
                BinOp::FSub => x - y,
                BinOp::FMul => x * y,
                BinOp::FDiv => x / y,
                BinOp::FRem => x % y,
                _ => return None,
            };
            let r = if ty == IrTy::F32 { (r as f32) as f64 } else { r };
            Some(Operand::Const(Const::Float(r)))
        }
        _ => {
            // Algebraic identities. These preserve integer wrapping semantics.
            if !ty.is_int() {
                if let Operand::Const(Const::Float(f)) = b {
                    match op {
                        BinOp::FMul if *f == 1.0 => return Some(a.clone()),
                        BinOp::FDiv if *f == 1.0 => return Some(a.clone()),
                        _ => {}
                    }
                }
                return None;
            }
            let bx = match b {
                Operand::Const(Const::Int(v)) => Some(norm_int(*v, ty)),
                _ => None,
            };
            let ax = match a {
                Operand::Const(Const::Int(v)) => Some(norm_int(*v, ty)),
                _ => None,
            };
            match op {
                BinOp::Add => {
                    if bx == Some(0) { return Some(a.clone()); }
                    if ax == Some(0) { return Some(b.clone()); }
                }
                BinOp::Sub => {
                    if bx == Some(0) { return Some(a.clone()); }
                }
                BinOp::Mul => {
                    if bx == Some(1) { return Some(a.clone()); }
                    if ax == Some(1) { return Some(b.clone()); }
                    if bx == Some(0) || ax == Some(0) { return Some(Operand::int(0)); }
                }
                BinOp::DivS | BinOp::DivU => {
                    if bx == Some(1) { return Some(a.clone()); }
                }
                BinOp::And => {
                    if bx == Some(0) || ax == Some(0) { return Some(Operand::int(0)); }
                    if bx == Some(-1) { return Some(a.clone()); }
                    if ax == Some(-1) { return Some(b.clone()); }
                }
                BinOp::Or => {
                    if bx == Some(0) { return Some(a.clone()); }
                    if ax == Some(0) { return Some(b.clone()); }
                    if bx == Some(-1) || ax == Some(-1) { return Some(Operand::int(-1)); }
                }
                BinOp::Xor => {
                    if bx == Some(0) { return Some(a.clone()); }
                    if ax == Some(0) { return Some(b.clone()); }
                }
                BinOp::Shl | BinOp::ShrS | BinOp::ShrU => {
                    if bx == Some(0) { return Some(a.clone()); }
                }
                _ => {}
            }
            None
        }
    }
}

fn fold_cmp(op: CmpOp, a: &Operand, b: &Operand, ty: IrTy) -> Option<Operand> {
    match (a, b) {
        (Operand::Const(Const::Int(x)), Operand::Const(Const::Int(y))) => {
            let (x, y) = (*x, *y);
            let r = match op {
                CmpOp::Eq => x == y,
                CmpOp::Ne => x != y,
                CmpOp::LtS => norm_int(x, ty) < norm_int(y, ty),
                CmpOp::LeS => norm_int(x, ty) <= norm_int(y, ty),
                CmpOp::GtS => norm_int(x, ty) > norm_int(y, ty),
                CmpOp::GeS => norm_int(x, ty) >= norm_int(y, ty),
                CmpOp::LtU => as_u(x, ty) < as_u(y, ty),
                CmpOp::LeU => as_u(x, ty) <= as_u(y, ty),
                CmpOp::GtU => as_u(x, ty) > as_u(y, ty),
                CmpOp::GeU => as_u(x, ty) >= as_u(y, ty),
                _ => return None,
            };
            Some(Operand::Const(Const::Bool(r)))
        }
        (Operand::Const(Const::Float(x)), Operand::Const(Const::Float(y))) => {
            let r = match op {
                CmpOp::FEq => x == y,
                CmpOp::FNe => x != y,
                CmpOp::FLt => x < y,
                CmpOp::FLe => x <= y,
                CmpOp::FGt => x > y,
                CmpOp::FGe => x >= y,
                _ => return None,
            };
            Some(Operand::Const(Const::Bool(r)))
        }
        (Operand::Const(Const::Bool(x)), Operand::Const(Const::Bool(y))) => {
            let r = match op {
                CmpOp::Eq => x == y,
                CmpOp::Ne => x != y,
                _ => return None,
            };
            Some(Operand::Const(Const::Bool(r)))
        }
        _ => {
            if matches!(op, CmpOp::Eq | CmpOp::Ne | CmpOp::LeS | CmpOp::GeS | CmpOp::LeU | CmpOp::GeU | CmpOp::FEq) {
                if let (Operand::Val(x), Operand::Val(y)) = (a, b) {
                    if x == y {
                        let r = matches!(op, CmpOp::Eq | CmpOp::LeS | CmpOp::GeS | CmpOp::LeU | CmpOp::GeU | CmpOp::FEq);
                        // Floating-point x == x is false for NaN, so do not fold
                        // self comparisons for floats.
                        if !ty.is_float() || !matches!(op, CmpOp::FEq) {
                            return Some(Operand::Const(Const::Bool(r)));
                        }
                    }
                }
            }
            None
        }
    }
}

fn fold_un(op: UnOp, a: &Operand, ty: IrTy) -> Option<Operand> {
    match (op, a) {
        (UnOp::Neg, Operand::Const(Const::Int(x))) => Some(Operand::Const(Const::Int(norm_int(-*x, ty)))),
        (UnOp::FNeg, Operand::Const(Const::Float(x))) => Some(Operand::Const(Const::Float(-*x))),
        (UnOp::Not, Operand::Const(Const::Bool(b))) => Some(Operand::Const(Const::Bool(!*b))),
        (UnOp::Not, Operand::Const(Const::Int(x))) => Some(Operand::Const(Const::Int(norm_int(!*x, ty)))),
        _ => None,
    }
}

fn fold_cast(op: CastOp, a: &Operand, from: IrTy, to: IrTy) -> Option<Operand> {
    match (op, a) {
        (CastOp::Trunc, Operand::Const(Const::Int(x))) => Some(Operand::Const(Const::Int(norm_int(*x, to)))),
        (CastOp::ZExt, Operand::Const(Const::Bool(b))) => Some(Operand::Const(Const::Int(if *b { 1 } else { 0 }))),
        (CastOp::ZExt, Operand::Const(Const::Int(x))) => {
            let u = match from {
                IrTy::I32 => (*x as u32) as u64,
                IrTy::Bool => if *x != 0 { 1 } else { 0 },
                _ => *x as u64,
            };
            if to.is_int() {
                Some(Operand::Const(Const::Int(norm_int(u as i128, to))))
            } else {
                None
            }
        }
        (CastOp::SExt, Operand::Const(Const::Int(x))) => {
            let s = match from {
                IrTy::I32 => (*x as i32) as i64,
                _ => *x as i64,
            };
            Some(Operand::Const(Const::Int(norm_int(s as i128, to))))
        }
        (CastOp::SIToFP, Operand::Const(Const::Int(x))) => {
            let v = norm_int(*x, from) as f64;
            Some(Operand::Const(Const::Float(if to == IrTy::F32 { (v as f32) as f64 } else { v })))
        }
        (CastOp::UIToFP, Operand::Const(Const::Int(x))) => {
            let v = as_u(*x, from) as f64;
            Some(Operand::Const(Const::Float(if to == IrTy::F32 { (v as f32) as f64 } else { v })))
        }
        (CastOp::FPToSI, Operand::Const(Const::Float(f))) => {
            if !f.is_finite() { return None; }
            let v = f.trunc();
            let ok = if to == IrTy::I32 { v >= i32::MIN as f64 && v <= i32::MAX as f64 } else { v >= -9.22e18 && v <= 9.22e18 };
            if ok { Some(Operand::Const(Const::Int(norm_int(v as i128, to)))) } else { None }
        }
        (CastOp::FPToUI, Operand::Const(Const::Float(f))) => {
            if !f.is_finite() || *f < 0.0 { return None; }
            let v = f.trunc();
            if v > u64::MAX as f64 { return None; }
            Some(Operand::Const(Const::Int(norm_int(v as u64 as i128, to))))
        }
        (CastOp::FPExt, Operand::Const(Const::Float(f))) => Some(Operand::Const(Const::Float(*f))),
        (CastOp::FPTrunc, Operand::Const(Const::Float(f))) => Some(Operand::Const(Const::Float((*f as f32) as f64))),
        _ => None,
    }
}

fn fold_bitcast(a: &Operand, from: IrTy, to: IrTy) -> Option<Operand> {
    match (a, from, to) {
        (Operand::Const(Const::Float(f)), IrTy::F32, IrTy::I32) => Some(Operand::Const(Const::Int(norm_int((*f as f32).to_bits() as i128, IrTy::I32)))),
        (Operand::Const(Const::Int(x)), IrTy::I32, IrTy::F32) => Some(Operand::Const(Const::Float(f32::from_bits(*x as u32) as f64))),
        (Operand::Const(Const::Float(f)), IrTy::F64, IrTy::I64) => Some(Operand::Const(Const::Int(f.to_bits() as i64 as i128))),
        (Operand::Const(Const::Int(x)), IrTy::I64, IrTy::F64) => Some(Operand::Const(Const::Float(f64::from_bits(*x as u64)))),
        _ => None,
    }
}

fn fold_inst(inst: &Inst) -> Option<(Val, Operand)> {
    match inst {
        Inst::Bin { dst, op, lhs, rhs, ty } => fold_bin(*op, lhs, rhs, *ty).map(|o| (*dst, o)),
        Inst::Un { dst, op, val, ty } => fold_un(*op, val, *ty).map(|o| (*dst, o)),
        Inst::Cmp { dst, op, lhs, rhs, ty } => fold_cmp(*op, lhs, rhs, *ty).map(|o| (*dst, o)),
        Inst::Cast { dst, op, val, from, to } => fold_cast(*op, val, *from, *to).map(|o| (*dst, o)),
        Inst::BitCast { dst, val, from, to } => fold_bitcast(val, *from, *to).map(|o| (*dst, o)),
        _ => None,
    }
}

pub fn simplify(func: &mut IrFunction) -> u64 {
    let mut count = 0u64;
    // Fold pure instructions.
    loop {
        let mut remove: Vec<(usize, usize)> = Vec::new();
        for bi in 0..func.blocks.len() {
            let len = func.blocks[bi].insts.len();
            for ii in 0..len {
                let inst = func.blocks[bi].insts[ii].clone();
                if let Some((dst, new_op)) = fold_inst(&inst) {
                    if new_op == Operand::Val(dst) {
                        continue;
                    }
                    replace_uses(func, dst, &new_op, Some((bi, ii)));
                    remove.push((bi, ii));
                }
            }
        }
        if remove.is_empty() {
            break;
        }
        count += remove.len() as u64;
        for bi in 0..func.blocks.len() {
            let mut idxs: Vec<usize> = remove.iter().filter(|(b, _)| *b == bi).map(|(_, i)| *i).collect();
            idxs.sort_unstable();
            idxs.dedup();
            for i in idxs.into_iter().rev() {
                let _ = func.blocks[bi].insts.remove(i);
            }
        }
    }
    // Simplify phis.
    loop {
        if migrate_phi_incoming(func) {
            count += 1;
        } else {
            break;
        }
    }
    // Simplify terminators.
    for b in &mut func.blocks {
        let new_term = match &b.term {
            Term::CondBr { cond, t, f } => match cond {
                Operand::Const(Const::Bool(true)) => Some(Term::Br(*t)),
                Operand::Const(Const::Bool(false)) => Some(Term::Br(*f)),
                _ if t == f => Some(Term::Br(*t)),
                _ => None,
            },
            Term::Br(t) => {
                if *t == b.id {
                    None
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(t) = new_term {
            b.term = t;
            count += 1;
        }
    }
    count
}

fn migrate_phi_incoming(func: &mut IrFunction) -> bool {
    let mut changed = false;
    for bi in 0..func.blocks.len() {
        let mut i = 0;
        while i < func.blocks[bi].insts.len() {
            let replacement: Option<(Val, Operand)> = match &func.blocks[bi].insts[i] {
                Inst::Phi { dst, incoming, .. } if !incoming.is_empty() => {
                    let first = incoming[0].0.clone();
                    if incoming.iter().all(|(o, _)| *o == first) && first != Operand::Val(*dst) {
                        Some((*dst, first))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some((dst, op)) = replacement {
                func.blocks[bi].insts.remove(i);
                replace_uses(func, dst, &op, None);
                changed = true;
            } else {
                i += 1;
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// Dead code elimination
// ---------------------------------------------------------------------------

// Remove phi nodes that are only used by other dead phis (for example the
// self-sustaining pairs left behind by mem2reg on dead variables). Simple
// use-count DCE cannot remove such cycles because each phi counts as a use of
// the other.
fn remove_dead_phis(func: &mut IrFunction) -> u64 {
    let mut needed: HashSet<Val> = HashSet::new();
    for b in &func.blocks {
        for inst in &b.insts {
            if !matches!(inst, Inst::Phi { .. }) {
                inst.for_each_use(|u| {
                    needed.insert(u);
                });
            }
        }
        b.term.for_each_use(|u| {
            needed.insert(u);
        });
    }
    loop {
        let mut changed = false;
        for b in &func.blocks {
            for inst in &b.insts {
                if let Inst::Phi { dst, incoming, .. } = inst {
                    if needed.contains(dst) {
                        for (op, _) in incoming {
                            if let Operand::Val(v) = op {
                                if needed.insert(*v) {
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut removed = 0u64;
    for b in &mut func.blocks {
        let before = b.insts.len();
        b.insts.retain(|inst| match inst {
            Inst::Phi { dst, .. } => needed.contains(dst),
            _ => true,
        });
        removed += (before - b.insts.len()) as u64;
    }
    removed
}

pub fn dce(func: &mut IrFunction) -> u64 {
    let mut removed = 0u64;
    loop {
        let uses = count_uses(func);
        let mut removed_any = false;
        for b in &mut func.blocks {
            let before = b.insts.len();
            b.insts.retain(|inst| {
                if !(inst.is_pure() || matches!(inst, Inst::Alloca { .. })) {
                    return true;
                }
                match inst.defined() {
                    Some(v) => uses.get(&v).copied().unwrap_or(0) > 0,
                    None => true,
                }
            });
            if b.insts.len() != before {
                removed += (before - b.insts.len()) as u64;
                removed_any = true;
            }
        }
        let dead_phis = remove_dead_phis(func);
        if dead_phis > 0 {
            removed += dead_phis;
            removed_any = true;
        }
        if !removed_any {
            break;
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// mem2reg: promote scalar entry allocas to SSA with phi nodes
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Cand {
    dst: Val,
    ty: IrTy,
}

pub fn mem2reg(func: &mut IrFunction) -> u64 {
    let n = func.blocks.len();
    if n == 0 {
        return 0;
    }
    let mut cands: Vec<Cand> = Vec::new();
    for inst in &func.blocks[0].insts {
        if let Inst::Alloca { dst, scalar: Some(ty), .. } = inst {
            cands.push(Cand { dst: *dst, ty: *ty });
        }
    }
    if cands.is_empty() {
        return 0;
    }
    let mut val_to_cand: HashMap<Val, usize> = HashMap::new();
    for (i, c) in cands.iter().enumerate() {
        val_to_cand.insert(c.dst, i);
    }
    let mut ok = vec![true; cands.len()];
    // Every use must be a direct Load/Store pointer operand.
    for b in &func.blocks {
        for inst in &b.insts {
            match inst {
                Inst::Load { ptr, ty, .. } => {
                    if let Operand::Val(v) = ptr {
                        if let Some(&ci) = val_to_cand.get(v) {
                            if *ty != cands[ci].ty {
                                ok[ci] = false;
                            }
                            continue;
                        }
                    }
                    inst.for_each_use(|u| {
                        if let Some(&ci) = val_to_cand.get(&u) {
                            ok[ci] = false;
                        }
                    });
                }
                Inst::Store { ptr, val, ty } => {
                    let mut matched = false;
                    if let Operand::Val(v) = ptr {
                        if let Some(&ci) = val_to_cand.get(v) {
                            matched = true;
                            if *ty != cands[ci].ty {
                                ok[ci] = false;
                            }
                            if matches!(val, Operand::Val(x) if *x == cands[ci].dst) {
                                ok[ci] = false;
                            }
                        }
                    }
                    if !matched {
                        inst.for_each_use(|u| {
                            if let Some(&ci) = val_to_cand.get(&u) {
                                ok[ci] = false;
                            }
                        });
                    } else {
                        // value operand may still use another candidate alloca
                        if let Operand::Val(u) = val {
                            if let Some(&ci) = val_to_cand.get(u) {
                                ok[ci] = false;
                            }
                        }
                    }
                }
                Inst::Phi { incoming, .. } => {
                    for (o, _) in incoming {
                        if let Operand::Val(u) = o {
                            if let Some(&ci) = val_to_cand.get(u) {
                                ok[ci] = false;
                            }
                        }
                    }
                }
                _ => inst.for_each_use(|u| {
                    if let Some(&ci) = val_to_cand.get(&u) {
                        ok[ci] = false;
                    }
                }),
            }
        }
        b.term.for_each_use(|u| {
            if let Some(&ci) = val_to_cand.get(&u) {
                ok[ci] = false;
            }
        });
    }
    let active: Vec<usize> = (0..cands.len()).filter(|i| ok[*i]).collect();
    if active.is_empty() {
        return 0;
    }
    let (preds, succs) = preds_succs(func);
    let dom = dominators(func);
    // Immediate dominators and dominator tree.
    let mut idom: Vec<Option<usize>> = vec![None; n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for b in 1..n {
        let mut best: Option<usize> = None;
        for &d in dom[b].iter() {
            if d == b {
                continue;
            }
            match best {
                None => best = Some(d),
                Some(cur) => {
                    if dom[d].len() > dom[cur].len() {
                        best = Some(d);
                    }
                }
            }
        }
        idom[b] = best;
        if let Some(p) = best {
            children[p].push(b);
        }
    }
    // Dominance frontiers.
    let mut df: Vec<HashSet<usize>> = vec![HashSet::new(); n];
    for b in 0..n {
        if preds[b].len() >= 2 {
            for &p in &preds[b] {
                let mut runner = p;
                while Some(runner) != idom[b] {
                    df[runner].insert(b);
                    match idom[runner] {
                        Some(next) if next != runner => runner = next,
                        _ => break,
                    }
                }
            }
        }
    }
    let na = active.len();
    let mut defs: Vec<HashSet<usize>> = vec![HashSet::new(); na];
    for ci in 0..na {
        let cdst = cands[active[ci]].dst;
        for (bi, b) in func.blocks.iter().enumerate() {
            for inst in &b.insts {
                if let Inst::Store { ptr: Operand::Val(v), .. } = inst {
                    if *v == cdst {
                        defs[ci].insert(bi);
                    }
                }
            }
        }
    }
    let mut phi_blocks: Vec<HashSet<usize>> = vec![HashSet::new(); na];
    for ci in 0..na {
        let mut work: Vec<usize> = defs[ci].iter().copied().collect();
        let mut in_work: HashSet<usize> = work.iter().copied().collect();
        while let Some(b) = work.pop() {
            for &y in &df[b] {
                if phi_blocks[ci].insert(y) {
                    if !defs[ci].contains(&y) && in_work.insert(y) {
                        work.push(y);
                    }
                }
            }
        }
    }
    let mut next_val = 0u32;
    for b in &func.blocks {
        for inst in &b.insts {
            if let Some(v) = inst.defined() {
                next_val = next_val.max(v + 1);
            }
        }
    }
    let mut fresh = || {
        let v = next_val;
        next_val += 1;
        v
    };
    let mut phi_dst: Vec<HashMap<usize, Val>> = vec![HashMap::new(); na];
    for ci in 0..na {
        let cty = cands[active[ci]].ty;
        let blocks: Vec<usize> = {
            let mut v: Vec<usize> = phi_blocks[ci].iter().copied().collect();
            v.sort_unstable();
            v
        };
        for b in blocks {
            let dst = fresh();
            phi_dst[ci].insert(b, dst);
            let pos = func.blocks[b].insts.iter().take_while(|i| matches!(i, Inst::Phi { .. })).count();
            func.blocks[b].insts.insert(pos, Inst::Phi { dst, ty: cty, incoming: Vec::new() });
        }
    }
    let mut active_map: HashMap<Val, usize> = HashMap::new();
    for (ci, &orig) in active.iter().enumerate() {
        active_map.insert(cands[orig].dst, ci);
    }
    let mut stacks: Vec<Vec<Operand>> = vec![vec![Operand::Const(Const::Undef)]; na];
    let mut repl: HashMap<Val, Operand> = HashMap::new();
    rename_block(0, &children, &succs, func, &active_map, &mut stacks, &phi_dst, &mut repl);
    // Apply replacements to all operands and terminators.
    for b in &mut func.blocks {
        for inst in &mut b.insts {
            inst.map_uses(|o| *o = resolve_op(o, &repl));
        }
        b.term.map_uses(|o| *o = resolve_op(o, &repl));
    }
    // Remove promoted allocas and their loads/stores.
    for b in &mut func.blocks {
        b.insts.retain(|inst| match inst {
            Inst::Alloca { dst, scalar: Some(_), .. } => !active_map.contains_key(dst),
            Inst::Load { ptr: Operand::Val(v), .. } => !active_map.contains_key(v),
            Inst::Store { ptr: Operand::Val(v), .. } => !active_map.contains_key(v),
            _ => true,
        });
    }
    // Remove phis with no incoming values (possible for dead loop blocks).
    for b in &mut func.blocks {
        b.insts.retain(|inst| !matches!(inst, Inst::Phi { incoming, .. } if incoming.is_empty()));
    }
    na as u64
}

#[allow(clippy::too_many_arguments)]
fn rename_block(
    b: usize,
    children: &[Vec<usize>],
    succs: &[Vec<usize>],
    func: &mut IrFunction,
    active_map: &HashMap<Val, usize>,
    stacks: &mut [Vec<Operand>],
    phi_dst: &[HashMap<usize, Val>],
    repl: &mut HashMap<Val, Operand>,
) {
    let na = stacks.len();
    let mut pushed = vec![0usize; na];
    for ci in 0..na {
        if let Some(&dst) = phi_dst[ci].get(&b) {
            stacks[ci].push(Operand::Val(dst));
            pushed[ci] += 1;
        }
    }
    let insts = std::mem::take(&mut func.blocks[b].insts);
    let mut kept = Vec::with_capacity(insts.len());
    for inst in insts {
        match &inst {
            Inst::Load { dst, ptr: Operand::Val(v), .. } if active_map.contains_key(v) => {
                let ci = active_map[v];
                let top = stacks[ci].last().cloned().unwrap_or(Operand::Const(Const::Undef));
                repl.insert(*dst, top);
            }
            Inst::Store { ptr: Operand::Val(v), val, .. } if active_map.contains_key(v) => {
                let ci = active_map[v];
                let top = resolve_op(val, repl);
                stacks[ci].push(top);
                pushed[ci] += 1;
            }
            _ => kept.push(inst),
        }
    }
    func.blocks[b].insts = kept;
    // Add phi incoming operands to successors.
    for &s in &succs[b] {
        for ci in 0..na {
            if let Some(&pdst) = phi_dst[ci].get(&s) {
                let top = resolve_op(stacks[ci].last().unwrap_or(&Operand::Const(Const::Undef)), repl);
                if let Some(Inst::Phi { incoming, .. }) = func.blocks[s].insts.iter_mut().find(|i| matches!(i, Inst::Phi { dst, .. } if *dst == pdst)) {
                    incoming.push((top, b as BlockId));
                }
            }
        }
    }
    for &c in &children[b] {
        rename_block(c, children, succs, func, active_map, stacks, phi_dst, repl);
    }
    for ci in 0..na {
        for _ in 0..pushed[ci] {
            stacks[ci].pop();
        }
    }
}

// ---------------------------------------------------------------------------
// Common subexpression elimination (dominator-aware)
// ---------------------------------------------------------------------------

fn operand_key(o: &Operand) -> String {
    match o {
        Operand::Val(v) => format!("#{v}"),
        Operand::Const(Const::Int(i)) => format!("i{i}"),
        Operand::Const(Const::Float(f)) => format!("f{:016x}", f.to_bits()),
        Operand::Const(Const::Bool(b)) => format!("b{b}"),
        Operand::Const(Const::Null) => "null".into(),
        Operand::Const(Const::Undef) => "undef".into(),
        Operand::Const(Const::FuncPtr(s)) => format!("fn:{s}"),
        Operand::Const(Const::GlobalPtr(s)) => format!("g:{s}"),
    }
}

fn cse_key(inst: &Inst) -> Option<String> {
    let k = match inst {
        Inst::Bin { op, lhs, rhs, ty, .. } => {
            let (a, b) = (operand_key(lhs), operand_key(rhs));
            let commutative = matches!(op, BinOp::Add | BinOp::Mul | BinOp::And | BinOp::Or | BinOp::Xor | BinOp::FAdd | BinOp::FMul);
            let (a, b) = if commutative && a > b { (b, a) } else { (a, b) };
            format!("bin {op:?} {ty:?} {a} {b}")
        }
        Inst::Un { op, val, ty, .. } => format!("un {op:?} {ty:?} {}", operand_key(val)),
        Inst::Cmp { op, lhs, rhs, ty, .. } => {
            let (mut a, mut b) = (operand_key(lhs), operand_key(rhs));
            if matches!(op, CmpOp::Eq | CmpOp::Ne | CmpOp::FEq | CmpOp::FNe) && a > b {
                std::mem::swap(&mut a, &mut b);
            }
            format!("cmp {op:?} {ty:?} {a} {b}")
        }
        Inst::Cast { op, val, from, to, .. } => format!("cast {op:?} {from:?} {to:?} {}", operand_key(val)),
        Inst::BitCast { val, from, to, .. } => format!("bitcast {from:?} {to:?} {}", operand_key(val)),
        Inst::Addr { base, offset, .. } => format!("addr {} {offset}", operand_key(base)),
        Inst::AddrIndex { base, index, stride, .. } => {
            format!("addridx {} {} {stride}", operand_key(base), operand_key(index))
        }
        _ => return None,
    };
    Some(k)
}

pub fn cse(func: &mut IrFunction) -> u64 {
    let order = rpo(func);
    let dom = dominators(func);
    let mut table: HashMap<String, (Val, usize)> = HashMap::new();
    let mut replacements: Vec<(Val, Operand)> = Vec::new();
    let mut remove: Vec<(usize, usize)> = Vec::new();
    for &b in &order {
        for (ii, inst) in func.blocks[b].insts.iter().enumerate() {
            let Some(dst) = inst.defined() else { continue };
            let Some(key) = cse_key(inst) else { continue };
            if let Some((prev_val, prev_block)) = table.get(&key) {
                if *prev_val != dst && dom[b].contains(prev_block) {
                    replacements.push((dst, Operand::Val(*prev_val)));
                    remove.push((b, ii));
                    continue;
                }
            }
            table.insert(key, (dst, b));
        }
    }
    let count = remove.len() as u64;
    if count == 0 {
        return 0;
    }
    for (old, new) in replacements {
        replace_uses(func, old, &new, None);
    }
    remove.sort_unstable();
    remove.dedup();
    for (b, i) in remove.into_iter().rev() {
        func.blocks[b].insts.remove(i);
    }
    count
}

// ---------------------------------------------------------------------------
// Inlining of small single-block functions
// ---------------------------------------------------------------------------

fn inline_candidate(callee: &IrFunction, caller: &str) -> bool {
    if callee.name == caller || callee.name == "main" || callee.blocks.len() != 1 {
        return false;
    }
    let b = &callee.blocks[0];
    if !matches!(b.term, Term::Return(_)) {
        return false;
    }
    let mut inst_count = 0usize;
    for inst in &b.insts {
        match inst {
            Inst::Alloca { .. } | Inst::Phi { .. } => return false,
            Inst::Call { callee: target, .. } if target == &callee.name => return false,
            _ => inst_count += 1,
        }
    }
    inst_count <= 48
}

fn inline_into(func: &mut IrFunction, callees: &HashMap<String, IrFunction>, budget: &mut usize) -> u64 {
    let mut inlined = 0u64;
    let mut next_val = 0u32;
    for b in &func.blocks {
        for inst in &b.insts {
            if let Some(v) = inst.defined() {
                next_val = next_val.max(v + 1);
            }
        }
    }
    let mut order: Vec<usize> = (0..func.blocks.len()).collect();
    let mut oi = 0usize;
    while oi < order.len() {
        let bi = order[oi];
        let mut ii = 0usize;
        while ii < func.blocks[bi].insts.len() {
            if *budget == 0 {
                return inlined;
            }
            let (callee_name, args, dst, ret) = match &func.blocks[bi].insts[ii] {
                Inst::Call { callee, args, dst, ret } => (callee.clone(), args.clone(), *dst, *ret),
                _ => {
                    ii += 1;
                    continue;
                }
            };
            let Some(callee) = callees.get(&callee_name) else {
                ii += 1;
                continue;
            };
            if !inline_candidate(callee, &func.name) || callee.params.len() != args.len() {
                ii += 1;
                continue;
            }
            let callee_ret = callee.ret;
            if callee_ret != ret {
                ii += 1;
                continue;
            }
            if callee.blocks[0].insts.len() + func.blocks[bi].insts.len() > 1500 {
                ii += 1;
                continue;
            }
            // Clone and rename callee instructions.
            let mut map: HashMap<Val, Operand> = HashMap::new();
            for (p, a) in callee.params.iter().zip(args.iter()) {
                map.insert(p.val, a.clone());
            }
            let mut cloned: Vec<Inst> = Vec::new();
            let mut ret_op: Option<Operand> = None;
            for inst in &callee.blocks[0].insts {
                let mut inst2 = inst.clone();
                // Remap operand uses.
                inst2.map_uses(|o| {
                    if let Operand::Val(v) = o {
                        if let Some(rep) = map.get(v) {
                            *o = rep.clone();
                        }
                    }
                });
                // Remap defining value to a fresh id.
                match &mut inst2 {
                    Inst::Alloca { .. } => {}
                    Inst::Load { dst, .. }
                    | Inst::Bin { dst, .. }
                    | Inst::Un { dst, .. }
                    | Inst::Cmp { dst, .. }
                    | Inst::Cast { dst, .. }
                    | Inst::BitCast { dst, .. }
                    | Inst::Addr { dst, .. }
                    | Inst::AddrIndex { dst, .. }
                    | Inst::Phi { dst, .. } => {
                        let old = *dst;
                        let nv = next_val;
                        next_val += 1;
                        map.insert(old, Operand::Val(nv));
                        *dst = nv;
                    }
                    Inst::Call { dst: Some(d), .. } => {
                        let old = *d;
                        let nv = next_val;
                        next_val += 1;
                        map.insert(old, Operand::Val(nv));
                        *d = nv;
                    }
                    _ => {}
                }
                cloned.push(inst2);
            }
            if let Term::Return(rv) = &callee.blocks[0].term {
                ret_op = rv.as_ref().map(|o| match o {
                    Operand::Val(v) => map.get(v).cloned().unwrap_or_else(|| o.clone()),
                    c => c.clone(),
                });
            }
            let cont = func.blocks.len() as BlockId;
            let old_term = func.blocks[bi].term.clone();
            func.blocks.push(IrBlock { id: cont, insts: Vec::new(), term: old_term });
            // The old terminator now belongs to `cont`. Every phi that used
            // `bi` as the predecessor for that edge must now use `cont`.
            for b in func.blocks.iter_mut() {
                for inst in b.insts.iter_mut() {
                    if let Inst::Phi { incoming, .. } = inst {
                        for (_, pb) in incoming.iter_mut() {
                            if *pb == bi as BlockId {
                                *pb = cont;
                            }
                        }
                    }
                }
            }
            // Keep instructions before the call in the current block.
            let mut prefix: Vec<Inst> = func.blocks[bi].insts.drain(..ii).collect();
            // Remove the call and keep suffix for continuation.
            let mut rest: Vec<Inst> = func.blocks[bi].insts.drain(..).collect();
            if !rest.is_empty() {
                rest.remove(0);
            }
            prefix.extend(cloned);
            func.blocks[bi].insts = prefix;
            func.blocks[bi].term = Term::Br(cont);
            func.blocks[cont as usize].insts = rest;
            if let Some(d) = dst {
                let op = ret_op.unwrap_or(Operand::Const(Const::Undef));
                replace_uses(func, d, &op, None);
            }
            inlined += 1;
            *budget -= 1;
            order.push(cont as usize);
            // Continue scanning at `ii` in `bi`: the call was replaced by the
            // inlined instructions followed by Br(cont). Remaining code in
            // `cont` is processed later through `order`.
        }
        oi += 1;
    }
    inlined
}

pub fn inline_module(module: &mut IrModule, max_total: usize) -> u64 {
    let snapshot: HashMap<String, IrFunction> = module.functions.iter().map(|f| (f.name.clone(), f.clone())).collect();
    let mut budget = max_total;
    let mut total = 0u64;
    // Prefer inlining small helpers into larger functions; order does not
    // matter for single-level inlining. Do two rounds to expose callees that
    // became single-block after their own callees were inlined.
    for _round in 0..2 {
        for f in &mut module.functions {
            if budget == 0 {
                break;
            }
            total += inline_into(f, &snapshot, &mut budget);
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Loop-invariant code motion (header instructions with invariant operands)
// ---------------------------------------------------------------------------

pub fn licm(func: &mut IrFunction) -> u64 {
    let n = func.blocks.len();
    let (preds, _succs) = preds_succs(func);
    let dom = dominators(func);
    let mut headers: Vec<(usize, Vec<usize>, Vec<usize>)> = Vec::new(); // header, loop blocks, latches
    let mut header_map: HashMap<usize, usize> = HashMap::new();
    for b in 0..n {
        for &p in &preds[b] {
            // back edge p -> b when b dominates p
            if dom[p].contains(&b) {
                let entry = header_map.entry(b).or_insert_with(|| {
                    headers.push((b, Vec::new(), Vec::new()));
                    headers.len() - 1
                });
                let (_, blocks, latches) = &mut headers[*entry];
                if !latches.contains(&p) {
                    latches.push(p);
                }
                let mut stack = vec![p];
                if !blocks.contains(&b) {
                    blocks.push(b);
                }
                while let Some(x) = stack.pop() {
                    if !blocks.contains(&x) {
                        blocks.push(x);
                    }
                    if x == b {
                        continue;
                    }
                    for &pp in &preds[x] {
                        if !blocks.contains(&pp) {
                            stack.push(pp);
                        }
                    }
                }
            }
        }
    }
    let mut hoisted = 0u64;
    for (header, loop_blocks, latches) in headers {
        // Require a unique outside predecessor with an unconditional branch.
        let outside: Vec<usize> = preds[header].iter().copied().filter(|p| !loop_blocks.contains(p)).collect();
        if outside.len() != 1 {
            continue;
        }
        let pre = outside[0];
        if !matches!(func.blocks[pre].term, Term::Br(t) if t as usize == header) {
            continue;
        }
        if latches.is_empty() {
            continue;
        }
        // Collect values defined inside the loop.
        let mut defined_in_loop: HashSet<Val> = HashSet::new();
        for &lb in &loop_blocks {
            for inst in &func.blocks[lb].insts {
                if let Some(v) = inst.defined() {
                    defined_in_loop.insert(v);
                }
            }
        }
        let mut hoist_set: HashSet<Val> = HashSet::new();
        let mut to_hoist: Vec<Inst> = Vec::new();
        // Only instructions in the header are hoisted; they execute on every
        // iteration. This avoids adding work on cold loop paths.
        let mut keep = Vec::new();
        let insts = std::mem::take(&mut func.blocks[header].insts);
        for inst in insts {
            let movable = match &inst {
                Inst::Bin { op, lhs, rhs, .. } => {
                    !matches!(op, BinOp::DivS | BinOp::DivU | BinOp::RemS | BinOp::RemU)
                        && operand_invariant(lhs, &defined_in_loop, &hoist_set)
                        && operand_invariant(rhs, &defined_in_loop, &hoist_set)
                }
                Inst::Un { val, .. } => operand_invariant(val, &defined_in_loop, &hoist_set),
                Inst::Cmp { lhs, rhs, .. } => {
                    operand_invariant(lhs, &defined_in_loop, &hoist_set)
                        && operand_invariant(rhs, &defined_in_loop, &hoist_set)
                }
                Inst::Cast { val, .. } | Inst::BitCast { val, .. } => operand_invariant(val, &defined_in_loop, &hoist_set),
                Inst::Addr { base, .. } => operand_invariant(base, &defined_in_loop, &hoist_set),
                Inst::AddrIndex { base, index, .. } => {
                    operand_invariant(base, &defined_in_loop, &hoist_set)
                        && operand_invariant(index, &defined_in_loop, &hoist_set)
                }
                _ => false,
            };
            if movable {
                if let Some(d) = inst.defined() {
                    hoist_set.insert(d);
                }
                to_hoist.push(inst);
            } else {
                keep.push(inst);
            }
        }
        func.blocks[header].insts = keep;
        if !to_hoist.is_empty() {
            hoisted += to_hoist.len() as u64;
            let pre_insts = &mut func.blocks[pre].insts;
            pre_insts.extend(to_hoist);
            // The preheader terminator stays Br(header).
        }
        let _ = (&header_map, &header_map.len());
    }
    hoisted
}

fn operand_invariant(op: &Operand, defined_in_loop: &HashSet<Val>, hoisted: &HashSet<Val>) -> bool {
    match op {
        Operand::Const(_) => true,
        Operand::Val(v) => !defined_in_loop.contains(v) || hoisted.contains(v),
    }
}

// ---------------------------------------------------------------------------
// Bounds-check elimination for innermost loops (loop versioning)
// ---------------------------------------------------------------------------

// For an innermost loop `while/for iv < limit`, a bounds check on `iv` or
// `offset + iv` is loop-invariant in its length bound except for the varying
// index. If a preheader guard proves the index range fits in the vector/array
// length, a cloned fast loop drops that check; the original loop remains as
// the checked fallback. No check is removed without this proof.

#[derive(Clone)]
enum LenSource {
    Op(Operand),
    Load { alloca: Val, offset: u64 },
}

#[derive(Clone)]
struct CheckSpec {
    block: usize,
    ok: usize,
    offset: Operand,
    limit: Operand,
    len: LenSource,
}

struct LoopPlan {
    pre: usize,
    header: usize,
    loop_blocks: Vec<usize>,
    checks: Vec<CheckSpec>,
}

fn defs_map(func: &IrFunction) -> HashMap<Val, (usize, usize)> {
    let mut defs = HashMap::new();
    for (bi, b) in func.blocks.iter().enumerate() {
        for (ii, inst) in b.insts.iter().enumerate() {
            if let Some(v) = inst.defined() {
                defs.insert(v, (bi, ii));
            }
        }
    }
    defs
}

fn trace_alloca_offset(func: &IrFunction, defs: &HashMap<Val, (usize, usize)>, op: &Operand) -> Option<(Val, u64)> {
    let mut cur = op.clone();
    let mut off = 0u64;
    for _ in 0..256 {
        match cur {
            Operand::Val(v) => {
                let &(bi, ii) = defs.get(&v)?;
                match &func.blocks[bi].insts[ii] {
                    Inst::Alloca { dst, .. } if *dst == v => return Some((v, off)),
                    Inst::Addr { base: Operand::Val(b), offset, .. } => {
                        off = off.checked_add(*offset)?;
                        cur = Operand::Val(*b);
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    None
}

fn tainted_closure(func: &IrFunction, root: Val) -> HashSet<Val> {
    let mut taint = HashSet::from([root]);
    loop {
        let mut changed = false;
        for b in &func.blocks {
            for inst in &b.insts {
                let (dst, base) = match inst {
                    Inst::Addr { dst, base, .. } | Inst::AddrIndex { dst, base, .. } => (*dst, base),
                    _ => continue,
                };
                if let Operand::Val(v) = base {
                    if taint.contains(v) && taint.insert(dst) {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    taint
}

fn alloca_is_non_escaping(func: &IrFunction, root: Val) -> bool {
    let taint = tainted_closure(func, root);
    for b in &func.blocks {
        for inst in &b.insts {
            match inst {
                // Direct stack address arithmetic only grows the taint set.
                Inst::Addr { .. } | Inst::AddrIndex { .. } => {}
                // Reading through a stack-derived pointer is fine and does not
                // taint the loaded scalar.
                Inst::Load { .. } => {}
                // Storing a stack-derived pointer value into memory lets that
                // address escape; storing scalar data through the pointer does
                // not.
                Inst::Store { val, .. } => {
                    if let Operand::Val(v) = val {
                        if taint.contains(v) {
                            return false;
                        }
                    }
                }
                // Memcpy copies bytes between memory locations; it does not
                // store the source/destination address itself. Addresses of
                // non-escaping allocas are never allowed into memory by the
                // Store check above, so copying their bytes cannot leak the
                // address either.
                Inst::Memcpy { .. } => {}
                _ => {
                    let mut escapes = false;
                    inst.for_each_use(|u| {
                        if taint.contains(&u) {
                            escapes = true;
                        }
                    });
                    if escapes {
                        return false;
                    }
                }
            }
        }
        let mut term_escapes = false;
        b.term.for_each_use(|u| {
            if taint.contains(&u) {
                term_escapes = true;
            }
        });
        if term_escapes {
            return false;
        }
    }
    true
}

fn loop_writes_alloca(func: &IrFunction, loop_blocks: &HashSet<usize>, root: Val) -> bool {
    let taint = tainted_closure(func, root);
    for &bi in loop_blocks {
        for inst in &func.blocks[bi].insts {
            match inst {
                Inst::Store { ptr: Operand::Val(v), .. } if taint.contains(v) => return true,
                Inst::Memcpy { dst: Operand::Val(v), .. } if taint.contains(v) => return true,
                _ => {}
            }
        }
    }
    false
}

fn is_bounds_fail_block(func: &IrFunction, bi: usize) -> bool {
    let Some(b) = func.blocks.get(bi) else { return false; };
    // A failure block must contain only the bounds-failure call (with its
    // index and length arguments) followed by `unreachable`. Extra side
    // effects or live-out values in such a block would be skipped by loop
    // cloning, so reject anything else.
    if b.insts.len() != 1 || !matches!(b.term, Term::Unreachable) {
        return false;
    }
    matches!(
        &b.insts[0],
        Inst::Call { dst: None, callee, args, ret }
            if callee == "__flux_bounds_fail" && args.len() == 2 && *ret == IrTy::Unit
    )
}

fn find_loop_plan(func: &IrFunction) -> Option<LoopPlan> {
    let n = func.blocks.len();
    if n < 2 {
        return None;
    }
    let (preds, succs) = preds_succs(func);
    let dom = dominators(func);
    let defs = defs_map(func);
    let mut loops: HashMap<usize, (HashSet<usize>, Vec<usize>)> = HashMap::new();
    let mut all_headers: HashSet<usize> = HashSet::new();
    for (p, _) in succs.iter().enumerate() {
        for &s in &succs[p] {
            if dom[p].contains(&s) {
                all_headers.insert(s);
                let entry = loops.entry(s).or_insert_with(|| (HashSet::from([s]), Vec::new()));
                entry.1.push(p);
                let mut stack = vec![p];
                while let Some(x) = stack.pop() {
                    if entry.0.insert(x) && x != s {
                        for &pp in &preds[x] {
                            stack.push(pp);
                        }
                    }
                }
            }
        }
    }
    let mut candidates: Vec<(usize, Vec<usize>, Vec<usize>)> = loops
        .into_iter()
        .map(|(h, (blocks, latches))| {
            let mut bs: Vec<usize> = blocks.iter().copied().collect();
            bs.sort_unstable();
            (h, bs, latches)
        })
        .collect();
    // Prefer small (innermost) loops first.
    candidates.sort_by_key(|(h, bs, _)| (bs.len(), *h));
    for (header, block_list, _latches) in candidates {
        let loop_set: HashSet<usize> = block_list.iter().copied().collect();
        // Restrict to innermost loops: no other loop header is inside.
        if all_headers.iter().any(|h2| *h2 != header && loop_set.contains(h2)) {
            continue;
        }
        // Only version loops with one unconditional preheader and where the
        // header dominates every block in the loop.
        let outside: Vec<usize> = preds[header].iter().copied().filter(|p| !loop_set.contains(p)).collect();
        if outside.len() != 1 {
            continue;
        }
        let pre = outside[0];
        if !matches!(func.blocks[pre].term, Term::Br(t) if t as usize == header) {
            continue;
        }
        if !block_list.iter().all(|b| dom[*b].contains(&header)) {
            continue;
        }
        let Term::CondBr { cond: Operand::Val(cond_val), t, f } = &func.blocks[header].term else { continue; };
        let body_entry = if loop_set.contains(&(*t as usize)) && !loop_set.contains(&(*f as usize)) {
            *t as usize
        } else {
            continue;
        };
        // Header condition must be `iv < limit` unsigned with iv a header phi
        // fed by the preheader.
        let mut cmp_lhs: Option<Val> = None;
        let mut limit_op: Option<Operand> = None;
        for inst in &func.blocks[header].insts {
            if let Inst::Cmp { dst, op: CmpOp::LtU, lhs: Operand::Val(lv), rhs, ty: IrTy::I64 } = inst {
                if dst == cond_val {
                    cmp_lhs = Some(*lv);
                    limit_op = Some(rhs.clone());
                }
            }
        }
        let (Some(iv), Some(limit)) = (cmp_lhs, limit_op) else { continue; };
        let iv_is_header_phi = func.blocks[header].insts.iter().any(|inst| {
            matches!(inst, Inst::Phi { dst, ty: IrTy::I64, incoming } if *dst == iv && incoming.iter().any(|(_, pb)| *pb as usize == pre))
        });
        if !iv_is_header_phi {
            continue;
        }
        let mut loop_defs: HashSet<Val> = HashSet::new();
        for &bi in &block_list {
            for inst in &func.blocks[bi].insts {
                if let Some(v) = inst.defined() {
                    loop_defs.insert(v);
                }
            }
        }
        let dominates_pre = |op: &Operand| -> bool {
            match op {
                Operand::Const(_) => true,
                Operand::Val(v) => match defs.get(v) {
                    Some(&(db, _)) => db == pre || dom[pre].contains(&db),
                    None => true,
                },
            }
        };
        let invariant = |op: &Operand| -> bool {
            match op {
                Operand::Const(_) => true,
                Operand::Val(v) => !loop_defs.contains(v) && dominates_pre(op),
            }
        };
        if !invariant(&limit) {
            continue;
        }
        // Collect checks inside this loop.
        let mut checks: Vec<CheckSpec> = Vec::new();
        let mut non_escape_cache: HashMap<Val, bool> = HashMap::new();
        let mut writes_cache: HashMap<Val, bool> = HashMap::new();
        for &cb in &block_list {
            if cb == header || cb == pre {
                continue;
            }
            if !dom[cb].contains(&body_entry) && cb != body_entry {
                continue;
            }
            let Term::CondBr { cond: Operand::Val(cv), t: ok, f: fail } = &func.blocks[cb].term else { continue; };
            let (ok_b, fail_b) = (*ok as usize, *fail as usize);
            if ok_b == fail_b || !loop_set.contains(&ok_b) || !is_bounds_fail_block(func, fail_b) {
                continue;
            }
            let mut cmp: Option<(Operand, Operand)> = None;
            if let Some(&(db, di)) = defs.get(cv) {
                if loop_set.contains(&db) && (db == cb || dom[cb].contains(&db)) {
                    if let Inst::Cmp { dst, op: CmpOp::LtU, lhs, rhs, ty: IrTy::I64 } = &func.blocks[db].insts[di] {
                        if dst == cv {
                            cmp = Some((lhs.clone(), rhs.clone()));
                        }
                    }
                }
            }
            let Some((index, len_op)) = cmp else { continue; };
            // index = iv, or index = offset + iv with offset loop-invariant.
            let offset = if index == Operand::Val(iv) {
                Some(Operand::int(0))
            } else if let Operand::Val(idx_v) = &index {
                match defs.get(idx_v) {
                    Some(&(db, di)) if loop_set.contains(&db) => match &func.blocks[db].insts[di] {
                        Inst::Bin { dst, op: BinOp::Add, lhs, rhs, ty: IrTy::I64 } if *dst == *idx_v => {
                            if *lhs == Operand::Val(iv) && invariant(rhs) {
                                Some(rhs.clone())
                            } else if *rhs == Operand::Val(iv) && invariant(lhs) {
                                Some(lhs.clone())
                            } else {
                                None
                            }
                        }
                        _ => None,
                    },
                    _ => None,
                }
            } else {
                None
            };
            let Some(offset) = offset else { continue; };
            // Length must be loop-invariant: a constant, an outer SSA value, or
            // a load from a non-escaping stack alloca that the loop never writes.
            let len_src = match &len_op {
                Operand::Const(_) => Some(LenSource::Op(len_op.clone())),
                Operand::Val(v) if !loop_defs.contains(v) => {
                    if invariant(&len_op) {
                        Some(LenSource::Op(len_op.clone()))
                    } else {
                        None
                    }
                }
                Operand::Val(v) => match defs.get(v) {
                    Some(&(db, di)) if loop_set.contains(&db) => match &func.blocks[db].insts[di] {
                        Inst::Load { dst, ptr: Operand::Val(pv), ty: IrTy::I64 } if *dst == *v => {
                            match trace_alloca_offset(func, &defs, &Operand::Val(*pv)) {
                                Some((alloca, off)) => {
                                    // The alloca must exist before the preheader so the
                                    // inserted guard load is well-defined.
                                    let alloca_ok = matches!(defs.get(&alloca), Some(&(ab, _)) if dom[pre].contains(&ab));
                                    let non_escape = *non_escape_cache
                                        .entry(alloca)
                                        .or_insert_with(|| alloca_is_non_escaping(func, alloca));
                                    let written = *writes_cache
                                        .entry(alloca)
                                        .or_insert_with(|| loop_writes_alloca(func, &loop_set, alloca));
                                    if alloca_ok && non_escape && !written {
                                        Some(LenSource::Load { alloca, offset: off })
                                    } else {
                                        None
                                    }
                                }
                                None => None,
                            }
                        }
                        _ => None,
                    },
                    _ => None,
                },
            };
            let Some(len) = len_src else { continue; };
            checks.push(CheckSpec { block: cb, ok: ok_b, offset, limit: limit.clone(), len });
        }
        if checks.is_empty() {
            continue;
        }
        // Values defined inside the loop may only be used outside through phis
        // on loop exit edges. Bounds-failure blocks stay with the slow loop.
        let mut outside_ok = true;
        'outer: for (bi, b) in func.blocks.iter().enumerate() {
            if loop_set.contains(&bi) || is_bounds_fail_block(func, bi) {
                continue;
            }
            for inst in &b.insts {
                match inst {
                    Inst::Phi { incoming, .. } => {
                        for (op, pb) in incoming {
                            if let Operand::Val(v) = op {
                                if loop_defs.contains(v) && !loop_set.contains(&(*pb as usize)) {
                                    outside_ok = false;
                                    break 'outer;
                                }
                            }
                        }
                    }
                    _ => {
                        let mut bad = false;
                        inst.for_each_use(|u| {
                            if loop_defs.contains(&u) {
                                bad = true;
                            }
                        });
                        if bad {
                            outside_ok = false;
                            break 'outer;
                        }
                    }
                }
            }
            let mut bad = false;
            b.term.for_each_use(|u| {
                if loop_defs.contains(&u) {
                    bad = true;
                }
            });
            if bad {
                outside_ok = false;
                break;
            }
        }
        if !outside_ok {
            continue;
        }
        return Some(LoopPlan { pre, header, loop_blocks: block_list, checks });
    }
    None
}

fn set_inst_def(inst: &mut Inst, v: Val) {
    match inst {
        Inst::Alloca { dst, .. }
        | Inst::Load { dst, .. }
        | Inst::Bin { dst, .. }
        | Inst::Un { dst, .. }
        | Inst::Cmp { dst, .. }
        | Inst::Cast { dst, .. }
        | Inst::BitCast { dst, .. }
        | Inst::Addr { dst, .. }
        | Inst::AddrIndex { dst, .. }
        | Inst::Phi { dst, .. } => *dst = v,
        Inst::Call { dst: Some(d), .. } => *d = v,
        _ => {}
    }
}

fn remap_operand(op: &Operand, map: &HashMap<Val, Val>) -> Operand {
    match op {
        Operand::Val(v) => Operand::Val(*map.get(v).unwrap_or(v)),
        _ => op.clone(),
    }
}

fn apply_loop_plan(func: &mut IrFunction, plan: LoopPlan) -> u64 {
    let LoopPlan { pre, header, loop_blocks, checks } = plan;
    let loop_set: HashSet<usize> = loop_blocks.iter().copied().collect();
    let mut next_val = 0u32;
    for b in &func.blocks {
        for inst in &b.insts {
            if let Some(v) = inst.defined() {
                next_val = next_val.max(v + 1);
            }
        }
    }
    let mut fresh = || {
        let v = next_val;
        next_val += 1;
        v
    };
    // Fresh ids for every value defined in the loop copy.
    let mut val_map: HashMap<Val, Val> = HashMap::new();
    for &bi in &loop_blocks {
        for inst in &func.blocks[bi].insts {
            if let Some(v) = inst.defined() {
                val_map.insert(v, fresh());
            }
        }
    }
    // Append cloned loop blocks.
    let base_id = func.blocks.len() as u32;
    let mut block_map: HashMap<usize, u32> = HashMap::new();
    for (i, &bi) in loop_blocks.iter().enumerate() {
        block_map.insert(bi, base_id + i as u32);
    }
    let target_ok: HashMap<usize, usize> = checks.iter().map(|c| (c.block, c.ok)).collect();
    let mut cloned_blocks: Vec<IrBlock> = Vec::with_capacity(loop_blocks.len());
    for &bi in &loop_blocks {
        let old = func.blocks[bi].clone();
        let new_id = block_map[&bi];
        let mut new_insts = Vec::with_capacity(old.insts.len());
        for mut inst in old.insts {
            if let Some(old_d) = inst.defined() {
                set_inst_def(&mut inst, val_map[&old_d]);
            }
            inst.map_uses(|o| {
                if let Operand::Val(v) = o {
                    if let Some(nv) = val_map.get(v) {
                        *o = Operand::Val(*nv);
                    }
                }
            });
            if let Inst::Phi { incoming, .. } = &mut inst {
                for (_, pb) in incoming.iter_mut() {
                    if let Some(&nb) = block_map.get(&(*pb as usize)) {
                        *pb = nb;
                    }
                }
            }
            new_insts.push(inst);
        }
        let mut term = old.term;
        term.map_uses(|o| {
            if let Operand::Val(v) = o {
                if let Some(nv) = val_map.get(v) {
                    *o = Operand::Val(*nv);
                }
            }
        });
        if let Some(&ok_old) = target_ok.get(&bi) {
            term = Term::Br(block_map[&ok_old]);
        } else {
            match &mut term {
                Term::Br(t) => {
                    if let Some(&nb) = block_map.get(&(*t as usize)) {
                        *t = nb;
                    }
                }
                Term::CondBr { t, f: fb, .. } => {
                    if let Some(&nb) = block_map.get(&(*t as usize)) {
                        *t = nb;
                    }
                    if let Some(&nb) = block_map.get(&(*fb as usize)) {
                        *fb = nb;
                    }
                }
                _ => {}
            }
        }
        cloned_blocks.push(IrBlock { id: new_id, insts: new_insts, term });
    }
    // Add the fast-loop incoming edges to phis in blocks outside the loop.
    for (bi, b) in func.blocks.iter_mut().enumerate() {
        if loop_set.contains(&bi) {
            continue;
        }
        for inst in &mut b.insts {
            if let Inst::Phi { incoming, .. } = inst {
                let extras: Vec<(Operand, BlockId)> = incoming
                    .iter()
                    .filter(|(_, pb)| loop_set.contains(&(*pb as usize)))
                    .map(|(op, pb)| (remap_operand(op, &val_map), block_map[&(*pb as usize)]))
                    .collect();
                incoming.extend(extras);
            }
        }
    }
    func.blocks.extend(cloned_blocks);
    // Build the preheader guard from the proved range conditions.
    let mut guard_insts: Vec<Inst> = Vec::new();
    let mut load_cache: HashMap<(Val, u64), Val> = HashMap::new();
    let mut combined: Option<Operand> = None;
    for c in &checks {
        let len_op = match &c.len {
            LenSource::Op(op) => op.clone(),
            LenSource::Load { alloca, offset } => {
                let dst = *load_cache.entry((*alloca, *offset)).or_insert_with(|| {
                    let ptr = if *offset == 0 {
                        Operand::Val(*alloca)
                    } else {
                        let a = fresh();
                        guard_insts.push(Inst::Addr { dst: a, base: Operand::Val(*alloca), offset: *offset });
                        Operand::Val(a)
                    };
                    let l = fresh();
                    guard_insts.push(Inst::Load { dst: l, ptr, ty: IrTy::I64 });
                    l
                });
                Operand::Val(dst)
            }
        };
        let offset_zero = matches!(c.offset, Operand::Const(Const::Int(0)));
        let g = if offset_zero {
            let d = fresh();
            guard_insts.push(Inst::Cmp { dst: d, op: CmpOp::LeU, lhs: c.limit.clone(), rhs: len_op, ty: IrTy::I64 });
            Operand::Val(d)
        } else {
            // end = offset + limit; require no unsigned wrap and end <= len.
            let end = fresh();
            guard_insts.push(Inst::Bin { dst: end, op: BinOp::Add, lhs: c.offset.clone(), rhs: c.limit.clone(), ty: IrTy::I64 });
            let noovf = fresh();
            guard_insts.push(Inst::Cmp { dst: noovf, op: CmpOp::GeU, lhs: Operand::Val(end), rhs: c.offset.clone(), ty: IrTy::I64 });
            let fits = fresh();
            guard_insts.push(Inst::Cmp { dst: fits, op: CmpOp::LeU, lhs: Operand::Val(end), rhs: len_op, ty: IrTy::I64 });
            let both = fresh();
            guard_insts.push(Inst::Bin { dst: both, op: BinOp::And, lhs: Operand::Val(noovf), rhs: Operand::Val(fits), ty: IrTy::Bool });
            Operand::Val(both)
        };
        combined = Some(match combined {
            None => g,
            Some(prev) => {
                let d = fresh();
                guard_insts.push(Inst::Bin { dst: d, op: BinOp::And, lhs: prev, rhs: g, ty: IrTy::Bool });
                Operand::Val(d)
            }
        });
    }
    let guard = combined.expect("loop plan has at least one check");
    func.blocks[pre].insts.extend(guard_insts);
    func.blocks[pre].term = Term::CondBr {
        cond: guard,
        t: block_map[&header],
        f: header as BlockId,
    };
    checks.len() as u64
}

pub fn bce_loops(func: &mut IrFunction) -> u64 {
    let mut total = 0u64;
    for _ in 0..64 {
        let Some(plan) = find_loop_plan(func) else { break; };
        let n = apply_loop_plan(func, plan);
        if n == 0 {
            break;
        }
        total += n;
    }
    total
}

// ---------------------------------------------------------------------------
// Structural IR verifier
// ---------------------------------------------------------------------------

pub fn check_module(module: &IrModule) -> Result<(), String> {
    let known: HashSet<&str> = module
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .chain(module.externs.keys().map(|k| k.as_str()))
        .collect();
    for f in &module.functions {
        if f.blocks.is_empty() {
            return Err(format!("function '{}' has no blocks", f.name));
        }
        let n = f.blocks.len();
        for (bi, b) in f.blocks.iter().enumerate() {
            if b.id as usize != bi {
                return Err(format!("function '{}': block id {} is not at index {}", f.name, b.id, bi));
            }
            let mut seen_non_phi = false;
            for inst in &b.insts {
                match inst {
                    Inst::Phi { incoming, .. } => {
                        if seen_non_phi {
                            return Err(format!("function '{}': phi node is not at the start of block {}", f.name, b.id));
                        }
                        for (_, pb) in incoming {
                            if *pb as usize >= n {
                                return Err(format!("function '{}': phi incoming block {} does not exist", f.name, pb));
                            }
                        }
                    }
                    Inst::Call { callee, .. } => {
                        seen_non_phi = true;
                        if !known.contains(callee.as_str()) {
                            return Err(format!("function '{}': call to undeclared function '{}'", f.name, callee));
                        }
                    }
                    _ => seen_non_phi = true,
                }
            }
            match &b.term {
                Term::Br(t) => {
                    if *t as usize >= n {
                        return Err(format!("function '{}': branch target block {} does not exist", f.name, t));
                    }
                }
                Term::CondBr { t, f: fb, .. } => {
                    if *t as usize >= n || *fb as usize >= n {
                        return Err(format!("function '{}': conditional branch target does not exist", f.name));
                    }
                }
                Term::Return(_) | Term::Unreachable => {}
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Pipeline
// ---------------------------------------------------------------------------

fn bump(stats: &mut Vec<(String, u64)>, name: &str, n: u64) {
    if n == 0 {
        return;
    }
    if let Some(e) = stats.iter_mut().find(|(k, _)| k == name) {
        e.1 += n;
    } else {
        stats.push((name.to_string(), n));
    }
}

pub fn optimize_module(module: &mut IrModule, level: u32) {
    if level == 0 {
        module.opt_stats.push(("optimization".into(), 0));
        return;
    }
    let mut stats: Vec<(String, u64)> = Vec::new();
    for f in &mut module.functions {
        prune_unreachable(f);
        bump(&mut stats, "constant folding", simplify(f));
        prune_unreachable(f);
        bump(&mut stats, "dead code elimination", dce(f));
        bump(&mut stats, "mem2reg (allocas promoted)", mem2reg(f));
        bump(&mut stats, "constant folding", simplify(f));
        prune_unreachable(f);
        bump(&mut stats, "dead code elimination", dce(f));
        bump(&mut stats, "CSE", cse(f));
        bump(&mut stats, "dead code elimination", dce(f));
        prune_unreachable(f);
    }
    if level >= 2 {
        bump(&mut stats, "inlined calls", inline_module(module, 512));
    }
    for f in &mut module.functions {
        prune_unreachable(f);
        bump(&mut stats, "constant folding", simplify(f));
        prune_unreachable(f);
        bump(&mut stats, "dead code elimination", dce(f));
        bump(&mut stats, "CSE", cse(f));
        bump(&mut stats, "dead code elimination", dce(f));
        if level >= 2 {
            bump(&mut stats, "LICM hoisted instructions", licm(f));
        }
        if level >= 1 {
            bump(&mut stats, "bounds checks removed in loop fast paths", bce_loops(f));
        }
        bump(&mut stats, "constant folding", simplify(f));
        prune_unreachable(f);
        bump(&mut stats, "dead code elimination", dce(f));
        prune_unreachable(f);
    }
    module.opt_stats = stats;
}
