use crate::sema::{EnumInstance, StructInstance, Ty};

#[derive(Clone, Debug)]
pub struct Layout {
    pub size: u64,
    pub align: u64,
    pub fields: Vec<u64>,
    /// Size of the discriminant for enum types (0 for non-enums).
    pub tag_size: u64,
    /// Offset of the payload area from the start of the enum (0 for non-enums).
    pub payload_offset: u64,
    /// Absolute field offsets for each enum variant (empty for non-enums).
    pub variant_fields: Vec<Vec<u64>>,
}

fn align_up(n: u64, a: u64) -> u64 {
    if a <= 1 {
        n
    } else {
        (n + a - 1) / a * a
    }
}

fn plain(size: u64, align: u64, fields: Vec<u64>) -> Layout {
    Layout { size, align, fields, tag_size: 0, payload_offset: 0, variant_fields: Vec::new() }
}

pub fn layout(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> Layout {
    match ty {
        Ty::Unit | Ty::Never => plain(0, 1, vec![]),
        Ty::Bool => plain(1, 1, vec![]),
        Ty::I32 | Ty::F32 => plain(4, 4, vec![]),
        Ty::I64 | Ty::U64 | Ty::Usize | Ty::F64 | Ty::Ref(_, _) | Ty::Ptr(_, _) | Ty::GpuBuf(_) | Ty::GpuShared(_) | Ty::Task(_)
        | Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Queue(_) | Ty::PriorityQueue(_) | Ty::LinkedList(_) => {
            plain(8, 8, vec![])
        }
        Ty::Deque(_) => plain(56, 8, vec![]),
        Ty::Str => plain(16, 8, vec![0, 8]),
        Ty::String | Ty::Vec(_) | Ty::Bytes => plain(24, 8, vec![0, 8, 16]),
        Ty::Array(elem, n) => {
            let l = layout(elem, structs, enums);
            plain(l.size.saturating_mul(*n as u64), l.align, vec![])
        }
        Ty::Slice(_, _) | Ty::Fn(_, _) | Ty::Closure(_) => plain(16, 8, vec![0, 8]),
        Ty::Struct(id) => {
            let inst = &structs[*id as usize];
            let mut off = 0u64;
            let mut align = 1u64;
            let mut fields = Vec::new();
            for (_, fty) in &inst.fields {
                let fl = layout(fty, structs, enums);
                if fl.align > align {
                    align = fl.align;
                }
                off = align_up(off, fl.align);
                fields.push(off);
                off += fl.size;
            }
            plain(align_up(off, align), align, fields)
        }
        Ty::Enum(id) => {
            let inst = &enums[*id as usize];
            // A 4-byte tag fits the IR's native I32 load/store width. Payloads
            // are aligned once; the largest variant determines the enum size.
            let tag_size = 4u64;
            let mut payload_align = 1u64;
            let mut max_payload_size = 0u64;
            let mut variant_offsets = Vec::new();
            for v in &inst.variants {
                let mut rel = 0u64;
                let mut offs = Vec::new();
                for (_, fty) in &v.fields {
                    let fl = layout(fty, structs, enums);
                    payload_align = payload_align.max(fl.align);
                    rel = align_up(rel, fl.align);
                    offs.push(rel);
                    rel += fl.size;
                }
                max_payload_size = max_payload_size.max(rel);
                variant_offsets.push(offs);
            }
            let payload_offset = align_up(tag_size, payload_align);
            let align = payload_align.max(tag_size);
            for offs in &mut variant_offsets {
                for o in offs.iter_mut() {
                    *o += payload_offset;
                }
            }
            let size = align_up(payload_offset + max_payload_size, align);
            Layout {
                size,
                align,
                fields: Vec::new(),
                tag_size,
                payload_offset,
                variant_fields: variant_offsets,
            }
        }
    }
}

pub fn size_of(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> u64 {
    layout(ty, structs, enums).size
}

pub fn align_of(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> u64 {
    layout(ty, structs, enums).align
}

pub fn field_offset(ty: &Ty, field: usize, structs: &[StructInstance], enums: &[EnumInstance]) -> u64 {
    layout(ty, structs, enums).fields.get(field).copied().unwrap_or(0)
}

pub fn needs_drop(ty: &Ty, structs: &[StructInstance], enums: &[EnumInstance]) -> bool {
    match ty {
        Ty::String | Ty::Vec(_) | Ty::GpuBuf(_) | Ty::Bytes | Ty::Task(_) | Ty::Fn(_, _) | Ty::Closure(_)
        | Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Deque(_) | Ty::Queue(_) | Ty::PriorityQueue(_)
        | Ty::LinkedList(_) => true,
        Ty::Array(elem, _) => needs_drop(elem, structs, enums),
        Ty::Struct(id) => structs[*id as usize].fields.iter().any(|(_, t)| needs_drop(t, structs, enums)),
        Ty::Enum(id) => enums[*id as usize]
            .variants
            .iter()
            .any(|v| v.fields.iter().any(|(_, t)| needs_drop(t, structs, enums))),
        _ => false,
    }
}

pub fn is_aggregate(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Str | Ty::String | Ty::Vec(_) | Ty::Array(_, _) | Ty::Struct(_) | Ty::Enum(_) | Ty::GpuBuf(_) | Ty::GpuShared(_) | Ty::Task(_)
        | Ty::Fn(_, _) | Ty::Closure(_)
        | Ty::HashMap(_, _) | Ty::HashSet(_) | Ty::Deque(_) | Ty::Queue(_) | Ty::PriorityQueue(_)
        | Ty::LinkedList(_) | Ty::Bytes
    )
}
