use crate::sema::{StructInstance, Ty};

#[derive(Clone, Debug)]
pub struct Layout {
    pub size: u64,
    pub align: u64,
    pub fields: Vec<u64>,
}

fn align_up(n: u64, a: u64) -> u64 {
    if a <= 1 {
        n
    } else {
        (n + a - 1) / a * a
    }
}

pub fn layout(ty: &Ty, structs: &[StructInstance]) -> Layout {
    match ty {
        Ty::Unit | Ty::Never => Layout { size: 0, align: 1, fields: vec![] },
        Ty::Bool => Layout { size: 1, align: 1, fields: vec![] },
        Ty::I32 | Ty::F32 => Layout { size: 4, align: 4, fields: vec![] },
        Ty::I64 | Ty::U64 | Ty::Usize | Ty::F64 | Ty::Ref(_, _) | Ty::Ptr(_, _) | Ty::GpuBuf(_) | Ty::GpuShared(_) | Ty::Task(_)
        | Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Deque(_) | Ty::Queue(_) | Ty::PriorityQueue(_) | Ty::LinkedList(_) => {
            Layout { size: 8, align: 8, fields: vec![] }
        }
        Ty::Str => Layout { size: 16, align: 8, fields: vec![0, 8] },
        Ty::String | Ty::Vec(_) | Ty::Bytes => Layout { size: 24, align: 8, fields: vec![0, 8, 16] },
        Ty::Array(elem, n) => {
            let l = layout(elem, structs);
            Layout { size: l.size.saturating_mul(*n as u64), align: l.align, fields: vec![] }
        }
        Ty::Slice(_, _) => Layout { size: 16, align: 8, fields: vec![] },
        Ty::Struct(id) => {
            let inst = &structs[*id as usize];
            let mut off = 0u64;
            let mut align = 1u64;
            let mut fields = Vec::new();
            for (_, fty) in &inst.fields {
                let fl = layout(fty, structs);
                if fl.align > align {
                    align = fl.align;
                }
                off = align_up(off, fl.align);
                fields.push(off);
                off += fl.size;
            }
            Layout { size: align_up(off, align), align, fields }
        }
    }
}

pub fn size_of(ty: &Ty, structs: &[StructInstance]) -> u64 {
    layout(ty, structs).size
}

pub fn align_of(ty: &Ty, structs: &[StructInstance]) -> u64 {
    layout(ty, structs).align
}

pub fn field_offset(ty: &Ty, field: usize, structs: &[StructInstance]) -> u64 {
    layout(ty, structs).fields.get(field).copied().unwrap_or(0)
}

pub fn needs_drop(ty: &Ty, structs: &[StructInstance]) -> bool {
    match ty {
        Ty::String | Ty::Vec(_) | Ty::GpuBuf(_) | Ty::Bytes
        | Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Deque(_) | Ty::Queue(_) | Ty::PriorityQueue(_)
        | Ty::LinkedList(_) => true,
        Ty::Array(elem, _) => needs_drop(elem, structs),
        Ty::Struct(id) => structs[*id as usize].fields.iter().any(|(_, t)| needs_drop(t, structs)),
        _ => false,
    }
}

pub fn is_aggregate(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Str | Ty::String | Ty::Vec(_) | Ty::Array(_, _) | Ty::Struct(_) | Ty::GpuBuf(_) | Ty::GpuShared(_) | Ty::Task(_)
        | Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Deque(_) | Ty::Queue(_) | Ty::PriorityQueue(_)
        | Ty::LinkedList(_) | Ty::Bytes
    )
}
