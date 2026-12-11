// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};

use crate::ast::{impl_method_key, BinaryOp, Item, SelfKind};
use crate::checker::CheckedProgram;
use crate::hybrid::{HybridExportDesc, HybridValKind};
use crate::span::SourceFile;

use super::types::*;
use super::Lowerer;

pub(super) fn ir_type_to_hybrid_kind(ty: &IrType) -> Option<HybridValKind> {
    match ty {
        IrType::I64 => Some(HybridValKind::I64),
        IrType::F32 => Some(HybridValKind::F32),
        IrType::Bool => Some(HybridValKind::Bool),
        IrType::Tensor { .. } => Some(HybridValKind::Tensor),
        _ => None,
    }
}

fn instr_is_hybrid_pure(instr: &IrInstr) -> bool {
    !matches!(
        instr,
        IrInstr::Print { .. }
            | IrInstr::Eprint { .. }
            | IrInstr::IoReadLine { .. }
            | IrInstr::IoReadExact { .. }
            | IrInstr::IoWriteBytes { .. }
            | IrInstr::FsOp { .. }
            | IrInstr::TermOp { .. }
            | IrInstr::PtyOp { .. }
            | IrInstr::SysAiOp { .. }
            | IrInstr::OsArgs { .. }
            | IrInstr::OsExit { .. }
            | IrInstr::OsPid { .. }
            | IrInstr::OsChmod { .. }
            | IrInstr::ProcRun { .. }
            | IrInstr::EnvGet { .. }
            | IrInstr::EnvGetOr { .. }
            | IrInstr::AutogradReset
            | IrInstr::AutogradTrack { .. }
            | IrInstr::AutogradDetach { .. }
            | IrInstr::AutogradBackward { .. }
            | IrInstr::AutogradGrad { .. }
            | IrInstr::ExternCall { .. }
            | IrInstr::FfiOp { .. }
            | IrInstr::FfiCallback { .. }
            | IrInstr::CallMutSelf { .. }
            | IrInstr::TimeOp { .. }
            | IrInstr::MathOp { .. }
            | IrInstr::CryptoOp { .. }
            | IrInstr::RegexOp { .. }
            | IrInstr::ArchiveOp { .. }
            | IrInstr::HttpQueryParam { .. }
            | IrInstr::HttpBinaryOp { .. }
            | IrInstr::TensorTopk { .. }
            | IrInstr::JsonStringify { .. }
            | IrInstr::ConfigToJson { .. }
            | IrInstr::JsonParse { .. }
            | IrInstr::DbOp { .. }
            | IrInstr::HttpHeaderGet { .. }
            | IrInstr::HttpMakeResponse { .. }
            | IrInstr::HttpSseResponse { .. }
            | IrInstr::HttpServe { .. }
            | IrInstr::McpRegisterTool { .. }
            | IrInstr::McpDispatchJsonrpc { .. }
            | IrInstr::McpServeStdio { .. }
            | IrInstr::McpServeHttp { .. }
            | IrInstr::Spawn { .. }
            | IrInstr::Join { .. }
            | IrInstr::ChanNew { .. }
            | IrInstr::ChanSend { .. }
            | IrInstr::ChanRecv { .. }
            | IrInstr::ChanClose { .. }
            | IrInstr::ChanIsClosed { .. }
            | IrInstr::ChanLen { .. }
            | IrInstr::MutexNew { .. }
            | IrInstr::MutexOp { .. }
            | IrInstr::RwLockNew { .. }
            | IrInstr::RwLockOp { .. }
            | IrInstr::AtomicNew { .. }
            | IrInstr::AtomicOp { .. }
            | IrInstr::SelectWait { .. }
            | IrInstr::UnixListen { .. }
            | IrInstr::UnixConnect { .. }
            | IrInstr::UnixOp { .. }
            | IrInstr::NetOp { .. }
            | IrInstr::OsSignalChan { .. }
            | IrInstr::ProcSpawn { .. }
            | IrInstr::ChildProcOp { .. }
            | IrInstr::HttpClientRequest { .. }
            | IrInstr::BytesOp { .. }
            | IrInstr::BytesSet { .. }
            | IrInstr::BytesMutOp { .. }
            | IrInstr::Assert { .. }
            | IrInstr::AssertEq { .. }
            | IrInstr::AssertNear { .. }
    )
}

fn instr_uses_tensor_compute(instr: &IrInstr) -> bool {
    match instr {
        IrInstr::Unary { ty, .. } => matches!(ty, IrType::Tensor { .. }),
        IrInstr::Binary {
            op,
            lhs_ty,
            rhs_ty,
            out_ty,
            ..
        } => {
            *op == BinaryOp::MatMul
                || matches!(lhs_ty, IrType::Tensor { .. })
                || matches!(rhs_ty, IrType::Tensor { .. })
                || matches!(out_ty, IrType::Tensor { .. })
        }
        IrInstr::TensorZeros { .. }
        | IrInstr::TensorOnes { .. }
        | IrInstr::TensorRand { .. }
        | IrInstr::TensorRelu { .. }
        | IrInstr::TensorTranspose { .. }
        | IrInstr::TensorReshape { .. }
        | IrInstr::TensorPermute { .. }
        | IrInstr::TensorConcat { .. }
        | IrInstr::TensorSplit { .. }
        | IrInstr::TensorExp { .. }
        | IrInstr::TensorLog { .. }
        | IrInstr::TensorSigmoid { .. }
        | IrInstr::TensorTanh { .. }
        | IrInstr::TensorSoftmax { .. }
        | IrInstr::TensorSilu { .. }
        | IrInstr::GpuMatmulFused { .. }
        | IrInstr::TensorRmsNorm { .. }
        | IrInstr::TensorEmbed { .. }
        | IrInstr::TensorRope { .. }
        | IrInstr::TensorCacheWrite { .. }
        | IrInstr::TensorKvAttention { .. }
        | IrInstr::TensorCausalAttention { .. }
        | IrInstr::TensorArgmax { .. }
        | IrInstr::TensorSum { .. }
        | IrInstr::TensorMean { .. }
        | IrInstr::TensorMseLoss { .. }
        | IrInstr::TensorCrossEntropy { .. }
        | IrInstr::TensorCosineSim { .. }
        | IrInstr::TensorL2Norm { .. }
        | IrInstr::TensorTopk { .. }
        | IrInstr::TensorIndex { .. }
        | IrInstr::TensorConst { .. }
        | IrInstr::GgufLoad { .. } => true,
        _ => false,
    }
}

/// Lowers pure, native-compatible tensor functions from a mixed agent program into an isolated `IrProgram`.
pub fn lower_hybrid_subset(
    source: &SourceFile,
    checked: &CheckedProgram,
) -> Option<(IrProgram, Vec<HybridExportDesc>)> {
    let mut lowerer = Lowerer {
        source,
        checked,
        errors: Vec::new(),
        extra_fns: Vec::new(),
        thunk_counter: 0,
    };
    let schemas = lowerer.collect_native_schemas();
    let enums = lowerer.collect_native_enums();
    lowerer.errors.clear();

    let mut candidates: HashMap<String, IrFn> = HashMap::new();
    for item in &checked.program.items {
        match item {
            Item::Fn(f) => {
                if f.name == "main" {
                    continue;
                }
                let Some(sig) = checked.functions.get(&f.name) else {
                    continue;
                };
                let err_start = lowerer.errors.len();
                let ir_fn = lowerer.lower_fn(f, sig);
                if lowerer.errors.len() > err_start {
                    lowerer.errors.truncate(err_start);
                    continue;
                }
                if !ir_fn.instrs.iter().all(instr_is_hybrid_pure) {
                    continue;
                }
                candidates.insert(f.name.clone(), ir_fn);
            }
            Item::Impl(imp) => {
                for m in &imp.methods {
                    if m.self_kind == SelfKind::MutValue {
                        continue;
                    }
                    let key = impl_method_key(&imp.target, &m.func.name);
                    let Some(sig) = checked.functions.get(&key) else {
                        continue;
                    };
                    let err_start = lowerer.errors.len();
                    let ir_fn = lowerer.lower_impl_method(
                        &key,
                        &imp.target,
                        false,
                        &m.func,
                        sig,
                    );
                    if lowerer.errors.len() > err_start {
                        lowerer.errors.truncate(err_start);
                        continue;
                    }
                    if !ir_fn.instrs.iter().all(instr_is_hybrid_pure) {
                        continue;
                    }
                    candidates.insert(key, ir_fn);
                }
            }
            _ => {}
        }
    }

    loop {
        let surviving: HashSet<String> = candidates.keys().cloned().collect();
        let before = candidates.len();
        candidates.retain(|_, ir_fn| {
            ir_fn.instrs.iter().all(|instr| match instr {
                IrInstr::Call { func, .. } => surviving.contains(func),
                _ => true,
            })
        });
        if candidates.len() == before {
            break;
        }
    }

    let mut export_names: Vec<String> = candidates
        .iter()
        .filter_map(|(name, ir_fn)| {
            if name.contains("::") {
                return None;
            }
            let params_ok = ir_fn
                .params
                .iter()
                .all(|(_, ty)| ir_type_to_hybrid_kind(ty).is_some());
            let ret_ok = ir_type_to_hybrid_kind(&ir_fn.ret_ty).is_some();
            if !params_ok || !ret_ok {
                return None;
            }
            let has_tensor_sig = ir_fn
                .params
                .iter()
                .any(|(_, ty)| matches!(ty, IrType::Tensor { .. }))
                || matches!(ir_fn.ret_ty, IrType::Tensor { .. });
            let has_tensor_op = ir_fn.instrs.iter().any(instr_uses_tensor_compute);
            if has_tensor_sig || has_tensor_op {
                Some(name.clone())
            } else {
                None
            }
        })
        .collect();
    export_names.sort();

    if export_names.is_empty() {
        return None;
    }

    let mut exports = Vec::with_capacity(export_names.len());
    let mut reachable: HashSet<String> = HashSet::new();
    let mut worklist: Vec<String> = Vec::with_capacity(export_names.len());

    for (idx, name) in export_names.iter().enumerate() {
        let ir_fn = candidates.get(name)?;
        let params: Vec<HybridValKind> = ir_fn
            .params
            .iter()
            .filter_map(|(_, ty)| ir_type_to_hybrid_kind(ty))
            .collect();
        let ret = ir_type_to_hybrid_kind(&ir_fn.ret_ty)?;
        let id = u32::try_from(idx).ok()?;
        exports.push(HybridExportDesc {
            id,
            name: name.clone(),
            params,
            ret,
        });
        if reachable.insert(name.clone()) {
            worklist.push(name.clone());
        }
    }

    while let Some(cur) = worklist.pop() {
        if let Some(ir_fn) = candidates.get(&cur) {
            for instr in &ir_fn.instrs {
                if let IrInstr::Call { func, .. } = instr {
                    if candidates.contains_key(func) && reachable.insert(func.clone()) {
                        worklist.push(func.clone());
                    }
                }
            }
        }
    }

    let mut ordered_fn_names: Vec<String> = reachable.into_iter().collect();
    ordered_fn_names.sort();
    let mut functions = Vec::with_capacity(ordered_fn_names.len());
    for name in ordered_fn_names {
        if let Some(ir_fn) = candidates.remove(&name) {
            functions.push(ir_fn);
        }
    }

    Some((
        IrProgram {
            schemas,
            enums,
            extern_fns: Vec::new(),
            functions,
        },
        exports,
    ))
}
