// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::ir::{IrEnum, IrFn, IrInstr, IrLValueStep, IrProgram, IrSchema, IrType};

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
        IrType::Request => "MoraHttpRequest".to_string(),
        IrType::Response => "MoraHttpResponse".to_string(),
        IrType::Option(inner) => format!("MoraOpt_{}", ir_type_mangle(inner)),
        IrType::Result(ok, err) => {
            format!("MoraRes_{}_V_{}", ir_type_mangle(ok), ir_type_mangle(err))
        }
        IrType::Enum(name) => format!("MoraEnum_{}", name),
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
        IrType::ShapeList
        | IrType::List(_)
        | IrType::Map(_, _)
        | IrType::Schema(_)
        | IrType::Option(_)
        | IrType::Result(_, _)
        | IrType::Enum(_) => "{0}",
        IrType::ProcResult => "{0, \"\", \"\"}",
        IrType::Request => "{\"\", \"\", \"\", \"\", {NULL}}",
        IrType::Response => "{200, \"text/plain; charset=utf-8\", \"\", {NULL}}",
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
            IrInstr::OsPid { dst } => {
                types[dst.0] = IrType::I64;
            }
            IrInstr::ProcRun { dst, .. } => {
                types[dst.0] = IrType::ProcResult;
            }
            IrInstr::IoReadLine { dst, .. } => {
                types[dst.0] = IrType::Str;
            }
            IrInstr::OptionSome { dst, inner_ty, .. } | IrInstr::OptionNone { dst, inner_ty } => {
                types[dst.0] = IrType::Option(Box::new(inner_ty.clone()));
            }
            IrInstr::ResultOk {
                dst,
                ok_ty,
                err_ty,
                ..
            }
            | IrInstr::ResultErr {
                dst,
                ok_ty,
                err_ty,
                ..
            } => {
                types[dst.0] = IrType::Result(Box::new(ok_ty.clone()), Box::new(err_ty.clone()));
            }
            IrInstr::EnumInit { dst, enum_name, .. } => {
                types[dst.0] = IrType::Enum(enum_name.clone());
            }
            IrInstr::SumTag { dst, .. } => {
                types[dst.0] = IrType::I64;
            }
            IrInstr::SumField { dst, field_ty, .. } => {
                types[dst.0] = field_ty.clone();
            }
            IrInstr::Call {
                dst,
                ret_ty,
                ..
            }
            | IrInstr::CallMutSelf {
                dst,
                ret_ty,
                ..
            }
            | IrInstr::ExternCall {
                dst,
                ret_ty,
                ..
            }
            | IrInstr::TimeOp {
                dst,
                out_ty: ret_ty,
                ..
            }
            | IrInstr::CryptoOp {
                dst,
                out_ty: ret_ty,
                ..
            }
            | IrInstr::TensorCosineSim {
                dst,
                out_ty: ret_ty,
                ..
            }
            | IrInstr::TensorL2Norm {
                dst,
                out_ty: ret_ty,
                ..
            }
            | IrInstr::DbOp {
                dst,
                out_ty: ret_ty,
                ..
            } if *ret_ty != IrType::Void => {
                types[dst.0] = ret_ty.clone();
            }
            IrInstr::HttpQueryParam { dst, .. } => {
                types[dst.0] = IrType::Option(Box::new(IrType::Str));
            }
            IrInstr::TensorTopk { dst, .. } => {
                types[dst.0] = IrType::List(Box::new(IrType::I64));
            }
            IrInstr::JsonStringify { dst, .. }
            | IrInstr::McpDispatchJsonrpc { dst, .. }
            | IrInstr::HttpHeaderGet { dst, .. } => {
                types[dst.0] = IrType::Str;
            }
            IrInstr::TensorIndex { dst, .. } => {
                types[dst.0] = IrType::F32;
            }
            IrInstr::HttpMakeResponse { dst, .. } => {
                types[dst.0] = IrType::Response;
            }
            IrInstr::JsonParse { dst, target_ty, .. } if *target_ty != IrType::Void => {
                types[dst.0] = target_ty.clone();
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
        IrType::Request => "http_request".to_string(),
        IrType::Response => "http_response".to_string(),
        IrType::Option(inner) => format!("O_{}_E", ir_type_mangle(inner)),
        IrType::Result(ok, err) => {
            format!("R_{}_V_{}_E", ir_type_mangle(ok), ir_type_mangle(err))
        }
        IrType::Enum(name) => format!("E{}_{}", name.len(), name),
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
    enum_map: &BTreeMap<String, &IrEnum>,
    visiting: &mut HashSet<String>,
) -> bool {
    match ty {
        IrType::List(_) | IrType::Map(_, _) | IrType::Request | IrType::Response => true,
        IrType::Option(inner) => type_contains_cow_rec(inner, schema_map, enum_map, visiting),
        IrType::Result(ok, err) => {
            type_contains_cow_rec(ok, schema_map, enum_map, visiting)
                || type_contains_cow_rec(err, schema_map, enum_map, visiting)
        }
        IrType::Schema(name) => {
            let key = format!("S:{}", name);
            if !visiting.insert(key.clone()) {
                return false;
            }
            let found = schema_map.get(name).is_some_and(|s| {
                s.fields
                    .iter()
                    .any(|(_, ft)| type_contains_cow_rec(ft, schema_map, enum_map, visiting))
            });
            visiting.remove(&key);
            found
        }
        IrType::Enum(name) => {
            let key = format!("E:{}", name);
            if !visiting.insert(key.clone()) {
                return false;
            }
            let found = enum_map.get(name).is_some_and(|e| {
                e.variants.iter().any(|(_, fts)| {
                    fts.iter()
                        .any(|ft| type_contains_cow_rec(ft, schema_map, enum_map, visiting))
                })
            });
            visiting.remove(&key);
            found
        }
        _ => false,
    }
}

pub(super) fn type_contains_cow(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
) -> bool {
    let mut visiting = HashSet::new();
    type_contains_cow_rec(ty, schema_map, enum_map, &mut visiting)
}

pub(super) fn ir_type_uses_proc_result(ty: &IrType) -> bool {
    match ty {
        IrType::ProcResult => true,
        IrType::List(inner) | IrType::Option(inner) => ir_type_uses_proc_result(inner),
        IrType::Map(k, v) | IrType::Result(k, v) => {
            ir_type_uses_proc_result(k) || ir_type_uses_proc_result(v)
        }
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
    for e in &program.enums {
        for (_, fts) in &e.variants {
            for ft in fts {
                if ir_type_uses_proc_result(ft) {
                    return true;
                }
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
                | IrInstr::OsPid { .. }
                | IrInstr::OsChmod { .. }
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

fn ir_type_is_sys_composite(ty: &IrType) -> bool {
    matches!(
        ty,
        IrType::List(_)
            | IrType::Map(_, _)
            | IrType::Option(_)
            | IrType::Result(_, _)
            | IrType::Enum(_)
    )
}

pub(super) fn program_uses_http(program: &IrProgram) -> bool {
    fn uses_http_ty(ty: &IrType) -> bool {
        match ty {
            IrType::Request | IrType::Response => true,
            IrType::List(i) | IrType::Option(i) => uses_http_ty(i),
            IrType::Map(k, v) | IrType::Result(k, v) => uses_http_ty(k) || uses_http_ty(v),
            _ => false,
        }
    }
    for s in &program.schemas {
        if s.fields.iter().any(|(_, ft)| uses_http_ty(ft)) {
            return true;
        }
    }
    for e in &program.enums {
        if e.variants
            .iter()
            .any(|(_, fts)| fts.iter().any(uses_http_ty))
        {
            return true;
        }
    }
    for func in &program.functions {
        if uses_http_ty(&func.ret_ty)
            || func.params.iter().any(|(_, t)| uses_http_ty(t))
            || func.locals.iter().any(|v| uses_http_ty(&v.ty))
        {
            return true;
        }
        for instr in &func.instrs {
            if matches!(
                instr,
                IrInstr::HttpHeaderGet { .. }
                    | IrInstr::HttpMakeResponse { .. }
                    | IrInstr::HttpServe { .. }
                    | IrInstr::McpServeHttp { .. }
            ) {
                return true;
            }
        }
    }
    false
}

pub(super) fn program_uses_mcp(program: &IrProgram) -> bool {
    program.functions.iter().any(|func| {
        func.instrs.iter().any(|instr| {
            matches!(
                instr,
                IrInstr::McpRegisterTool { .. }
                    | IrInstr::McpDispatchJsonrpc { .. }
                    | IrInstr::McpServeStdio { .. }
                    | IrInstr::McpServeHttp { .. }
            )
        })
    })
}

pub(super) fn program_uses_db(program: &IrProgram) -> bool {
    program.functions.iter().any(|func| {
        func.instrs
            .iter()
            .any(|instr| matches!(instr, IrInstr::DbOp { .. }))
    })
}

pub(super) fn program_uses_prod(program: &IrProgram) -> bool {
    if program_uses_mcp(program) {
        return true;
    }
    program.functions.iter().any(|func| {
        func.instrs.iter().any(|instr| {
            matches!(
                instr,
                IrInstr::TimeOp { .. }
                    | IrInstr::CryptoOp { .. }
                    | IrInstr::HttpQueryParam { .. }
                    | IrInstr::HttpMakeResponse {
                        body_json_ty: Some(_),
                        ..
                    }
                    | IrInstr::TensorCosineSim { .. }
                    | IrInstr::TensorL2Norm { .. }
                    | IrInstr::TensorTopk { .. }
                    | IrInstr::JsonStringify { .. }
                    | IrInstr::JsonParse { .. }
                    | IrInstr::DbOp { .. }
            )
        })
    })
}

pub(super) fn program_uses_sys(program: &IrProgram) -> bool {
    if program_uses_os(program)
        || program_uses_http(program)
        || program_uses_mcp(program)
        || program_uses_prod(program)
        || !program.enums.is_empty()
    {
        return true;
    }
    for s in &program.schemas {
        for (_, ft) in &s.fields {
            if ir_type_is_sys_composite(ft)
                || matches!(ft, IrType::Schema(_) | IrType::Tensor { .. })
            {
                return true;
            }
        }
    }
    for func in &program.functions {
        if ir_type_is_sys_composite(&func.ret_ty)
            || func.params.iter().any(|(_, t)| ir_type_is_sys_composite(t))
            || func.locals.iter().any(|v| ir_type_is_sys_composite(&v.ty))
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
                | IrInstr::MapValues { .. }
                | IrInstr::OptionSome { .. }
                | IrInstr::OptionNone { .. }
                | IrInstr::ResultOk { .. }
                | IrInstr::ResultErr { .. }
                | IrInstr::EnumInit { .. }
                | IrInstr::SumTag { .. }
                | IrInstr::SumField { .. } => return true,
                IrInstr::FieldSet { path, .. }
                    if path
                        .iter()
                        .any(|s| matches!(s, IrLValueStep::Index { .. } | IrLValueStep::MapIndex { .. })) =>
                {
                    return true;
                }
                IrInstr::Binary { lhs_ty, .. }
                    if ir_type_is_sys_composite(lhs_ty) || matches!(lhs_ty, IrType::Schema(_)) =>
                {
                    return true;
                }
                IrInstr::Print { ty, .. }
                    if ir_type_is_sys_composite(ty) || matches!(ty, IrType::Schema(_)) =>
                {
                    return true;
                }
                IrInstr::ToStr { src_ty, .. }
                    if ir_type_is_sys_composite(src_ty) || matches!(src_ty, IrType::Schema(_)) =>
                {
                    return true;
                }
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

fn collect_program_root_types(program: &IrProgram) -> Vec<IrType> {
    let mut roots = Vec::new();
    for s in &program.schemas {
        roots.push(IrType::Schema(s.name.clone()));
    }
    for e in &program.enums {
        roots.push(IrType::Enum(e.name.clone()));
    }
    for func in &program.functions {
        roots.push(func.ret_ty.clone());
        for (_, pty) in &func.params {
            roots.push(pty.clone());
        }
        for v in &func.locals {
            roots.push(v.ty.clone());
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::LoadVar { ty, .. } | IrInstr::StoreVar { ty, .. } => {
                    roots.push(ty.clone());
                }
                IrInstr::StructInit { schema, fields, .. } => {
                    roots.push(IrType::Schema(schema.clone()));
                    for (_, _, ft) in fields {
                        roots.push(ft.clone());
                    }
                }
                IrInstr::FieldGet { ty, .. } | IrInstr::FieldSet { ty, .. } => {
                    roots.push(ty.clone());
                }
                IrInstr::ListNew { elem_ty, .. }
                | IrInstr::ListGet { elem_ty, .. }
                | IrInstr::ListSet { elem_ty, .. }
                | IrInstr::ListPush { elem_ty, .. }
                | IrInstr::ListAppend { elem_ty, .. } => {
                    roots.push(IrType::List(Box::new(elem_ty.clone())));
                }
                IrInstr::MapNew { key_ty, val_ty, .. }
                | IrInstr::MapGet { key_ty, val_ty, .. }
                | IrInstr::MapGetOr { key_ty, val_ty, .. }
                | IrInstr::MapSet { key_ty, val_ty, .. }
                | IrInstr::MapRemove { key_ty, val_ty, .. } => {
                    roots.push(IrType::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone())));
                }
                IrInstr::MapHas { key_ty, .. } => {
                    roots.push(key_ty.clone());
                }
                IrInstr::MapKeys { key_ty, .. } => {
                    roots.push(IrType::List(Box::new(key_ty.clone())));
                }
                IrInstr::MapValues { val_ty, .. } => {
                    roots.push(IrType::List(Box::new(val_ty.clone())));
                }
                IrInstr::ShapeToList { .. } => {
                    roots.push(IrType::List(Box::new(IrType::I64)));
                }
                IrInstr::StrOp { out_ty, .. } | IrInstr::FsOp { out_ty, .. } => {
                    roots.push(out_ty.clone());
                }
                IrInstr::OsArgs { .. } => {
                    roots.push(IrType::List(Box::new(IrType::Str)));
                }
                IrInstr::ProcRun { .. } => {
                    roots.push(IrType::ProcResult);
                }
                IrInstr::OptionSome { inner_ty, .. } | IrInstr::OptionNone { inner_ty, .. } => {
                    roots.push(IrType::Option(Box::new(inner_ty.clone())));
                }
                IrInstr::ResultOk { ok_ty, err_ty, .. }
                | IrInstr::ResultErr { ok_ty, err_ty, .. } => {
                    roots.push(IrType::Result(
                        Box::new(ok_ty.clone()),
                        Box::new(err_ty.clone()),
                    ));
                }
                IrInstr::EnumInit {
                    enum_name, fields, ..
                } => {
                    roots.push(IrType::Enum(enum_name.clone()));
                    for (_, ft) in fields {
                        roots.push(ft.clone());
                    }
                }
                IrInstr::SumTag { sum_ty, .. } => {
                    roots.push(sum_ty.clone());
                }
                IrInstr::SumField {
                    sum_ty, field_ty, ..
                } => {
                    roots.push(sum_ty.clone());
                    roots.push(field_ty.clone());
                }
                IrInstr::Call { args, ret_ty, .. } | IrInstr::ExternCall { args, ret_ty, .. } => {
                    for (_, at) in args {
                        roots.push(at.clone());
                    }
                    roots.push(ret_ty.clone());
                }
                IrInstr::CallMutSelf {
                    target_ty,
                    args,
                    ret_ty,
                    ..
                } => {
                    roots.push(target_ty.clone());
                    for (_, at) in args {
                        roots.push(at.clone());
                    }
                    roots.push(ret_ty.clone());
                }
                IrInstr::Binary {
                    lhs_ty,
                    rhs_ty,
                    out_ty,
                    ..
                } => {
                    roots.push(lhs_ty.clone());
                    roots.push(rhs_ty.clone());
                    roots.push(out_ty.clone());
                }
                IrInstr::Print { ty, .. } | IrInstr::Eprint { ty, .. } => {
                    roots.push(ty.clone());
                }
                IrInstr::ToStr { src_ty, .. } => {
                    roots.push(src_ty.clone());
                }
                IrInstr::HttpQueryParam { .. } => {
                    roots.push(IrType::Option(Box::new(IrType::Str)));
                }
                IrInstr::HttpMakeResponse { body_json_ty, .. } => {
                    roots.push(IrType::Response);
                    roots.push(IrType::Map(
                        Box::new(IrType::Str),
                        Box::new(IrType::Str),
                    ));
                    if let Some(bt) = body_json_ty {
                        roots.push(bt.clone());
                    }
                }
                IrInstr::HttpServe { .. } => {
                    roots.push(IrType::Request);
                    roots.push(IrType::Response);
                }
                IrInstr::McpRegisterTool {
                    input_schema,
                    ret_ty,
                    ..
                } => {
                    if let Some(sname) = input_schema {
                        roots.push(IrType::Schema(sname.clone()));
                    }
                    if *ret_ty != IrType::Void {
                        roots.push(ret_ty.clone());
                    }
                }
                IrInstr::TensorTopk { .. } => {
                    roots.push(IrType::List(Box::new(IrType::I64)));
                }
                IrInstr::JsonStringify { src_ty, .. } => {
                    roots.push(src_ty.clone());
                }
                IrInstr::JsonParse { target_ty, .. } => {
                    roots.push(target_ty.clone());
                }
                IrInstr::TimeOp { out_ty, .. }
                | IrInstr::CryptoOp { out_ty, .. }
                | IrInstr::TensorCosineSim { out_ty, .. }
                | IrInstr::TensorL2Norm { out_ty, .. }
                | IrInstr::DbOp { out_ty, .. }
                    if *out_ty != IrType::Void =>
                {
                    roots.push(out_ty.clone());
                }
                _ => {}
            }
        }
    }
    roots
}

fn can_reach_hard(
    ty: &IrType,
    targets: &HashSet<String>,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
    seen: &mut HashSet<String>,
) -> bool {
    match ty {
        IrType::List(_) | IrType::Map(_, _) => false,
        IrType::Option(inner) => {
            let m = ir_type_mangle(ty);
            if targets.contains(&m) {
                return true;
            }
            if !seen.insert(m) {
                return false;
            }
            can_reach_hard(inner, targets, schema_map, enum_map, seen)
        }
        IrType::Result(ok, err) => {
            let m = ir_type_mangle(ty);
            if targets.contains(&m) {
                return true;
            }
            if !seen.insert(m) {
                return false;
            }
            can_reach_hard(ok, targets, schema_map, enum_map, seen)
                || can_reach_hard(err, targets, schema_map, enum_map, seen)
        }
        IrType::Schema(name) => {
            let m = ir_type_mangle(ty);
            if targets.contains(&m) {
                return true;
            }
            if !seen.insert(m) {
                return false;
            }
            schema_map.get(name).is_some_and(|s| {
                s.fields
                    .iter()
                    .any(|(_, ft)| can_reach_hard(ft, targets, schema_map, enum_map, seen))
            })
        }
        IrType::Enum(name) => {
            let m = ir_type_mangle(ty);
            if targets.contains(&m) {
                return true;
            }
            if !seen.insert(m) {
                return false;
            }
            enum_map.get(name).is_some_and(|e| {
                e.variants.iter().any(|(_, fts)| {
                    fts.iter()
                        .any(|ft| can_reach_hard(ft, targets, schema_map, enum_map, seen))
                })
            })
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_typedef_order_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
    visiting: &mut HashSet<String>,
    emitted: &mut HashSet<String>,
    deferred: &mut std::collections::VecDeque<IrType>,
    out: &mut Vec<IrType>,
) {
    match ty {
        IrType::List(inner) => {
            if can_reach_hard(inner, visiting, schema_map, enum_map, &mut HashSet::new()) {
                deferred.push_back((**inner).clone());
            } else {
                collect_typedef_order_rec(
                    inner, schema_map, enum_map, visiting, emitted, deferred, out,
                );
            }
        }
        IrType::Map(k, v) => {
            for part in [k.as_ref(), v.as_ref()] {
                if can_reach_hard(part, visiting, schema_map, enum_map, &mut HashSet::new()) {
                    deferred.push_back(part.clone());
                } else {
                    collect_typedef_order_rec(
                        part, schema_map, enum_map, visiting, emitted, deferred, out,
                    );
                }
            }
        }
        IrType::Option(inner) => {
            let m = ir_type_mangle(ty);
            if emitted.contains(&m) || !visiting.insert(m.clone()) {
                return;
            }
            collect_typedef_order_rec(
                inner, schema_map, enum_map, visiting, emitted, deferred, out,
            );
            visiting.remove(&m);
            if emitted.insert(m) {
                out.push(ty.clone());
            }
        }
        IrType::Result(ok, err) => {
            let m = ir_type_mangle(ty);
            if emitted.contains(&m) || !visiting.insert(m.clone()) {
                return;
            }
            collect_typedef_order_rec(ok, schema_map, enum_map, visiting, emitted, deferred, out);
            collect_typedef_order_rec(err, schema_map, enum_map, visiting, emitted, deferred, out);
            visiting.remove(&m);
            if emitted.insert(m) {
                out.push(ty.clone());
            }
        }
        IrType::Schema(name) => {
            let m = ir_type_mangle(ty);
            if emitted.contains(&m) || !visiting.insert(m.clone()) {
                return;
            }
            if let Some(s) = schema_map.get(name) {
                for (_, ft) in &s.fields {
                    collect_typedef_order_rec(
                        ft, schema_map, enum_map, visiting, emitted, deferred, out,
                    );
                }
            }
            visiting.remove(&m);
            if emitted.insert(m) {
                out.push(ty.clone());
            }
        }
        IrType::Enum(name) => {
            let m = ir_type_mangle(ty);
            if emitted.contains(&m) || !visiting.insert(m.clone()) {
                return;
            }
            if let Some(e) = enum_map.get(name) {
                for (_, fts) in &e.variants {
                    for ft in fts {
                        collect_typedef_order_rec(
                            ft, schema_map, enum_map, visiting, emitted, deferred, out,
                        );
                    }
                }
            }
            visiting.remove(&m);
            if emitted.insert(m) {
                out.push(ty.clone());
            }
        }
        _ => {}
    }
}

pub(super) fn emit_composite_typedefs(
    out: &mut String,
    program: &IrProgram,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
    uses_autograd: bool,
) {
    let mut worklist: std::collections::VecDeque<IrType> =
        collect_program_root_types(program).into();
    let mut visiting = HashSet::new();
    let mut emitted = HashSet::new();
    let mut ordered = Vec::new();

    while let Some(ty) = worklist.pop_front() {
        collect_typedef_order_rec(
            &ty,
            schema_map,
            enum_map,
            &mut visiting,
            &mut emitted,
            &mut worklist,
            &mut ordered,
        );
    }

    for ty in &ordered {
        match ty {
            IrType::Schema(name) => {
                if let Some(s) = schema_map.get(name) {
                    let _ = writeln!(out, "typedef struct MoraSchema_{} {{", s.name);
                    if s.fields.is_empty() {
                        let _ = writeln!(out, "    int _empty;");
                    } else {
                        for (fname, fty) in &s.fields {
                            let _ = writeln!(
                                out,
                                "    {} f_{};",
                                c_type_mode(fty, uses_autograd),
                                fname
                            );
                        }
                    }
                    let _ = writeln!(out, "}} MoraSchema_{};\n", s.name);
                }
            }
            IrType::Enum(name) => {
                if let Some(e) = enum_map.get(name) {
                    let _ = writeln!(out, "typedef struct MoraEnum_{} {{", e.name);
                    let _ = writeln!(out, "    int64_t tag;");
                    let _ = writeln!(out, "    union {{");
                    let _ = writeln!(out, "        int _dummy;");
                    for (v_idx, (_, fts)) in e.variants.iter().enumerate() {
                        if !fts.is_empty() {
                            let _ = writeln!(out, "        struct {{");
                            for (f_idx, ft) in fts.iter().enumerate() {
                                let _ = writeln!(
                                    out,
                                    "            {} f{};",
                                    c_type_mode(ft, uses_autograd),
                                    f_idx
                                );
                            }
                            let _ = writeln!(out, "        }} v{};", v_idx);
                        }
                    }
                    let _ = writeln!(out, "    }} u;");
                    let _ = writeln!(out, "}} MoraEnum_{};\n", e.name);
                }
            }
            IrType::Option(inner) => {
                let ct = c_type_mode(ty, uses_autograd);
                let ci = c_type_mode(inner, uses_autograd);
                let _ = writeln!(out, "typedef struct {} {{", ct);
                let _ = writeln!(out, "    uint8_t tag;");
                let _ = writeln!(out, "    {} val;", ci);
                let _ = writeln!(out, "}} {};\n", ct);
            }
            IrType::Result(ok, err) => {
                let ct = c_type_mode(ty, uses_autograd);
                let cok = c_type_mode(ok, uses_autograd);
                let cerr = c_type_mode(err, uses_autograd);
                let _ = writeln!(out, "typedef struct {} {{", ct);
                let _ = writeln!(out, "    uint8_t tag;");
                let _ = writeln!(out, "    union {{");
                let _ = writeln!(out, "        {} ok;", cok);
                let _ = writeln!(out, "        {} err;", cerr);
                let _ = writeln!(out, "    }} u;");
                let _ = writeln!(out, "}} {};\n", ct);
            }
            _ => {}
        }
    }
}

fn collect_ir_type_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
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
        IrType::List(inner) | IrType::Option(inner) => {
            collect_ir_type_rec(inner, schema_map, enum_map, seen, visiting, out);
        }
        IrType::Map(k, v) | IrType::Result(k, v) => {
            collect_ir_type_rec(k, schema_map, enum_map, seen, visiting, out);
            collect_ir_type_rec(v, schema_map, enum_map, seen, visiting, out);
        }
        IrType::Schema(name) => {
            if let Some(s) = schema_map.get(name) {
                for (_, ft) in &s.fields {
                    collect_ir_type_rec(ft, schema_map, enum_map, seen, visiting, out);
                }
            }
        }
        IrType::Enum(name) => {
            if let Some(e) = enum_map.get(name) {
                for (_, fts) in &e.variants {
                    for ft in fts {
                        collect_ir_type_rec(ft, schema_map, enum_map, seen, visiting, out);
                    }
                }
            }
        }
        IrType::Request | IrType::Response => {
            let hdr = IrType::Map(Box::new(IrType::Str), Box::new(IrType::Str));
            collect_ir_type_rec(&hdr, schema_map, enum_map, seen, visiting, out);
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
    enum_map: &BTreeMap<String, &IrEnum>,
    uses_autograd: bool,
) {
    let mut seen = HashSet::new();
    let mut visiting = HashSet::new();
    let mut order = Vec::new();

    for ty in collect_program_root_types(program) {
        collect_ir_type_rec(&ty, schema_map, enum_map, &mut seen, &mut visiting, &mut order);
    }

    // Forward declarations for mark_shared, eq, fmt
    for ty in &order {
        let m = ir_type_mangle(ty);
        let ct = c_type_mode(ty, uses_autograd);
        if type_contains_cow(ty, schema_map, enum_map) {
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
        if type_contains_cow(ty, schema_map, enum_map) {
            let _ = writeln!(out, "static void mora_mark_shared_{}({} *v) {{", m, ct);
            match ty {
                IrType::List(_) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Map(_, _) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Request | IrType::Response => {
                    let _ = writeln!(
                        out,
                        "    if (v && v->f_headers.buf) v->f_headers.buf->shared = true;"
                    );
                }
                IrType::Option(inner) => {
                    if type_contains_cow(inner, schema_map, enum_map) {
                        let im = ir_type_mangle(inner);
                        let _ = writeln!(
                            out,
                            "    if (v && v->tag == 1u) mora_mark_shared_{}(&v->val);",
                            im
                        );
                    }
                }
                IrType::Result(ok, err) => {
                    if type_contains_cow(ok, schema_map, enum_map) {
                        let okm = ir_type_mangle(ok);
                        let _ = writeln!(
                            out,
                            "    if (v && v->tag == 0u) mora_mark_shared_{}(&v->u.ok);",
                            okm
                        );
                    }
                    if type_contains_cow(err, schema_map, enum_map) {
                        let errm = ir_type_mangle(err);
                        let _ = writeln!(
                            out,
                            "    if (v && v->tag == 1u) mora_mark_shared_{}(&v->u.err);",
                            errm
                        );
                    }
                }
                IrType::Schema(sname) => {
                    if let Some(s) = schema_map.get(sname) {
                        for (fname, ft) in &s.fields {
                            if type_contains_cow(ft, schema_map, enum_map) {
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
                IrType::Enum(ename) => {
                    if let Some(e) = enum_map.get(ename) {
                        let _ = writeln!(out, "    if (!v) return;");
                        let _ = writeln!(out, "    switch (v->tag) {{");
                        for (v_idx, (_, fts)) in e.variants.iter().enumerate() {
                            if fts
                                .iter()
                                .any(|ft| type_contains_cow(ft, schema_map, enum_map))
                            {
                                let _ = writeln!(out, "        case {}LL:", v_idx);
                                for (f_idx, ft) in fts.iter().enumerate() {
                                    if type_contains_cow(ft, schema_map, enum_map) {
                                        let fm = ir_type_mangle(ft);
                                        let _ = writeln!(
                                            out,
                                            "            mora_mark_shared_{}(&v->u.v{}.f{});",
                                            fm, v_idx, f_idx
                                        );
                                    }
                                }
                                let _ = writeln!(out, "            break;");
                            }
                        }
                        let _ = writeln!(out, "        default: break;");
                        let _ = writeln!(out, "    }}");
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
            IrType::Request => {
                let hdr_m = ir_type_mangle(&IrType::Map(
                    Box::new(IrType::Str),
                    Box::new(IrType::Str),
                ));
                let _ = writeln!(
                    out,
                    "    return strcmp(a.f_method ? a.f_method : \"\", b.f_method ? b.f_method : \"\") == 0 && strcmp(a.f_path ? a.f_path : \"\", b.f_path ? b.f_path : \"\") == 0 && strcmp(a.f_query ? a.f_query : \"\", b.f_query ? b.f_query : \"\") == 0 && strcmp(a.f_body ? a.f_body : \"\", b.f_body ? b.f_body : \"\") == 0 && mora_eq_{}(a.f_headers, b.f_headers);",
                    hdr_m
                );
            }
            IrType::Response => {
                let hdr_m = ir_type_mangle(&IrType::Map(
                    Box::new(IrType::Str),
                    Box::new(IrType::Str),
                ));
                let _ = writeln!(
                    out,
                    "    return a.f_status == b.f_status && strcmp(a.f_content_type ? a.f_content_type : \"\", b.f_content_type ? b.f_content_type : \"\") == 0 && strcmp(a.f_body ? a.f_body : \"\", b.f_body ? b.f_body : \"\") == 0 && mora_eq_{}(a.f_headers, b.f_headers);",
                    hdr_m
                );
            }
            IrType::Option(inner) => {
                let im = ir_type_mangle(inner);
                let _ = writeln!(
                    out,
                    "    if (a.tag != b.tag) return false;\n    if (a.tag == 0u) return true;\n    return mora_eq_{}(a.val, b.val);",
                    im
                );
            }
            IrType::Result(ok, err) => {
                let okm = ir_type_mangle(ok);
                let errm = ir_type_mangle(err);
                let _ = writeln!(
                    out,
                    "    if (a.tag != b.tag) return false;\n    if (a.tag == 0u) return mora_eq_{}(a.u.ok, b.u.ok);\n    return mora_eq_{}(a.u.err, b.u.err);",
                    okm, errm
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
            IrType::Enum(ename) => {
                let _ = writeln!(out, "    if (a.tag != b.tag) return false;");
                if let Some(e) = enum_map.get(ename) {
                    let _ = writeln!(out, "    switch (a.tag) {{");
                    for (v_idx, (_, fts)) in e.variants.iter().enumerate() {
                        if !fts.is_empty() {
                            let _ = writeln!(out, "        case {}LL:", v_idx);
                            for (f_idx, ft) in fts.iter().enumerate() {
                                let fm = ir_type_mangle(ft);
                                let _ = writeln!(
                                    out,
                                    "            if (!mora_eq_{}(a.u.v{}.f{}, b.u.v{}.f{})) return false;",
                                    fm, v_idx, f_idx, v_idx, f_idx
                                );
                            }
                            let _ = writeln!(out, "            return true;");
                        }
                    }
                    let _ = writeln!(out, "        default: return true;");
                    let _ = writeln!(out, "    }}");
                } else {
                    let _ = writeln!(out, "    return true;");
                }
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
            IrType::Request => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"Request(\"); mora_sb_push_str(sb, v.f_method ? v.f_method : \"\"); mora_sb_push_bytes(sb, \" \", 1); mora_sb_push_str(sb, v.f_path ? v.f_path : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::Response => {
                let _ = writeln!(
                    out,
                    "    char tmp[64]; snprintf(tmp, sizeof(tmp), \"Response(status=%lld)\", (long long)v.f_status); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::Option(inner) => {
                let im = ir_type_mangle(inner);
                let _ = writeln!(
                    out,
                    "    if (v.tag == 0u) {{\n        mora_sb_push_str(sb, \"None\");\n    }} else {{\n        mora_sb_push_str(sb, \"Some(\");\n        mora_fmt_{}(sb, v.val, true);\n        mora_sb_push_bytes(sb, \")\", 1);\n    }}",
                    im
                );
            }
            IrType::Result(ok, err) => {
                let okm = ir_type_mangle(ok);
                let errm = ir_type_mangle(err);
                let _ = writeln!(
                    out,
                    "    if (v.tag == 0u) {{\n        mora_sb_push_str(sb, \"Ok(\");\n        mora_fmt_{}(sb, v.u.ok, true);\n        mora_sb_push_bytes(sb, \")\", 1);\n    }} else {{\n        mora_sb_push_str(sb, \"Err(\");\n        mora_fmt_{}(sb, v.u.err, true);\n        mora_sb_push_bytes(sb, \")\", 1);\n    }}",
                    okm, errm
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
            IrType::Enum(ename) => {
                if let Some(e) = enum_map.get(ename) {
                    let _ = writeln!(out, "    switch (v.tag) {{");
                    for (v_idx, (vname, fts)) in e.variants.iter().enumerate() {
                        let _ = writeln!(out, "        case {}LL:", v_idx);
                        if fts.is_empty() {
                            let _ = writeln!(
                                out,
                                "            mora_sb_push_str(sb, \"{}::{}\");",
                                ename, vname
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                "            mora_sb_push_str(sb, \"{}::{}(\");",
                                ename, vname
                            );
                            for (f_idx, ft) in fts.iter().enumerate() {
                                if f_idx > 0 {
                                    let _ = writeln!(
                                        out,
                                        "            mora_sb_push_bytes(sb, \", \", 2);"
                                    );
                                }
                                let fm = ir_type_mangle(ft);
                                let _ = writeln!(
                                    out,
                                    "            mora_fmt_{}(sb, v.u.v{}.f{}, true);",
                                    fm, v_idx, f_idx
                                );
                            }
                            let _ = writeln!(out, "            mora_sb_push_bytes(sb, \")\", 1);");
                        }
                        let _ = writeln!(out, "            break;");
                    }
                    let _ = writeln!(out, "        default: break;");
                    let _ = writeln!(out, "    }}");
                }
            }
            IrType::Void => {}
        }
        let _ = writeln!(out, "}}\n");
    }

    emit_json_and_db_helpers(out, program, schema_map, enum_map, uses_autograd);
}

fn emit_json_and_db_helpers(
    out: &mut String,
    program: &IrProgram,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
    uses_autograd: bool,
) {
    let mut write_roots = Vec::new();
    let mut read_roots = Vec::new();
    let mut db_schemas: BTreeMap<String, ()> = BTreeMap::new();
    for func in &program.functions {
        for instr in &func.instrs {
            match instr {
                IrInstr::JsonStringify { src_ty, .. } => {
                    write_roots.push(src_ty.clone());
                }
                IrInstr::HttpMakeResponse {
                    body_json_ty: Some(bt),
                    ..
                } => {
                    write_roots.push(bt.clone());
                }
                IrInstr::JsonParse { target_ty, .. } => {
                    if !matches!(target_ty, IrType::Tensor { rank } if *rank == 1 || *rank == 2) {
                        read_roots.push(target_ty.clone());
                    }
                }
                IrInstr::McpRegisterTool {
                    input_schema,
                    ret_ty,
                    ..
                } => {
                    if let Some(sname) = input_schema {
                        read_roots.push(IrType::Schema(sname.clone()));
                    }
                    if !matches!(ret_ty, IrType::Void | IrType::Str) {
                        write_roots.push(ret_ty.clone());
                    }
                }
                IrInstr::DbOp {
                    op: crate::ir::DbOpKind::Query | crate::ir::DbOpKind::QueryParams,
                    schema: Some(sname),
                    ..
                } => {
                    db_schemas.insert(sname.clone(), ());
                }
                _ => {}
            }
        }
    }

    if !write_roots.is_empty() {
        let mut seen = HashSet::new();
        let mut visiting = HashSet::new();
        let mut write_order = Vec::new();
        for ty in &write_roots {
            collect_ir_type_rec(ty, schema_map, enum_map, &mut seen, &mut visiting, &mut write_order);
        }
        for ty in &write_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(out, "static void mora_json_write_{}(MoraStrBuf *sb, {} v);", m, ct);
        }
        out.push('\n');
        for ty in &write_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(out, "static void mora_json_write_{}(MoraStrBuf *sb, {} v) {{", m, ct);
            match ty {
                IrType::I64 => {
                    let _ = writeln!(
                        out,
                        "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v); mora_sb_push_str(sb, tmp);"
                    );
                }
                IrType::F32 => {
                    let fv = if uses_autograd { "v.val" } else { "v" };
                    let _ = writeln!(out, "    mora_json_write_f32_val(sb, {});", fv);
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    mora_sb_push_str(sb, v ? \"true\" : \"false\");");
                }
                IrType::Str => {
                    let _ = writeln!(out, "    mora_json_write_escaped_str(sb, v);");
                }
                IrType::Tensor { .. } => {
                    let tv = if uses_autograd { "v.t" } else { "v" };
                    let _ = writeln!(out, "    mora_json_write_tensor(sb, {});", tv);
                }
                IrType::ShapeList => {
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_bytes(sb, \"[\", 1);\n    for (size_t i = 0; i < v.len; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \",\", 1);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);"
                    );
                }
                IrType::List(inner) => {
                    let im = ir_type_mangle(inner);
                    let ci = c_type_mode(inner, uses_autograd);
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_bytes(sb, \"[\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *p = v.buf ? (const {} *)v.buf->data : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \",\", 1);\n        mora_json_write_{}(sb, p[i]);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);",
                        ci, ci, im
                    );
                }
                IrType::Map(k, val_ty) => {
                    let km = ir_type_mangle(k);
                    let vm = ir_type_mangle(val_ty);
                    let ck = c_type_mode(k, uses_autograd);
                    let cv = c_type_mode(val_ty, uses_autograd);
                    let key_stmt = if **k == IrType::Str {
                        "mora_json_write_escaped_str(sb, pk[i]);".to_string()
                    } else {
                        format!(
                            "MoraStrBuf ksb; mora_sb_init(&ksb); mora_fmt_{}(&ksb, pk[i], false); mora_json_write_escaped_str(sb, ksb.buf ? ksb.buf : \"\"); free(ksb.buf);",
                            km
                        )
                    };
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_bytes(sb, \"{{\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *pk = v.buf ? (const {} *)v.buf->keys : NULL;\n    const {} *pv = v.buf ? (const {} *)v.buf->vals : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \",\", 1);\n        {}\n        mora_sb_push_bytes(sb, \":\", 1);\n        mora_json_write_{}(sb, pv[i]);\n    }}\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                        ck, ck, cv, cv, key_stmt, vm
                    );
                }
                IrType::Option(inner) => {
                    let im = ir_type_mangle(inner);
                    let _ = writeln!(
                        out,
                        "    if (v.tag == 0u) mora_sb_push_str(sb, \"null\"); else mora_json_write_{}(sb, v.val);",
                        im
                    );
                }
                IrType::Schema(sname) => {
                    let _ = writeln!(out, "    mora_sb_push_bytes(sb, \"{{\", 1);");
                    if let Some(s) = schema_map.get(sname) {
                        for (idx, (fname, ft)) in s.fields.iter().enumerate() {
                            if idx > 0 {
                                let _ = writeln!(out, "    mora_sb_push_bytes(sb, \",\", 1);");
                            }
                            let fm = ir_type_mangle(ft);
                            let _ = writeln!(
                                out,
                                "    mora_json_write_escaped_str(sb, \"{}\"); mora_sb_push_bytes(sb, \":\", 1); mora_json_write_{}(sb, v.f_{});",
                                fname, fm, fname
                            );
                        }
                    } else {
                        let _ = writeln!(out, "    (void)v;");
                    }
                    let _ = writeln!(out, "    mora_sb_push_bytes(sb, \"}}\", 1);");
                }
                IrType::ProcResult => {
                    let _ = writeln!(
                        out,
                        "    char stbuf[32]; snprintf(stbuf, sizeof(stbuf), \"%lld\", (long long)v.status);\n    mora_sb_push_str(sb, \"{{\\\"status\\\":\"); mora_sb_push_str(sb, stbuf);\n    mora_sb_push_str(sb, \",\\\"stdout\\\":\"); mora_json_write_escaped_str(sb, v.f_stdout);\n    mora_sb_push_str(sb, \",\\\"stderr\\\":\"); mora_json_write_escaped_str(sb, v.f_stderr);\n    mora_sb_push_bytes(sb, \"}}\", 1);"
                    );
                }
                IrType::Request => {
                    let hdr_m = ir_type_mangle(&IrType::Map(
                        Box::new(IrType::Str),
                        Box::new(IrType::Str),
                    ));
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_str(sb, \"{{\\\"method\\\":\"); mora_json_write_escaped_str(sb, v.f_method);\n    mora_sb_push_str(sb, \",\\\"path\\\":\"); mora_json_write_escaped_str(sb, v.f_path);\n    mora_sb_push_str(sb, \",\\\"query\\\":\"); mora_json_write_escaped_str(sb, v.f_query);\n    mora_sb_push_str(sb, \",\\\"body\\\":\"); mora_json_write_escaped_str(sb, v.f_body);\n    mora_sb_push_str(sb, \",\\\"headers\\\":\"); mora_json_write_{}(sb, v.f_headers);\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                        hdr_m
                    );
                }
                IrType::Response => {
                    let hdr_m = ir_type_mangle(&IrType::Map(
                        Box::new(IrType::Str),
                        Box::new(IrType::Str),
                    ));
                    let _ = writeln!(
                        out,
                        "    char stbuf[32]; snprintf(stbuf, sizeof(stbuf), \"%lld\", (long long)v.f_status);\n    mora_sb_push_str(sb, \"{{\\\"status\\\":\"); mora_sb_push_str(sb, stbuf);\n    mora_sb_push_str(sb, \",\\\"content_type\\\":\"); mora_json_write_escaped_str(sb, v.f_content_type);\n    mora_sb_push_str(sb, \",\\\"body\\\":\"); mora_json_write_escaped_str(sb, v.f_body);\n    mora_sb_push_str(sb, \",\\\"headers\\\":\"); mora_json_write_{}(sb, v.f_headers);\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                        hdr_m
                    );
                }
                IrType::Result(_, _) | IrType::Enum(_) => {
                    let _ = writeln!(
                        out,
                        "    MoraStrBuf fsb; mora_sb_init(&fsb); mora_fmt_{}(&fsb, v, false); mora_json_write_escaped_str(sb, fsb.buf ? fsb.buf : \"\"); free(fsb.buf);",
                        m
                    );
                }
                IrType::Void => {
                    let _ = writeln!(out, "    (void)v; mora_sb_push_str(sb, \"null\");");
                }
            }
            let _ = writeln!(out, "}}\n");
        }
    }

    if !read_roots.is_empty() {
        let mut seen = HashSet::new();
        let mut visiting = HashSet::new();
        let mut read_order = Vec::new();
        for ty in &read_roots {
            collect_ir_type_rec(ty, schema_map, enum_map, &mut seen, &mut visiting, &mut read_order);
        }
        for ty in &read_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(
                out,
                "static {} mora_json_read_{}(MoraJsonCur *c, MoraArena *a);",
                ct, m
            );
        }
        out.push('\n');
        for ty in &read_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(
                out,
                "static {} mora_json_read_{}(MoraJsonCur *c, MoraArena *a) {{",
                ct, m
            );
            match ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    (void)a; return mora_json_parse_i64(c);");
                }
                IrType::F32 => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    (void)a; float fv = mora_json_parse_f32(c); return (MoraAgF32){{ fv, 0.0f, -1, false }};"
                        );
                    } else {
                        let _ = writeln!(out, "    (void)a; return mora_json_parse_f32(c);");
                    }
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    (void)a; return mora_json_parse_bool(c);");
                }
                IrType::Str => {
                    let _ = writeln!(out, "    return mora_json_parse_str(c, a);");
                }
                IrType::Tensor { rank: 1 } => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    MoraTensor t = mora_json_parse_tensor_1d(c, a, -1); return (MoraAgTensor){{ t, -1, false }};"
                        );
                    } else {
                        let _ = writeln!(out, "    return mora_json_parse_tensor_1d(c, a, -1);");
                    }
                }
                IrType::Tensor { rank: 2 } => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    MoraTensor t = mora_json_parse_tensor_2d(c, a, -1, -1); return (MoraAgTensor){{ t, -1, false }};"
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "    return mora_json_parse_tensor_2d(c, a, -1, -1);"
                        );
                    }
                }
                IrType::Option(inner) => {
                    let im = ir_type_mangle(inner);
                    let _ = writeln!(
                        out,
                        "    if (mora_json_peek_null(c)) {{ {0} out = {{0}}; out.tag = 0u; return out; }}\n    {0} out = {{0}}; out.tag = 1u; out.val = mora_json_read_{1}(c, a); return out;",
                        ct, im
                    );
                }
                IrType::List(inner) => {
                    let im = ir_type_mangle(inner);
                    let ci = c_type_mode(inner, uses_autograd);
                    let mark_fn = if type_contains_cow(inner, schema_map, enum_map) {
                        format!("mora_mark_raw_{}", im)
                    } else {
                        "NULL".to_string()
                    };
                    let _ = writeln!(
                        out,
                        "    mora_json_ws(c);\n    if (*c->p != '[') mora_json_fail(\"json: mengharapkan array '['\");\n    c->p++;\n    MoraList out = mora_list_new(sizeof({0}), 0u);\n    mora_json_ws(c);\n    if (*c->p != ']') {{\n        for (;;) {{\n            {0} elem = mora_json_read_{1}(c, a);\n            mora_list_push_raw(&out, &elem, sizeof({0}), {2});\n            mora_json_ws(c);\n            if (*c->p == ',') {{ c->p++; continue; }}\n            if (*c->p == ']') break;\n            mora_json_fail(\"json: array tidak ditutup\");\n        }}\n    }}\n    c->p++;\n    return out;",
                        ci, im, mark_fn
                    );
                }
                IrType::Map(k, val_ty) if **k == IrType::Str => {
                    let vm = ir_type_mangle(val_ty);
                    let cv = c_type_mode(val_ty, uses_autograd);
                    let mark_fn = if type_contains_cow(val_ty, schema_map, enum_map) {
                        format!("mora_mark_raw_{}", vm)
                    } else {
                        "NULL".to_string()
                    };
                    let _ = writeln!(
                        out,
                        "    mora_json_ws(c);\n    if (*c->p != '{{') mora_json_fail(\"json: mengharapkan objek '{{'\");\n    c->p++;\n    MoraMap out = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof({0}));\n    mora_json_ws(c);\n    if (*c->p != '}}') {{\n        for (;;) {{\n            const char *k = mora_json_parse_str(c, a);\n            mora_json_ws(c);\n            if (*c->p != ':') mora_json_fail(\"json: mengharapkan ':'\");\n            c->p++;\n            {0} val = mora_json_read_{1}(c, a);\n            mora_map_set_raw(&out, MORA_KEY_STR, sizeof(const char *), sizeof({0}), &k, &val, {2});\n            mora_json_ws(c);\n            if (*c->p == ',') {{ c->p++; continue; }}\n            if (*c->p == '}}') break;\n            mora_json_fail(\"json: objek tidak ditutup\");\n        }}\n    }}\n    c->p++;\n    return out;",
                        cv, vm, mark_fn
                    );
                }
                IrType::Schema(sname) => {
                    let _ = writeln!(
                        out,
                        "    mora_json_ws(c);\n    if (*c->p != '{{') mora_json_fail(\"json: mengharapkan objek '{0}'\");\n    c->p++;\n    {1} out = {{0}};",
                        sname, ct
                    );
                    if let Some(s) = schema_map.get(sname) {
                        for (fname, ft) in &s.fields {
                            if !matches!(ft, IrType::Option(_)) {
                                let _ = writeln!(out, "    bool has_{} = false;", fname);
                            }
                        }
                        let _ = writeln!(out, "    mora_json_ws(c);");
                        let _ = writeln!(out, "    if (*c->p != '}}') {{");
                        let _ = writeln!(out, "        for (;;) {{");
                        let _ = writeln!(out, "            const char *k = mora_json_parse_str(c, a);");
                        let _ = writeln!(out, "            mora_json_ws(c);");
                        let _ = writeln!(out, "            if (*c->p != ':') mora_json_fail(\"json: mengharapkan ':'\");");
                        let _ = writeln!(out, "            c->p++;");
                        if s.fields.is_empty() {
                            let _ = writeln!(out, "            (void)k; mora_json_skip_value(c);");
                        } else {
                            for (idx, (fname, ft)) in s.fields.iter().enumerate() {
                                let kw = if idx == 0 { "if" } else { "else if" };
                                let fm = ir_type_mangle(ft);
                                if matches!(ft, IrType::Option(_)) {
                                    let _ = writeln!(
                                        out,
                                        "            {} (strcmp(k, \"{}\") == 0) {{ out.f_{} = mora_json_read_{}(c, a); }}",
                                        kw, fname, fname, fm
                                    );
                                } else {
                                    let _ = writeln!(
                                        out,
                                        "            {} (strcmp(k, \"{}\") == 0) {{ out.f_{} = mora_json_read_{}(c, a); has_{} = true; }}",
                                        kw, fname, fname, fm, fname
                                    );
                                }
                            }
                            let _ = writeln!(out, "            else {{ mora_json_skip_value(c); }}");
                        }
                        let _ = writeln!(out, "            mora_json_ws(c);");
                        let _ = writeln!(out, "            if (*c->p == ',') {{ c->p++; continue; }}");
                        let _ = writeln!(out, "            if (*c->p == '}}') break;");
                        let _ = writeln!(out, "            mora_json_fail(\"json: objek tidak ditutup\");");
                        let _ = writeln!(out, "        }}");
                        let _ = writeln!(out, "    }}");
                        let _ = writeln!(out, "    c->p++;");
                        for (fname, ft) in &s.fields {
                            if !matches!(ft, IrType::Option(_)) {
                                let _ = writeln!(
                                    out,
                                    "    if (!has_{}) mora_json_fail(\"json: field '{}.{}' hilang\");",
                                    fname, sname, fname
                                );
                            }
                        }
                    } else {
                        let _ = writeln!(out, "    (void)a; mora_json_skip_value(c);");
                    }
                    let _ = writeln!(out, "    return out;");
                }
                IrType::Void => {
                    let _ = writeln!(out, "    (void)a; mora_json_skip_value(c);");
                }
                _ => {
                    let _ = writeln!(
                        out,
                        "    (void)c; (void)a; mora_json_fail(\"json.parse belum mendukung target tipe ini\");\n    {} dummy = {{0}}; return dummy;",
                        ct
                    );
                }
            }
            let _ = writeln!(out, "}}\n");
        }
    }

    for sname in db_schemas.keys() {
        let s_ty = IrType::Schema(sname.clone());
        let s_ct = c_type_mode(&s_ty, uses_autograd);
        let mark_fn = if type_contains_cow(&s_ty, schema_map, enum_map) {
            format!("mora_mark_raw_{}", ir_type_mangle(&s_ty))
        } else {
            "NULL".to_string()
        };
        let _ = writeln!(
            out,
            "static MoraList mora_db_query_{}(MoraArena *a, const char *path, const char *sql, MoraList params, bool has_params) {{",
            sname
        );
        let _ = writeln!(out, "    (void)a;");
        let _ = writeln!(out, "    sqlite3 *db = mora_db_connection(path);");
        let _ = writeln!(out, "    sqlite3_stmt *stmt = NULL;");
        let _ = writeln!(
            out,
            "    if (sqlite3_prepare_v2(db, sql ? sql : \"\", -1, &stmt, NULL) != SQLITE_OK) {{"
        );
        let _ = writeln!(
            out,
            "        fprintf(stderr, \"error[E0401]: gagal menyiapkan query SQLite: %s\\n\", sqlite3_errmsg(db));"
        );
        let _ = writeln!(out, "        exit(1);");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "    if (has_params) mora_db_bind_str_list(stmt, params);");
        let _ = writeln!(out, "    int ncols = sqlite3_column_count(stmt);");
        if let Some(s) = schema_map.get(sname) {
            for idx in 0..s.fields.len() {
                let _ = writeln!(out, "    int col_{} = -1;", idx);
            }
            let _ = writeln!(out, "    for (int ci = 0; ci < ncols; ci++) {{");
            let _ = writeln!(out, "        const char *cname = sqlite3_column_name(stmt, ci);");
            let _ = writeln!(out, "        if (!cname) continue;");
            for (idx, (fname, _)) in s.fields.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "        if (col_{} < 0 && strcmp(cname, \"{}\") == 0) col_{} = ci;",
                    idx, fname, idx
                );
            }
            let _ = writeln!(out, "    }}");
            for (idx, (fname, _)) in s.fields.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "    if (col_{} < 0) {{ sqlite3_finalize(stmt); fprintf(stderr, \"error[E0401]: kolom '{}' tidak ditemukan pada hasil query SQLite\\n\"); exit(1); }}",
                    idx, fname
                );
            }
            let _ = writeln!(
                out,
                "    MoraList out = mora_list_new(sizeof({}), 0u);",
                s_ct
            );
            let _ = writeln!(out, "    int rc;");
            let _ = writeln!(out, "    while ((rc = sqlite3_step(stmt)) == SQLITE_ROW) {{");
            let _ = writeln!(out, "        {} row = {{0}};", s_ct);
            for (idx, (fname, ft)) in s.fields.iter().enumerate() {
                match ft {
                    IrType::I64 => {
                        let _ = writeln!(out, "        row.f_{} = mora_db_col_i64(stmt, col_{});", fname, idx);
                    }
                    IrType::F32 => {
                        if uses_autograd {
                            let _ = writeln!(
                                out,
                                "        row.f_{} = (MoraAgF32){{ mora_db_col_f32(stmt, col_{}), 0.0f, -1, false }};",
                                fname, idx
                            );
                        } else {
                            let _ = writeln!(out, "        row.f_{} = mora_db_col_f32(stmt, col_{});", fname, idx);
                        }
                    }
                    IrType::Bool => {
                        let _ = writeln!(out, "        row.f_{} = mora_db_col_bool(stmt, col_{});", fname, idx);
                    }
                    IrType::Str => {
                        let _ = writeln!(out, "        row.f_{} = mora_db_col_str(a, stmt, col_{});", fname, idx);
                    }
                    _ => {}
                }
            }
            let _ = writeln!(
                out,
                "        mora_list_push_raw(&out, &row, sizeof({}), {});",
                s_ct, mark_fn
            );
            let _ = writeln!(out, "    }}");
            let _ = writeln!(out, "    if (rc != SQLITE_DONE) {{");
            let _ = writeln!(
                out,
                "        fprintf(stderr, \"error[E0401]: gagal membaca baris SQLite: %s\\n\", sqlite3_errmsg(db));"
            );
            let _ = writeln!(out, "        sqlite3_finalize(stmt); exit(1);");
            let _ = writeln!(out, "    }}");
        } else {
            let _ = writeln!(out, "    (void)ncols;");
            let _ = writeln!(
                out,
                "    MoraList out = mora_list_new(sizeof({}), 0u);",
                s_ct
            );
        }
        let _ = writeln!(out, "    sqlite3_finalize(stmt);");
        let _ = writeln!(out, "    return out;");
        let _ = writeln!(out, "}}\n");
    }
}

pub(super) fn lvalue_target_c_expr(
    var: crate::ir::VarId,
    root_ty: &IrType,
    path: &[IrLValueStep],
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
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
                let mark_fn = if type_contains_cow(elem_ty, schema_map, enum_map) {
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
                let mark_fn = if type_contains_cow(val_ty, schema_map, enum_map) {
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

pub(super) fn emit_server_adapters(
    out: &mut String,
    program: &IrProgram,
    uses_autograd: bool,
    forward_only: bool,
) {
    let mut http_handlers: BTreeMap<String, ()> = BTreeMap::new();
    let mut mcp_tools: BTreeMap<String, (Option<String>, IrType)> = BTreeMap::new();

    for func in &program.functions {
        for instr in &func.instrs {
            match instr {
                IrInstr::HttpServe { handler_fn, .. } => {
                    http_handlers.insert(handler_fn.clone(), ());
                }
                IrInstr::McpRegisterTool {
                    handler_fn,
                    input_schema,
                    ret_ty,
                    ..
                } => {
                    mcp_tools
                        .entry(handler_fn.clone())
                        .or_insert_with(|| (input_schema.clone(), ret_ty.clone()));
                }
                _ => {}
            }
        }
    }

    for handler_fn in http_handlers.keys() {
        let cf = super::c_fn_ident(handler_fn);
        if forward_only {
            let _ = writeln!(
                out,
                "static MoraHttpResponse mora_http_adapter_{}(MoraArenaPool *pool, MoraHttpRequest req);",
                handler_fn
            );
        } else {
            let _ = writeln!(
                out,
                "static MoraHttpResponse mora_http_adapter_{}(MoraArenaPool *pool, MoraHttpRequest req) {{\n    return {}(pool, 0, req);\n}}\n",
                handler_fn, cf
            );
        }
    }

    for (handler_fn, (input_schema, ret_ty)) in &mcp_tools {
        let cf = super::c_fn_ident(handler_fn);
        let sig = format!(
            "static const char *mora_mcp_adapter_{}(MoraArenaPool *pool, const char *args_json, bool *is_object_out, bool *is_plain_text_out, bool *parse_err_out, const char **err_msg_out)",
            handler_fn
        );
        if forward_only {
            let _ = writeln!(out, "{};", sig);
            continue;
        }
        let _ = writeln!(out, "{} {{", sig);
        let _ = writeln!(
            out,
            "    *is_object_out = false; *is_plain_text_out = false; *parse_err_out = false; *err_msg_out = NULL;"
        );
        let call_expr = if let Some(sname) = input_schema {
            let sty = IrType::Schema(sname.clone());
            let sct = c_type_mode(&sty, uses_autograd);
            let sm = ir_type_mangle(&sty);
            let _ = writeln!(out, "    {} arg = {{0}};", sct);
            let _ = writeln!(out, "    g_mora_json_catch = true;");
            let _ = writeln!(
                out,
                "    if (setjmp(g_mora_json_jmp) != 0) {{ g_mora_json_catch = false; *parse_err_out = true; *err_msg_out = g_mora_json_err_msg; return \"\"; }}"
            );
            let _ = writeln!(
                out,
                "    {{ MoraJsonCur _cur = {{ args_json ? args_json : \"{{}}\" }}; arg = mora_json_read_{}(&_cur, &g_mora_sys_arena); mora_json_ws(&_cur); if (*_cur.p != '\\0') mora_json_fail(\"karakter sisa argumen JSON\"); }}",
                sm
            );
            let _ = writeln!(out, "    g_mora_json_catch = false;");
            format!("{}(pool, 0, arg)", cf)
        } else {
            let _ = writeln!(out, "    (void)args_json;");
            format!("{}(pool, 0)", cf)
        };

        match ret_ty {
            IrType::Void => {
                let _ = writeln!(out, "    {};", call_expr);
                let _ = writeln!(out, "    *is_plain_text_out = true;");
                let _ = writeln!(out, "    return \"ok\";");
            }
            IrType::Str => {
                let _ = writeln!(out, "    const char *res = {};", call_expr);
                let _ = writeln!(out, "    *is_plain_text_out = true;");
                let _ = writeln!(out, "    return res ? res : \"\";");
            }
            other => {
                let rct = c_type_mode(other, uses_autograd);
                let rm = ir_type_mangle(other);
                let is_obj = matches!(other, IrType::Schema(_) | IrType::Map(_, _));
                let _ = writeln!(out, "    {} res = {};", rct, call_expr);
                if is_obj {
                    let _ = writeln!(out, "    *is_object_out = true;");
                }
                let _ = writeln!(
                    out,
                    "    MoraStrBuf _sb; mora_sb_init(&_sb); mora_json_write_{}(&_sb, res); return mora_sb_finish(&g_mora_sys_arena, &_sb);",
                    rm
                );
            }
        }
        let _ = writeln!(out, "}}\n");
    }

    if forward_only && (!http_handlers.is_empty() || !mcp_tools.is_empty()) {
        out.push('\n');
    }
}

