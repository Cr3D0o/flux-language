use std::collections::{HashMap, HashSet, VecDeque};

use crate::ir::*;
use crate::profile::PgoData;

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

fn dominators(func: &IrFunction) -> Vec<HashSet<usize>> {
    let n = func.blocks.len();
    let (preds, succs) = preds_succs(func);
    let mut dom: Vec<HashSet<usize>> = vec![HashSet::new(); n];
    if n == 0 {
        return dom;
    }
    // Compute a reverse postorder of reachable blocks. Processing blocks in
    // this order propagates dominator information along forward edges in one
    // pass, instead of making one pass per block along straight-line chains.
    let mut visited = vec![false; n];
    let mut postorder = Vec::with_capacity(n);
    let mut stack = vec![(0usize, 0usize)];
    visited[0] = true;
    while let Some((b, next)) = stack.last_mut() {
        if *next < succs[*b].len() {
            let s = succs[*b][*next];
            *next += 1;
            if !visited[s] {
                visited[s] = true;
                stack.push((s, 0));
            }
        } else {
            postorder.push(*b);
            stack.pop();
        }
    }
    let all: HashSet<usize> = (0..n).filter(|b| visited[*b]).collect();
    for b in 1..n {
        if visited[b] {
            dom[b] = all.clone();
        }
    }
    dom[0] = HashSet::from([0]);
    let mut changed = true;
    while changed {
        changed = false;
        for &b in postorder.iter().rev() {
            if b == 0 {
                continue;
            }
            let mut it = preds[b].iter().filter(|p| visited[**p]);
            let Some(&first) = it.next() else {
                continue;
            };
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
    if n == 0 {
        return false;
    }
    let vis = reachable_blocks(func);
    let (preds, _) = preds_succs(func);
    let mut changed = false;
    // A phi must have exactly one incoming value per actual predecessor edge
    // in the retained CFG. Filtering only by reachability left stale entries
    // when branch folding/threading removed one edge from a live predecessor.
    for b in 0..n {
        if !vis[b] {
            continue;
        }
        let pred_set: HashSet<u32> = preds[b]
            .iter()
            .copied()
            .filter(|p| *p < n && vis[*p])
            .map(|p| p as u32)
            .collect();
        for inst in &mut func.blocks[b].insts {
            if let Inst::Phi { incoming, .. } = inst {
                let before = incoming.len();
                let mut seen: HashSet<u32> = HashSet::new();
                incoming.retain(|(_, pb)| pred_set.contains(pb) && seen.insert(*pb));
                if incoming.len() != before {
                    changed = true;
                }
            }
        }
    }
    if vis.iter().all(|x| *x) {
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
                // Entries were validated against live predecessor edges above.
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
        (Operand::Const(Const::Bool(x)), Operand::Const(Const::Bool(y))) => {
            let r = match op {
                BinOp::And => *x && *y,
                BinOp::Or => *x || *y,
                BinOp::Xor => *x ^ *y,
                _ => return None,
            };
            Some(Operand::Const(Const::Bool(r)))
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
            if ty == IrTy::Bool {
                let ax = if let Operand::Const(Const::Bool(v)) = a { Some(*v) } else { None };
                let bx = if let Operand::Const(Const::Bool(v)) = b { Some(*v) } else { None };
                match op {
                    BinOp::And => {
                        if ax == Some(false) || bx == Some(false) { return Some(Operand::Const(Const::Bool(false))); }
                        if ax == Some(true) { return Some(b.clone()); }
                        if bx == Some(true) { return Some(a.clone()); }
                    }
                    BinOp::Or => {
                        if ax == Some(true) || bx == Some(true) { return Some(Operand::Const(Const::Bool(true))); }
                        if ax == Some(false) { return Some(b.clone()); }
                        if bx == Some(false) { return Some(a.clone()); }
                    }
                    BinOp::Xor => {
                        if ax == Some(false) { return Some(b.clone()); }
                        if bx == Some(false) { return Some(a.clone()); }
                    }
                    _ => {}
                }
                return None;
            }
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
            let same_int = a == b && matches!(a, Operand::Val(_));
            match op {
                BinOp::Add => {
                    if bx == Some(0) { return Some(a.clone()); }
                    if ax == Some(0) { return Some(b.clone()); }
                }
                BinOp::Sub => {
                    if bx == Some(0) { return Some(a.clone()); }
                    if same_int { return Some(Operand::int(0)); }
                }
                BinOp::Mul => {
                    if bx == Some(1) { return Some(a.clone()); }
                    if ax == Some(1) { return Some(b.clone()); }
                    if bx == Some(0) || ax == Some(0) { return Some(Operand::int(0)); }
                }
                BinOp::DivS | BinOp::DivU => {
                    if bx == Some(1) { return Some(a.clone()); }
                }
                BinOp::RemS | BinOp::RemU => {
                    if bx == Some(1) { return Some(Operand::int(0)); }
                }
                BinOp::And => {
                    if bx == Some(0) || ax == Some(0) { return Some(Operand::int(0)); }
                    if bx == Some(-1) { return Some(a.clone()); }
                    if ax == Some(-1) { return Some(b.clone()); }
                    if same_int { return Some(a.clone()); }
                }
                BinOp::Or => {
                    if bx == Some(0) { return Some(a.clone()); }
                    if ax == Some(0) { return Some(b.clone()); }
                    if bx == Some(-1) || ax == Some(-1) { return Some(Operand::int(-1)); }
                    if same_int { return Some(a.clone()); }
                }
                BinOp::Xor => {
                    if bx == Some(0) { return Some(a.clone()); }
                    if ax == Some(0) { return Some(b.clone()); }
                    if same_int { return Some(Operand::int(0)); }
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
            // Floating-point self comparisons depend on NaN and signed zero,
            // so only integer and boolean identities are folded here.
            if !ty.is_float() {
                if let (Operand::Val(x), Operand::Val(y)) = (a, b) {
                    if x == y {
                        let r = match op {
                            CmpOp::Eq | CmpOp::LeS | CmpOp::GeS | CmpOp::LeU | CmpOp::GeU => true,
                            CmpOp::Ne | CmpOp::LtS | CmpOp::GtS | CmpOp::LtU | CmpOp::GtU => false,
                            _ => return None,
                        };
                        return Some(Operand::Const(Const::Bool(r)));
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
    if from == to {
        return Some(a.clone());
    }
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
    if from == to {
        return Some(a.clone());
    }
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

// Structural identity for operands used by value-folding passes. Floats must
// compare by bit pattern: IEEE +0.0 == -0.0, but they produce different results
// for operations such as 1.0 / x and must never be merged by phi/SCCP folding.
fn operand_identical(a: &Operand, b: &Operand) -> bool {
    match (a, b) {
        (Operand::Val(x), Operand::Val(y)) => x == y,
        (Operand::Const(Const::Float(x)), Operand::Const(Const::Float(y))) => x.to_bits() == y.to_bits(),
        (Operand::Const(x), Operand::Const(y)) => x == y,
        _ => false,
    }
}

fn migrate_phi_incoming(func: &mut IrFunction) -> bool {
    let mut changed = false;
    for bi in 0..func.blocks.len() {
        let mut i = 0;
        while i < func.blocks[bi].insts.len() {
            let replacement: Option<(Val, Operand)> = match &func.blocks[bi].insts[i] {
                Inst::Phi { dst, incoming, .. } if !incoming.is_empty() => {
                    let mut non_self = incoming
                        .iter()
                        .map(|(o, _)| o)
                        .filter(|o| **o != Operand::Val(*dst));
                    let first = non_self.next().cloned();
                    match first {
                        Some(first) if non_self.all(|o| operand_identical(o, &first)) => Some((*dst, first)),
                        _ => None,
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
// Global value numbering with dominator-scoped expression tables. Values are
// hashed structurally instead of formatting temporary strings for every
// expression, which keeps the pass fast on large functions.
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum VOp {
    Val(Val),
    Int(i128),
    Float(u64),
    Bool(bool),
    Null,
    Undef,
    Func(String),
    Global(String),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum VKey {
    Bin(BinOp, IrTy, VOp, VOp),
    Un(UnOp, IrTy, VOp),
    Cmp(CmpOp, IrTy, VOp, VOp),
    Cast(CastOp, IrTy, IrTy, VOp),
    BitCast(IrTy, IrTy, VOp),
    Addr(VOp, u64),
    AddrIndex(VOp, VOp, u64),
}

fn vop(o: &Operand) -> VOp {
    match o {
        Operand::Val(v) => VOp::Val(*v),
        Operand::Const(Const::Int(i)) => VOp::Int(*i),
        Operand::Const(Const::Float(f)) => VOp::Float(f.to_bits()),
        Operand::Const(Const::Bool(b)) => VOp::Bool(*b),
        Operand::Const(Const::Null) => VOp::Null,
        Operand::Const(Const::Undef) => VOp::Undef,
        Operand::Const(Const::FuncPtr(s)) => VOp::Func(s.clone()),
        Operand::Const(Const::GlobalPtr(s)) => VOp::Global(s.clone()),
    }
}

fn cse_key(inst: &Inst) -> Option<VKey> {
    Some(match inst {
        Inst::Bin { op, lhs, rhs, ty, .. } => {
            let (mut a, mut b) = (vop(lhs), vop(rhs));
            let commutative = matches!(op, BinOp::Add | BinOp::Mul | BinOp::And | BinOp::Or | BinOp::Xor | BinOp::FAdd | BinOp::FMul);
            if commutative && a > b {
                std::mem::swap(&mut a, &mut b);
            }
            VKey::Bin(*op, *ty, a, b)
        }
        Inst::Un { op, val, ty, .. } => VKey::Un(*op, *ty, vop(val)),
        Inst::Cmp { op, lhs, rhs, ty, .. } => {
            let (mut a, mut b) = (vop(lhs), vop(rhs));
            let mut norm = *op;
            match norm {
                CmpOp::GtS => { norm = CmpOp::LtS; std::mem::swap(&mut a, &mut b); }
                CmpOp::GeS => { norm = CmpOp::LeS; std::mem::swap(&mut a, &mut b); }
                CmpOp::GtU => { norm = CmpOp::LtU; std::mem::swap(&mut a, &mut b); }
                CmpOp::GeU => { norm = CmpOp::LeU; std::mem::swap(&mut a, &mut b); }
                CmpOp::FGt => { norm = CmpOp::FLt; std::mem::swap(&mut a, &mut b); }
                CmpOp::FGe => { norm = CmpOp::FLe; std::mem::swap(&mut a, &mut b); }
                CmpOp::Eq | CmpOp::Ne | CmpOp::FEq | CmpOp::FNe if a > b => std::mem::swap(&mut a, &mut b),
                _ => {}
            }
            VKey::Cmp(norm, *ty, a, b)
        }
        Inst::Cast { op, val, from, to, .. } => VKey::Cast(*op, *from, *to, vop(val)),
        Inst::BitCast { val, from, to, .. } => VKey::BitCast(*from, *to, vop(val)),
        Inst::Addr { base, offset, .. } => VKey::Addr(vop(base), *offset),
        Inst::AddrIndex { base, index, stride, .. } => VKey::AddrIndex(vop(base), vop(index), *stride),
        _ => return None,
    })
}

fn gvn_dfs(
    b: usize,
    children: &[Vec<usize>],
    func: &IrFunction,
    table: &mut HashMap<VKey, Val>,
    replacements: &mut Vec<(Val, Operand)>,
    remove: &mut Vec<(usize, usize)>,
) {
    let mut inserted: Vec<VKey> = Vec::new();
    for (ii, inst) in func.blocks[b].insts.iter().enumerate() {
        let Some(dst) = inst.defined() else { continue };
        let Some(key) = cse_key(inst) else { continue };
        if let Some(prev) = table.get(&key) {
            if *prev != dst {
                replacements.push((dst, Operand::Val(*prev)));
                remove.push((b, ii));
            }
        } else {
            table.insert(key.clone(), dst);
            inserted.push(key);
        }
    }
    for &ch in &children[b] {
        gvn_dfs(ch, children, func, table, replacements, remove);
    }
    for k in inserted {
        table.remove(&k);
    }
}

pub fn cse(func: &mut IrFunction) -> u64 {
    let n = func.blocks.len();
    if n == 0 {
        return 0;
    }
    prune_unreachable(func);
    let n = func.blocks.len();
    let dom = dominators(func);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for b in 1..n {
        if dom[b].is_empty() {
            continue;
        }
        let mut idom = 0usize;
        let mut best = 0usize;
        for &d in &dom[b] {
            if d != b && dom[d].len() >= best {
                best = dom[d].len();
                idom = d;
            }
        }
        children[idom].push(b);
    }
    let mut table: HashMap<VKey, Val> = HashMap::new();
    let mut replacements: Vec<(Val, Operand)> = Vec::new();
    let mut remove: Vec<(usize, usize)> = Vec::new();
    gvn_dfs(0, &children, func, &mut table, &mut replacements, &mut remove);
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
    let mut hot_inlined = 0u64;
    inline_into_pgo(func, callees, budget, None, &mut hot_inlined)
}

fn inline_into_pgo(
    func: &mut IrFunction,
    callees: &HashMap<String, IrFunction>,
    budget: &mut usize,
    hot: Option<&HashSet<String>>,
    hot_inlined: &mut u64,
) -> u64 {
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
                    Inst::Call { dst: Some(d), .. } | Inst::CallIndirect { dst: Some(d), .. } => {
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
            if let Some(h) = hot {
                if h.contains(&func.name) || h.contains(&callee_name) {
                    *hot_inlined += 1;
                }
            }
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

/// Profile-guided inlining: hot callers are visited first and hot call sites
/// get a larger budget and a dedicated statistic. Semantics are identical to
/// normal inlining; the profile only changes which safe single-block helpers
/// receive the budget first.
pub fn inline_module_pgo(module: &mut IrModule, max_total: usize, pgo: &PgoData) -> (u64, u64) {
    let snapshot: HashMap<String, IrFunction> = module.functions.iter().map(|f| (f.name.clone(), f.clone())).collect();
    let hot = pgo.hot_functions.clone();
    let mut order: Vec<usize> = (0..module.functions.len()).collect();
    order.sort_by(|&a, &b| {
        let ha = hot.contains(&module.functions[a].name);
        let hb = hot.contains(&module.functions[b].name);
        hb.cmp(&ha).then(a.cmp(&b))
    });
    let mut budget = max_total;
    let mut total = 0u64;
    let mut hot_inlined = 0u64;
    for _round in 0..2 {
        for &idx in &order {
            if budget == 0 {
                break;
            }
            let f = &mut module.functions[idx];
            total += inline_into_pgo(f, &snapshot, &mut budget, Some(&hot), &mut hot_inlined);
        }
    }
    (total, hot_inlined)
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
        if !loop_blocks.iter().all(|b| dom[*b].contains(&header)) {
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
        // Hoist pure, speculatable instructions from any loop block. A pure
        // operation cannot trap, so moving it to the preheader is safe even
        // when the original block is conditional or the loop runs zero times.
        // Division/remainder and float-to-int casts are excluded because they
        // can trap or produce poison on a path that did not execute before.
        loop {
            let mut progress = false;
            for &lb in &loop_blocks {
                let insts = std::mem::take(&mut func.blocks[lb].insts);
                let mut keep = Vec::with_capacity(insts.len());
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
                        Inst::Cast { op, val, .. } => {
                            !matches!(op, CastOp::FPToSI | CastOp::FPToUI)
                                && operand_invariant(val, &defined_in_loop, &hoist_set)
                        }
                        Inst::BitCast { val, .. } => operand_invariant(val, &defined_in_loop, &hoist_set),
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
                        progress = true;
                    } else {
                        keep.push(inst);
                    }
                }
                func.blocks[lb].insts = keep;
            }
            if !progress {
                break;
            }
        }
        if !to_hoist.is_empty() {
            hoisted += to_hoist.len() as u64;
            let pre_insts = &mut func.blocks[pre].insts;
            pre_insts.extend(to_hoist);
            // The preheader terminator stays Br(header).
        }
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
        Inst::Call { dst: Some(d), .. } | Inst::CallIndirect { dst: Some(d), .. } => *d = v,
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

// ---------------------------------------------------------------------------
// Strength reduction and redundant cast/copy elimination
// ---------------------------------------------------------------------------

fn pow2_log(op: &Operand, ty: IrTy) -> Option<u32> {
    if let Operand::Const(Const::Int(v)) = op {
        if *v > 0 {
            let u = *v as u128;
            if u.is_power_of_two() {
                let l = u.trailing_zeros();
                if l > 0 && l < int_bits(ty) {
                    return Some(l);
                }
            }
        }
    }
    None
}

pub fn strength_reduce(func: &mut IrFunction) -> u64 {
    let mut count = 0u64;
    for b in &mut func.blocks {
        for inst in &mut b.insts {
            let change: Option<(BinOp, Operand, Operand)> = match inst {
                Inst::Bin { op, lhs, rhs, ty, .. } if ty.is_int() => match op {
                    BinOp::Mul => {
                        if let Some(l) = pow2_log(rhs, *ty) {
                            Some((BinOp::Shl, lhs.clone(), Operand::int(l as i128)))
                        } else if let Some(l) = pow2_log(lhs, *ty) {
                            Some((BinOp::Shl, rhs.clone(), Operand::int(l as i128)))
                        } else {
                            None
                        }
                    }
                    BinOp::DivU => pow2_log(rhs, *ty).map(|l| {
                        (BinOp::ShrU, lhs.clone(), Operand::int(l as i128))
                    }),
                    BinOp::RemU => pow2_log(rhs, *ty).map(|l| {
                        let bits = int_bits(*ty);
                        let mask = if bits == 32 { (1u64 << l) - 1 } else { ((1u128 << l) - 1) as u64 };
                        (BinOp::And, lhs.clone(), Operand::int(norm_int(mask as i128, *ty)))
                    }),
                    _ => None,
                },
                _ => None,
            };
            if let Some((new_op, new_lhs, new_rhs)) = change {
                if let Inst::Bin { op, lhs, rhs, .. } = inst {
                    *op = new_op;
                    *lhs = new_lhs;
                    *rhs = new_rhs;
                    count += 1;
                }
            }
        }
    }
    count
}

pub fn eliminate_redundant_casts(func: &mut IrFunction) -> u64 {
    let mut total = 0u64;
    for _ in 0..32 {
        let defs = defs_map(func);
        let mut replacements: Vec<(Val, Operand)> = Vec::new();
        let mut removes: Vec<(usize, usize)> = Vec::new();
        let mut modifies: Vec<(usize, usize, Inst)> = Vec::new();
        for (bi, b) in func.blocks.iter().enumerate() {
            for (ii, inst) in b.insts.iter().enumerate() {
                match inst {
                    Inst::Cast { dst, op, val: Operand::Val(v), from, to } => {
                        if let Some(&(db, di)) = defs.get(v) {
                            if let Inst::Cast { dst: _, op: inner_op, val: inner, from: in_from, to: in_to } = &func.blocks[db].insts[di] {
                                if in_to == from {
                                    match (op, inner_op) {
                                        (CastOp::Trunc, CastOp::ZExt)
                                        | (CastOp::Trunc, CastOp::SExt)
                                            if in_from == to => {
                                                replacements.push((*dst, inner.clone()));
                                                removes.push((bi, ii));
                                            }
                                        (CastOp::ZExt, CastOp::ZExt)
                                            if to.bits() > from.bits() && from.bits() > in_from.bits() => {
                                                modifies.push((bi, ii, Inst::Cast { dst: *dst, op: CastOp::ZExt, val: inner.clone(), from: *in_from, to: *to }));
                                            }
                                        (CastOp::SExt, CastOp::SExt)
                                            if to.bits() > from.bits() && from.bits() > in_from.bits() => {
                                                modifies.push((bi, ii, Inst::Cast { dst: *dst, op: CastOp::SExt, val: inner.clone(), from: *in_from, to: *to }));
                                            }
                                        (CastOp::Trunc, CastOp::Trunc)
                                            if in_from.bits() > from.bits() && from.bits() > to.bits() => {
                                                modifies.push((bi, ii, Inst::Cast { dst: *dst, op: CastOp::Trunc, val: inner.clone(), from: *in_from, to: *to }));
                                            }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    Inst::BitCast { dst, val: Operand::Val(v), from, to } => {
                        if let Some(&(db, di)) = defs.get(v) {
                            if let Inst::BitCast { dst: _, val: inner, from: in_from, to: in_to } = &func.blocks[db].insts[di] {
                                if in_to == from && in_from.bits() == to.bits() {
                                    if in_from == to {
                                        replacements.push((*dst, inner.clone()));
                                        removes.push((bi, ii));
                                    } else {
                                        modifies.push((bi, ii, Inst::BitCast { dst: *dst, val: inner.clone(), from: *in_from, to: *to }));
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if replacements.is_empty() && removes.is_empty() && modifies.is_empty() {
            break;
        }
        for (bi, ii, new_inst) in modifies {
            func.blocks[bi].insts[ii] = new_inst;
        }
        for (old, new) in &replacements {
            replace_uses(func, *old, new, None);
        }
        removes.sort_unstable();
        removes.dedup();
        for (bi, ii) in removes.iter().rev() {
            func.blocks[*bi].insts.remove(*ii);
        }
        total += (removes.len() + replacements.len()) as u64;
    }
    total
}

// ---------------------------------------------------------------------------
// Sparse conditional constant propagation (SCCP)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Lat {
    Top,
    Const(Operand),
    Bottom,
}

impl PartialEq for Lat {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Lat::Top, Lat::Top) | (Lat::Bottom, Lat::Bottom) => true,
            (Lat::Const(x), Lat::Const(y)) => operand_identical(x, y),
            _ => false,
        }
    }
}

fn lat_meet(a: Lat, b: Lat) -> Lat {
    match (a, b) {
        (Lat::Bottom, _) | (_, Lat::Bottom) => Lat::Bottom,
        (Lat::Top, x) | (x, Lat::Top) => x,
        (Lat::Const(x), Lat::Const(y)) if operand_identical(&x, &y) => Lat::Const(x),
        (Lat::Const(_), Lat::Const(_)) => Lat::Bottom,
    }
}

pub fn sccp(func: &mut IrFunction) -> u64 {
    let n = func.blocks.len();
    if n == 0 {
        return 0;
    }
    let mut lat: HashMap<Val, Lat> = HashMap::new();
    let mut use_blocks: HashMap<Val, Vec<usize>> = HashMap::new();
    for (bi, b) in func.blocks.iter().enumerate() {
        for inst in &b.insts {
            if let Some(d) = inst.defined() {
                lat.insert(d, Lat::Top);
            }
            inst.for_each_use(|v| {
                let e = use_blocks.entry(v).or_default();
                if !e.contains(&bi) {
                    e.push(bi);
                }
            });
        }
        b.term.for_each_use(|v| {
            let e = use_blocks.entry(v).or_default();
            if !e.contains(&bi) {
                e.push(bi);
            }
        });
    }
    // Parameters are runtime-defined values, not undefined lattice entries:
    // mark them overdefined so loop-carried phis cannot become constants.
    for p in &func.params {
        lat.insert(p.val, Lat::Bottom);
    }
    let mut executable = vec![false; n];
    let mut exec_edges: HashSet<(usize, usize)> = HashSet::new();
    let mut in_queue = vec![false; n];
    let mut queue: VecDeque<usize> = VecDeque::new();
    executable[0] = true;
    in_queue[0] = true;
    queue.push_back(0);
    let mut steps = 0usize;
    let mut changed_values: HashMap<usize, Vec<Val>> = HashMap::new();
    while let Some(b) = queue.pop_front() {
        in_queue[b] = false;
        steps += 1;
        if steps > 200_000 {
            break;
        }
        changed_values.entry(b).or_default().clear();
        let inst_count = func.blocks[b].insts.len();
        for ii in 0..inst_count {
            let inst = func.blocks[b].insts[ii].clone();
            let Some(dst) = inst.defined() else { continue };
            let new_lat = if let Inst::Phi { incoming, .. } = &inst {
                let mut acc: Option<Lat> = None;
                for (op, pb) in incoming {
                    let pb = *pb as usize;
                    if pb >= n || !exec_edges.contains(&(pb, b)) {
                        continue;
                    }
                    let item = match op {
                        Operand::Const(_) => Lat::Const(op.clone()),
                        Operand::Val(v) => lat.get(v).cloned().unwrap_or(Lat::Top),
                    };
                    acc = Some(match acc {
                        None => item,
                        Some(prev) => lat_meet(prev, item),
                    });
                }
                acc.unwrap_or(Lat::Top)
            } else {
                let mut subst = inst.clone();
                subst.map_uses(|o| {
                    if let Operand::Val(v) = o {
                        if let Some(Lat::Const(c)) = lat.get(v) {
                            *o = c.clone();
                        }
                    }
                });
                let folded = match &inst {
                    Inst::Bin { .. } | Inst::Un { .. } | Inst::Cmp { .. } | Inst::Cast { .. } | Inst::BitCast { .. } => {
                        fold_inst(&subst).and_then(|(_, o)| match o {
                            Operand::Const(c) => Some(Lat::Const(Operand::Const(c))),
                            _ => None,
                        })
                    }
                    _ => None,
                };
                if let Some(l) = folded {
                    l
                } else if !matches!(inst, Inst::Bin { .. } | Inst::Un { .. } | Inst::Cmp { .. } | Inst::Cast { .. } | Inst::BitCast { .. } | Inst::Addr { .. } | Inst::AddrIndex { .. }) {
                    Lat::Bottom
                } else {
                    let mut any_top = false;
                    let mut any_bottom = false;
                    inst.for_each_use(|v| match lat.get(&v) {
                        Some(Lat::Top) | None => any_top = true,
                        Some(Lat::Bottom) => any_bottom = true,
                        Some(Lat::Const(_)) => {}
                    });
                    if any_bottom {
                        Lat::Bottom
                    } else if any_top {
                        Lat::Top
                    } else {
                        Lat::Bottom
                    }
                }
            };
            let old = lat.get(&dst).cloned().unwrap_or(Lat::Top);
            if new_lat != old {
                lat.insert(dst, new_lat);
                changed_values.entry(b).or_default().push(dst);
            }
        }
        // Requeue users of changed values, including the current block.
        let mut requeue: Vec<usize> = Vec::new();
        if let Some(vals) = changed_values.get(&b) {
            for v in vals {
                if let Some(us) = use_blocks.get(v) {
                    for &ub in us {
                        if !requeue.contains(&ub) {
                            requeue.push(ub);
                        }
                    }
                }
            }
        }
        let push_block = |target: usize, exec: &mut Vec<bool>, in_q: &mut Vec<bool>, q: &mut VecDeque<usize>| {
            if target < exec.len() && !in_q[target] {
                in_q[target] = true;
                q.push_back(target);
            }
        };
        let edge_and_push = |from: usize, to: usize, edges: &mut HashSet<(usize, usize)>, exec: &mut Vec<bool>, in_q: &mut Vec<bool>, q: &mut VecDeque<usize>| {
            if to >= exec.len() {
                return;
            }
            let inserted = edges.insert((from, to));
            let new_block = !exec[to];
            exec[to] = true;
            if inserted || new_block {
                if !in_q[to] {
                    in_q[to] = true;
                    q.push_back(to);
                }
            }
        };
        match func.blocks[b].term.clone() {
            Term::Br(t) => {
                edge_and_push(b, t as usize, &mut exec_edges, &mut executable, &mut in_queue, &mut queue);
            }
            Term::CondBr { cond, t, f } => {
                let known = match &cond {
                    Operand::Const(Const::Bool(v)) => Some(*v),
                    Operand::Val(v) => match lat.get(v) {
                        Some(Lat::Const(Operand::Const(Const::Bool(bv)))) => Some(*bv),
                        _ => None,
                    },
                    _ => None,
                };
                match known {
                    Some(true) => edge_and_push(b, t as usize, &mut exec_edges, &mut executable, &mut in_queue, &mut queue),
                    Some(false) => edge_and_push(b, f as usize, &mut exec_edges, &mut executable, &mut in_queue, &mut queue),
                    None => {
                        edge_and_push(b, t as usize, &mut exec_edges, &mut executable, &mut in_queue, &mut queue);
                        edge_and_push(b, f as usize, &mut exec_edges, &mut executable, &mut in_queue, &mut queue);
                    }
                }
            }
            _ => {}
        }
        for ub in requeue {
            push_block(ub, &mut executable, &mut in_queue, &mut queue);
        }
    }
    // Apply the final constant lattice to all uses.
    let mut applied = 0u64;
    let mut repl: Vec<(Val, Operand)> = lat
        .iter()
        .filter_map(|(v, l)| match l {
            Lat::Const(c) => Some((*v, c.clone())),
            _ => None,
        })
        .collect();
    repl.sort_by_key(|(v, _)| *v);
    for (old, c) in repl {
        for b in &mut func.blocks {
            for inst in &mut b.insts {
                inst.map_uses(|o| {
                    if *o == Operand::Val(old) {
                        *o = c.clone();
                        applied += 1;
                    }
                });
            }
            b.term.map_uses(|o| {
                if *o == Operand::Val(old) {
                    *o = c.clone();
                    applied += 1;
                }
            });
        }
    }
    applied
}

// ---------------------------------------------------------------------------
// Dead store elimination (local, alias-conservative)
// ---------------------------------------------------------------------------

fn ty_store_bytes(ty: IrTy) -> u64 {
    ((ty.bits() as u64) + 7) / 8
}

fn access_span(func: &IrFunction, defs: &HashMap<Val, (usize, usize)>, ptr: &Operand, ty: IrTy) -> Option<(Val, u64, u64)> {
    let (root, off) = trace_alloca_offset(func, defs, ptr)?;
    Some((root, off, ty_store_bytes(ty)))
}

fn spans_may_alias(a: Option<(Val, u64, u64)>, b: Option<(Val, u64, u64)>) -> bool {
    match (a, b) {
        (Some((r1, o1, s1)), Some((r2, o2, s2))) => {
            r1 == r2 && o1 < o2.saturating_add(s2) && o2 < o1.saturating_add(s1)
        }
        _ => true,
    }
}

pub fn dse(func: &mut IrFunction) -> u64 {
    let defs = defs_map(func);
    let mut non_escape: HashMap<Val, bool> = HashMap::new();
    let mut dead: Vec<(usize, usize)> = Vec::new();
    for (bi, b) in func.blocks.iter().enumerate() {
        let mut pending: Vec<(usize, Option<(Val, u64, u64)>, Operand, IrTy)> = Vec::new();
        for (ii, inst) in b.insts.iter().enumerate() {
            match inst {
                Inst::Load { ptr, ty, .. } => {
                    let load_span = access_span(func, &defs, ptr, *ty);
                    pending.retain(|(_, sp, _, _)| !spans_may_alias(*sp, load_span));
                }
                Inst::Store { ptr, ty, .. } => {
                    let new_span = access_span(func, &defs, ptr, *ty);
                    let new_bytes = ty_store_bytes(*ty);
                    pending.retain(|(idx, old_span, old_ptr, old_ty)| {
                        let old_bytes = ty_store_bytes(*old_ty);
                        let full_overwrite = match (*old_span, new_span) {
                            (Some((r1, o1, s1)), Some((r2, o2, s2))) => {
                                r1 == r2 && o1 >= o2 && o1.saturating_add(s1) <= o2.saturating_add(s2)
                            }
                            _ => old_ptr == ptr && new_bytes >= old_bytes,
                        };
                        if full_overwrite {
                            dead.push((bi, *idx));
                            false
                        } else {
                            true
                        }
                    });
                    pending.push((ii, new_span, ptr.clone(), *ty));
                }
                Inst::Call { .. } | Inst::CallIndirect { .. } => {
                    pending.retain(|(_, sp, _, _)| {
                        if let Some((root, _, _)) = sp {
                            *non_escape.entry(*root).or_insert_with(|| alloca_is_non_escaping(func, *root))
                        } else {
                            false
                        }
                    });
                }
                Inst::Memcpy { src, size, .. } => {
                    let src_span = trace_alloca_offset(func, &defs, src).map(|(root, off)| (root, off, *size));
                    pending.retain(|(_, sp, _, _)| !spans_may_alias(*sp, src_span));
                }
                _ => {}
            }
        }
    }
    dead.sort_unstable();
    dead.dedup();
    let count = dead.len() as u64;
    for (bi, ii) in dead.into_iter().rev() {
        func.blocks[bi].insts.remove(ii);
    }
    count
}

// ---------------------------------------------------------------------------
// Control-flow simplification: block merging and empty-block threading
// ---------------------------------------------------------------------------

pub fn simplify_cfg(func: &mut IrFunction) -> u64 {
    let mut total = 0u64;
    for _ in 0..4096 {
        prune_unreachable(func);
        let n = func.blocks.len();
        if n <= 1 {
            break;
        }
        let (preds, _) = preds_succs(func);
        let dom = dominators(func);
        let mut changed = false;
        for b in 1..n {
            if preds[b].len() != 1 {
                continue;
            }
            let p = preds[b][0];
            if p == b || p >= n {
                continue;
            }
            if !matches!(func.blocks[p].term, Term::Br(t) if t as usize == b) {
                continue;
            }
            let phi_dsts: HashSet<Val> = func.blocks[b]
                .insts
                .iter()
                .filter_map(|inst| match inst {
                    Inst::Phi { dst, .. } => Some(*dst),
                    _ => None,
                })
                .collect();
            let mut repls: Vec<(Val, Operand)> = Vec::new();
            let mut ok = true;
            for inst in &func.blocks[b].insts {
                if let Inst::Phi { dst, incoming, .. } = inst {
                    let Some((op, _)) = incoming.iter().find(|(_, pb)| *pb as usize == p) else {
                        ok = false;
                        break;
                    };
                    if *op == Operand::Val(*dst) {
                        ok = false;
                        break;
                    }
                    if let Operand::Val(v) = op {
                        if phi_dsts.contains(v) {
                            ok = false;
                            break;
                        }
                    }
                    repls.push((*dst, op.clone()));
                }
            }
            if !ok {
                continue;
            }
            for (old, new) in &repls {
                replace_uses(func, *old, new, None);
            }
            let mut moved = Vec::new();
            for inst in std::mem::take(&mut func.blocks[b].insts) {
                if !matches!(inst, Inst::Phi { .. }) {
                    moved.push(inst);
                }
            }
            let new_term = std::mem::replace(&mut func.blocks[b].term, Term::Unreachable);
            for blk in &mut func.blocks {
                for inst in &mut blk.insts {
                    if let Inst::Phi { incoming, .. } = inst {
                        for (_, pb) in incoming.iter_mut() {
                            if *pb as usize == b {
                                *pb = p as BlockId;
                            }
                        }
                    }
                }
            }
            func.blocks[p].insts.extend(moved);
            func.blocks[p].term = new_term;
            total += 1;
            changed = true;
            break;
        }
        if changed {
            continue;
        }
        for b in 1..n {
            if !func.blocks[b].insts.is_empty() {
                continue;
            }
            let t = match func.blocks[b].term {
                Term::Br(t) if t as usize != b => t as usize,
                _ => continue,
            };
            if t >= n {
                continue;
            }
            // Keep dedicated preheader blocks for loop headers. LICM and
            // bounds-check versioning place guards and invariants in them.
            if preds[t].iter().any(|q| *q != b && dom[*q].contains(&t)) {
                continue;
            }
            let mut unique_preds = preds[b].clone();
            unique_preds.sort_unstable();
            unique_preds.dedup();
            if unique_preds.is_empty() || unique_preds.len() != preds[b].len() {
                continue;
            }
            if unique_preds.iter().any(|p| preds[t].contains(p)) {
                continue;
            }
            for &p in &unique_preds {
                match &mut func.blocks[p].term {
                    Term::Br(x) if *x as usize == b => *x = t as u32,
                    Term::CondBr { t: tt, f: ff, .. } => {
                        if *tt as usize == b {
                            *tt = t as u32;
                        }
                        if *ff as usize == b {
                            *ff = t as u32;
                        }
                    }
                    _ => {}
                }
            }
            for blk in 0..n {
                for inst in &mut func.blocks[blk].insts {
                    if let Inst::Phi { incoming, .. } = inst {
                        if let Some(pos) = incoming.iter().position(|(_, pb)| *pb as usize == b) {
                            let (val, _) = incoming[pos].clone();
                            incoming.remove(pos);
                            for &p in &unique_preds {
                                incoming.push((val.clone(), p as u32));
                            }
                        }
                    }
                }
            }
            func.blocks[b].term = Term::Unreachable;
            total += 1;
            changed = true;
            break;
        }
        if !changed {
            break;
        }
    }
    total
}

// Thread branch facts through single-predecessor edges. When a block is the
// true or false target of a conditional branch, a repeated test of the same
// boolean value has a known outcome on that edge.
pub fn fold_redundant_branches(func: &mut IrFunction) -> u64 {
    let mut total = 0u64;
    for _ in 0..64 {
        prune_unreachable(func);
        let (preds, _) = preds_succs(func);
        let mut changed = false;
        for b in 1..func.blocks.len() {
            if preds[b].len() != 1 {
                continue;
            }
            let p = preds[b][0];
            if p == b {
                continue;
            }
            let (cv, truth) = match &func.blocks[p].term {
                Term::CondBr { cond: Operand::Val(cv), t, f } if t != f => {
                    if *t as usize == b {
                        (*cv, true)
                    } else if *f as usize == b {
                        (*cv, false)
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            let replacement = match &func.blocks[b].term {
                Term::CondBr { cond: Operand::Val(c2), t, f } if *c2 == cv && t != f => {
                    Some(if truth { *t } else { *f })
                }
                _ => None,
            };
            if let Some(t) = replacement {
                func.blocks[b].term = Term::Br(t);
                total += 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Function specialisation on constant arguments
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Hash)]
enum SpecVal {
    Int(i128),
    Bool(bool),
    Float(u64),
}

fn spec_key_arg(op: &Operand) -> Option<SpecVal> {
    match op {
        Operand::Const(Const::Int(v)) => Some(SpecVal::Int(*v)),
        Operand::Const(Const::Bool(v)) => Some(SpecVal::Bool(*v)),
        Operand::Const(Const::Float(v)) => Some(SpecVal::Float(v.to_bits())),
        _ => None,
    }
}

pub fn specialize_module(module: &mut IrModule, budget: usize) -> (u64, u64) {
    specialize_module_impl(module, budget, 4, None)
}

/// PGO-guided workload specialisation: processes hot functions first and
/// allows a larger clone budget for hot call sites. Each clone still replaces
/// only proven-constant arguments, so behaviour is unchanged.
pub fn specialize_module_pgo(module: &mut IrModule, budget: usize, pgo: &PgoData) -> (u64, u64) {
    let hot = pgo.hot_functions.clone();
    specialize_module_impl(module, budget, 8, Some(&hot))
}

fn specialize_module_impl(module: &mut IrModule, budget: usize, per_callee_limit: usize, hot: Option<&HashSet<String>>) -> (u64, u64) {
    let mut originals: Vec<IrFunction> = module.functions.clone();
    if let Some(h) = hot {
        // Visit hot callers first so their constant-argument patterns consume
        // the specialisation budget before cold call sites.
        originals.sort_by(|a, b| h.contains(&b.name).cmp(&h.contains(&a.name)));
    }
    let names: HashSet<String> = originals.iter().map(|f| f.name.clone()).collect();
    let callable: HashMap<String, IrFunction> = originals
        .iter()
        .filter(|f| {
            if f.name == "main" || f.name.starts_with("__flux") {
                return false;
            }
            let insts: usize = f.blocks.iter().map(|b| b.insts.len()).sum();
            if f.params.is_empty() || f.params.len() > 8 || f.blocks.len() > 16 || insts > 96 {
                return false;
            }
            !f.blocks.iter().any(|b| b.insts.iter().any(|inst| matches!(inst, Inst::Call { callee, .. } if *callee == f.name)))
        })
        .map(|f| (f.name.clone(), f.clone()))
        .collect();
    let mut patterns: HashMap<(String, Vec<Option<SpecVal>>), (String, Vec<Option<Const>>, Vec<usize>)> = HashMap::new();
    let mut per_callee: HashMap<String, usize> = HashMap::new();
    let mut clones: Vec<IrFunction> = Vec::new();
    for f in originals.iter() {
        for b in f.blocks.iter() {
            for inst in &b.insts {
                if let Inst::Call { callee, args, .. } = inst {
                    let Some(callee_fn) = callable.get(callee) else { continue };
                    if args.len() != callee_fn.params.len() {
                        continue;
                    }
                    let mut pattern: Vec<Option<SpecVal>> = Vec::with_capacity(args.len());
                    let mut consts: Vec<Option<Const>> = Vec::with_capacity(args.len());
                    let mut any = false;
                    for a in args {
                        match spec_key_arg(a) {
                            Some(k) => {
                                any = true;
                                pattern.push(Some(k));
                                if let Operand::Const(c) = a {
                                    consts.push(Some(c.clone()));
                                } else {
                                    consts.push(None);
                                }
                            }
                            None => {
                                pattern.push(None);
                                consts.push(None);
                            }
                        }
                    }
                    if !any {
                        continue;
                    }
                    let key = (callee.clone(), pattern);
                    if patterns.contains_key(&key) {
                        continue;
                    }
                    if clones.len() >= budget || *per_callee.get(callee).unwrap_or(&0) >= per_callee_limit {
                        continue;
                    }
                    let drop_idx: Vec<usize> = consts
                        .iter()
                        .enumerate()
                        .filter_map(|(i, c)| if c.is_some() { Some(i) } else { None })
                        .collect();
                    if drop_idx.is_empty() {
                        continue;
                    }
                    let mut n = 0u32;
                    let new_name = loop {
                        let cand = format!("__flux_spec_{n}_{}", callee);
                        if !names.contains(&cand) && !clones.iter().any(|f| f.name == cand) {
                            break cand;
                        }
                        n += 1;
                    };
                    let mut clone = callee_fn.clone();
                    let mut new_params = Vec::new();
                    for (pi, p) in callee_fn.params.iter().enumerate() {
                        if let Some(Some(c)) = consts.get(pi) {
                            replace_uses(&mut clone, p.val, &Operand::Const(c.clone()), None);
                        } else {
                            new_params.push(p.clone());
                        }
                    }
                    clone.params = new_params;
                    clone.name = new_name.clone();
                    *per_callee.entry(callee.clone()).or_insert(0) += 1;
                    patterns.insert(key, (new_name, consts, drop_idx));
                    clones.push(clone);
                }
            }
        }
    }
    let mut applied = 0u64;
    // Apply call-site rewrites by scanning the original functions. Cloned
    // functions keep their original call sites so recursion cannot grow.
    for f in module.functions.iter_mut().take(originals.len()) {
        for b in &mut f.blocks {
            for inst in &mut b.insts {
                if let Inst::Call { callee, args, .. } = inst {
                    if !callable.contains_key(callee) || args.len() != callable[callee].params.len() {
                        continue;
                    }
                    let mut pattern: Vec<Option<SpecVal>> = Vec::with_capacity(args.len());
                    let mut any = false;
                    for a in args.iter() {
                        match spec_key_arg(a) {
                            Some(k) => {
                                any = true;
                                pattern.push(Some(k));
                            }
                            None => pattern.push(None),
                        }
                    }
                    if !any {
                        continue;
                    }
                    if let Some((new_name, _, drop_idx)) = patterns.get(&(callee.clone(), pattern)) {
                        *callee = new_name.clone();
                        let mut kept = Vec::with_capacity(args.len());
                        for (ai, a) in args.iter().enumerate() {
                            if !drop_idx.contains(&ai) {
                                kept.push(a.clone());
                            }
                        }
                        *args = kept;
                        applied += 1;
                    }
                }
            }
        }
    }
    let clone_count = clones.len() as u64;
    module.functions.extend(clones);
    (clone_count, applied)
}

// ---------------------------------------------------------------------------
// Compile-time dead function elimination
// ---------------------------------------------------------------------------

fn scan_operand_ref(op: &Operand, out: &mut Vec<String>) {
    if let Operand::Const(Const::FuncPtr(n)) | Operand::Const(Const::GlobalPtr(n)) = op {
        out.push(n.clone());
    }
}

fn scan_inst_refs(inst: &Inst, out: &mut Vec<String>) {
    match inst {
        Inst::Alloca { .. } => {}
        Inst::Load { ptr, .. } => scan_operand_ref(ptr, out),
        Inst::Store { ptr, val, .. } => {
            scan_operand_ref(ptr, out);
            scan_operand_ref(val, out);
        }
        Inst::Bin { lhs, rhs, .. } => {
            scan_operand_ref(lhs, out);
            scan_operand_ref(rhs, out);
        }
        Inst::Un { val, .. } | Inst::Cast { val, .. } | Inst::BitCast { val, .. } => scan_operand_ref(val, out),
        Inst::Cmp { lhs, rhs, .. } => {
            scan_operand_ref(lhs, out);
            scan_operand_ref(rhs, out);
        }
        Inst::Addr { base, .. } => scan_operand_ref(base, out),
        Inst::AddrIndex { base, index, .. } => {
            scan_operand_ref(base, out);
            scan_operand_ref(index, out);
        }
        Inst::Call { callee, args, .. } => {
            out.push(callee.clone());
            for a in args {
                scan_operand_ref(a, out);
            }
        }
        Inst::CallIndirect { callee, args, .. } => {
            scan_operand_ref(callee, out);
            for a in args {
                scan_operand_ref(a, out);
            }
        }
        Inst::Memcpy { dst, src, .. } => {
            scan_operand_ref(dst, out);
            scan_operand_ref(src, out);
        }
        Inst::Phi { incoming, .. } => {
            for (o, _) in incoming {
                scan_operand_ref(o, out);
            }
        }
    }
}

pub fn remove_unused_functions(module: &mut IrModule) -> u64 {
    if module.functions.len() <= 1 || !module.functions.iter().any(|f| f.name == "main") {
        return 0;
    }
    let known: HashSet<String> = module.functions.iter().map(|f| f.name.clone()).collect();
    let mut used: HashSet<String> = HashSet::from(["main".to_string()]);
    loop {
        let mut refs: Vec<String> = Vec::new();
        for f in &module.functions {
            if !used.contains(&f.name) {
                continue;
            }
            for b in &f.blocks {
                for inst in &b.insts {
                    scan_inst_refs(inst, &mut refs);
                }
                match &b.term {
                    Term::CondBr { cond, .. } => scan_operand_ref(cond, &mut refs),
                    Term::Return(Some(v)) => scan_operand_ref(v, &mut refs),
                    _ => {}
                }
            }
        }
        let mut changed = false;
        for r in refs {
            if known.contains(&r) && used.insert(r) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let before = module.functions.len();
    module.functions.retain(|f| used.contains(&f.name));
    (before - module.functions.len()) as u64
}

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
        if f.entry != 0 {
            return Err(format!("function '{}': entry block must be 0", f.name));
        }
        let n = f.blocks.len();
        let mut actual_preds: Vec<HashSet<BlockId>> = vec![HashSet::new(); n];
        for b in &f.blocks {
            for s in b.term.successors() {
                if (s as usize) < n {
                    actual_preds[s as usize].insert(b.id);
                }
            }
        }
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
                        let mut incoming_preds: HashSet<BlockId> = HashSet::new();
                        for (_, pb) in incoming {
                            if *pb as usize >= n {
                                return Err(format!("function '{}': phi incoming block {} does not exist", f.name, pb));
                            }
                            if !actual_preds[bi].contains(pb) {
                                return Err(format!(
                                    "function '{}': phi incoming block {} is not a predecessor of block {}",
                                    f.name, pb, b.id
                                ));
                            }
                            if !incoming_preds.insert(*pb) {
                                return Err(format!(
                                    "function '{}': duplicate phi incoming block {} in block {}",
                                    f.name, pb, b.id
                                ));
                            }
                        }
                        for p in &actual_preds[bi] {
                            if !incoming_preds.contains(p) {
                                return Err(format!(
                                    "function '{}': phi node in block {} is missing predecessor {}",
                                    f.name, b.id, p
                                ));
                            }
                        }
                    }
                    Inst::Call { callee, .. } => {
                        seen_non_phi = true;
                        if !known.contains(callee.as_str()) {
                            return Err(format!("function '{}': call to undeclared function '{}'", f.name, callee));
                        }
                    }
                    Inst::CallIndirect { args, arg_tys, .. } => {
                        seen_non_phi = true;
                        if args.len() != arg_tys.len() {
                            return Err(format!(
                                "function '{}': indirect call in block {} has {} argument(s) but {} type(s)",
                                f.name, b.id, args.len(), arg_tys.len()
                            ));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sccp_lattice_preserves_signed_zero() {
        let pos = Lat::Const(Operand::Const(Const::Float(0.0)));
        let neg = Lat::Const(Operand::Const(Const::Float(-0.0)));
        assert!(pos != neg);
        assert_eq!(lat_meet(pos.clone(), neg.clone()), Lat::Bottom);
        assert_eq!(lat_meet(pos.clone(), pos.clone()), pos);
        let same_neg = Lat::Const(Operand::Const(Const::Float(-0.0)));
        assert_eq!(lat_meet(neg.clone(), same_neg), neg);
    }

    #[test]
    fn prune_removes_stale_phi_edge_and_verifier_rejects_it() {
        let mut func = IrFunction {
            name: "f".into(),
            params: Vec::new(),
            ret: IrTy::I64,
            entry: 0,
            blocks: vec![
                IrBlock {
                    id: 0,
                    insts: Vec::new(),
                    term: Term::CondBr { cond: Operand::Const(Const::Bool(true)), t: 1, f: 2 },
                },
                IrBlock { id: 1, insts: Vec::new(), term: Term::Br(3) },
                IrBlock { id: 2, insts: Vec::new(), term: Term::Br(4) },
                IrBlock {
                    id: 3,
                    insts: vec![Inst::Phi {
                        dst: 1,
                        ty: IrTy::I64,
                        incoming: vec![(Operand::int(7), 1), (Operand::int(9), 2)],
                    }],
                    term: Term::Return(Some(Operand::Val(1))),
                },
                IrBlock { id: 4, insts: Vec::new(), term: Term::Return(Some(Operand::int(0))) },
            ],
        };
        let mut module = IrModule::new();
        module.functions.push(func.clone());
        assert!(check_module(&module).is_err());
        assert!(prune_unreachable(&mut func));
        let phi = func
            .blocks
            .iter()
            .find_map(|b| {
                b.insts.iter().find_map(|i| match i {
                    Inst::Phi { incoming, .. } => Some(incoming.clone()),
                    _ => None,
                })
            });
        assert_eq!(phi, Some(vec![(Operand::int(7), 1)]));
        module.functions = vec![func];
        assert!(check_module(&module).is_ok());
    }

    #[test]
    fn trivial_phi_does_not_merge_signed_zero() {
        let mut func = IrFunction {
            name: "f".into(),
            params: Vec::new(),
            ret: IrTy::F64,
            entry: 0,
            blocks: vec![
                IrBlock { id: 0, insts: Vec::new(), term: Term::Br(1) },
                IrBlock {
                    id: 1,
                    insts: vec![Inst::Phi {
                        dst: 1,
                        ty: IrTy::F64,
                        incoming: vec![(Operand::Const(Const::Float(0.0)), 0), (Operand::Const(Const::Float(-0.0)), 0)],
                    }],
                    term: Term::Return(Some(Operand::Val(1))),
                },
            ],
        };
        assert!(!migrate_phi_incoming(&mut func));
    }
}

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
    optimize_module_with_pgo(module, level, None);
}

pub fn optimize_module_with_pgo(module: &mut IrModule, level: u32, pgo: Option<&PgoData>) {
    if level == 0 {
        module.opt_stats.push(("optimization".into(), 0));
        if let Some(p) = pgo {
            bump(&mut module.opt_stats, "PGO profile loaded (function records)", p.funcs.len() as u64);
        }
        return;
    }
    let mut stats: Vec<(String, u64)> = Vec::new();
    if let Some(p) = pgo {
        bump(&mut stats, "PGO profile loaded (function records)", p.funcs.len() as u64);
        bump(&mut stats, "PGO hot functions", p.hot_functions.len() as u64);
        bump(&mut stats, "PGO branch sites with weights", p.branch_hint_count());
    }
    if level >= 2 {
        bump(&mut stats, "unused functions removed", remove_unused_functions(module));
    }
    for f in &mut module.functions {
        prune_unreachable(f);
        bump(&mut stats, "constant folding", simplify(f));
        bump(&mut stats, "CFG simplifications", simplify_cfg(f));
        bump(&mut stats, "redundant branches removed", fold_redundant_branches(f));
        prune_unreachable(f);
        bump(&mut stats, "dead code elimination", dce(f));
        bump(&mut stats, "mem2reg (allocas promoted)", mem2reg(f));
        bump(&mut stats, "constant folding", simplify(f));
        bump(&mut stats, "strength reduction", strength_reduce(f));
        bump(&mut stats, "redundant casts removed", eliminate_redundant_casts(f));
        prune_unreachable(f);
        bump(&mut stats, "SCCP constants propagated", sccp(f));
        prune_unreachable(f);
        bump(&mut stats, "constant folding", simplify(f));
        bump(&mut stats, "CFG simplifications", simplify_cfg(f));
        bump(&mut stats, "redundant branches removed", fold_redundant_branches(f));
        prune_unreachable(f);
        bump(&mut stats, "dead code elimination", dce(f));
        bump(&mut stats, "GVN/CSE", cse(f));
        bump(&mut stats, "dead stores removed", dse(f));
        bump(&mut stats, "redundant casts removed", eliminate_redundant_casts(f));
        bump(&mut stats, "dead code elimination", dce(f));
        prune_unreachable(f);
    }
    if level >= 2 {
        let (specs, calls) = if let Some(p) = pgo {
            specialize_module_pgo(module, 64, p)
        } else {
            specialize_module(module, 32)
        };
        bump(&mut stats, "functions specialised", specs);
        bump(&mut stats, "specialised call sites", calls);
        if pgo.is_some() && specs > 0 {
            bump(&mut stats, "PGO workload specialisation clones", specs);
        }
        if let Some(p) = pgo {
            let (inlined, hot_inlined) = inline_module_pgo(module, 512, p);
            bump(&mut stats, "inlined calls", inlined);
            bump(&mut stats, "PGO hot inlined calls", hot_inlined);
        } else {
            bump(&mut stats, "inlined calls", inline_module(module, 512));
        }
    }
    for f in &mut module.functions {
        prune_unreachable(f);
        bump(&mut stats, "constant folding", simplify(f));
        bump(&mut stats, "CFG simplifications", simplify_cfg(f));
        bump(&mut stats, "redundant branches removed", fold_redundant_branches(f));
        prune_unreachable(f);
        bump(&mut stats, "dead code elimination", dce(f));
        bump(&mut stats, "strength reduction", strength_reduce(f));
        bump(&mut stats, "redundant casts removed", eliminate_redundant_casts(f));
        bump(&mut stats, "GVN/CSE", cse(f));
        bump(&mut stats, "dead stores removed", dse(f));
        bump(&mut stats, "dead code elimination", dce(f));
        if level >= 2 {
            bump(&mut stats, "LICM hoisted instructions", licm(f));
        }
        if level >= 1 {
            bump(&mut stats, "bounds checks removed in loop fast paths", bce_loops(f));
        }
        bump(&mut stats, "constant folding", simplify(f));
        bump(&mut stats, "CFG simplifications", simplify_cfg(f));
        bump(&mut stats, "redundant branches removed", fold_redundant_branches(f));
        prune_unreachable(f);
        bump(&mut stats, "SCCP constants propagated", sccp(f));
        bump(&mut stats, "constant folding", simplify(f));
        bump(&mut stats, "dead code elimination", dce(f));
        prune_unreachable(f);
    }
    if let Some(p) = pgo {
        // PGO hot-loop pass: rerun loop optimisation on measured hot functions,
        // including at opt level 1 where LICM is normally disabled. Every pass
        // below is semantics-preserving and follows the same IR verifier.
        let mut hot_funcs = 0u64;
        let mut hot_passes = 0u64;
        for f in &mut module.functions {
            if !p.is_hot(&f.name) {
                continue;
            }
            hot_funcs += 1;
            let before = hot_passes;
            hot_passes += licm(f);
            hot_passes += bce_loops(f);
            hot_passes += strength_reduce(f);
            if hot_passes != before {
                simplify(f);
                simplify_cfg(f);
                dce(f);
            }
        }
        bump(&mut stats, "PGO hot-loop functions", hot_funcs);
        bump(&mut stats, "PGO hot-loop passes", hot_funcs * 3);
        bump(&mut stats, "PGO hot-loop optimizations", hot_passes);
        if p.prefer_cpu_sched {
            bump(&mut stats, "PGO CPU scheduler hint", 1);
        }
    }
    if level >= 2 {
        bump(&mut stats, "unused functions removed", remove_unused_functions(module));
    }
    module.opt_stats = stats;
}
