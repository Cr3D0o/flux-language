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
                // LLVM prints float constants as 64-bit double hex values and
                // requires the value to be exactly representable in float.
                IrTy::F32 => format!("0x{:016X}", ((*f as f32) as f64).to_bits()),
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
    profile: bool,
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
                } else if *stride == 0 {
                    let _ = writeln!(o, "  %v{dst} = getelementptr i8, ptr {}, i64 0", base_s);
                } else {
                    let scale_expr = if *stride == 1 {
                        idx_s
                    } else if stride.is_power_of_two() {
                        let n = self.tmp;
                        self.tmp += 1;
                        let tmp = format!("%t{n}");
                        let _ = writeln!(o, "  {} = shl i64 {}, {}", tmp, idx_s, stride.trailing_zeros());
                        tmp
                    } else {
                        let n = self.tmp;
                        self.tmp += 1;
                        let tmp = format!("%t{n}");
                        let _ = writeln!(o, "  {} = mul i64 {}, {}", tmp, idx_s, *stride as i64);
                        tmp
                    };
                    let _ = writeln!(o, "  %v{dst} = getelementptr i8, ptr {}, i64 {}", base_s, scale_expr);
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
            Inst::CallIndirect { dst, callee, args, arg_tys, ret } => {
                let mut parts = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    let t = arg_tys.get(i).copied().unwrap_or(IrTy::I64);
                    parts.push(format!("{} {}", ty_name(t), op(a, t)));
                }
                let argstr = parts.join(", ");
                let callee_s = op(callee, IrTy::Ptr);
                let call = format!("call {} {}({})", ty_name(*ret), callee_s, argstr);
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
                if self.profile {
                    let _ = writeln!(o, "  call void @__flux_prof_memcpy(i64 {})", *size as i64);
                }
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
        "__flux_deque_cap_for" => (&[I64], I64, false, false, false),
        "__flux_deque_alloc_data" => (&[I64, I64, I64], Ptr, true, false, false),
        "__flux_deque_grow_i64" => (&[Ptr, Ptr, I64, I64, I64], Unit, false, false, false),
        "__flux_deque_drop_elements" => (&[Ptr, I64, I64, I64, I64, Ptr], Unit, false, false, false),
        "__flux_hashmap_insert_i64" => (&[Ptr, I64, I64], I32, false, false, false),
        "__flux_hashmap_get_or_i64" => (&[Ptr, I64, I64], I64, false, false, false),
        "__flux_hashmap_remove_or_i64" => (&[Ptr, I64, I64], I64, false, false, false),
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
        "__flux_string_push_i64" => (&[Ptr, I64], Unit, false, false, false),
        "__flux_string_push_u64" => (&[Ptr, I64], Unit, false, false, false),
        "__flux_string_push_f64" => (&[Ptr, F64], Unit, false, false, false),
        "__flux_string_push_bool" => (&[Ptr, I32], Unit, false, false, false),
        "__flux_format" => (&[Ptr, I64, Ptr, I64, Ptr], Unit, false, false, false),
        "__flux_read_file" => (&[Ptr, I64, Ptr], Unit, false, false, false),
        "__flux_write_file" => (&[Ptr, I64, Ptr, I64], Unit, false, false, false),
        "__flux_args_vec" => (&[Ptr], Unit, false, false, false),
        "__flux_env_get" => (&[Ptr, I64, Ptr], Unit, false, false, false),
        "__flux_env_or" => (&[Ptr, I64, Ptr, I64, Ptr], Unit, false, false, false),
        "__flux_env_has" => (&[Ptr, I64], I32, false, false, false),
        "__flux_set_env" => (&[Ptr, I64, Ptr, I64], I32, false, false, false),
        "__flux_parse_i64" => (&[Ptr, I64], I64, false, false, false),
        "__flux_parse_u64" => (&[Ptr, I64], I64, false, false, false),
        "__flux_parse_f64" => (&[Ptr, I64], F64, false, false, false),
        "__flux_time_ns" => (&[], I64, false, false, false),
        "__flux_threads" => (&[], I64, false, false, false),
        "__flux_task_spawn" => (&[Ptr, Ptr, I64, I64], Ptr, true, false, false),
        "__flux_task_spawn_ex" => (&[Ptr, Ptr, I64, I64, Ptr, Ptr], Ptr, true, false, false),
        "__flux_task_join" => (&[Ptr, Ptr], Unit, false, false, false),
        "__flux_task_cancel" => (&[Ptr], Unit, false, false, false),
        "__flux_task_drop" => (&[Ptr], Unit, false, false, false),
        "__flux_pool_shutdown" => (&[], Unit, false, false, false),
        "__flux_par_sum_range" => (&[Ptr, I64, I64, I64, I64, I64], I64, false, false, false),
        "__flux_par_sum_range_repeat" => (&[Ptr, I64, I64, I64, I64, I64, I64, I64, I64], I64, false, false, false),
        "__flux_par_sum_whole" => (&[Ptr, I64, I64], I64, false, false, false),
        "__flux_par_map_scalar" => (&[Ptr, I64, Ptr, I64, I64, I64, I64, I64, I64, I64, I64], Unit, false, false, false),
        "__flux_par_map2" => (&[Ptr, I64, Ptr, I64, Ptr, I64, I64, I64, I64, I64, I64, I64], Unit, false, false, false),
        "__flux_par_map_repeat" => (&[
            I64, Ptr, I64, Ptr, I64, Ptr, I64, I64, I64,
            I64, Ptr, I64, Ptr, I64, Ptr, I64, I64, I64,
            I64, I64, I64, I64, I64, I64, I64, I64,
        ], Unit, false, false, false),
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
    emit_llvm_with_profile(module, triple, false, None)
}

/// Emit LLVM IR with optional opt-in profiling instrumentation and PGO hints.
/// When `instrument` is false and `pgo` is None this produces exactly the same
/// text as the historical emitter, so normal release builds are unchanged.
pub fn emit_llvm_with_profile(
    module: &IrModule,
    triple: &str,
    instrument: bool,
    pgo: Option<&crate::profile::PgoData>,
) -> String {
    let mut sigs: HashMap<String, (Vec<IrTy>, IrTy)> = HashMap::new();
    for f in &module.functions {
        sigs.insert(f.name.clone(), (f.params.iter().map(|p| p.ty).collect(), f.ret));
    }
    for (name, e) in &module.externs {
        sigs.insert(name.clone(), (e.params.clone(), e.ret));
    }
    let uses_sched = module.externs.keys().any(|k| k.starts_with("__flux_sched_"));
    let cpu_sched_hint = pgo.map(|p| p.prefer_cpu_sched).unwrap_or(false) && uses_sched;
    let mut ctx = Ctx { sigs, tmp: 0, out: String::new(), profile: instrument };
    let o = &mut ctx.out;
    let _ = writeln!(o, "; FLUX compiler native output (LLVM IR backend)");
    let _ = writeln!(o, "source_filename = \"flux\"");
    let _ = writeln!(o, "target triple = \"{}\"", triple);
    let _ = writeln!(o);
    let _ = writeln!(o, "declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)");
    if module.uses_cli_args {
        // argv is stored for later `args()` calls, so this declaration does not
        // use the nocapture attribute applied to ordinary runtime pointers.
        let _ = writeln!(o, "declare void @__flux_set_args(i32, ptr) nounwind");
    }
    // Sort declarations so emitted IR is deterministic across runs. Hash map
    // iteration order otherwise changes the text and defeats cached builds.
    let mut extern_names: Vec<&String> = module.externs.keys().collect();
    extern_names.sort();
    for name in extern_names {
        let e = &module.externs[name];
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
                // Fresh allocation sizes let LLVM reason about object bounds and
                // remove dead allocations without assuming a general allocator.
                let alloc_attr = match e.name.as_str() {
                    "__flux_alloc" => " allocsize(0)",
                    "__flux_vec_alloc" => " allocsize(0, 1)",
                    "__flux_deque_alloc_data" => " allocsize(0, 1)",
                    "__flux_realloc" => " allocsize(2)",
                    _ => "",
                };
                let _ = writeln!(o, "declare {} @{}({}){}{}", ret, e.name, ps.join(", "), attrs, alloc_attr);
            }
            None => {
                let _ = writeln!(o, "{}", plain_sig(&e.params, e.ret));
            }
        }
    }
    if instrument {
        let _ = writeln!(o, "declare void @__flux_prof_init() nounwind");
        let _ = writeln!(o, "declare void @__flux_prof_enter(ptr, ptr) nounwind");
        let _ = writeln!(o, "declare void @__flux_prof_exit() nounwind");
        let _ = writeln!(o, "declare void @__flux_prof_register_branch(ptr, ptr, ptr, i64) nounwind");
        let _ = writeln!(o, "declare void @__flux_prof_memcpy(i64) nounwind");
        let _ = writeln!(o, "@__flux_prof_active = external global i8");
    }
    if cpu_sched_hint {
        let _ = writeln!(o, "declare void @__flux_sched_apply_profile_hint(i32) nounwind");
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

    // Profiling globals: one cached function-id slot and NUL-terminated name per
    // function, plus direct taken/not-taken counter globals per conditional
    // branch. Branch IR increments the counters inline with atomicrmw, avoiding
    // a runtime function call on every branch.
    let mut branch_slots: HashMap<(usize, BlockId), usize> = HashMap::new();
    let mut branch_site_meta: Vec<(usize, i64)> = Vec::new();
    if instrument {
        let mut site = 0usize;
        for (fi, f) in module.functions.iter().enumerate() {
            for b in &f.blocks {
                if matches!(b.term, Term::CondBr { .. }) {
                    branch_slots.insert((fi, b.id), site);
                    branch_site_meta.push((fi, b.id as i64));
                    site += 1;
                }
            }
        }
        for (i, f) in module.functions.iter().enumerate() {
            let mut bytes = f.name.as_bytes().to_vec();
            bytes.push(0);
            let _ = writeln!(
                o,
                "@flux_prof_fn_name_{i} = private unnamed_addr constant [{} x i8] c\"{}\", align 1",
                bytes.len(),
                escape_bytes(&bytes)
            );
            let _ = writeln!(o, "@flux_prof_fn_slot_{i} = internal global i64 0, align 8");
        }
        for s in 0..site {
            let _ = writeln!(o, "@flux_prof_br_taken_{s} = internal global i64 0, align 8");
            let _ = writeln!(o, "@flux_prof_br_not_{s} = internal global i64 0, align 8");
        }
        if !module.functions.is_empty() {
            let _ = writeln!(o);
        }
    }

    // PGO code layout: emit hot functions first in descending profile order,
    // neutral functions in source order, and cold functions last. Without a
    // profile this is the identity order (normal builds remain byte-identical).
    let mut order: Vec<usize> = (0..module.functions.len()).collect();
    if let Some(p) = pgo {
        let rank = |name: &str| -> (u8, u64) {
            if p.is_hot(name) {
                let ns = p.funcs.get(name).map(|f| f.self_ns).unwrap_or(0);
                (0u8, u64::MAX - ns)
            } else if p.is_cold(name) {
                (2u8, 0)
            } else {
                (1u8, 0)
            }
        };
        order.sort_by(|&a, &b| {
            let fa = &module.functions[a];
            let fb = &module.functions[b];
            rank(&fa.name).cmp(&rank(&fb.name)).then(a.cmp(&b))
        });
    }

    let mut md_defs: Vec<(u32, u32, u32)> = Vec::new();
    for &fi in &order {
        let f = &module.functions[fi];
        ctx.tmp = 0;
        let main_with_args = f.name == "main" && module.uses_cli_args;
        let params: Vec<String> = if main_with_args {
            vec!["i32 %flux_argc".to_string(), "ptr %flux_argv".to_string()]
        } else {
            f.params.iter().map(|p| format!("{} %v{}", ty_name(p.ty), p.val)).collect()
        };
        let linkage = if f.name == "main" { "" } else { "internal " };
        let mut attrs = String::from(" nounwind");
        if let Some(p) = pgo {
            if p.is_hot(&f.name) {
                attrs.push_str(" hot inlinehint");
            } else if p.is_cold(&f.name) {
                attrs.push_str(" cold");
            }
        }
        let _ = writeln!(ctx.out, "define {}{} @{}({}){} {{", linkage, ty_name(f.ret), f.name, params.join(", "), attrs);
        for b in &f.blocks {
            let _ = writeln!(ctx.out, "b{}:", b.id);
            if main_with_args && b.id == f.entry {
                let _ = writeln!(ctx.out, "  call void @__flux_set_args(i32 %flux_argc, ptr %flux_argv)");
            }
            if instrument && b.id == f.entry {
                if f.name == "main" {
                    let _ = writeln!(ctx.out, "  call void @__flux_prof_init()");
                    for (s, (sfi, block)) in branch_site_meta.iter().enumerate() {
                        let _ = writeln!(
                            ctx.out,
                            "  call void @__flux_prof_register_branch(ptr @flux_prof_br_taken_{s}, ptr @flux_prof_br_not_{s}, ptr @flux_prof_fn_name_{sfi}, i64 {block})"
                        );
                    }
                }
                let _ = writeln!(
                    ctx.out,
                    "  call void @__flux_prof_enter(ptr @flux_prof_fn_slot_{fi}, ptr @flux_prof_fn_name_{fi})"
                );
            }
            if cpu_sched_hint && f.name == "main" && b.id == f.entry {
                let _ = writeln!(ctx.out, "  call void @__flux_sched_apply_profile_hint(i32 1)");
            }
            for inst in &b.insts {
                ctx.emit_inst(inst);
            }
            match &b.term {
                Term::Br(t) => {
                    let _ = writeln!(ctx.out, "  br label %b{}", t);
                }
                Term::CondBr { cond, t, f: fb } => {
                    let cond_s = op(cond, IrTy::Bool);
                    let mut prof = String::new();
                    if let Some(p) = pgo {
                        if let Some((wt, wf)) = p.branch_weights(&f.name, b.id) {
                            let md = md_defs.len() as u32;
                            md_defs.push((md, wt, wf));
                            prof = format!(", !prof !{md}");
                        }
                    }
                    if instrument {
                        let slot = branch_slots.get(&(fi, b.id)).copied().unwrap_or(0);
                        let _ = writeln!(ctx.out, "  %flux_prof_on_{slot} = load i8, ptr @__flux_prof_active, align 1");
                        let _ = writeln!(ctx.out, "  %flux_prof_armed_{slot} = icmp ne i8 %flux_prof_on_{slot}, 0");
                        let _ = writeln!(ctx.out, "  br i1 %flux_prof_armed_{slot}, label %flux_prof_count_{slot}, label %flux_prof_cont_{slot}");
                        let _ = writeln!(ctx.out, "flux_prof_count_{slot}:");
                        let _ = writeln!(
                            ctx.out,
                            "  %flux_prof_ptr_{slot} = select i1 {cond_s}, ptr @flux_prof_br_taken_{slot}, ptr @flux_prof_br_not_{slot}"
                        );
                        let _ = writeln!(
                            ctx.out,
                            "  %flux_prof_old_{slot} = atomicrmw add ptr %flux_prof_ptr_{slot}, i64 1 monotonic"
                        );
                        let _ = writeln!(ctx.out, "  br label %flux_prof_cont_{slot}");
                        let _ = writeln!(ctx.out, "flux_prof_cont_{slot}:");
                    }
                    let _ = writeln!(ctx.out, "  br i1 {}, label %b{}, label %b{}{}", cond_s, t, fb, prof);
                }
                Term::Return(Some(v)) => {
                    let val = op(v, f.ret);
                    if instrument {
                        let _ = writeln!(ctx.out, "  call void @__flux_prof_exit()");
                    }
                    let _ = writeln!(ctx.out, "  ret {} {}", ty_name(f.ret), val);
                }
                Term::Return(None) => {
                    if instrument {
                        let _ = writeln!(ctx.out, "  call void @__flux_prof_exit()");
                    }
                    let _ = writeln!(ctx.out, "  ret void");
                }
                Term::Unreachable => {
                    if instrument {
                        let _ = writeln!(ctx.out, "  call void @__flux_prof_exit()");
                    }
                    let _ = writeln!(ctx.out, "  unreachable");
                }
            }
        }
        let _ = writeln!(ctx.out, "}}");
        let _ = writeln!(ctx.out);
    }
    for (id, wt, wf) in md_defs {
        let _ = writeln!(ctx.out, "!{id} = !{{!\"branch_weights\", i32 {wt}, i32 {wf}}}");
    }
    ctx.out
}
