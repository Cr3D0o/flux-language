// Vulkan Compute SPIR-V generator.
//
// Emits one SPIR-V 1.3 compute module containing an entry point
// `flux_kernel_<i>` for every checked FLUX GPU kernel. The module uses
// StorageBuffer descriptors: bindings 0..nbufs-1 are slice buffers and binding
// nbufs is the argument block (scalar slots followed by hidden slice lengths).
// Each entry point has its own descriptor variables and Input builtins; all
// entry points share one module and can be created as separate Vulkan compute
// pipelines by the runtime.
use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::consteval::ConstVal;
use crate::diag::{CompileError, Span};
use crate::sema::*;

const OP_ENTRY_POINT: u16 = 15;
const OP_EXECUTION_MODE: u16 = 16;
const OP_EXECUTION_MODE_ID: u16 = 331;
const OP_SPEC_CONSTANT: u16 = 50;
const OP_CAPABILITY: u16 = 17;
const OP_MEMORY_MODEL: u16 = 14;
const OP_TYPE_VOID: u16 = 19;
const OP_TYPE_BOOL: u16 = 20;
const OP_TYPE_INT: u16 = 21;
const OP_TYPE_FLOAT: u16 = 22;
const OP_TYPE_VECTOR: u16 = 23;
const OP_TYPE_ARRAY: u16 = 28;
const OP_TYPE_RUNTIME_ARRAY: u16 = 29;
const OP_TYPE_STRUCT: u16 = 30;
const OP_TYPE_POINTER: u16 = 32;
const OP_TYPE_FUNCTION: u16 = 33;
const OP_CONSTANT_TRUE: u16 = 41;
const OP_CONSTANT_FALSE: u16 = 42;
const OP_CONSTANT: u16 = 43;
const OP_FUNCTION: u16 = 54;
const OP_FUNCTION_END: u16 = 56;
const OP_VARIABLE: u16 = 59;
const OP_LOAD: u16 = 61;
const OP_STORE: u16 = 62;
const OP_ACCESS_CHAIN: u16 = 65;
const OP_DECORATE: u16 = 71;
const OP_MEMBER_DECORATE: u16 = 72;
const OP_COMPOSITE_EXTRACT: u16 = 81;
const OP_CONVERT_F_TO_U: u16 = 109;
const OP_CONVERT_F_TO_S: u16 = 110;
const OP_CONVERT_S_TO_F: u16 = 111;
const OP_CONVERT_U_TO_F: u16 = 112;
const OP_U_CONVERT: u16 = 113;
const OP_S_CONVERT: u16 = 114;
const OP_BITCAST: u16 = 124;
const OP_S_NEGATE: u16 = 126;
const OP_F_NEGATE: u16 = 127;
const OP_I_ADD: u16 = 128;
const OP_F_ADD: u16 = 129;
const OP_I_SUB: u16 = 130;
const OP_F_SUB: u16 = 131;
const OP_I_MUL: u16 = 132;
const OP_F_MUL: u16 = 133;
const OP_U_DIV: u16 = 134;
const OP_S_DIV: u16 = 135;
const OP_F_DIV: u16 = 136;
const OP_U_MOD: u16 = 137;
const OP_S_REM: u16 = 138;
const OP_F_REM: u16 = 140;
const OP_LOGICAL_EQUAL: u16 = 164;
const OP_LOGICAL_NOT_EQUAL: u16 = 165;
const OP_LOGICAL_OR: u16 = 166;
const OP_LOGICAL_AND: u16 = 167;
const OP_LOGICAL_NOT: u16 = 168;
const OP_SELECT: u16 = 169;
const OP_I_EQUAL: u16 = 170;
const OP_I_NOT_EQUAL: u16 = 171;
const OP_U_GREATER_THAN: u16 = 172;
const OP_S_GREATER_THAN: u16 = 173;
const OP_U_GREATER_THAN_EQUAL: u16 = 174;
const OP_S_GREATER_THAN_EQUAL: u16 = 175;
const OP_U_LESS_THAN: u16 = 176;
const OP_S_LESS_THAN: u16 = 177;
const OP_U_LESS_THAN_EQUAL: u16 = 178;
const OP_S_LESS_THAN_EQUAL: u16 = 179;
const OP_F_ORD_EQUAL: u16 = 180;
const OP_F_UNORD_NOT_EQUAL: u16 = 183;
const OP_F_ORD_LESS_THAN: u16 = 184;
const OP_F_ORD_GREATER_THAN: u16 = 186;
const OP_F_ORD_LESS_THAN_EQUAL: u16 = 188;
const OP_F_ORD_GREATER_THAN_EQUAL: u16 = 190;
const OP_SHIFT_RIGHT_LOGICAL: u16 = 194;
const OP_SHIFT_RIGHT_ARITHMETIC: u16 = 195;
const OP_SHIFT_LEFT_LOGICAL: u16 = 196;
const OP_BITWISE_OR: u16 = 197;
const OP_BITWISE_XOR: u16 = 198;
const OP_BITWISE_AND: u16 = 199;
const OP_NOT: u16 = 200;
const OP_CONTROL_BARRIER: u16 = 224;
const OP_PHI: u16 = 245;
const OP_LOOP_MERGE: u16 = 246;
const OP_SELECTION_MERGE: u16 = 247;
const OP_LABEL: u16 = 248;
const OP_BRANCH: u16 = 249;
const OP_BRANCH_CONDITIONAL: u16 = 250;
const OP_RETURN: u16 = 253;
const OP_GROUP_NON_UNIFORM_SHUFFLE: u16 = 345;

const CAP_SHADER: u32 = 1;
const CAP_INT64: u32 = 11;
const CAP_GROUP_NON_UNIFORM: u32 = 61;
const CAP_GROUP_NON_UNIFORM_SHUFFLE: u32 = 65;
const STORAGE_INPUT: u32 = 1;
const STORAGE_WORKGROUP: u32 = 4;
const STORAGE_FUNCTION: u32 = 7;
const STORAGE_STORAGE_BUFFER: u32 = 12;
const DEC_SPEC_ID: u32 = 1;
const DEC_BLOCK: u32 = 2;
const DEC_ARRAY_STRIDE: u32 = 6;
const DEC_BUILTIN: u32 = 11;
const DEC_BINDING: u32 = 33;
const DEC_DESCRIPTOR_SET: u32 = 34;
const DEC_OFFSET: u32 = 35;
const BUILTIN_GLOBAL_INVOCATION_ID: u32 = 28;
const BUILTIN_LOCAL_INVOCATION_ID: u32 = 27;
const BUILTIN_WORKGROUP_ID: u32 = 26;
const BUILTIN_SUBGROUP_SIZE: u32 = 36;
const BUILTIN_SUBGROUP_LOCAL_INVOCATION_ID: u32 = 41;
const EXECUTION_MODEL_GLCOMPUTE: u32 = 5;
const EXECUTION_MODE_LOCAL_SIZE: u32 = 17;
const EXECUTION_MODE_LOCAL_SIZE_ID: u32 = 38;
const SCOPE_WORKGROUP: u32 = 2;
const SCOPE_SUBGROUP: u32 = 3;
const MEMORY_SEMANTICS_WORKGROUP_BARRIER: u32 = 0x8 | 0x100;

fn emit_words(out: &mut Vec<u32>, op: u16, operands: &[u32]) {
    let wc = (1 + operands.len()) as u32;
    out.push((wc << 16) | op as u32);
    out.extend_from_slice(operands);
}

fn string_words(s: &str) -> Vec<u32> {
    let mut bytes = s.as_bytes().to_vec();
    bytes.push(0);
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    bytes
        .chunks(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

struct Builder {
    next_id: u32,
    caps: Vec<u32>,
    annotations: Vec<u32>,
    types_consts: Vec<u32>,
    globals: Vec<u32>,
    functions: Vec<u32>,
    entry_points: Vec<(u32, String, [u32; 3], Vec<u32>, [u32; 3])>,
    type_void: u32,
    type_bool: u32,
    type_u32: u32,
    type_i32: u32,
    type_u64: u32,
    type_i64: u32,
    type_f32: u32,
    type_vec3u: u32,
    fn_type: u32,
    int_cache: HashMap<(u32, bool), u32>,
    float_cache: HashMap<u32, u32>,
    ptr_cache: HashMap<(u32, u32), u32>,
    array_cache: HashMap<(u32, u32), u32>,
    runtime_array_cache: HashMap<(u32, u32), u32>,
    const_cache: HashMap<(u32, Vec<u32>), u32>,
    const_true: u32,
    const_false: u32,
}

impl Builder {
    fn new() -> Self {
        let mut b = Builder {
            next_id: 1,
            caps: vec![CAP_SHADER, CAP_INT64],
            annotations: Vec::new(),
            types_consts: Vec::new(),
            globals: Vec::new(),
            functions: Vec::new(),
            entry_points: Vec::new(),
            type_void: 0,
            type_bool: 0,
            type_u32: 0,
            type_i32: 0,
            type_u64: 0,
            type_i64: 0,
            type_f32: 0,
            type_vec3u: 0,
            fn_type: 0,
            int_cache: HashMap::new(),
            float_cache: HashMap::new(),
            ptr_cache: HashMap::new(),
            array_cache: HashMap::new(),
            runtime_array_cache: HashMap::new(),
            const_cache: HashMap::new(),
            const_true: 0,
            const_false: 0,
        };
        b.type_void = b.alloc();
        emit_words(&mut b.types_consts, OP_TYPE_VOID, &[b.type_void]);
        b.type_bool = b.alloc();
        emit_words(&mut b.types_consts, OP_TYPE_BOOL, &[b.type_bool]);
        b.type_u32 = b.int_type(32, false);
        b.type_i32 = b.int_type(32, true);
        b.type_u64 = b.int_type(64, false);
        b.type_i64 = b.int_type(64, true);
        b.type_f32 = b.alloc();
        b.float_cache.insert(32, b.type_f32);
        emit_words(&mut b.types_consts, OP_TYPE_FLOAT, &[b.type_f32, 32]);
        b.type_vec3u = b.alloc();
        emit_words(&mut b.types_consts, OP_TYPE_VECTOR, &[b.type_vec3u, b.type_u32, 3]);
        b.fn_type = b.alloc();
        emit_words(&mut b.types_consts, OP_TYPE_FUNCTION, &[b.fn_type, b.type_void]);
        b.const_true = b.alloc();
        emit_words(&mut b.types_consts, OP_CONSTANT_TRUE, &[b.type_bool, b.const_true]);
        b.const_false = b.alloc();
        emit_words(&mut b.types_consts, OP_CONSTANT_FALSE, &[b.type_bool, b.const_false]);
        b
    }

    fn alloc(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn int_type(&mut self, width: u32, signed: bool) -> u32 {
        if let Some(id) = self.int_cache.get(&(width, signed)) {
            return *id;
        }
        let id = self.alloc();
        emit_words(&mut self.types_consts, OP_TYPE_INT, &[id, width, signed as u32]);
        self.int_cache.insert((width, signed), id);
        id
    }

    fn pointer_type(&mut self, storage: u32, pointee: u32) -> u32 {
        if let Some(id) = self.ptr_cache.get(&(storage, pointee)) {
            return *id;
        }
        let id = self.alloc();
        emit_words(&mut self.types_consts, OP_TYPE_POINTER, &[id, storage, pointee]);
        self.ptr_cache.insert((storage, pointee), id);
        id
    }

    fn array_type(&mut self, elem: u32, len_const: u32) -> u32 {
        if let Some(id) = self.array_cache.get(&(elem, len_const)) {
            return *id;
        }
        let id = self.alloc();
        emit_words(&mut self.types_consts, OP_TYPE_ARRAY, &[id, elem, len_const]);
        self.array_cache.insert((elem, len_const), id);
        id
    }

    fn runtime_array_strided(&mut self, elem: u32, stride: u32) -> u32 {
        if let Some(id) = self.runtime_array_cache.get(&(elem, stride)) {
            return *id;
        }
        let id = self.alloc();
        emit_words(&mut self.types_consts, OP_TYPE_RUNTIME_ARRAY, &[id, elem]);
        emit_words(&mut self.annotations, OP_DECORATE, &[id, DEC_ARRAY_STRIDE, stride]);
        self.runtime_array_cache.insert((elem, stride), id);
        id
    }

    fn const_words(&mut self, type_id: u32, words: &[u32]) -> u32 {
        let key = (type_id, words.to_vec());
        if let Some(id) = self.const_cache.get(&key) {
            return *id;
        }
        let id = self.alloc();
        let mut ops = vec![type_id, id];
        ops.extend_from_slice(words);
        emit_words(&mut self.types_consts, OP_CONSTANT, &ops);
        self.const_cache.insert(key, id);
        id
    }

    fn const_u32(&mut self, v: u32) -> u32 {
        self.const_words(self.type_u32, &[v])
    }

    fn const_u64(&mut self, v: u64) -> u32 {
        self.const_words(self.type_u64, &[v as u32, (v >> 32) as u32])
    }

    fn const_i32(&mut self, v: i32) -> u32 {
        self.const_words(self.type_i32, &[v as u32])
    }

    fn const_i64(&mut self, v: i64) -> u32 {
        self.const_words(self.type_i64, &[v as u32, ((v as u64) >> 32) as u32])
    }

    fn const_f32_bits(&mut self, bits: u32) -> u32 {
        self.const_words(self.type_f32, &[bits])
    }

    fn const_bool(&mut self, v: bool) -> u32 {
        if v { self.const_true } else { self.const_false }
    }

    fn zero_for(&mut self, ty: &Ty) -> u32 {
        match ty {
            Ty::Bool => self.const_bool(false),
            Ty::I32 => self.const_i32(0),
            Ty::I64 => self.const_i64(0),
            Ty::U64 | Ty::Usize => self.const_u64(0),
            Ty::F32 => self.const_f32_bits(0),
            _ => self.const_u64(0),
        }
    }

    fn one_for(&mut self, ty: &Ty) -> u32 {
        match ty {
            Ty::Bool => self.const_bool(true),
            Ty::I32 => self.const_i32(1),
            Ty::I64 => self.const_i64(1),
            Ty::U64 | Ty::Usize => self.const_u64(1),
            Ty::F32 => self.const_f32_bits(0x3f800000),
            _ => self.const_u64(1),
        }
    }

    fn ty_id(&mut self, ty: &Ty) -> Option<u32> {
        Some(match ty {
            Ty::Bool => self.type_bool,
            Ty::I32 => self.type_i32,
            Ty::I64 => self.type_i64,
            Ty::U64 | Ty::Usize => self.type_u64,
            Ty::F32 => self.type_f32,
            _ => return None,
        })
    }

    fn int_width(ty: &Ty) -> Option<u32> {
        match ty {
            Ty::I32 => Some(32),
            Ty::I64 | Ty::U64 | Ty::Usize => Some(64),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct SpvVal {
    id: u32,
    ty: Ty,
    // For concrete integer/float/boolean FLUX scalar types.
}

fn scalar_ty(ty: &Ty) -> bool {
    matches!(ty, Ty::Bool | Ty::I32 | Ty::I64 | Ty::U64 | Ty::Usize | Ty::F32)
}

struct Scan {
    scalar_bindings: Vec<BindingId>,
    seen_scalar: HashSet<BindingId>,
    shared: Vec<(BindingId, Ty, usize)>,
    seen_shared: HashSet<BindingId>,
}

impl Scan {
    fn add_scalar(&mut self, bid: BindingId, ty: &Ty) {
        if scalar_ty(ty) && self.seen_scalar.insert(bid) {
            self.scalar_bindings.push(bid);
        }
    }
    fn add_shared(&mut self, bid: BindingId, elem: &Ty, len: usize) {
        if self.seen_shared.insert(bid) {
            self.shared.push((bid, elem.clone(), len));
        }
    }
}

fn scan_expr_bindings(e: &Expr, p: &CheckedProgram, scan: &mut Scan) {
    match &e.kind {
        ExprKind::For { start, end, body, .. } => {
            if let Some(bid) = p.for_binding.get(&e.id) {
                scan.add_scalar(*bid, &p.bindings[*bid as usize].ty);
            }
            scan_expr_bindings(start, p, scan);
            scan_expr_bindings(end, p, scan);
            scan_block_bindings(body, p, scan);
        }
        ExprKind::If { cond, then_block, else_branch } => {
            scan_expr_bindings(cond, p, scan);
            scan_block_bindings(then_block, p, scan);
            if let Some(eb) = else_branch {
                scan_expr_bindings(eb, p, scan);
            }
        }
        ExprKind::While { cond, body } => {
            scan_expr_bindings(cond, p, scan);
            scan_block_bindings(body, p, scan);
        }
        ExprKind::Loop { body } => scan_block_bindings(body, p, scan),
        ExprKind::Block(b) => scan_block_bindings(b, p, scan),
        ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } | ExprKind::Return(Some(expr)) => {
            scan_expr_bindings(expr, p, scan)
        }
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Assign { lhs, rhs, .. } => {
            scan_expr_bindings(lhs, p, scan);
            scan_expr_bindings(rhs, p, scan);
        }
        ExprKind::Index { base, index } => {
            scan_expr_bindings(base, p, scan);
            scan_expr_bindings(index, p, scan);
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            scan_expr_bindings(receiver, p, scan);
            for a in args {
                scan_expr_bindings(a, p, scan);
            }
        }
        ExprKind::GpuCall { name, args, .. } | ExprKind::SchedCall { name, args, .. } => {
            if name != "directive" {
                for a in args {
                    scan_expr_bindings(a, p, scan);
                }
            }
        }
        ExprKind::Call { args, .. } | ExprKind::ArrayLit(args) => {
            for a in args {
                scan_expr_bindings(a, p, scan);
            }
        }
        ExprKind::ArrayRepeat(a, b) => {
            scan_expr_bindings(a, p, scan);
            scan_expr_bindings(b, p, scan);
        }
        _ => {}
    }
}

fn scan_block_bindings(b: &Block, p: &CheckedProgram, scan: &mut Scan) {
    for stmt in &b.stmts {
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                if let Some(bid) = p.let_binding.get(&stmt.id) {
                    let ty = &p.bindings[*bid as usize].ty;
                    match ty {
                        Ty::GpuShared(elem) => {
                            if let Some(len) = p.shared_binding_lens.get(bid) {
                                scan.add_shared(*bid, elem, *len);
                            }
                        }
                        _ => scan.add_scalar(*bid, ty),
                    }
                }
                scan_expr_bindings(init, p, scan);
            }
            StmtKind::Expr(e) => scan_expr_bindings(e, p, scan),
        }
    }
    if let Some(t) = &b.tail {
        scan_expr_bindings(t, p, scan);
    }
}

struct KernelGen<'a> {
    b: &'a mut Builder,
    p: &'a CheckedProgram,
    kernel: &'a KernelInfo,
    code: Vec<u32>,
    terminated: bool,
    current_label: u32,
    var_ids: HashMap<BindingId, u32>,
    var_tys: HashMap<BindingId, Ty>,
    shared_ids: HashMap<BindingId, u32>,
    shared_elem: HashMap<BindingId, Ty>,
    shared_lens: HashMap<BindingId, u64>,
    slice_vars: HashMap<BindingId, u32>,
    slice_ptr_tys: HashMap<BindingId, u32>,
    slice_elem: HashMap<BindingId, Ty>,
    slice_len_vars: HashMap<BindingId, u32>,
    loop_stack: Vec<(u32, u32)>,
    args_var: u32,
    args_ptr_u64: u32,
    nbufs: usize,
    nscalars: usize,
    local_size: [u32; 3],
    group_size_spec: u32,
    interface_inputs: Vec<u32>,
    input_vars: HashMap<u32, u32>,
}

fn err(msg: impl Into<String>, span: Span) -> CompileError {
    CompileError::new(msg.into(), span)
}

impl<'a> KernelGen<'a> {
    fn emit(&mut self, op: u16, operands: &[u32]) {
        emit_words(&mut self.code, op, operands);
    }

    fn result(&mut self, op: u16, result_type: u32, operands: &[u32]) -> u32 {
        let id = self.b.alloc();
        let wc = (3 + operands.len()) as u32;
        self.code.push((wc << 16) | op as u32);
        self.code.push(result_type);
        self.code.push(id);
        self.code.extend_from_slice(operands);
        id
    }

    fn label(&mut self, id: u32) {
        self.emit(OP_LABEL, &[id]);
        self.terminated = false;
        self.current_label = id;
    }

    fn branch(&mut self, target: u32) {
        self.emit(OP_BRANCH, &[target]);
        self.terminated = true;
    }

    fn branch_if(&mut self, cond: u32, then_l: u32, else_l: u32) {
        self.emit(OP_BRANCH_CONDITIONAL, &[cond, then_l, else_l]);
        self.terminated = true;
    }

    fn type_id(&mut self, ty: &Ty, span: Span) -> Result<u32, CompileError> {
        self.b.ty_id(ty).ok_or_else(|| err(format!("Vulkan backend does not support kernel type {}", display_ty(ty)), span))
    }

    fn new_label(&mut self) -> u32 {
        self.b.alloc()
    }

    fn const_u32_val(&mut self, v: u32) -> SpvVal {
        SpvVal { id: self.b.const_u32(v), ty: Ty::Usize }
    }

    // ------------------------------------------------------------------ module setup

    fn make_ssbo(&mut self, binding: u32, elem: &Ty, elem_size: u32) -> Result<(u32, u32), CompileError> {
        let elem_tid = self.type_id(elem, self.kernel.span)?;
        let arr_tid = self.b.runtime_array_strided(elem_tid, elem_size);
        let struct_tid = self.b.alloc();
        emit_words(&mut self.b.types_consts, OP_TYPE_STRUCT, &[struct_tid, arr_tid]);
        emit_words(&mut self.b.annotations, OP_DECORATE, &[struct_tid, DEC_BLOCK]);
        emit_words(&mut self.b.annotations, OP_MEMBER_DECORATE, &[struct_tid, 0, DEC_OFFSET, 0]);
        let ptr_struct = self.b.pointer_type(STORAGE_STORAGE_BUFFER, struct_tid);
        let var = self.b.alloc();
        emit_words(&mut self.b.globals, OP_VARIABLE, &[ptr_struct, var, STORAGE_STORAGE_BUFFER]);
        emit_words(&mut self.b.annotations, OP_DECORATE, &[var, DEC_DESCRIPTOR_SET, 0]);
        emit_words(&mut self.b.annotations, OP_DECORATE, &[var, DEC_BINDING, binding]);
        let ptr_elem = self.b.pointer_type(STORAGE_STORAGE_BUFFER, elem_tid);
        Ok((var, ptr_elem))
    }

    fn input_var(&mut self, builtin: u32, vec3: bool) -> u32 {
        if let Some(v) = self.input_vars.get(&builtin) {
            return *v;
        }
        let ty = if vec3 { self.b.type_vec3u } else { self.b.type_u32 };
        let ptr = self.b.pointer_type(STORAGE_INPUT, ty);
        let var = self.b.alloc();
        emit_words(&mut self.b.globals, OP_VARIABLE, &[ptr, var, STORAGE_INPUT]);
        emit_words(&mut self.b.annotations, OP_DECORATE, &[var, DEC_BUILTIN, builtin]);
        self.input_vars.insert(builtin, var);
        self.interface_inputs.push(var);
        var
    }

    fn load_arg_u64(&mut self, index: u32) -> u32 {
        let member0 = self.b.const_u32(0);
        let idx = self.b.const_u32(index);
        let ptr = self.result(OP_ACCESS_CHAIN, self.args_ptr_u64, &[self.args_var, member0, idx]);
        self.result(OP_LOAD, self.b.type_u64, &[ptr])
    }

    fn load_slot_as(&mut self, slot: u32, ty: &Ty, span: Span) -> Result<u32, CompileError> {
        match ty {
            Ty::Bool => {
                let z = self.b.const_u64(0);
                Ok(self.result(OP_I_NOT_EQUAL, self.b.type_bool, &[slot, z]))
            }
            Ty::I32 => {
                let low = self.result(OP_U_CONVERT, self.b.type_u32, &[slot]);
                Ok(self.result(OP_BITCAST, self.b.type_i32, &[low]))
            }
            Ty::I64 => Ok(self.result(OP_BITCAST, self.b.type_i64, &[slot])),
            Ty::U64 | Ty::Usize => Ok(slot),
            Ty::F32 => {
                let low = self.result(OP_U_CONVERT, self.b.type_u32, &[slot]);
                Ok(self.result(OP_BITCAST, self.b.type_f32, &[low]))
            }
            _ => Err(err(format!("Vulkan backend does not support scalar kernel parameter type {}", display_ty(ty)), span)),
        }
    }

    fn load_input_u64(&mut self, builtin: u32, vec3: bool) -> u32 {
        let var = self.input_var(builtin, vec3);
        if vec3 {
            let ptr_vec = self.b.pointer_type(STORAGE_INPUT, self.b.type_vec3u);
            let _ = ptr_vec;
            let vec = self.result(OP_LOAD, self.b.type_vec3u, &[var]);
            let x = self.result(OP_COMPOSITE_EXTRACT, self.b.type_u32, &[vec, 0]);
            self.result(OP_U_CONVERT, self.b.type_u64, &[x])
        } else {
            let x = self.result(OP_LOAD, self.b.type_u32, &[var]);
            self.result(OP_U_CONVERT, self.b.type_u64, &[x])
        }
    }

    // ------------------------------------------------------------------ value helpers

    fn load_ptr(&mut self, ptr: u32, ty: &Ty, span: Span) -> Result<SpvVal, CompileError> {
        let tid = self.type_id(ty, span)?;
        let id = self.result(OP_LOAD, tid, &[ptr]);
        Ok(SpvVal { id, ty: ty.clone() })
    }

    fn store_ptr(&mut self, ptr: u32, val: &SpvVal) {
        self.emit(OP_STORE, &[ptr, val.id]);
    }

    fn to_u64(&mut self, v: &SpvVal, span: Span) -> Result<u32, CompileError> {
        match v.ty {
            Ty::U64 | Ty::Usize => Ok(v.id),
            Ty::I64 => Ok(self.result(OP_BITCAST, self.b.type_u64, &[v.id])),
            Ty::I32 => {
                let wide = self.result(OP_S_CONVERT, self.b.type_i64, &[v.id]);
                Ok(self.result(OP_BITCAST, self.b.type_u64, &[wide]))
            }
            Ty::Bool => {
                let one = self.b.const_u64(1);
                let zero = self.b.const_u64(0);
                Ok(self.result(OP_SELECT, self.b.type_u64, &[v.id, one, zero]))
            }
            _ => Err(err("Vulkan backend only supports integer indices", span)),
        }
    }

    fn to_u32(&mut self, v: &SpvVal, span: Span) -> Result<u32, CompileError> {
        let u = self.to_u64(v, span)?;
        Ok(self.result(OP_U_CONVERT, self.b.type_u32, &[u]))
    }

    fn int_convert(&mut self, val: &SpvVal, dst: &Ty, span: Span) -> Result<u32, CompileError> {
        let sw = Builder::int_width(&val.ty).ok_or_else(|| err("expected integer value", span))?;
        let dw = Builder::int_width(dst).ok_or_else(|| err("expected integer conversion target", span))?;
        let ssigned = val.ty.is_signed_int();
        let dsigned = dst.is_signed_int();
        let dst_tid = self.type_id(dst, span)?;
        if sw == dw {
            if ssigned == dsigned {
                return Ok(val.id);
            }
            return Ok(self.result(OP_BITCAST, dst_tid, &[val.id]));
        }
        let inter_tid = self.b.int_type(dw, ssigned);
        let converted = self.result(if ssigned { OP_S_CONVERT } else { OP_U_CONVERT }, inter_tid, &[val.id]);
        if ssigned == dsigned {
            Ok(converted)
        } else {
            Ok(self.result(OP_BITCAST, dst_tid, &[converted]))
        }
    }

    fn cast_value(&mut self, val: &SpvVal, dst: &Ty, span: Span) -> Result<SpvVal, CompileError> {
        if &val.ty == dst {
            return Ok(val.clone());
        }
        let id = match (dst, &val.ty) {
            (Ty::Bool, Ty::Bool) => val.id,
            (Ty::Bool, Ty::F32) => {
                let z = self.b.const_f32_bits(0);
                self.result(OP_F_UNORD_NOT_EQUAL, self.b.type_bool, &[val.id, z])
            }
            (Ty::Bool, ty) if ty.is_int() => {
                let z = self.b.zero_for(ty);
                self.result(OP_I_NOT_EQUAL, self.b.type_bool, &[val.id, z])
            }
            (ty, Ty::Bool) if ty.is_int() => {
                let one = self.b.one_for(ty);
                let zero = self.b.zero_for(ty);
                let tid = self.type_id(ty, span)?;
                self.result(OP_SELECT, tid, &[val.id, one, zero])
            }
            (Ty::F32, Ty::Bool) => {
                let one = self.b.const_f32_bits(0x3f800000);
                let zero = self.b.const_f32_bits(0);
                self.result(OP_SELECT, self.b.type_f32, &[val.id, one, zero])
            }
            (ty, src) if ty.is_int() && src.is_int() => self.int_convert(val, ty, span)?,
            (Ty::F32, src) if src.is_int() => {
                let op = if src.is_signed_int() { OP_CONVERT_S_TO_F } else { OP_CONVERT_U_TO_F };
                self.result(op, self.b.type_f32, &[val.id])
            }
            (ty, Ty::F32) if ty.is_int() => {
                let tid = self.type_id(ty, span)?;
                let op = if ty.is_signed_int() { OP_CONVERT_F_TO_S } else { OP_CONVERT_F_TO_U };
                self.result(op, tid, &[val.id])
            }
            (Ty::F32, Ty::F32) => val.id,
            _ => {
                return Err(err(
                    format!("Vulkan backend cannot cast {} to {}", display_ty(&val.ty), display_ty(dst)),
                    span,
                ))
            }
        };
        Ok(SpvVal { id, ty: dst.clone() })
    }

    fn zero_of_ty(&mut self, ty: &Ty) -> u32 {
        self.b.zero_for(ty)
    }

    fn guard_if(&mut self, cond: u32) {
        let ret_l = self.new_label();
        let cont_l = self.new_label();
        self.emit(OP_SELECTION_MERGE, &[cont_l, 0]);
        self.branch_if(cond, ret_l, cont_l);
        self.label(ret_l);
        self.emit(OP_RETURN, &[]);
        self.terminated = true;
        self.label(cont_l);
    }

    fn check_nonzero(&mut self, divisor: u32, ty: &Ty, span: Span) -> Result<(), CompileError> {
        if ty.is_int() {
            let z = self.b.zero_for(ty);
            let is_zero = self.result(OP_I_EQUAL, self.b.type_bool, &[divisor, z]);
            self.guard_if(is_zero);
        } else if matches!(ty, Ty::F32) {
            let z = self.b.const_f32_bits(0);
            let is_zero = self.result(OP_F_ORD_EQUAL, self.b.type_bool, &[divisor, z]);
            self.guard_if(is_zero);
        } else {
            return Err(err("unsupported division type in Vulkan kernel", span));
        }
        Ok(())
    }

    fn binary_op(&mut self, op: BinOp, ty: &Ty, l: u32, r: u32, span: Span) -> Result<u32, CompileError> {
        let tid = self.type_id(ty, span)?;
        let signed = ty.is_signed_int();
        let is_float = matches!(ty, Ty::F32);
        let id = match op {
            BinOp::Add => self.result(if is_float { OP_F_ADD } else { OP_I_ADD }, tid, &[l, r]),
            BinOp::Sub => self.result(if is_float { OP_F_SUB } else { OP_I_SUB }, tid, &[l, r]),
            BinOp::Mul => self.result(if is_float { OP_F_MUL } else { OP_I_MUL }, tid, &[l, r]),
            BinOp::Div => {
                let opcode = if is_float { OP_F_DIV } else if signed { OP_S_DIV } else { OP_U_DIV };
                self.result(opcode, tid, &[l, r])
            }
            BinOp::Rem => {
                let opcode = if is_float { OP_F_REM } else if signed { OP_S_REM } else { OP_U_MOD };
                self.result(opcode, tid, &[l, r])
            }
            BinOp::BitAnd => self.result(OP_BITWISE_AND, tid, &[l, r]),
            BinOp::BitOr => self.result(OP_BITWISE_OR, tid, &[l, r]),
            BinOp::BitXor => self.result(OP_BITWISE_XOR, tid, &[l, r]),
            BinOp::Shl => self.result(OP_SHIFT_LEFT_LOGICAL, tid, &[l, r]),
            BinOp::Shr => {
                self.result(if signed { OP_SHIFT_RIGHT_ARITHMETIC } else { OP_SHIFT_RIGHT_LOGICAL }, tid, &[l, r])
            }
            BinOp::Eq => {
                if is_float {
                    self.result(OP_F_ORD_EQUAL, self.b.type_bool, &[l, r])
                } else if matches!(ty, Ty::Bool) {
                    self.result(OP_LOGICAL_EQUAL, self.b.type_bool, &[l, r])
                } else {
                    self.result(OP_I_EQUAL, self.b.type_bool, &[l, r])
                }
            }
            BinOp::Ne => {
                if is_float {
                    self.result(OP_F_UNORD_NOT_EQUAL, self.b.type_bool, &[l, r])
                } else if matches!(ty, Ty::Bool) {
                    self.result(OP_LOGICAL_NOT_EQUAL, self.b.type_bool, &[l, r])
                } else {
                    self.result(OP_I_NOT_EQUAL, self.b.type_bool, &[l, r])
                }
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let opcode = if is_float {
                    match op {
                        BinOp::Lt => OP_F_ORD_LESS_THAN,
                        BinOp::Le => OP_F_ORD_LESS_THAN_EQUAL,
                        BinOp::Gt => OP_F_ORD_GREATER_THAN,
                        _ => OP_F_ORD_GREATER_THAN_EQUAL,
                    }
                } else if signed {
                    match op {
                        BinOp::Lt => OP_S_LESS_THAN,
                        BinOp::Le => OP_S_LESS_THAN_EQUAL,
                        BinOp::Gt => OP_S_GREATER_THAN,
                        _ => OP_S_GREATER_THAN_EQUAL,
                    }
                } else {
                    match op {
                        BinOp::Lt => OP_U_LESS_THAN,
                        BinOp::Le => OP_U_LESS_THAN_EQUAL,
                        BinOp::Gt => OP_U_GREATER_THAN,
                        _ => OP_U_GREATER_THAN_EQUAL,
                    }
                };
                self.result(opcode, self.b.type_bool, &[l, r])
            }
            BinOp::And | BinOp::Or => unreachable!("short-circuit ops are lowered separately"),
        };
        Ok(id)
    }

    // ------------------------------------------------------------------ expressions

    fn slice_binding_of(&self, e: &Expr) -> Option<BindingId> {
        match self.p.var_res.get(&e.id) {
            Some(VarRes::Local(bid)) if self.slice_vars.contains_key(bid) => Some(*bid),
            _ => None,
        }
    }

    fn shared_binding_of(&self, e: &Expr) -> Option<BindingId> {
        match self.p.var_res.get(&e.id) {
            Some(VarRes::Local(bid)) if self.shared_ids.contains_key(bid) => Some(*bid),
            _ => None,
        }
    }

    fn lvalue_ptr(&mut self, e: &Expr) -> Result<(u32, Ty), CompileError> {
        match &e.kind {
            ExprKind::Var(_) => {
                let Some(VarRes::Local(bid)) = self.p.var_res.get(&e.id) else {
                    return Err(err("unsupported assignment target in gpu function", e.span));
                };
                let ptr = *self.var_ids.get(bid).ok_or_else(|| err("gpu: missing local variable", e.span))?;
                let ty = self.var_tys.get(bid).cloned().ok_or_else(|| err("gpu: missing local type", e.span))?;
                Ok((ptr, ty))
            }
            ExprKind::Index { base, index } => self.index_ptr(base, index, e.span),
            _ => Err(err("unsupported assignment target in gpu function", e.span)),
        }
    }

    fn index_ptr(&mut self, base: &Expr, index: &Expr, span: Span) -> Result<(u32, Ty), CompileError> {
        let idxv = self.emit_expr(index)?;
        let idx64 = self.to_u64(&idxv, span)?;
        let max32 = self.b.const_u64(0xFFFF_FFFF);
        let too_wide = self.result(OP_U_GREATER_THAN, self.b.type_bool, &[idx64, max32]);
        if let Some(bid) = self.slice_binding_of(base) {
            let len_var = *self.slice_len_vars.get(&bid).ok_or_else(|| err("gpu: missing slice length", span))?;
            let len = self.result(OP_LOAD, self.b.type_u64, &[len_var]);
            let oob = self.result(OP_U_GREATER_THAN_EQUAL, self.b.type_bool, &[idx64, len]);
            let bad = self.result(OP_LOGICAL_OR, self.b.type_bool, &[oob, too_wide]);
            self.guard_if(bad);
            let idx32 = self.result(OP_U_CONVERT, self.b.type_u32, &[idx64]);
            let member0 = self.b.const_u32(0);
            let var = *self.slice_vars.get(&bid).unwrap();
            let ptr_ty = *self.slice_ptr_tys.get(&bid).unwrap();
            let ptr = self.result(OP_ACCESS_CHAIN, ptr_ty, &[var, member0, idx32]);
            let elem = self.slice_elem.get(&bid).cloned().unwrap();
            Ok((ptr, elem))
        } else if let Some(bid) = self.shared_binding_of(base) {
            let len = *self.shared_lens.get(&bid).ok_or_else(|| err("gpu: missing shared length", span))?;
            let len_c = self.b.const_u64(len);
            let oob = self.result(OP_U_GREATER_THAN_EQUAL, self.b.type_bool, &[idx64, len_c]);
            let bad = self.result(OP_LOGICAL_OR, self.b.type_bool, &[oob, too_wide]);
            self.guard_if(bad);
            let idx32 = self.result(OP_U_CONVERT, self.b.type_u32, &[idx64]);
            let var = *self.shared_ids.get(&bid).unwrap();
            let elem = self.shared_elem.get(&bid).cloned().unwrap();
            let elem_tid = self.type_id(&elem, span)?;
            let ptr_ty = self.b.pointer_type(STORAGE_WORKGROUP, elem_tid);
            let ptr = self.result(OP_ACCESS_CHAIN, ptr_ty, &[var, idx32]);
            Ok((ptr, elem))
        } else {
            Err(err("gpu: indexing a non-slice value is not supported", span))
        }
    }

    fn emit_expr(&mut self, e: &Expr) -> Result<SpvVal, CompileError> {
        let ty = self.p.expr_ty.get(&e.id).cloned().unwrap_or(Ty::Unit);
        match &e.kind {
            ExprKind::Int(v, _) => {
                let id = match ty {
                    Ty::I32 => self.b.const_i32(*v as i32),
                    Ty::I64 => self.b.const_i64(*v as i64),
                    Ty::U64 | Ty::Usize => self.b.const_u64(*v as u64),
                    _ => self.b.const_i64(*v as i64),
                };
                Ok(SpvVal { id, ty })
            }
            ExprKind::Float(v, _) => {
                if ty != Ty::F32 {
                    return Err(err("Vulkan backend supports only f32 kernel float literals", e.span));
                }
                let id = self.b.const_f32_bits((*v as f32).to_bits());
                Ok(SpvVal { id, ty: Ty::F32 })
            }
            ExprKind::Bool(v) => Ok(SpvVal { id: self.b.const_bool(*v), ty: Ty::Bool }),
            ExprKind::Var(_) => match self.p.var_res.get(&e.id) {
                Some(VarRes::Local(bid)) => {
                    if self.slice_vars.contains_key(bid) || self.shared_ids.contains_key(bid) {
                        return Err(err("gpu: slice or threadgroup storage cannot be used as a scalar value", e.span));
                    }
                    let ptr = *self.var_ids.get(bid).ok_or_else(|| err("gpu: unresolved variable", e.span))?;
                    let vty = self.var_tys.get(bid).cloned().ok_or_else(|| err("gpu: unresolved variable type", e.span))?;
                    let tid = self.type_id(&vty, e.span)?;
                    let id = self.result(OP_LOAD, tid, &[ptr]);
                    Ok(SpvVal { id, ty: vty })
                }
                Some(VarRes::Const(name)) => {
                    let cv = self.p.const_vals.get(name).cloned().unwrap_or(ConstVal::Int(0));
                    let id = match cv {
                        ConstVal::Int(i) => match ty {
                            Ty::I32 => self.b.const_i32(i as i32),
                            Ty::I64 => self.b.const_i64(i as i64),
                            Ty::U64 | Ty::Usize => self.b.const_u64(i as u64),
                            _ => self.b.const_i64(i as i64),
                        },
                        ConstVal::Float(f) => self.b.const_f32_bits((f as f32).to_bits()),
                        ConstVal::Bool(b) => self.b.const_bool(b),
                        ConstVal::Unit => self.b.const_u64(0),
                    };
                    Ok(SpvVal { id, ty })
                }
                None => Err(err("gpu: unresolved variable", e.span)),
            },
            ExprKind::Unary { op, expr } => {
                let v = self.emit_expr(expr)?;
                let tid = self.type_id(&v.ty, e.span)?;
                let id = match op {
                    UnOp::Neg => {
                        if matches!(v.ty, Ty::F32) {
                            self.result(OP_F_NEGATE, tid, &[v.id])
                        } else if v.ty.is_signed_int() {
                            self.result(OP_S_NEGATE, tid, &[v.id])
                        } else {
                            let z = self.b.zero_for(&v.ty);
                            let opcode = OP_I_SUB;
                            self.result(opcode, tid, &[z, v.id])
                        }
                    }
                    UnOp::Not => {
                        if v.ty == Ty::Bool {
                            self.result(OP_LOGICAL_NOT, self.b.type_bool, &[v.id])
                        } else {
                            self.result(OP_NOT, tid, &[v.id])
                        }
                    }
                    _ => return Err(err("borrowing is not supported in gpu functions", e.span)),
                };
                Ok(SpvVal { id, ty: v.ty })
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let lty = self.p.expr_ty.get(&lhs.id).cloned().unwrap_or(Ty::I64);
                if matches!(op, BinOp::And | BinOp::Or) && lty == Ty::Bool {
                    // Short-circuit evaluation via a selection and an OpPhi.
                    let l = self.emit_expr(lhs)?;
                    let short_l = self.new_label();
                    let rhs_l = self.new_label();
                    let merge_l = self.new_label();
                    self.emit(OP_SELECTION_MERGE, &[merge_l, 0]);
                    if *op == BinOp::And {
                        self.branch_if(l.id, rhs_l, short_l);
                    } else {
                        self.branch_if(l.id, short_l, rhs_l);
                    }
                    self.label(short_l);
                    let short_val = self.b.const_bool(*op == BinOp::Or);
                    self.branch(merge_l);
                    let short_pred = self.current_label;
                    self.label(rhs_l);
                    let r = self.emit_expr(rhs)?;
                    let rhs_pred = self.current_label;
                    if !self.terminated {
                        self.branch(merge_l);
                    }
                    self.label(merge_l);
                    let id = self.result(
                        OP_PHI,
                        self.b.type_bool,
                        &[short_val, short_pred, r.id, rhs_pred],
                    );
                    return Ok(SpvVal { id, ty: Ty::Bool });
                }
                let l = self.emit_expr(lhs)?;
                let r = self.emit_expr(rhs)?;
                let rty = self.p.expr_ty.get(&e.id).cloned().unwrap_or(lty.clone());
                if matches!(op, BinOp::Div | BinOp::Rem) {
                    self.check_nonzero(r.id, &r.ty, e.span)?;
                }
                // Shift amounts must have the same bit width as the shifted value.
                let (l_id, r_id) = if matches!(op, BinOp::Shl | BinOp::Shr) && l.ty != r.ty {
                    let rc = self.int_convert(&r, &l.ty, e.span)?;
                    (l.id, rc)
                } else {
                    (l.id, r.id)
                };
                let id = self.binary_op(*op, &l.ty, l_id, r_id, e.span)?;
                Ok(SpvVal { id, ty: rty })
            }
            ExprKind::Cast { expr, .. } => {
                let v = self.emit_expr(expr)?;
                self.cast_value(&v, &ty, e.span)
            }
            ExprKind::Index { base, index } => {
                let (ptr, elem) = self.index_ptr(base, index, e.span)?;
                self.load_ptr(ptr, &elem, e.span)
            }
            ExprKind::MethodCall { receiver, name, args, .. } => {
                if name == "len" && args.is_empty() {
                    let bid = self.slice_binding_of(receiver).ok_or_else(|| err("gpu: only slice.len() is supported", e.span))?;
                    let len_var = *self.slice_len_vars.get(&bid).ok_or_else(|| err("gpu: missing slice length", e.span))?;
                    let id = self.result(OP_LOAD, self.b.type_u64, &[len_var]);
                    Ok(SpvVal { id, ty: Ty::Usize })
                } else {
                    Err(err("gpu: unsupported method call", e.span))
                }
            }
            ExprKind::GpuCall { name, args, .. } => match name.as_str() {
                "thread_id" if args.is_empty() => {
                    let id = self.load_input_u64(BUILTIN_GLOBAL_INVOCATION_ID, true);
                    Ok(SpvVal { id, ty: Ty::Usize })
                }
                "local_id" if args.is_empty() => {
                    let id = self.load_input_u64(BUILTIN_LOCAL_INVOCATION_ID, true);
                    Ok(SpvVal { id, ty: Ty::Usize })
                }
                "group_id" if args.is_empty() => {
                    let id = self.load_input_u64(BUILTIN_WORKGROUP_ID, true);
                    Ok(SpvVal { id, ty: Ty::Usize })
                }
                "group_size" if args.is_empty() => {
                    let id = self.result(OP_U_CONVERT, self.b.type_u64, &[self.group_size_spec]);
                    Ok(SpvVal { id, ty: Ty::Usize })
                }
                "lane_id" if args.is_empty() => {
                    let id = self.load_input_u64(BUILTIN_SUBGROUP_LOCAL_INVOCATION_ID, false);
                    Ok(SpvVal { id, ty: Ty::Usize })
                }
                "subgroup_size" if args.is_empty() => {
                    let id = self.load_input_u64(BUILTIN_SUBGROUP_SIZE, false);
                    Ok(SpvVal { id, ty: Ty::Usize })
                }
                "shuffle_i32" | "shuffle_f32" if args.len() == 2 => {
                    let v = self.emit_expr(&args[0])?;
                    let lane = self.emit_expr(&args[1])?;
                    let lane32 = self.to_u32(&lane, e.span)?;
                    let scope = self.b.const_u32(SCOPE_SUBGROUP);
                    let tid = self.type_id(&v.ty, e.span)?;
                    let id = self.result(OP_GROUP_NON_UNIFORM_SHUFFLE, tid, &[scope, v.id, lane32]);
                    Ok(SpvVal { id, ty: v.ty })
                }
                "barrier" if args.is_empty() => Err(err("gpu.barrier() must be used as a statement", e.span)),
                "directive" => Err(err("gpu.directive must be used as a statement", e.span)),
                "threadgroup" => Err(err("gpu.threadgroup storage must be bound directly with let", e.span)),
                _ => Err(err("gpu: unsupported gpu call in Vulkan kernel", e.span)),
            },
            _ => Err(err("expression is not supported in Vulkan gpu functions yet", e.span)),
        }
    }

    // ------------------------------------------------------------------ statements

    fn emit_block(&mut self, block: &Block) -> Result<(), CompileError> {
        for stmt in &block.stmts {
            if self.terminated {
                break;
            }
            self.emit_stmt(stmt)?;
        }
        if let Some(tail) = &block.tail {
            if !self.terminated {
                self.emit_expr_stmt(tail)?;
            }
        }
        Ok(())
    }

    fn emit_stmt(&mut self, stmt: &Stmt) -> Result<(), CompileError> {
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                let bid = *self.p.let_binding.get(&stmt.id).ok_or_else(|| err("gpu: missing let binding", stmt.span))?;
                let ty = self.p.bindings[bid as usize].ty.clone();
                if matches!(ty, Ty::GpuShared(_)) {
                    return Ok(());
                }
                let val = self.emit_expr(init)?;
                let ptr = *self.var_ids.get(&bid).ok_or_else(|| err("gpu: missing let variable", stmt.span))?;
                self.store_ptr(ptr, &val);
                Ok(())
            }
            StmtKind::Expr(e) => self.emit_expr_stmt(e),
        }
    }

    fn emit_expr_stmt(&mut self, e: &Expr) -> Result<(), CompileError> {
        match &e.kind {
            ExprKind::GpuCall { name, .. } if name == "directive" => Ok(()),
            ExprKind::GpuCall { name, args, .. } if name == "barrier" && args.is_empty() => {
                let exec = self.b.const_u32(SCOPE_WORKGROUP);
                let mem = self.b.const_u32(SCOPE_WORKGROUP);
                let sem = self.b.const_u32(MEMORY_SEMANTICS_WORKGROUP_BARRIER);
                self.emit(OP_CONTROL_BARRIER, &[exec, mem, sem]);
                Ok(())
            }
            ExprKind::Assign { op, lhs, rhs } => {
                let (ptr, lty) = self.lvalue_ptr(lhs)?;
                if matches!(op, AssignOp::Assign) {
                    let r = self.emit_expr(rhs)?;
                    self.store_ptr(ptr, &r);
                    return Ok(());
                }
                let r = self.emit_expr(rhs)?;
                if matches!(op, AssignOp::DivAssign | AssignOp::RemAssign) && lty.is_int() {
                    self.check_nonzero(r.id, &lty, e.span)?;
                }
                let old = self.load_ptr(ptr, &lty, e.span)?;
                let (bop, shift) = match op {
                    AssignOp::AddAssign => (Some(BinOp::Add), None),
                    AssignOp::SubAssign => (Some(BinOp::Sub), None),
                    AssignOp::MulAssign => (Some(BinOp::Mul), None),
                    AssignOp::DivAssign => (Some(BinOp::Div), None),
                    AssignOp::RemAssign => (Some(BinOp::Rem), None),
                    AssignOp::BitAndAssign => (Some(BinOp::BitAnd), None),
                    AssignOp::BitOrAssign => (Some(BinOp::BitOr), None),
                    AssignOp::BitXorAssign => (Some(BinOp::BitXor), None),
                    AssignOp::ShlAssign => (None, Some(true)),
                    AssignOp::ShrAssign => (None, Some(false)),
                    AssignOp::Assign => unreachable!(),
                };
                let r_id = if shift.is_some() && r.ty != lty {
                    self.int_convert(&r, &lty, e.span)?
                } else {
                    r.id
                };
                let new_id = if let Some(bop) = bop {
                    self.binary_op(bop, &lty, old.id, r_id, e.span)?
                } else {
                    let tid = self.type_id(&lty, e.span)?;
                    let opcode = if shift == Some(true) {
                        OP_SHIFT_LEFT_LOGICAL
                    } else if lty.is_signed_int() {
                        OP_SHIFT_RIGHT_ARITHMETIC
                    } else {
                        OP_SHIFT_RIGHT_LOGICAL
                    };
                    self.result(opcode, tid, &[old.id, r_id])
                };
                self.store_ptr(ptr, &SpvVal { id: new_id, ty: lty });
                Ok(())
            }
            ExprKind::If { .. } => self.emit_if_stmt(e),
            ExprKind::While { cond, body } => self.emit_while(cond, body),
            ExprKind::For { start, end, body, .. } => self.emit_for(e, start, end, body),
            ExprKind::Loop { body } => self.emit_loop(body),
            ExprKind::Break => {
                let Some((brk, _)) = self.loop_stack.last().copied() else {
                    return Err(err("break outside loop", e.span));
                };
                self.branch(brk);
                Ok(())
            }
            ExprKind::Continue => {
                let Some((_, cont)) = self.loop_stack.last().copied() else {
                    return Err(err("continue outside loop", e.span));
                };
                self.branch(cont);
                Ok(())
            }
            ExprKind::Return(_) => {
                self.emit(OP_RETURN, &[]);
                self.terminated = true;
                Ok(())
            }
            _ => {
                let _ = self.emit_expr(e)?;
                Ok(())
            }
        }
    }

    fn emit_if_stmt(&mut self, e: &Expr) -> Result<(), CompileError> {
        let ExprKind::If { cond, then_block, else_branch } = &e.kind else { unreachable!() };
        let c = self.emit_expr(cond)?;
        let then_l = self.new_label();
        let else_l = self.new_label();
        let merge_l = self.new_label();
        self.emit(OP_SELECTION_MERGE, &[merge_l, 0]);
        self.branch_if(c.id, then_l, if else_branch.is_some() { else_l } else { merge_l });
        self.label(then_l);
        self.emit_block(then_block)?;
        if !self.terminated {
            self.branch(merge_l);
        }
        if let Some(eb) = else_branch {
            self.label(else_l);
            match &eb.kind {
                ExprKind::Block(b) => self.emit_block(b)?,
                _ => self.emit_expr_stmt(eb)?,
            }
            if !self.terminated {
                self.branch(merge_l);
            }
        }
        self.label(merge_l);
        Ok(())
    }

    fn emit_while(&mut self, cond: &Expr, body: &Block) -> Result<(), CompileError> {
        let header = self.new_label();
        let cond_l = self.new_label();
        let body_l = self.new_label();
        let cont_l = self.new_label();
        let merge_l = self.new_label();
        self.branch(header);
        self.label(header);
        self.emit(OP_LOOP_MERGE, &[merge_l, cont_l, 0]);
        self.branch(cond_l);
        self.label(cond_l);
        let c = self.emit_expr(cond)?;
        self.branch_if(c.id, body_l, merge_l);
        self.label(body_l);
        self.loop_stack.push((merge_l, cont_l));
        self.emit_block(body)?;
        self.loop_stack.pop();
        if !self.terminated {
            self.branch(cont_l);
        }
        self.label(cont_l);
        self.branch(header);
        self.label(merge_l);
        Ok(())
    }

    fn emit_for(&mut self, e: &Expr, start: &Expr, end: &Expr, body: &Block) -> Result<(), CompileError> {
        let bid = *self.p.for_binding.get(&e.id).ok_or_else(|| err("gpu: missing for binding", e.span))?;
        let lty = self.p.bindings[bid as usize].ty.clone();
        let start_v = self.emit_expr(start)?;
        let end_v = self.emit_expr(end)?;
        let ptr = *self.var_ids.get(&bid).ok_or_else(|| err("gpu: missing for variable", e.span))?;
        self.store_ptr(ptr, &start_v);
        let header = self.new_label();
        let cond_l = self.new_label();
        let body_l = self.new_label();
        let inc_l = self.new_label();
        let merge_l = self.new_label();
        self.branch(header);
        self.label(header);
        self.emit(OP_LOOP_MERGE, &[merge_l, inc_l, 0]);
        self.branch(cond_l);
        self.label(cond_l);
        let cur = self.load_ptr(ptr, &lty, e.span)?;
        let cond_id = self.binary_op(BinOp::Lt, &lty, cur.id, end_v.id, e.span)?;
        self.branch_if(cond_id, body_l, merge_l);
        self.label(body_l);
        self.loop_stack.push((merge_l, inc_l));
        self.emit_block(body)?;
        self.loop_stack.pop();
        if !self.terminated {
            self.branch(inc_l);
        }
        self.label(inc_l);
        let cur2 = self.load_ptr(ptr, &lty, e.span)?;
        let one = self.b.one_for(&lty);
        let next = self.binary_op(BinOp::Add, &lty, cur2.id, one, e.span)?;
        self.store_ptr(ptr, &SpvVal { id: next, ty: lty });
        self.branch(header);
        self.label(merge_l);
        Ok(())
    }

    fn emit_loop(&mut self, body: &Block) -> Result<(), CompileError> {
        let header = self.new_label();
        let body_l = self.new_label();
        let cont_l = self.new_label();
        let merge_l = self.new_label();
        self.branch(header);
        self.label(header);
        self.emit(OP_LOOP_MERGE, &[merge_l, cont_l, 0]);
        self.branch(body_l);
        self.label(body_l);
        self.loop_stack.push((merge_l, cont_l));
        self.emit_block(body)?;
        self.loop_stack.pop();
        if !self.terminated {
            self.branch(cont_l);
        }
        self.label(cont_l);
        self.branch(header);
        self.label(merge_l);
        Ok(())
    }

    // ------------------------------------------------------------------ kernel driver

    fn generate(mut self, ki: usize) -> Result<(), CompileError> {
        // Directives: Vulkan fixes the 1-D workgroup size in the SPIR-V module.
        let dir = |name: &str| self.kernel.directives.iter().find(|d| d.name == name).map(|d| d.value);
        let lx = dir("vulkan.local_size_x").unwrap_or(64) as u32;
        let ly = dir("vulkan.local_size_y").unwrap_or(1) as u32;
        let lz = dir("vulkan.local_size_z").unwrap_or(1) as u32;
        if ly != 1 || lz != 1 {
            return Err(err("Vulkan backend supports 1-D workgroups; local_size_y and local_size_z must be 1", self.kernel.span));
        }
        if lx == 0 || lx > 1024 {
            return Err(err("Vulkan local_size_x must be between 1 and 1024", self.kernel.span));
        }
        self.local_size = [lx, ly, lz];
        // Workgroup size is specialised per pipeline so a FLUX launch can pick
        // the threadgroup size at run time (matching Metal/CUDA semantics).
        let mut spec_ids = [0u32; 3];
        for (axis, val) in [lx, ly, lz].into_iter().enumerate() {
            let sid = self.b.alloc();
            emit_words(&mut self.b.types_consts, OP_SPEC_CONSTANT, &[self.b.type_u32, sid, val]);
            emit_words(&mut self.b.annotations, OP_DECORATE, &[sid, DEC_SPEC_ID, 3 * ki as u32 + axis as u32]);
            spec_ids[axis] = sid;
        }
        self.group_size_spec = spec_ids[0];

        let nbufs = self.kernel.params.iter().filter(|p| matches!(p.ty, Ty::Slice(_, _))).count();
        let nscalars = self.kernel.params.len() - nbufs;
        self.nbufs = nbufs;
        self.nscalars = nscalars;

        // Descriptor variables for slice buffers.
        let mut slice_idx = 0u32;
        for p in &self.kernel.params {
            if let Ty::Slice(elem, _) = &p.ty {
                let (var, ptr_ty) = self.make_ssbo(slice_idx, elem, 4)?;
                self.slice_vars.insert(p.binding, var);
                self.slice_ptr_tys.insert(p.binding, ptr_ty);
                self.slice_elem.insert(p.binding, (**elem).clone());
                slice_idx += 1;
            }
        }
        // Argument slots (scalars then hidden lengths), always at binding nbufs.
        let (args_var, args_ptr_u64) = self.make_ssbo(nbufs as u32, &Ty::U64, 8)?;
        self.args_var = args_var;
        self.args_ptr_u64 = args_ptr_u64;
        // Pre-scan every binding used by the kernel.
        let mut scan = Scan {
            scalar_bindings: Vec::new(),
            seen_scalar: HashSet::new(),
            shared: Vec::new(),
            seen_shared: HashSet::new(),
        };
        for p in &self.kernel.params {
            match &p.ty {
                Ty::Slice(_, _) => {}
                _ => scan.add_scalar(p.binding, &p.ty),
            }
        }
        scan_block_bindings(&self.kernel.body, self.p, &mut scan);

        // Allocate shared Workgroup arrays.
        for (bid, elem, len) in &scan.shared {
            let elem_tid = self.type_id(elem, self.kernel.span)?;
            let len_c = self.b.const_u32(*len as u32);
            let arr_tid = self.b.array_type(elem_tid, len_c);
            let ptr_arr = self.b.pointer_type(STORAGE_WORKGROUP, arr_tid);
            let var = self.b.alloc();
            emit_words(&mut self.b.globals, OP_VARIABLE, &[ptr_arr, var, STORAGE_WORKGROUP]);
            self.shared_ids.insert(*bid, var);
            self.shared_elem.insert(*bid, elem.clone());
            self.shared_lens.insert(*bid, *len as u64);
        }

        // Allocate Function variables (must be the first instructions of entry).
        let mut entry_vars: Vec<Vec<u32>> = Vec::new();
        for bid in &scan.scalar_bindings {
            let ty = self.p.bindings[*bid as usize].ty.clone();
            let tid = self.type_id(&ty, self.kernel.span)?;
            let ptr_ty = self.b.pointer_type(STORAGE_FUNCTION, tid);
            let var = self.b.alloc();
            entry_vars.push(vec![ptr_ty, var, STORAGE_FUNCTION]);
            self.var_ids.insert(*bid, var);
            self.var_tys.insert(*bid, ty);
        }
        // Slice length locals (u64).
        let ptr_u64_fn = self.b.pointer_type(STORAGE_FUNCTION, self.b.type_u64);
        let mut scalar_params: Vec<(BindingId, Ty)> = Vec::new();
        for (i, p) in self.kernel.params.iter().enumerate() {
            if matches!(p.ty, Ty::Slice(_, _)) {
                let var = self.b.alloc();
                entry_vars.push(vec![ptr_u64_fn, var, STORAGE_FUNCTION]);
                self.slice_len_vars.insert(p.binding, var);
            } else {
                scalar_params.push((p.binding, p.ty.clone()));
                let _ = i;
            }
        }

        // Function header and entry block variable declarations.
        let fn_id = self.b.alloc();
        let entry_label = self.b.alloc();
        self.current_label = entry_label;
        self.terminated = false;
        emit_words(&mut self.code, OP_FUNCTION, &[self.b.type_void, fn_id, 0, self.b.fn_type]);
        self.label(entry_label);
        for v in &entry_vars {
            self.emit(OP_VARIABLE, v);
        }

        // Initialize scalar parameters from the argument block.
        for (scalar_idx, (bid, ty)) in scalar_params.iter().enumerate() {
            let slot = self.load_arg_u64(scalar_idx as u32);
            let val = self.load_slot_as(slot, ty, self.kernel.span)?;
            let ptr = *self.var_ids.get(bid).unwrap();
            self.emit(OP_STORE, &[ptr, val]);
        }
        // Initialize hidden slice lengths.
        let mut slice_i = 0u32;
        for p in &self.kernel.params {
            if matches!(p.ty, Ty::Slice(_, _)) {
                let len = self.load_arg_u64(nscalars as u32 + slice_i);
                let var = *self.slice_len_vars.get(&p.binding).unwrap();
                self.emit(OP_STORE, &[var, len]);
                slice_i += 1;
            }
        }

        self.emit_block(&self.kernel.body)?;
        if !self.terminated {
            self.emit(OP_RETURN, &[]);
            self.terminated = true;
        }
        emit_words(&mut self.code, OP_FUNCTION_END, &[]);
        self.b.functions.extend_from_slice(&self.code);
        let name = format!("flux_kernel_{}", ki);
        self.b.entry_points.push((fn_id, name, self.local_size, self.interface_inputs.clone(), spec_ids));
        Ok(())
    }
}

/// Generates one SPIR-V 1.3 compute module with entry points
/// `flux_kernel_0..N-1`. Validated structurally by the compiler tests and
/// executable by the Vulkan runtime when a Vulkan device is available.
pub fn generate_spirv(checked: &CheckedProgram) -> Result<Vec<u8>, CompileError> {
    if checked.kernels.is_empty() {
        return Ok(Vec::new());
    }
    let mut b = Builder::new();
    for (ki, kernel) in checked.kernels.iter().enumerate() {
        let gen = KernelGen {
            b: &mut b,
            p: checked,
            kernel,
            code: Vec::new(),
            terminated: false,
            current_label: 0,
            var_ids: HashMap::new(),
            var_tys: HashMap::new(),
            shared_ids: HashMap::new(),
            shared_elem: HashMap::new(),
            shared_lens: HashMap::new(),
            slice_vars: HashMap::new(),
            slice_ptr_tys: HashMap::new(),
            slice_elem: HashMap::new(),
            slice_len_vars: HashMap::new(),
            loop_stack: Vec::new(),
            args_var: 0,
            args_ptr_u64: 0,
            nbufs: 0,
            nscalars: 0,
            local_size: [64, 1, 1],
            group_size_spec: 0,
            interface_inputs: Vec::new(),
            input_vars: HashMap::new(),
        };
        gen.generate(ki)?;
    }

    // Subgroup capabilities are only advertised when a kernel needs them.
    let mut has_shuffle = false;
    let mut has_subgroup = false;
    for inst in &b.functions {
        let _ = inst;
    }
    // Detect from instruction stream: OpGroupNonUniformShuffle = 345, and
    // subgroup Input builtins were decorated above.
    {
        let mut i = 0usize;
        while i < b.functions.len() {
            let w = b.functions[i];
            let op = (w & 0xffff) as u16;
            if op == OP_GROUP_NON_UNIFORM_SHUFFLE {
                has_shuffle = true;
                has_subgroup = true;
            }
            let wc = (w >> 16) as usize;
            if wc == 0 { break; }
            i += wc;
        }
        let mut i = 0usize;
        while i < b.annotations.len() {
            let w = b.annotations[i];
            let wc = (w >> 16) as usize;
            if wc == 0 { break; }
            if (w & 0xffff) as u16 == OP_DECORATE && b.annotations.get(i + 2).copied() == Some(DEC_BUILTIN) {
                let builtin = b.annotations.get(i + 3).copied().unwrap_or(0);
                if builtin == BUILTIN_SUBGROUP_SIZE || builtin == BUILTIN_SUBGROUP_LOCAL_INVOCATION_ID {
                    has_subgroup = true;
                }
            }
            i += wc;
        }
    }
    if has_subgroup && !b.caps.contains(&CAP_GROUP_NON_UNIFORM) {
        b.caps.push(CAP_GROUP_NON_UNIFORM);
    }
    if has_shuffle && !b.caps.contains(&CAP_GROUP_NON_UNIFORM_SHUFFLE) {
        b.caps.push(CAP_GROUP_NON_UNIFORM_SHUFFLE);
    }

    let mut words: Vec<u32> = Vec::new();
    words.extend_from_slice(&[0x0723_0203, 0x0001_0300, 0, b.next_id, 0]);
    for cap in &b.caps {
        emit_words(&mut words, OP_CAPABILITY, &[*cap]);
    }
    emit_words(&mut words, OP_MEMORY_MODEL, &[0, 1]);
    for (fn_id, name, _local, iface, _spec) in &b.entry_points {
        let mut ops = vec![EXECUTION_MODEL_GLCOMPUTE, *fn_id];
        ops.extend_from_slice(&string_words(name));
        ops.extend_from_slice(iface);
        emit_words(&mut words, OP_ENTRY_POINT, &ops);
    }
    for (fn_id, _, _local, _, spec) in &b.entry_points {
        emit_words(
            &mut words,
            OP_EXECUTION_MODE_ID,
            &[*fn_id, EXECUTION_MODE_LOCAL_SIZE_ID, spec[0], spec[1], spec[2]],
        );
    }
    words.extend_from_slice(&b.annotations);
    words.extend_from_slice(&b.types_consts);
    words.extend_from_slice(&b.globals);
    words.extend_from_slice(&b.functions);
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    Ok(bytes)
}
