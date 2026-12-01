// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::ir::{IrFn, IrInstr, IrLValueStep, IrProgram, IrSchema, IrType};

pub(super) fn c_type_mode(ty: &IrType, uses_autograd: bool) -> String {
    match ty {
        IrType::I64 => "int64_t".to_string(),
        IrType::F32 => if uses_autograd { "MoraAgFloat" } else { "float" }.to_string(),
        IrType::Bool => "bool".to_string(),
        IrType::Str => "const char *".to_string(),
        IrType::Void => "void".to_string(),
        IrType::Tensor { .. } => {
            if uses_autograd { "MoraAgTensor" } else { "MoraTensor" }.to_string()
        }
        IrType::ShapeList => "MoraShape".to_string(),
        IrType::List(_) => "MoraList".to_string(),
        IrType::Map(_, _) => "MoraMap".to_string(),
        IrType::Schema(name) => format!("MoraSchema_{}", name),
        IrType::ProcResult => "MoraProcResult".to_string(),
    }
}

pub(super) fn c_type(ty: &IrType) -> String {
    c_type_mode(ty, false)
}

pub(super) fn c_zero_init_mode(ty: &IrType, uses_autograd: bool) -> &'static str {
    match ty {
        IrType::I64 => "0",
        IrType::F32 => if uses_autograd { "{0.0f, -1, 0u}" } else { "0.0f" },
        IrType::Bool => "false",
        IrType::Str => "\"\"",
        IrType::Void => "",
        IrType::Tensor { .. } => if uses_autograd { "{{{0}}, -1, 0u}" } else { "{0}" },
        IrType::ShapeList | IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_) => "{0}",
        IrType::ProcResult => "{0, \"\", \"\"}",
    }
}

pub(super) fn escape_c_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(super) fn collect_reg_types(func: &IrFn) -> Vec<IrType> {
    let mut types = vec![IrType::I64; func.num_regs];
    for instr in &func.instrs {
        match instr {
            IrInstr::PromoteTensor { dst, .. } => types[dst.0] = IrType::Tensor { rank: 1 },
            IrInstr::PromoteStr { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::ConstInt { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::ConstFloat { dst, .. } => types[dst.0] = IrType::F32,
            IrInstr::ConstBool { dst, .. } => types[dst.0] = IrType::Bool,
            IrInstr::ConstStr { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::LoadVar { dst, ty, .. } => types[dst.0] = ty.clone(),
            IrInstr::Unary { dst, ty, .. } => types[dst.0] = ty.clone(),
            IrInstr::Binary { dst, out_ty, .. } => types[dst.0] = out_ty.clone(),
            IrInstr::TensorZeros { dst, dims, .. }
            | IrInstr::TensorOnes { dst, dims, .. }
            | IrInstr::TensorRand { dst, dims, .. } => {
                types[dst.0] = IrType::Tensor { rank: dims.len() };
            }
            IrInstr::TensorConst { dst, shape, .. } => {
                types[dst.0] = IrType::Tensor { rank: shape.len() };
            }
            IrInstr::TensorTranspose { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 2 };
            }
            IrInstr::TensorRelu { dst, src, .. }
            | IrInstr::TensorExp { dst, src, .. }
            | IrInstr::TensorLog { dst, src, .. }
            | IrInstr::TensorSigmoid { dst, src, .. }
            | IrInstr::TensorSilu { dst, src, .. }
            | IrInstr::TensorTanh { dst, src, .. }
            | IrInstr::TensorSoftmax { dst, src, .. }
            | IrInstr::AutogradTrack { dst, src, .. }
            | IrInstr::AutogradDetach { dst, src, .. }
            | IrInstr::AutogradGrad { dst, src, .. } => {
                types[dst.0] = types[src.0].clone();
            }
            IrInstr::GpuMatmulFused { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 2 };
            }
            IrInstr::TensorRmsNorm { dst, x, .. }
            | IrInstr::TensorRope { dst, x, .. } => {
                types[dst.0] = types[x.0].clone();
            }
            IrInstr::TensorEmbed { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 1 };
            }
            IrInstr::TensorCacheWrite { dst, cache, .. } => {
                types[dst.0] = types[cache.0].clone();
            }
            IrInstr::TensorKvAttention { dst, q, .. } => {
                types[dst.0] = types[q.0].clone();
            }
            IrInstr::TensorCausalAttention { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 2 };
            }
            IrInstr::TensorArgmax { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::TensorSum { dst, .. }
            | IrInstr::TensorMean { dst, .. }
            | IrInstr::TensorMseLoss { dst, .. }
            | IrInstr::TensorCrossEntropy { dst, .. } => types[dst.0] = IrType::F32,
            IrInstr::TensorShape { dst, .. } => types[dst.0] = IrType::ShapeList,
            IrInstr::ShapeLen { dst, .. }
            | IrInstr::ShapeIndex { dst, .. }
            | IrInstr::StrLen { dst, .. }
            | IrInstr::CastInt { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::EnvGet { dst, .. }
            | IrInstr::EnvGetOr { dst, .. }
            | IrInstr::GgufMeta { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::GgufLoad { dst, .. } => types[dst.0] = IrType::Tensor { rank: 1 },
            IrInstr::CastFloat { dst, .. } => types[dst.0] = IrType::F32,
            IrInstr::ToStr { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::StructInit { dst, schema, .. } => {
                types[dst.0] = IrType::Schema(schema.clone());
            }
            IrInstr::FieldGet { dst, ty, .. } => types[dst.0] = ty.clone(),
            IrInstr::ListNew { dst, elem_ty, .. } | IrInstr::ListAppend { dst, elem_ty, .. } => {
                types[dst.0] = IrType::List(Box::new(elem_ty.clone()));
            }
            IrInstr::ListLen { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::ListGet { dst, elem_ty, .. } => types[dst.0] = elem_ty.clone(),
            IrInstr::ShapeToList { dst, .. } => {
                types[dst.0] = IrType::List(Box::new(IrType::I64));
            }
            IrInstr::StrOp { dst, out_ty, .. } | IrInstr::FsOp { dst, out_ty, .. } => {
                types[dst.0] = out_ty.clone();
            }
            IrInstr::MapNew {
                dst,
                key_ty,
                val_ty,
                ..
            } => {
                types[dst.0] = IrType::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone()));
            }
            IrInstr::MapLen { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::MapGet { dst, val_ty, .. } | IrInstr::MapGetOr { dst, val_ty, .. } => {
                types[dst.0] = val_ty.clone();
            }
            IrInstr::MapHas { dst, .. } | IrInstr::MapRemove { dst, .. } => {
                types[dst.0] = IrType::Bool;
            }
            IrInstr::MapKeys { dst, key_ty, .. } => {
                types[dst.0] = IrType::List(Box::new(key_ty.clone()));
            }
            IrInstr::MapValues { dst, val_ty, .. } => {
                types[dst.0] = IrType::List(Box::new(val_ty.clone()));
            }
            IrInstr::OsArgs { dst } => {
                types[dst.0] = IrType::List(Box::new(IrType::Str));
            }
            IrInstr::ProcRun { dst, .. } => {
                types[dst.0] = IrType::ProcResult;
            }
            IrInstr::IoReadLine { dst, .. } => {
                types[dst.0] = IrType::Str;
            }
            IrInstr::Call {
                dst,
                ret_ty,
                ..
            }
            | IrInstr::ExternCall {
                dst,
                ret_ty,
                ..
            } if *ret_ty != IrType::Void => {
                types[dst.0] = ret_ty.clone();
            }
            _ => {}
        }
    }
    types
}


pub(super) fn is_c_abi_type(ty: &IrType, allow_void: bool) -> bool {
    match ty {
        IrType::I64 | IrType::F32 | IrType::Bool | IrType::Str | IrType::Tensor { .. } => true,
        IrType::Void => allow_void,
        _ => false,
    }
}

pub(super) fn ir_type_mangle(ty: &IrType) -> String {
    match ty {
        IrType::I64 => "i64".to_string(),
        IrType::F32 => "f32".to_string(),
        IrType::Bool => "bool".to_string(),
        IrType::Str => "str".to_string(),
        IrType::Void => "void".to_string(),
        IrType::Tensor { rank } => format!("t{}", rank),
        IrType::ShapeList => "shape".to_string(),
        IrType::List(inner) => format!("L_{}_E", ir_type_mangle(inner)),
        IrType::Map(k, v) => format!("M_{}_V_{}_E", ir_type_mangle(k), ir_type_mangle(v)),
        IrType::Schema(name) => format!("S{}_{}", name.len(), name),
        IrType::ProcResult => "proc_result".to_string(),
    }
}

pub(super) fn map_key_kind_c(ty: &IrType) -> &'static str {
    match ty {
        IrType::I64 => "MORA_KEY_I64",
        IrType::Bool => "MORA_KEY_BOOL",
        _ => "MORA_KEY_STR",
    }
}

fn type_contains_cow_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    visiting: &mut HashSet<String>,
) -> bool {
    match ty {
        IrType::List(_) | IrType::Map(_, _) => true,
        IrType::Schema(name) => {
            if !visiting.insert(name.clone()) {
                return false;
            }
            let found = schema_map.get(name).is_some_and(|s| {
                s.fields
                    .iter()
                    .any(|(_, ft)| type_contains_cow_rec(ft, schema_map, visiting))
            });
            visiting.remove(name);
            found
        }
        _ => false,
    }
}

pub(super) fn type_contains_cow(ty: &IrType, schema_map: &BTreeMap<String, &IrSchema>) -> bool {
    let mut visiting = HashSet::new();
    type_contains_cow_rec(ty, schema_map, &mut visiting)
}

pub(super) fn ir_type_uses_proc_result(ty: &IrType) -> bool {
    match ty {
        IrType::ProcResult => true,
        IrType::List(inner) => ir_type_uses_proc_result(inner),
        IrType::Map(k, v) => ir_type_uses_proc_result(k) || ir_type_uses_proc_result(v),
        _ => false,
    }
}

pub(super) fn program_uses_os(program: &IrProgram) -> bool {
    for s in &program.schemas {
        for (_, ft) in &s.fields {
            if ir_type_uses_proc_result(ft) {
                return true;
            }
        }
    }
    for func in &program.functions {
        if ir_type_uses_proc_result(&func.ret_ty)
            || func.params.iter().any(|(_, t)| ir_type_uses_proc_result(t))
            || func.locals.iter().any(|v| ir_type_uses_proc_result(&v.ty))
        {
            return true;
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::FsOp { .. }
                | IrInstr::OsArgs { .. }
                | IrInstr::OsExit { .. }
                | IrInstr::ProcRun { .. }
                | IrInstr::Eprint { .. }
                | IrInstr::IoReadLine { .. } => return true,
                IrInstr::FieldGet { schema, .. } if schema == "ProcResult" => return true,
                _ => {}
            }
        }
    }
    false
}

pub(super) fn program_uses_sys(program: &IrProgram) -> bool {
    if program_uses_os(program) {
        return true;
    }
    for s in &program.schemas {
        for (_, ft) in &s.fields {
            if matches!(ft, IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_)) {
                return true;
            }
        }
    }
    for func in &program.functions {
        if matches!(func.ret_ty, IrType::List(_) | IrType::Map(_, _))
            || func
                .params
                .iter()
                .any(|(_, t)| matches!(t, IrType::List(_) | IrType::Map(_, _)))
            || func
                .locals
                .iter()
                .any(|v| matches!(v.ty, IrType::List(_) | IrType::Map(_, _)))
        {
            return true;
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::ListNew { .. }
                | IrInstr::ListLen { .. }
                | IrInstr::ListGet { .. }
                | IrInstr::ListSet { .. }
                | IrInstr::ListPush { .. }
                | IrInstr::ListAppend { .. }
                | IrInstr::ShapeToList { .. }
                | IrInstr::StrOp { .. }
                | IrInstr::StrLen { .. }
                | IrInstr::MapNew { .. }
                | IrInstr::MapLen { .. }
                | IrInstr::MapGet { .. }
                | IrInstr::MapGetOr { .. }
                | IrInstr::MapHas { .. }
                | IrInstr::MapSet { .. }
                | IrInstr::MapRemove { .. }
                | IrInstr::MapKeys { .. }
                | IrInstr::MapValues { .. } => return true,
                IrInstr::FieldSet { path, .. }
                    if path
                        .iter()
                        .any(|s| matches!(s, IrLValueStep::Index { .. } | IrLValueStep::MapIndex { .. })) =>
                {
                    return true;
                }
                IrInstr::Binary {
                    lhs_ty: IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_),
                    ..
                } => return true,
                IrInstr::Print {
                    ty: IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_),
                    ..
                } => return true,
                IrInstr::ToStr {
                    src_ty: IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_),
                    ..
                } => return true,
                IrInstr::CastInt { src_ty, .. } | IrInstr::CastFloat { src_ty, .. }
                    if *src_ty == IrType::Str =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

fn collect_schema_deps_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    visiting: &mut HashSet<String>,
    visited: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    match ty {
        IrType::List(inner) => collect_schema_deps_rec(inner, schema_map, visiting, visited, out),
        IrType::Map(k, v) => {
            collect_schema_deps_rec(k, schema_map, visiting, visited, out);
            collect_schema_deps_rec(v, schema_map, visiting, visited, out);
        }
        IrType::Schema(name) => {
            if visited.contains(name) || !visiting.insert(name.clone()) {
                return;
            }
            if let Some(s) = schema_map.get(name) {
                for (_, ft) in &s.fields {
                    collect_schema_deps_rec(ft, schema_map, visiting, visited, out);
                }
            }
            visiting.remove(name);
            if visited.insert(name.clone()) {
                out.push(name.clone());
            }
        }
        _ => {}
    }
}

pub(super) fn topo_sort_schemas(schemas: &[IrSchema]) -> Vec<&IrSchema> {
    let mut schema_map = BTreeMap::new();
    for s in schemas {
        schema_map.insert(s.name.clone(), s);
    }
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    let mut names = Vec::new();
    for s in schemas {
        collect_schema_deps_rec(
            &IrType::Schema(s.name.clone()),
            &schema_map,
            &mut visiting,
            &mut visited,
            &mut names,
        );
    }
    names
        .into_iter()
        .filter_map(|n| schema_map.get(&n).copied())
        .collect()
}

fn collect_ir_type_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    seen: &mut HashSet<String>,
    visiting: &mut HashSet<String>,
    out: &mut Vec<IrType>,
) {
    if *ty == IrType::Void {
        return;
    }
    let m = ir_type_mangle(ty);
    if seen.contains(&m) || !visiting.insert(m.clone()) {
        return;
    }
    match ty {
        IrType::List(inner) => {
            collect_ir_type_rec(inner, schema_map, seen, visiting, out);
        }
        IrType::Map(k, v) => {
            collect_ir_type_rec(k, schema_map, seen, visiting, out);
            collect_ir_type_rec(v, schema_map, seen, visiting, out);
        }
        IrType::Schema(name) => {
            if let Some(s) = schema_map.get(name) {
                for (_, ft) in &s.fields {
                    collect_ir_type_rec(ft, schema_map, seen, visiting, out);
                }
            }
        }
        _ => {}
    }
    visiting.remove(&m);
    if seen.insert(m) {
        out.push(ty.clone());
    }
}

pub(super) fn emit_sys_type_helpers(
    out: &mut String,
    program: &IrProgram,
    schema_map: &BTreeMap<String, &IrSchema>,
    uses_autograd: bool,
) {
    let mut seen = HashSet::new();
    let mut visiting = HashSet::new();
    let mut order = Vec::new();

    for s in &program.schemas {
        collect_ir_type_rec(
            &IrType::Schema(s.name.clone()),
            schema_map,
            &mut seen,
            &mut visiting,
            &mut order,
        );
    }
    for func in &program.functions {
        collect_ir_type_rec(&func.ret_ty, schema_map, &mut seen, &mut visiting, &mut order);
        for (_, pty) in &func.params {
            collect_ir_type_rec(pty, schema_map, &mut seen, &mut visiting, &mut order);
        }
        for v in &func.locals {
            collect_ir_type_rec(&v.ty, schema_map, &mut seen, &mut visiting, &mut order);
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::ListNew { elem_ty, .. }
                | IrInstr::ListGet { elem_ty, .. }
                | IrInstr::ListSet { elem_ty, .. }
                | IrInstr::ListPush { elem_ty, .. }
                | IrInstr::ListAppend { elem_ty, .. } => {
                    let list_ty = IrType::List(Box::new(elem_ty.clone()));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapNew { key_ty, val_ty, .. }
                | IrInstr::MapGet { key_ty, val_ty, .. }
                | IrInstr::MapGetOr { key_ty, val_ty, .. }
                | IrInstr::MapSet { key_ty, val_ty, .. }
                | IrInstr::MapRemove { key_ty, val_ty, .. } => {
                    let map_ty = IrType::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone()));
                    collect_ir_type_rec(&map_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapHas { key_ty, .. } => {
                    collect_ir_type_rec(key_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapKeys { key_ty, .. } => {
                    let list_ty = IrType::List(Box::new(key_ty.clone()));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapValues { val_ty, .. } => {
                    let list_ty = IrType::List(Box::new(val_ty.clone()));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::ShapeToList { .. } => {
                    let list_ty = IrType::List(Box::new(IrType::I64));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::StrOp { out_ty, .. } | IrInstr::FsOp { out_ty, .. } => {
                    collect_ir_type_rec(out_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::OsArgs { .. } => {
                    let list_ty = IrType::List(Box::new(IrType::Str));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::ProcRun { .. } => {
                    collect_ir_type_rec(
                        &IrType::ProcResult,
                        schema_map,
                        &mut seen,
                        &mut visiting,
                        &mut order,
                    );
                }
                IrInstr::Binary { lhs_ty, rhs_ty, .. } => {
                    collect_ir_type_rec(lhs_ty, schema_map, &mut seen, &mut visiting, &mut order);
                    collect_ir_type_rec(rhs_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::Print { ty, .. } | IrInstr::Eprint { ty, .. } => {
                    collect_ir_type_rec(ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::ToStr { src_ty, .. } => {
                    collect_ir_type_rec(src_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                _ => {}
            }
        }
    }

    // Forward declarations for mark_shared, eq, fmt
    for ty in &order {
        let m = ir_type_mangle(ty);
        let ct = c_type_mode(ty, uses_autograd);
        if type_contains_cow(ty, schema_map) {
            let _ = writeln!(out, "static void mora_mark_shared_{}({} *v);", m, ct);
            let _ = writeln!(out, "static void mora_mark_raw_{}(void *p);", m);
        }
        let _ = writeln!(out, "static bool mora_eq_{}({} a, {} b);", m, ct, ct);
        let _ = writeln!(
            out,
            "static void mora_fmt_{}(MoraStrBuf *sb, {} v, bool quote_str);",
            m, ct
        );
    }
    out.push('\n');

    // Definitions in post-order
    for ty in &order {
        let m = ir_type_mangle(ty);
        let ct = c_type_mode(ty, uses_autograd);
        if type_contains_cow(ty, schema_map) {
            let _ = writeln!(out, "static void mora_mark_shared_{}({} *v) {{", m, ct);
            match ty {
                IrType::List(_) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Map(_, _) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Schema(sname) => {
                    if let Some(s) = schema_map.get(sname) {
                        for (fname, ft) in &s.fields {
                            if type_contains_cow(ft, schema_map) {
                                let fm = ir_type_mangle(ft);
                                let _ = writeln!(
                                    out,
                                    "    mora_mark_shared_{}(&v->f_{});",
                                    fm, fname
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
            let _ = writeln!(out, "}}");
            let _ = writeln!(
                out,
                "static void mora_mark_raw_{}(void *p) {{ mora_mark_shared_{}(({} *)p); }}\n",
                m, m, ct
            );
        }

        // Equality helper
        let _ = writeln!(out, "static bool mora_eq_{}({} a, {} b) {{", m, ct, ct);
        match ty {
            IrType::I64 | IrType::Bool => {
                let _ = writeln!(out, "    return a == b;");
            }
            IrType::F32 => {
                if uses_autograd {
                    let _ = writeln!(out, "    return a.val == b.val;");
                } else {
                    let _ = writeln!(out, "    return a == b;");
                }
            }
            IrType::Str => {
                let _ = writeln!(
                    out,
                    "    return strcmp(a ? a : \"\", b ? b : \"\") == 0;"
                );
            }
            IrType::ShapeList => {
                let _ = writeln!(
                    out,
                    "    if (a.len != b.len) return false;\n    for (size_t i = 0; i < a.len; i++) if (a.dims[i] != b.dims[i]) return false;\n    return true;"
                );
            }
            IrType::Tensor { .. } => {
                let ta = if uses_autograd { "a.t" } else { "a" };
                let tb = if uses_autograd { "b.t" } else { "b" };
                let _ = writeln!(
                    out,
                    "    MoraTensor ta = {}, tb = {};\n    if (ta.rank != tb.rank) return false;\n    for (size_t i = 0; i < ta.rank; i++) if (ta.dims[i] != tb.dims[i]) return false;\n    for (size_t i = 0; i < ta.len; i++) if (ta.data[i] != tb.data[i]) return false;\n    return true;",
                    ta, tb
                );
            }
            IrType::List(inner) => {
                let im = ir_type_mangle(inner);
                let ci = c_type_mode(inner, uses_autograd);
                let _ = writeln!(
                    out,
                    "    size_t la = a.buf ? a.buf->len : 0;\n    size_t lb = b.buf ? b.buf->len : 0;\n    if (la != lb) return false;\n    const {} *pa = a.buf ? (const {} *)a.buf->data : NULL;\n    const {} *pb = b.buf ? (const {} *)b.buf->data : NULL;\n    for (size_t i = 0; i < la; i++) if (!mora_eq_{}(pa[i], pb[i])) return false;\n    return true;",
                    ci, ci, ci, ci, im
                );
            }
            IrType::Map(k, v) => {
                let km = ir_type_mangle(k);
                let vm = ir_type_mangle(v);
                let ck = c_type_mode(k, uses_autograd);
                let cv = c_type_mode(v, uses_autograd);
                let _ = writeln!(
                    out,
                    "    size_t la = a.buf ? a.buf->len : 0;\n    size_t lb = b.buf ? b.buf->len : 0;\n    if (la != lb) return false;\n    const {} *ka = a.buf ? (const {} *)a.buf->keys : NULL;\n    const {} *kb = b.buf ? (const {} *)b.buf->keys : NULL;\n    const {} *va = a.buf ? (const {} *)a.buf->vals : NULL;\n    const {} *vb = b.buf ? (const {} *)b.buf->vals : NULL;\n    for (size_t i = 0; i < la; i++) {{\n        if (!mora_eq_{}(ka[i], kb[i])) return false;\n        if (!mora_eq_{}(va[i], vb[i])) return false;\n    }}\n    return true;",
                    ck, ck, ck, ck, cv, cv, cv, cv, km, vm
                );
            }
            IrType::ProcResult => {
                let _ = writeln!(
                    out,
                    "    return a.status == b.status && strcmp(a.f_stdout ? a.f_stdout : \"\", b.f_stdout ? b.f_stdout : \"\") == 0 && strcmp(a.f_stderr ? a.f_stderr : \"\", b.f_stderr ? b.f_stderr : \"\") == 0;"
                );
            }
            IrType::Schema(sname) => {
                if let Some(s) = schema_map.get(sname) {
                    for (fname, ft) in &s.fields {
                        let fm = ir_type_mangle(ft);
                        let _ = writeln!(
                            out,
                            "    if (!mora_eq_{}(a.f_{}, b.f_{})) return false;",
                            fm, fname, fname
                        );
                    }
                }
                let _ = writeln!(out, "    return true;");
            }
            IrType::Void => {
                let _ = writeln!(out, "    (void)a; (void)b; return true;");
            }
        }
        let _ = writeln!(out, "}}\n");

        // Display formatter helper
        let _ = writeln!(
            out,
            "static void mora_fmt_{}(MoraStrBuf *sb, {} v, bool quote_str) {{",
            m, ct
        );
        let _ = writeln!(out, "    (void)quote_str;");
        match ty {
            IrType::I64 => {
                let _ = writeln!(
                    out,
                    "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::F32 => {
                let fv = if uses_autograd { "v.val" } else { "v" };
                let _ = writeln!(
                    out,
                    "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%.7g\", (double)({})); mora_sb_push_str(sb, tmp);",
                    fv
                );
            }
            IrType::Bool => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, v ? \"true\" : \"false\");"
                );
            }
            IrType::Str => {
                let _ = writeln!(
                    out,
                    "    if (quote_str) mora_sb_push_quoted_str(sb, v); else mora_sb_push_str(sb, v);"
                );
            }
            IrType::ShapeList => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"[\", 1);\n    for (size_t i = 0; i < v.len; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);"
                );
            }
            IrType::Tensor { .. } => {
                let tv = if uses_autograd { "v.t" } else { "v" };
                let _ = writeln!(
                    out,
                    "    MoraTensor tv = {};\n    mora_sb_push_str(sb, \"f32[\");\n    for (size_t i = 0; i < tv.rank; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)tv.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_str(sb, \"]([\");\n    size_t prev = tv.len < 6 ? tv.len : 6;\n    for (size_t i = 0; i < prev; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%.4f\", (double)tv.data[i]); mora_sb_push_str(sb, tmp);\n    }}\n    if (tv.len > prev) mora_sb_push_str(sb, \", ...\");\n    mora_sb_push_str(sb, \"])\");",
                    tv
                );
            }
            IrType::List(inner) => {
                let im = ir_type_mangle(inner);
                let ci = c_type_mode(inner, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"[\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *p = v.buf ? (const {} *)v.buf->data : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        mora_fmt_{}(sb, p[i], true);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);",
                    ci, ci, im
                );
            }
            IrType::Map(k, v) => {
                let km = ir_type_mangle(k);
                let vm = ir_type_mangle(v);
                let ck = c_type_mode(k, uses_autograd);
                let cv = c_type_mode(v, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"{{\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *pk = v.buf ? (const {} *)v.buf->keys : NULL;\n    const {} *pv = v.buf ? (const {} *)v.buf->vals : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        mora_fmt_{}(sb, pk[i], true);\n        mora_sb_push_bytes(sb, \": \", 2);\n        mora_fmt_{}(sb, pv[i], true);\n    }}\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                    ck, ck, cv, cv, km, vm
                );
            }
            IrType::ProcResult => {
                let _ = writeln!(
                    out,
                    "    char tmp[64]; snprintf(tmp, sizeof(tmp), \"ProcResult(status=%lld)\", (long long)v.status); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::Schema(sname) => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"{} {{ \");", sname);
                if let Some(s) = schema_map.get(sname) {
                    let mut sorted = s.fields.clone();
                    sorted.sort_by(|a, b| a.0.cmp(&b.0));
                    for (idx, (fname, ft)) in sorted.iter().enumerate() {
                        if idx > 0 {
                            let _ = writeln!(out, "    mora_sb_push_bytes(sb, \", \", 2);");
                        }
                        let _ = writeln!(out, "    mora_sb_push_str(sb, \"{}: \");", fname);
                        let fm = ir_type_mangle(ft);
                        let _ = writeln!(out, "    mora_fmt_{}(sb, v.f_{}, true);", fm, fname);
                    }
                }
                let _ = writeln!(out, "    mora_sb_push_str(sb, \" }}\");");
            }
            IrType::Void => {}
        }
        let _ = writeln!(out, "}}\n");
    }
}

pub(super) fn lvalue_target_c_expr(
    var: crate::ir::VarId,
    root_ty: &IrType,
    path: &[IrLValueStep],
    schema_map: &BTreeMap<String, &IrSchema>,
    uses_autograd: bool,
) -> (String, IrType) {
    let mut expr = format!("(&v{})", var.0);
    let mut cur_ty = root_ty.clone();
    for step in path {
        match step {
            IrLValueStep::Field { owner_schema, field } => {
                expr = format!("(&({}->f_{}))", expr, field);
                cur_ty = schema_map
                    .get(owner_schema)
                    .and_then(|s| s.fields.iter().find(|(n, _)| n == field))
                    .map(|(_, t)| t.clone())
                    .unwrap_or(IrType::Void);
            }
            IrLValueStep::Index { idx, elem_ty } => {
                let c_elem = c_type_mode(elem_ty, uses_autograd);
                let mark_fn = if type_contains_cow(elem_ty, schema_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                expr = format!(
                    "(({} *)mora_list_get_mut_ptr((MoraList *){}, r{}, sizeof({}), {}))",
                    c_elem, expr, idx.0, c_elem, mark_fn
                );
                cur_ty = elem_ty.clone();
            }
            IrLValueStep::MapIndex {
                key,
                key_ty,
                val_ty,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let mark_fn = if type_contains_cow(val_ty, schema_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                expr = format!(
                    "(({} *)mora_map_get_mut_ptr((MoraMap *){}, &r{}, {}, sizeof({}), sizeof({}), {}))",
                    cv, expr, key.0, kind, ck, cv, mark_fn
                );
                cur_ty = val_ty.clone();
            }
        }
    }
    (expr, cur_ty)
}

