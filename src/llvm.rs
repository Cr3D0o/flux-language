use std::collections::HashMap;
use std::fmt::Write as _;

use crate::ir::*;

fn escape_bytes(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes {
        if b >= 0x20 && b < 0x7f && b != b'"' && b != b'\\' {
            s.push(b as char);
        } else {
            let _ = write!(s, "\\{:02X}", b);
        }
    }
    s
}

fn op(opnd: &Operand, ty: IrTy) -> String {
    match opnd {
        Operand::Val(v) => format!("%v{v}"),
        Operand::Const(c) => match c {
            Const::Int(i) => match ty {
                IrTy::Bool => {
                    if *i != 0 { "true".into() } else { "false".into() }
                }
                IrTy::I32 => (*i as i32).to_string(),
                IrTy::I64 => (*i as i64).to_string(),
                IrTy::Ptr => format!("inttoptr (i64 {} to ptr)", *i as i64),
                _ => i.to_string(),
            },
            Const::Float(f) => match ty {
                IrTy::F32 => format!("0x{:016X}", (f.to_bits())),
                IrTy::F64 => format!("0x{:016X}", f.to_bits()),
                _ => format!("0x{:016X}", f.to_bits()),
            },
            Const::Bool(b) => {
                if *b { "true".into() } else { "false".into() }
            }
            Const::Null => "null".into(),
            Const::Undef => "undef".into(),
            Const::FuncPtr(s) | Const::GlobalPtr(s) => format!("@{s}"),
        },
    }
}

fn ty_name(ty: IrTy) -> &'static str {
    ty.llvm()
}

struct Ctx {
    sigs: HashMap<String, (Vec<IrTy>, IrTy)>,
    tmp: u32,
    out: String,
}

impl Ctx {
    fn emit_inst(&mut self, inst: &Inst) {
        let o = &mut self.out;
        match inst {
            Inst::Alloca { dst, size, align, scalar } => match scalar {
                Some(ty) => {
                    let _ = writeln!(o, "  %v{dst} = alloca {}, align {}", ty_name(*ty), align);
                }
                None => {
                    let _ = writeln!(o, "  %v{dst} = alloca [{} x i8], align {}", size.max(&1), align);
                }
            },
            Inst::Load { dst, ptr, ty } => {
                let _ = writeln!(o, "  %v{dst} = load {}, ptr {}", ty_name(*ty), op(ptr, IrTy::Ptr));
            }
            Inst::Store { ptr, val, ty } => {
                let _ = writeln!(o, "  store {} {}, ptr {}", ty_name(*ty), op(val, *ty), op(ptr, IrTy::Ptr));
            }
            Inst::Bin { dst, op: bop, lhs, rhs, ty } => {
                let name = match bop {
                    BinOp::Add => "add",
                    BinOp::Sub => "sub",
                    BinOp::Mul => "mul",
                    BinOp::DivS => "sdiv",
                    BinOp::DivU => "udiv",
                    BinOp::RemS => "srem",
                    BinOp::RemU => "urem",
                    BinOp::And => "and",
                    BinOp::Or => "or",
                    BinOp::Xor => "xor",
                    BinOp::Shl => "shl",
                    BinOp::ShrS => "ashr",
                    BinOp::ShrU => "lshr",
                    BinOp::FAdd => "fadd",
                    BinOp::FSub => "fsub",
                    BinOp::FMul => "fmul",
                    BinOp::FDiv => "fdiv",
                    BinOp::FRem => "frem",
                };
                let t = ty_name(*ty);
                let _ = writeln!(o, "  %v{dst} = {} {} {}, {}", name, t, op(lhs, *ty), op(rhs, *ty));
            }
            Inst::Un { dst, op: uop, val, ty } => {
                let t = ty_name(*ty);
                match uop {
                    UnOp::FNeg => {
                        let _ = writeln!(o, "  %v{dst} = fneg {} {}", t, op(val, *ty));
                    }
                    UnOp::Not => {
                        if *ty == IrTy::Bool {
                            let _ = writeln!(o, "  %v{dst} = xor i1 {}, true", op(val, *ty));
                        } else {
                            let _ = writeln!(o, "  %v{dst} = xor {} {}, -1", t, op(val, *ty));
                        }
                    }
                    UnOp::Neg => {
                        let _ = writeln!(o, "  %v{dst} = sub {} 0, {}", t, op(val, *ty));
                    }
                }
            }
            Inst::Cmp { dst, op: cop, lhs, rhs, ty } => {
                let (kind, pred) = match cop {
                    CmpOp::Eq => ("icmp", "eq"),
                    CmpOp::Ne => ("icmp", "ne"),
                    CmpOp::LtS => ("icmp", "slt"),
                    CmpOp::LeS => ("icmp", "sle"),
                    CmpOp::GtS => ("icmp", "sgt"),
                    CmpOp::GeS => ("icmp", "sge"),
                    CmpOp::LtU => ("icmp", "ult"),
                    CmpOp::LeU => ("icmp", "ule"),
                    CmpOp::GtU => ("icmp", "ugt"),
                    CmpOp::GeU => ("icmp", "uge"),
                    CmpOp::FLt => ("fcmp", "olt"),
                    CmpOp::FLe => ("fcmp", "ole"),
                    CmpOp::FGt => ("fcmp", "ogt"),
                    CmpOp::FGe => ("fcmp", "oge"),
                    CmpOp::FEq => ("fcmp", "oeq"),
                    CmpOp::FNe => ("fcmp", "une"),
                };
                let _ = writeln!(o, "  %v{dst} = {} {} {} {}, {}", kind, pred, ty_name(*ty), op(lhs, *ty), op(rhs, *ty));
            }
            Inst::Cast { dst, op: cop, val, from, to } => {
                let name = match cop {
                    CastOp::Trunc => "trunc",
                    CastOp::ZExt => "zext",
                    CastOp::SExt => "sext",
                    CastOp::FPToSI => "fptosi",
                    CastOp::FPToUI => "fptoui",
                    CastOp::SIToFP => "sitofp",
                    CastOp::UIToFP => "uitofp",
                    CastOp::FPTrunc => "fptrunc",
                    CastOp::FPExt => "fpext",
                };
                let _ = writeln!(o, "  %v{dst} = {} {} {} to {}", name, ty_name(*from), op(val, *from), ty_name(*to));
            }
            Inst::BitCast { dst, val, from, to } => {
                let _ = writeln!(o, "  %v{dst} = bitcast {} {} to {}", ty_name(*from), op(val, *from), ty_name(*to));
            }
            Inst::Addr { dst, base, offset } => {
                let _ = writeln!(o, "  %v{dst} = getelementptr i8, ptr {}, i64 {}", op(base, IrTy::Ptr), *offset as i64);
            }
            Inst::AddrIndex { dst, base, index, stride } => {
                let base_s = op(base, IrTy::Ptr);
                let idx_s = op(index, IrTy::I64);
                if let Operand::Const(Const::Int(i)) = index {
                    let off = (*i as i64).wrapping_mul(*stride as i64);
                    let _ = writeln!(o, "  %v{dst} = getelementptr i8, ptr {}, i64 {}", base_s, off);
                } else {
                    let n = self.tmp;
                    self.tmp += 1;
                    let tmp = format!("%t{n}");
                    let _ = writeln!(o, "  {} = mul i64 {}, {}", tmp, idx_s, *stride as i64);
                    let _ = writeln!(o, "  %v{dst} = getelementptr i8, ptr {}, i64 {}", base_s, tmp);
                }
            }
            Inst::Call { dst, callee, args, ret } => {
                let (ptys, _ret) = self.sigs.get(callee).cloned().unwrap_or((vec![], *ret));
                let mut parts = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    let t = ptys.get(i).copied().unwrap_or(IrTy::I64);
                    parts.push(format!("{} {}", ty_name(t), op(a, t)));
                }
                let argstr = parts.join(", ");
                let call = format!("call {} @{}({})", ty_name(*ret), callee, argstr);
                match dst {
                    Some(d) => {
                        let _ = writeln!(o, "  %v{} = {}", d, call);
                    }
                    None => {
                        let _ = writeln!(o, "  {}", call);
                    }
                }
            }
            Inst::Memcpy { dst, src, size } => {
                let _ = writeln!(
                    o,
                    "  call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
                    op(dst, IrTy::Ptr),
                    op(src, IrTy::Ptr),
                    *size as i64
                );
            }
            Inst::Phi { dst, ty, incoming } => {
                let mut parts = Vec::new();
                for (operand, bb) in incoming {
                    parts.push(format!("[ {}, %b{} ]", op(operand, *ty), bb));
                }
                let _ = writeln!(o, "  %v{dst} = phi {} {}", ty_name(*ty), parts.join(", "));
            }
        }
    }
}

// ABI description for known runtime entry points. Attributes are applied
// only when the declared extern signature matches this table exactly, so a
// user `extern "C"` function that happens to reuse a runtime name keeps a
// plain declaration with its own signature and no borrowed attributes.
//
// `nocapture` means the callee does not keep a pointer after it returns (it
// only reads/writes/copies it during the call), so LLVM can prove that
// Vec/String structs and stack temporaries do not escape and can promote
// their fields into SSA registers. `noalias` on allocators states that the
// returned block is newly allocated and does not overlap any object already
// visible to the caller.
struct RuntimeSpec {
    params: &'static [IrTy],
    ret: IrTy,
    ret_noalias: bool,
    noreturn: bool,
    cold: bool,
}

fn runtime_spec(name: &str) -> Option<RuntimeSpec> {
    use IrTy::*;
    let (params, ret, ret_noalias, noreturn, cold): (&'static [IrTy], IrTy, bool, bool, bool) = match name {
        "__flux_alloc" => (&[I64, I64], Ptr, true, false, false),
        "__flux_realloc" => (&[Ptr, I64, I64, I64], Ptr, true, false, false),
        "__flux_free" => (&[Ptr], Unit, false, false, false),
        "__flux_vec_alloc" => (&[I64, I64, I64], Ptr, true, false, false),
        "__flux_vec_push_grow" => (&[Ptr, Ptr, I64, I64, Ptr, I64, I64], Unit, false, false, false),
        "__flux_vec_new" => (&[Ptr], Unit, false, false, false),
        "__flux_vec_reserve" => (&[Ptr, I64, I64], Unit, false, false, false),
        "__flux_vec_with_capacity" => (&[Ptr, I64, I64, I64], Unit, false, false, false),
        "__flux_vec_push" => (&[Ptr, Ptr, I64, I64], Unit, false, false, false),
        "__flux_vec_clear" => (&[Ptr], Unit, false, false, false),
        "__flux_vec_free" => (&[Ptr], Unit, false, false, false),
        "__flux_string_new" => (&[Ptr], Unit, false, false, false),
        "__flux_string_from" => (&[Ptr, I64, Ptr], Unit, false, false, false),
        "__flux_string_push_str" => (&[Ptr, Ptr, I64], Unit, false, false, false),
        "__flux_string_free" => (&[Ptr], Unit, false, false, false),
        "__flux_write" => (&[Ptr, I64], Unit, false, false, false),
        "__flux_print_i64" => (&[I64], Unit, false, false, false),
        "__flux_print_u64" => (&[I64], Unit, false, false, false),
        "__flux_print_f64" => (&[F64], Unit, false, false, false),
        "__flux_print_bool" => (&[I32], Unit, false, false, false),
        "__flux_print_newline" => (&[], Unit, false, false, false),
        "__flux_time_ns" => (&[], I64, false, false, false),
        "__flux_threads" => (&[], I64, false, false, false),
        "__flux_task_spawn" => (&[Ptr, Ptr, I64, I64], Ptr, true, false, false),
        "__flux_task_join" => (&[Ptr, Ptr], Unit, false, false, false),
        "__flux_task_cancel" => (&[Ptr], Unit, false, false, false),
        "__flux_pool_shutdown" => (&[], Unit, false, false, false),
        "__flux_par_sum_range" => (&[Ptr, I64, I64, I64, I64, I64], I64, false, false, false),
        "__flux_par_sum_whole" => (&[Ptr, I64, I64], I64, false, false, false),
        "__flux_par_map_scalar" => (&[Ptr, I64, Ptr, I64, I64, I64, I64, I64, I64, I64, I64], Unit, false, false, false),
        "__flux_par_map2" => (&[Ptr, I64, Ptr, I64, Ptr, I64, I64, I64, I64, I64, I64, I64], Unit, false, false, false),
        "__flux_par_scale_whole" => (&[Ptr, I64, I64, I64, I64], Unit, false, false, false),
        "__flux_par_fill_whole" => (&[Ptr, I64, I64, I64, I64], Unit, false, false, false),
        "__flux_par_add_collections" => (&[Ptr, I64, Ptr, I64, Ptr, I64, I64, I64], Unit, false, false, false),
        "__flux_par_matmul" => (&[Ptr, I64, Ptr, I64, Ptr, I64, I64], Unit, false, false, false),
        "__flux_channel_new" => (&[I64], I64, false, false, false),
        "__flux_channel_send" => (&[I64, I64], Unit, false, false, false),
        "__flux_channel_recv" => (&[I64], I64, false, false, false),
        "__flux_channel_close" => (&[I64], Unit, false, false, false),
        "__flux_exit" => (&[I32], Unit, false, true, false),
        "__flux_bounds_fail" => (&[I64, I64], Unit, false, true, true),
        _ => return None,
    };
    Some(RuntimeSpec { params, ret, ret_noalias, noreturn, cold })
}

pub fn emit_llvm(module: &IrModule, triple: &str) -> String {
    let mut sigs: HashMap<String, (Vec<IrTy>, IrTy)> = HashMap::new();
    for f in &module.functions {
        sigs.insert(f.name.clone(), (f.params.iter().map(|p| p.ty).collect(), f.ret));
    }
    for (name, e) in &module.externs {
        sigs.insert(name.clone(), (e.params.clone(), e.ret));
    }
    let mut ctx = Ctx { sigs, tmp: 0, out: String::new() };
    let o = &mut ctx.out;
    let _ = writeln!(o, "; FLUX compiler native output (LLVM IR backend)");
    let _ = writeln!(o, "source_filename = \"flux\"");
    let _ = writeln!(o, "target triple = \"{}\"", triple);
    let _ = writeln!(o);
    let _ = writeln!(o, "declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)");
    for e in module.externs.values() {
        // llvm.memcpy is already declared above; do not duplicate it.
        if e.name.starts_with("llvm.") {
            continue;
        }
        let plain_sig = |params: &[IrTy], ret: IrTy| {
            let ps: Vec<String> = params.iter().map(|t| ty_name(*t).to_string()).collect();
            format!("declare {} @{}({})", ty_name(ret), e.name, ps.join(", "))
        };
        let spec = runtime_spec(&e.name).filter(|s| s.params == e.params.as_slice() && s.ret == e.ret);
        match spec {
            Some(s) => {
                let ps: Vec<String> = e
                    .params
                    .iter()
                    .map(|t| {
                        if *t == IrTy::Ptr {
                            format!("{} nocapture", ty_name(*t))
                        } else {
                            ty_name(*t).to_string()
                        }
                    })
                    .collect();
                let ret = format!("{}{}", if s.ret_noalias { "noalias " } else { "" }, ty_name(e.ret));
                let mut attrs = String::new();
                if s.noreturn {
                    attrs.push_str(" noreturn");
                }
                if s.cold {
                    attrs.push_str(" cold");
                }
                attrs.push_str(" nounwind");
                let _ = writeln!(o, "declare {} @{}({}){}", ret, e.name, ps.join(", "), attrs);
            }
            None => {
                let _ = writeln!(o, "{}", plain_sig(&e.params, e.ret));
            }
        }
    }
    let _ = writeln!(o);
    for (i, bytes) in module.strings.iter().enumerate() {
        let _ = writeln!(
            o,
            "@flux_str_{i} = private unnamed_addr constant [{} x i8] c\"{}\", align 1",
            bytes.len(),
            escape_bytes(bytes)
        );
    }
    if !module.strings.is_empty() {
        let _ = writeln!(o);
    }
    for f in &module.functions {
        ctx.tmp = 0;
        let params: Vec<String> = f.params.iter().map(|p| format!("{} %v{}", ty_name(p.ty), p.val)).collect();
        let _ = writeln!(ctx.out, "define {} @{}({}) {{", ty_name(f.ret), f.name, params.join(", "));
        for b in &f.blocks {
            let _ = writeln!(ctx.out, "b{}:", b.id);
            for inst in &b.insts {
                ctx.emit_inst(inst);
            }
            match &b.term {
                Term::Br(t) => {
                    let _ = writeln!(ctx.out, "  br label %b{}", t);
                }
                Term::CondBr { cond, t, f: fb } => {
                    let _ = writeln!(ctx.out, "  br i1 {}, label %b{}, label %b{}", op(cond, IrTy::Bool), t, fb);
                }
                Term::Return(Some(v)) => {
                    let _ = writeln!(ctx.out, "  ret {} {}", ty_name(f.ret), op(v, f.ret));
                }
                Term::Return(None) => {
                    let _ = writeln!(ctx.out, "  ret void");
                }
                Term::Unreachable => {
                    let _ = writeln!(ctx.out, "  unreachable");
                }
            }
        }
        let _ = writeln!(ctx.out, "}}");
        let _ = writeln!(ctx.out);
    }
    ctx.out
}
