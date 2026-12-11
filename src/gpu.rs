// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use crate::ast::BinaryOp;
use crate::ir::{GpuActivation, IrFn, IrInstr, IrProgram, IrType, Reg};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuTarget {
    #[default]
    None,
    Auto,
    Vulkan,
    Cuda,
    Metal,
}

impl GpuTarget {
    pub fn is_enabled(self) -> bool {
        !matches!(self, GpuTarget::None)
    }

    pub fn from_output_path(path: &std::path::Path) -> Self {
        match path.extension().and_then(|e| e.to_str()) {
            Some("cu") => GpuTarget::Cuda,
            Some("metal") | Some("mm") => GpuTarget::Metal,
            _ => GpuTarget::Vulkan,
        }
    }
}

impl FromStr for GpuTarget {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "cpu" => Ok(GpuTarget::None),
            "auto" => Ok(GpuTarget::Auto),
            "vulkan" | "vk" => Ok(GpuTarget::Vulkan),
            "cuda" => Ok(GpuTarget::Cuda),
            "metal" | "mtl" => Ok(GpuTarget::Metal),
            other => Err(format!(
                "target GPU tidak dikenal '{}'; pilih: auto, vulkan, cuda, metal, none",
                other
            )),
        }
    }
}

impl fmt::Display for GpuTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuTarget::None => write!(f, "none"),
            GpuTarget::Auto => write!(f, "auto"),
            GpuTarget::Vulkan => write!(f, "vulkan"),
            GpuTarget::Cuda => write!(f, "cuda"),
            GpuTarget::Metal => write!(f, "metal"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuPlanStats {
    pub target: GpuTarget,
    pub fused_matmuls: usize,
    pub standalone_matmuls: usize,
    pub elemwise_ops: usize,
    pub total_gpu_ops: usize,
}

pub fn program_uses_autograd(program: &IrProgram) -> bool {
    program.functions.iter().any(|f| {
        f.instrs.iter().any(|i| {
            matches!(
                i,
                IrInstr::AutogradReset
                    | IrInstr::AutogradTrack { .. }
                    | IrInstr::AutogradDetach { .. }
                    | IrInstr::AutogradBackward { .. }
                    | IrInstr::AutogradGrad { .. }
            )
        })
    })
}

fn count_reg_reads(func: &IrFn) -> HashMap<Reg, usize> {
    let mut counts: HashMap<Reg, usize> = HashMap::new();
    let mut bump = |r: Reg| {
        *counts.entry(r).or_insert(0) += 1;
    };
    for instr in &func.instrs {
        match instr {
            IrInstr::ArenaMark { .. }
            | IrInstr::ArenaReset { .. }
            | IrInstr::ConstInt { .. }
            | IrInstr::ConstFloat { .. }
            | IrInstr::ConstF64 { .. }
            | IrInstr::ConstBool { .. }
            | IrInstr::ConstStr { .. }
            | IrInstr::LoadVar { .. }
            | IrInstr::TensorConst { .. }
            | IrInstr::AutogradReset
            | IrInstr::LoopStart { .. }
            | IrInstr::LoopEnd { .. }
            | IrInstr::Label(_)
            | IrInstr::Jump(_)
            | IrInstr::MakeClosure { .. }
            | IrInstr::CallClosure { .. }
            | IrInstr::PushDefer(_)
            | IrInstr::PopDefer
            | IrInstr::HandlerEnd => {}
            IrInstr::PromoteTensor { src, .. }
            | IrInstr::PromoteStr { src, .. }
            | IrInstr::StoreVar { src, .. }
            | IrInstr::Unary { src, .. }
            | IrInstr::TensorRelu { src, .. }
            | IrInstr::TensorTranspose { src, .. }
            | IrInstr::TensorExp { src, .. }
            | IrInstr::TensorLog { src, .. }
            | IrInstr::TensorSigmoid { src, .. }
            | IrInstr::TensorTanh { src, .. }
            | IrInstr::TensorSoftmax { src, .. }
            | IrInstr::TensorSilu { src, .. }
            | IrInstr::TensorArgmax { src, .. }
            | IrInstr::TensorSum { src, .. }
            | IrInstr::TensorMean { src, .. }
            | IrInstr::TensorShape { src, .. }
            | IrInstr::ShapeLen { src, .. }
            | IrInstr::ListLen { src, .. }
            | IrInstr::ShapeToList { src, .. }
            | IrInstr::StrLen { src, .. }
            | IrInstr::AutogradTrack { src, .. }
            | IrInstr::AutogradDetach { src, .. }
            | IrInstr::AutogradGrad { src, .. }
            | IrInstr::AssertTensorShape { src, .. }
            | IrInstr::CastInt { src, .. }
            | IrInstr::CastFloat { src, .. }
            | IrInstr::CastF64 { src, .. }
            | IrInstr::ToStr { src, .. }
            | IrInstr::Print { src, .. } => bump(*src),
            IrInstr::Assert { cond, message } => {
                bump(*cond);
                if let Some(m) = message {
                    bump(*m);
                }
            }
            IrInstr::AssertEq { lhs, rhs, .. } => {
                bump(*lhs);
                bump(*rhs);
            }
            IrInstr::AssertNear { lhs, rhs, tol } => {
                bump(*lhs);
                bump(*rhs);
                bump(*tol);
            }
            IrInstr::Binary { lhs, rhs, .. } => {
                bump(*lhs);
                bump(*rhs);
            }
            IrInstr::GpuMatmulFused { lhs, rhs, bias, .. } => {
                bump(*lhs);
                bump(*rhs);
                if let Some(b) = bias {
                    bump(*b);
                }
            }
            IrInstr::TensorZeros { dims, .. }
            | IrInstr::TensorOnes { dims, .. }
            | IrInstr::TensorRand { dims, .. } => {
                for d in dims {
                    bump(*d);
                }
            }
            IrInstr::TensorReshape { src, dims, .. } => {
                bump(*src);
                for d in dims {
                    bump(*d);
                }
            }
            IrInstr::TensorPermute { src, axes, .. } => {
                bump(*src);
                for a in axes {
                    bump(*a);
                }
            }
            IrInstr::TensorConcat { a, b, axis, .. } => {
                bump(*a);
                bump(*b);
                bump(*axis);
            }
            IrInstr::TensorSplit {
                src, axis, chunks, ..
            } => {
                bump(*src);
                bump(*axis);
                bump(*chunks);
            }
            IrInstr::TensorRmsNorm { x, weight, eps, .. } => {
                bump(*x);
                bump(*weight);
                bump(*eps);
            }
            IrInstr::TensorEmbed { table, id, .. } => {
                bump(*table);
                bump(*id);
            }
            IrInstr::TensorRope { x, pos, theta, .. } => {
                bump(*x);
                bump(*pos);
                bump(*theta);
            }
            IrInstr::TensorCacheWrite {
                cache, pos, row, ..
            } => {
                bump(*cache);
                bump(*pos);
                bump(*row);
            }
            IrInstr::TensorKvAttention {
                q,
                k_cache,
                v_cache,
                kv_len,
                ..
            } => {
                bump(*q);
                bump(*k_cache);
                bump(*v_cache);
                bump(*kv_len);
            }
            IrInstr::TensorCausalAttention { q, k, v, .. } => {
                bump(*q);
                bump(*k);
                bump(*v);
            }
            IrInstr::TensorMseLoss { pred, target, .. } => {
                bump(*pred);
                bump(*target);
            }
            IrInstr::TensorCrossEntropy {
                logits, targets, ..
            } => {
                bump(*logits);
                bump(*targets);
            }
            IrInstr::ShapeIndex { src, idx, .. } => {
                bump(*src);
                bump(*idx);
            }
            IrInstr::EnvGet { key, .. } => bump(*key),
            IrInstr::EnvGetOr { key, default, .. } => {
                bump(*key);
                bump(*default);
            }
            IrInstr::GgufMeta { path, key, .. } => {
                bump(*path);
                bump(*key);
            }
            IrInstr::GgufLoad { path, name, .. } => {
                bump(*path);
                bump(*name);
            }
            IrInstr::GgufSave {
                path,
                name,
                tensor,
                quant,
            } => {
                bump(*path);
                bump(*name);
                bump(*tensor);
                if let Some(q) = quant {
                    bump(*q);
                }
            }
            IrInstr::GgufSetMeta { path, key, value } => {
                bump(*path);
                bump(*key);
                bump(*value);
            }
            IrInstr::AutogradBackward { loss } => bump(*loss),
            IrInstr::StructInit { fields, .. } => {
                for (_, r, _) in fields {
                    bump(*r);
                }
            }
            IrInstr::FieldGet { obj, .. } => bump(*obj),
            IrInstr::FieldSet { path, val, .. } => {
                for step in path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx, .. } => bump(*idx),
                        crate::ir::IrLValueStep::MapIndex { key, .. } => bump(*key),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                bump(*val);
            }
            IrInstr::ListNew { items, .. } => {
                for r in items {
                    bump(*r);
                }
            }
            IrInstr::ListGet { list, idx, .. } => {
                bump(*list);
                bump(*idx);
            }
            IrInstr::ListSet { path, idx, val, .. } => {
                for step in path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx: ir, .. } => bump(*ir),
                        crate::ir::IrLValueStep::MapIndex { key, .. } => bump(*key),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                bump(*idx);
                bump(*val);
            }
            IrInstr::ListPush { path, val, .. } => {
                for step in path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx: ir, .. } => bump(*ir),
                        crate::ir::IrLValueStep::MapIndex { key, .. } => bump(*key),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                bump(*val);
            }
            IrInstr::ListAppend { list, val, .. } => {
                bump(*list);
                bump(*val);
            }
            IrInstr::StrOp { args, .. }
            | IrInstr::FsOp { args, .. }
            | IrInstr::TermOp { args, .. }
            | IrInstr::PtyOp { args, .. }
            | IrInstr::SysAiOp { args, .. } => {
                for r in args {
                    bump(*r);
                }
            }
            IrInstr::MapNew { entries, .. } => {
                for (k, v) in entries {
                    bump(*k);
                    bump(*v);
                }
            }
            IrInstr::MapLen { src, .. } => bump(*src),
            IrInstr::MapGet { map, key, .. } | IrInstr::MapHas { map, key, .. } => {
                bump(*map);
                bump(*key);
            }
            IrInstr::MapGetOr {
                map, key, default, ..
            } => {
                bump(*map);
                bump(*key);
                bump(*default);
            }
            IrInstr::MapSet { path, key, val, .. } => {
                for step in path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx, .. } => bump(*idx),
                        crate::ir::IrLValueStep::MapIndex { key: kr, .. } => bump(*kr),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                bump(*key);
                bump(*val);
            }
            IrInstr::MapRemove { path, key, .. } => {
                for step in path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx, .. } => bump(*idx),
                        crate::ir::IrLValueStep::MapIndex { key: kr, .. } => bump(*kr),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                bump(*key);
            }
            IrInstr::MapKeys { map, .. } | IrInstr::MapValues { map, .. } => bump(*map),
            IrInstr::OsArgs { .. } | IrInstr::OsPid { .. } | IrInstr::IoReadLine { .. } => {}
            IrInstr::OsExit { code } => bump(*code),
            IrInstr::OsChmod { path, mode } => {
                bump(*path);
                bump(*mode);
            }
            IrInstr::ProcRun { cmd, args, env, .. } => {
                bump(*cmd);
                bump(*args);
                if let Some(e) = env {
                    bump(*e);
                }
            }
            IrInstr::Eprint { src, .. }
            | IrInstr::ArchiveOp { arg: src, .. }
            | IrInstr::IoReadExact { len: src, .. }
            | IrInstr::IoWriteBytes { data: src, .. } => bump(*src),
            IrInstr::TimeOp { args, .. }
            | IrInstr::MathOp { args, .. }
            | IrInstr::CryptoOp { args, .. }
            | IrInstr::RegexOp { args, .. }
            | IrInstr::HttpBinaryOp { args, .. }
            | IrInstr::DbOp { args, .. } => {
                for r in args {
                    bump(*r);
                }
            }
            IrInstr::HttpQueryParam { query, key, .. } => {
                bump(*query);
                bump(*key);
            }
            IrInstr::TensorCosineSim { a, b, .. } => {
                bump(*a);
                bump(*b);
            }
            IrInstr::TensorL2Norm { src, .. } | IrInstr::JsonStringify { src, .. } => bump(*src),
            IrInstr::TensorTopk { scores, k, .. } => {
                bump(*scores);
                bump(*k);
            }
            IrInstr::ConfigToJson { raw, .. } | IrInstr::JsonParse { raw, .. } => bump(*raw),
            IrInstr::TensorIndex { src, idx, .. } => {
                bump(*src);
                bump(*idx);
            }
            IrInstr::HttpHeaderGet { src, name, .. } => {
                bump(*src);
                bump(*name);
            }
            IrInstr::HttpMakeResponse {
                status,
                content_type,
                body,
                headers,
                ..
            } => {
                bump(*status);
                if let Some(c) = content_type {
                    bump(*c);
                }
                bump(*body);
                if let Some(h) = headers {
                    bump(*h);
                }
            }
            IrInstr::HttpSseResponse {
                events,
                status,
                headers,
                ..
            } => {
                bump(*events);
                if let Some(s) = status {
                    bump(*s);
                }
                if let Some(h) = headers {
                    bump(*h);
                }
            }
            IrInstr::HttpServe { addr, workers, .. } => {
                bump(*addr);
                if let Some(w) = workers {
                    bump(*w);
                }
            }
            IrInstr::McpRegisterTool {
                name, description, ..
            } => {
                bump(*name);
                bump(*description);
            }
            IrInstr::McpDispatchJsonrpc {
                body,
                server_name,
                server_version,
                ..
            } => {
                bump(*body);
                bump(*server_name);
                bump(*server_version);
            }
            IrInstr::McpServeStdio {
                server_name,
                server_version,
            } => {
                bump(*server_name);
                bump(*server_version);
            }
            IrInstr::McpServeHttp {
                addr,
                server_name,
                server_version,
                workers,
            } => {
                bump(*addr);
                bump(*server_name);
                bump(*server_version);
                if let Some(w) = workers {
                    bump(*w);
                }
            }
            IrInstr::OptionSome { val, .. }
            | IrInstr::ResultOk { val, .. }
            | IrInstr::ResultErr { val, .. } => bump(*val),
            IrInstr::OptionNone { .. } => {}
            IrInstr::EnumInit { fields, .. } => {
                for (r, _) in fields {
                    bump(*r);
                }
            }
            IrInstr::SumTag { src, .. } | IrInstr::SumField { src, .. } => bump(*src),
            IrInstr::Call { args, .. } | IrInstr::ExternCall { args, .. } => {
                for (r, _) in args {
                    bump(*r);
                }
            }
            IrInstr::FfiOp {
                arg, arg2, arg3, ..
            } => {
                if let Some(r) = arg {
                    bump(*r);
                }
                if let Some(r2) = arg2 {
                    bump(*r2);
                }
                if let Some(r3) = arg3 {
                    bump(*r3);
                }
            }
            IrInstr::FfiCallback { .. } => {}
            IrInstr::CallMutSelf {
                target_path, args, ..
            } => {
                for step in target_path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx, .. } => bump(*idx),
                        crate::ir::IrLValueStep::MapIndex { key, .. } => bump(*key),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                for (r, _) in args {
                    bump(*r);
                }
            }
            IrInstr::JumpIfFalse { cond, .. } => bump(*cond),
            IrInstr::Return(Some((r, _))) => bump(*r),
            IrInstr::Return(None) => {}
            IrInstr::Spawn { args, .. } => {
                for r in args {
                    bump(*r);
                }
            }
            IrInstr::Join { task, .. } => bump(*task),
            IrInstr::ChanNew { cap, .. } => {
                if let Some(r) = cap {
                    bump(*r);
                }
            }
            IrInstr::ChanSend { chan, val, .. } => {
                bump(*chan);
                bump(*val);
            }
            IrInstr::ChanRecv {
                chan, timeout_ms, ..
            } => {
                bump(*chan);
                if let Some(r) = timeout_ms {
                    bump(*r);
                }
            }
            IrInstr::ChanClose { chan }
            | IrInstr::ChanIsClosed { chan, .. }
            | IrInstr::ChanLen { chan, .. } => bump(*chan),
            IrInstr::MutexNew { init, .. } => bump(*init),
            IrInstr::MutexOp { mutex, arg, .. } => {
                bump(*mutex);
                if let Some(r) = arg {
                    bump(*r);
                }
            }
            IrInstr::RwLockNew { init, .. } => bump(*init),
            IrInstr::RwLockOp { rwlock, arg, .. } => {
                bump(*rwlock);
                if let Some(r) = arg {
                    bump(*r);
                }
            }
            IrInstr::AtomicNew { init, .. } => bump(*init),
            IrInstr::AtomicOp {
                atomic, arg, arg2, ..
            } => {
                bump(*atomic);
                if let Some(r) = arg {
                    bump(*r);
                }
                if let Some(r) = arg2 {
                    bump(*r);
                }
            }
            IrInstr::SelectWait { arms, .. } => {
                for arm in arms {
                    match arm {
                        crate::ir::IrSelectArm::ChanRecv { chan, .. } => bump(*chan),
                        crate::ir::IrSelectArm::UnixAccept { listener, .. }
                        | crate::ir::IrSelectArm::TcpAccept { listener, .. }
                        | crate::ir::IrSelectArm::WsAccept { listener, .. } => bump(*listener),
                        crate::ir::IrSelectArm::UnixReadLine { stream, .. }
                        | crate::ir::IrSelectArm::TcpReadLine { stream, .. } => bump(*stream),
                        crate::ir::IrSelectArm::WsRecv { conn, .. } => bump(*conn),
                        crate::ir::IrSelectArm::ChildReadLine { proc, .. } => bump(*proc),
                        crate::ir::IrSelectArm::Timeout { ms } => bump(*ms),
                        crate::ir::IrSelectArm::Default => {}
                    }
                }
            }
            IrInstr::OsSignalChan { signals, .. } => bump(*signals),
            IrInstr::ProcSpawn { cmd, args, env, .. } => {
                bump(*cmd);
                bump(*args);
                if let Some(e) = env {
                    bump(*e);
                }
            }
            IrInstr::ChildProcOp { proc, arg, .. } => {
                bump(*proc);
                if let Some(a) = arg {
                    bump(*a);
                }
            }
            IrInstr::UnixListen { path, mode, .. } => {
                bump(*path);
                if let Some(r) = mode {
                    bump(*r);
                }
            }
            IrInstr::UnixConnect { path, .. } => bump(*path),
            IrInstr::UnixOp { target, arg, .. } => {
                bump(*target);
                if let Some(r) = arg {
                    bump(*r);
                }
            }
            IrInstr::NetOp { args, .. } => {
                for r in args {
                    bump(*r);
                }
            }
            IrInstr::HttpClientRequest {
                method,
                url,
                headers,
                body,
                timeout_ms,
                ..
            } => {
                bump(*method);
                bump(*url);
                if let Some(r) = headers {
                    bump(*r);
                }
                if let Some(r) = body {
                    bump(*r);
                }
                if let Some(r) = timeout_ms {
                    bump(*r);
                }
            }
            IrInstr::BytesOp { args, .. } => {
                for r in args {
                    bump(*r);
                }
            }
            IrInstr::BytesSet { path, idx, val, .. } => {
                for step in path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx, .. } => bump(*idx),
                        crate::ir::IrLValueStep::MapIndex { key, .. } => bump(*key),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                bump(*idx);
                bump(*val);
            }
            IrInstr::BytesMutOp { path, arg, .. } => {
                for step in path {
                    match step {
                        crate::ir::IrLValueStep::Index { idx, .. } => bump(*idx),
                        crate::ir::IrLValueStep::MapIndex { key, .. } => bump(*key),
                        crate::ir::IrLValueStep::Field { .. } => {}
                    }
                }
                if let Some(r) = arg {
                    bump(*r);
                }
            }
        }
    }
    counts
}

fn match_activation(
    instr: &IrInstr,
    expected_src: Reg,
) -> Option<(Reg, GpuActivation, crate::ir::ArenaRegion)> {
    match instr {
        IrInstr::TensorRelu { dst, src, region } if *src == expected_src => {
            Some((*dst, GpuActivation::Relu, *region))
        }
        IrInstr::TensorSilu { dst, src, region } if *src == expected_src => {
            Some((*dst, GpuActivation::Silu, *region))
        }
        IrInstr::TensorTanh { dst, src, region } if *src == expected_src => {
            Some((*dst, GpuActivation::Tanh, *region))
        }
        IrInstr::TensorSigmoid { dst, src, region } if *src == expected_src => {
            Some((*dst, GpuActivation::Sigmoid, *region))
        }
        _ => None,
    }
}

fn match_bias_add(instr: &IrInstr, mm_dst: Reg) -> Option<(Reg, Reg, crate::ir::ArenaRegion)> {
    if let IrInstr::Binary {
        dst,
        op: BinaryOp::Add,
        lhs,
        rhs,
        lhs_ty,
        rhs_ty,
        out_ty: IrType::Tensor { rank: 2 },
        region,
    } = instr
    {
        if *lhs == mm_dst && matches!(rhs_ty, IrType::Tensor { rank: 1 }) && *rhs != mm_dst {
            return Some((*dst, *rhs, *region));
        }
        if *rhs == mm_dst && matches!(lhs_ty, IrType::Tensor { rank: 1 }) && *lhs != mm_dst {
            return Some((*dst, *lhs, *region));
        }
    }
    None
}

fn pure_setup_dst(instr: &IrInstr) -> Option<Reg> {
    match instr {
        IrInstr::ConstInt { dst, .. }
        | IrInstr::ConstFloat { dst, .. }
        | IrInstr::ConstBool { dst, .. }
        | IrInstr::ConstStr { dst, .. }
        | IrInstr::LoadVar { dst, .. }
        | IrInstr::TensorZeros { dst, .. }
        | IrInstr::TensorOnes { dst, .. }
        | IrInstr::TensorRand { dst, .. }
        | IrInstr::TensorConst { dst, .. }
        | IrInstr::Unary { dst, .. }
        | IrInstr::Binary { dst, .. }
        | IrInstr::CastInt { dst, .. }
        | IrInstr::CastFloat { dst, .. }
        | IrInstr::CastF64 { dst, .. } => Some(*dst),
        _ => None,
    }
}

/// Lowers eligible Mora IR tensor subgraphs (2D@2D MatMul + optional 1D bias + activation)
/// into `IrInstr::GpuMatmulFused` and collects GPU dispatch statistics.
pub fn plan_gpu_offload(program: &mut IrProgram, target: GpuTarget) -> GpuPlanStats {
    let mut stats = GpuPlanStats {
        target,
        ..Default::default()
    };
    if !target.is_enabled() {
        return stats;
    }

    let uses_autograd = program_uses_autograd(program);
    for func in &mut program.functions {
        if !uses_autograd {
            let uses = count_reg_reads(func);
            let instrs = &func.instrs;
            let mut out = Vec::with_capacity(instrs.len());
            let mut i = 0;
            while i < instrs.len() {
                if let IrInstr::Binary {
                    dst: mm_dst,
                    op: BinaryOp::MatMul,
                    lhs,
                    rhs,
                    lhs_ty: IrType::Tensor { rank: 2 },
                    rhs_ty: IrType::Tensor { rank: 2 },
                    out_ty: IrType::Tensor { rank: 2 },
                    ..
                } = &instrs[i]
                {
                    let mm_uses = uses.get(mm_dst).copied().unwrap_or(0);
                    if mm_uses == 1 {
                        // Case 1: MatMul immediately followed by activation (no bias)
                        if i + 1 < instrs.len() {
                            if let Some((act_dst, act, act_region)) =
                                match_activation(&instrs[i + 1], *mm_dst)
                            {
                                out.push(IrInstr::GpuMatmulFused {
                                    dst: act_dst,
                                    lhs: *lhs,
                                    rhs: *rhs,
                                    bias: None,
                                    act,
                                    region: act_region,
                                });
                                stats.fused_matmuls += 1;
                                i += 2;
                                continue;
                            }
                        }

                        // Case 2: MatMul + (pure bias load/eval ops) + 1D Add [+ Activation]
                        let max_look = (i + 9).min(instrs.len());
                        let mut fused_bias = false;
                        for j in (i + 1)..max_look {
                            if let Some((add_dst, bias_reg, add_region)) =
                                match_bias_add(&instrs[j], *mm_dst)
                            {
                                let prefix_ok = instrs[(i + 1)..j].iter().all(|ins| {
                                    matches!(pure_setup_dst(ins), Some(d) if d != *lhs && d != *rhs && d != *mm_dst)
                                });
                                if prefix_ok {
                                    out.extend(instrs[(i + 1)..j].iter().cloned());
                                    let add_uses = uses.get(&add_dst).copied().unwrap_or(0);
                                    if add_uses == 1 && j + 1 < instrs.len() {
                                        if let Some((act_dst, act, act_region)) =
                                            match_activation(&instrs[j + 1], add_dst)
                                        {
                                            out.push(IrInstr::GpuMatmulFused {
                                                dst: act_dst,
                                                lhs: *lhs,
                                                rhs: *rhs,
                                                bias: Some(bias_reg),
                                                act,
                                                region: act_region,
                                            });
                                            stats.fused_matmuls += 1;
                                            i = j + 2;
                                            fused_bias = true;
                                            break;
                                        }
                                    }
                                    out.push(IrInstr::GpuMatmulFused {
                                        dst: add_dst,
                                        lhs: *lhs,
                                        rhs: *rhs,
                                        bias: Some(bias_reg),
                                        act: GpuActivation::None,
                                        region: add_region,
                                    });
                                    stats.fused_matmuls += 1;
                                    i = j + 1;
                                    fused_bias = true;
                                    break;
                                }
                                break;
                            }
                            if !matches!(pure_setup_dst(&instrs[j]), Some(d) if d != *lhs && d != *rhs && d != *mm_dst)
                            {
                                break;
                            }
                        }
                        if fused_bias {
                            continue;
                        }
                    }
                }
                out.push(instrs[i].clone());
                i += 1;
            }
            func.instrs = out;
        }

        for instr in &func.instrs {
            match instr {
                IrInstr::GpuMatmulFused { .. } => {}
                IrInstr::Binary {
                    op: BinaryOp::MatMul,
                    lhs_ty: IrType::Tensor { rank: 2 },
                    rhs_ty: IrType::Tensor { rank: 2 },
                    out_ty: IrType::Tensor { rank: 2 },
                    ..
                } => {
                    stats.standalone_matmuls += 1;
                }
                IrInstr::Binary {
                    op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                    lhs_ty: IrType::Tensor { .. },
                    rhs_ty: IrType::Tensor { .. },
                    out_ty: IrType::Tensor { .. },
                    ..
                } => {
                    stats.elemwise_ops += 1;
                }
                _ => {}
            }
        }
    }

    stats.total_gpu_ops = stats.fused_matmuls + stats.standalone_matmuls + stats.elemwise_ops;
    stats
}

/// GLSL 450 Vulkan 1.0 tiled 16x16 shared-memory fused MatMul + Bias + Activation compute shader.
pub const GLSL_MATMUL_FUSED_SHADER: &str = r#"#version 450
layout(local_size_x = 16, local_size_y = 16, local_size_z = 1) in;

layout(std430, set = 0, binding = 0) readonly buffer BufA { float A[]; };
layout(std430, set = 0, binding = 1) readonly buffer BufB { float B[]; };
layout(std430, set = 0, binding = 2) readonly buffer BufBias { float Bias[]; };
layout(std430, set = 0, binding = 3) writeonly buffer BufC { float C[]; };

layout(push_constant) uniform PushConstants {
    uint M;
    uint K;
    uint N;
    uint bias_len;
    uint act;
} pc;

shared float tileA[16][16];
shared float tileB[16][16];

void main() {
    uint row = gl_GlobalInvocationID.y;
    uint col = gl_GlobalInvocationID.x;
    uint lx = gl_LocalInvocationID.x;
    uint ly = gl_LocalInvocationID.y;

    float acc = 0.0;
    uint num_tiles = (pc.K + 15u) / 16u;
    for (uint t = 0u; t < num_tiles; ++t) {
        uint a_col = t * 16u + lx;
        uint b_row = t * 16u + ly;
        tileA[ly][lx] = (row < pc.M && a_col < pc.K) ? A[row * pc.K + a_col] : 0.0;
        tileB[ly][lx] = (b_row < pc.K && col < pc.N) ? B[b_row * pc.N + col] : 0.0;
        barrier();
        for (uint k = 0u; k < 16u; ++k) {
            acc += tileA[ly][k] * tileB[k][lx];
        }
        barrier();
    }

    if (row < pc.M && col < pc.N) {
        if (pc.bias_len == 1u) {
            acc += Bias[0];
        } else if (pc.bias_len > 1u) {
            acc += Bias[col];
        }
        if (pc.act == 1u) {
            acc = max(acc, 0.0);
        } else if (pc.act == 2u) {
            float xc = clamp(-acc, -88.0, 88.0);
            acc = acc / (1.0 + exp(xc));
        } else if (pc.act == 3u) {
            float xc = clamp(acc, -20.0, 20.0);
            acc = tanh(xc);
        } else if (pc.act == 4u) {
            float xc = clamp(-acc, -88.0, 88.0);
            acc = 1.0 / (1.0 + exp(xc));
        }
        C[row * pc.N + col] = acc;
    }
}
"#;

/// GLSL 450 Vulkan 1.0 elementwise binary compute shader.
pub const GLSL_ELEM_BIN_SHADER: &str = r#"#version 450
layout(local_size_x = 256, local_size_y = 1, local_size_z = 1) in;

layout(std430, set = 0, binding = 0) readonly buffer BufA { float A[]; };
layout(std430, set = 0, binding = 1) readonly buffer BufB { float B[]; };
layout(std430, set = 0, binding = 3) writeonly buffer BufC { float C[]; };

layout(push_constant) uniform PushConstants {
    uint len;
    uint op;
    uint _pad0;
    uint _pad1;
    uint _pad2;
} pc;

void main() {
    uint i = gl_GlobalInvocationID.x;
    if (i >= pc.len) {
        return;
    }
    float a = A[i];
    float b = B[i];
    if (pc.op == 0u) {
        C[i] = a + b;
    } else if (pc.op == 1u) {
        C[i] = a - b;
    } else if (pc.op == 2u) {
        C[i] = a * b;
    } else {
        C[i] = a / b;
    }
}
"#;

/// Validated SPIR-V 1.0 binary words compiled from GLSL_MATMUL_FUSED_SHADER (`spirv-val --target-env vulkan1.0`).
pub const SPIRV_MATMUL_FUSED: &[u32] = &[
    0x07230203, 0x00010000, 0x000d000b, 0x0000011c, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0007000f, 0x00000005, 0x00000004, 0x6e69616d, 0x00000000, 0x0000000b, 0x00000015, 0x00060010,
    0x00000004, 0x00000011, 0x00000010, 0x00000010, 0x00000001, 0x00040047, 0x0000000b, 0x0000000b,
    0x0000001c, 0x00040047, 0x00000015, 0x0000000b, 0x0000001b, 0x00030047, 0x00000020, 0x00000002,
    0x00050048, 0x00000020, 0x00000000, 0x00000023, 0x00000000, 0x00050048, 0x00000020, 0x00000001,
    0x00000023, 0x00000004, 0x00050048, 0x00000020, 0x00000002, 0x00000023, 0x00000008, 0x00050048,
    0x00000020, 0x00000003, 0x00000023, 0x0000000c, 0x00050048, 0x00000020, 0x00000004, 0x00000023,
    0x00000010, 0x00040047, 0x00000055, 0x00000006, 0x00000004, 0x00030047, 0x00000056, 0x00000003,
    0x00040048, 0x00000056, 0x00000000, 0x00000018, 0x00050048, 0x00000056, 0x00000000, 0x00000023,
    0x00000000, 0x00030047, 0x00000058, 0x00000018, 0x00040047, 0x00000058, 0x00000021, 0x00000000,
    0x00040047, 0x00000058, 0x00000022, 0x00000000, 0x00040047, 0x00000078, 0x00000006, 0x00000004,
    0x00030047, 0x00000079, 0x00000003, 0x00040048, 0x00000079, 0x00000000, 0x00000018, 0x00050048,
    0x00000079, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x0000007b, 0x00000018, 0x00040047,
    0x0000007b, 0x00000021, 0x00000001, 0x00040047, 0x0000007b, 0x00000022, 0x00000000, 0x00040047,
    0x000000b3, 0x00000006, 0x00000004, 0x00030047, 0x000000b4, 0x00000003, 0x00040048, 0x000000b4,
    0x00000000, 0x00000018, 0x00050048, 0x000000b4, 0x00000000, 0x00000023, 0x00000000, 0x00030047,
    0x000000b6, 0x00000018, 0x00040047, 0x000000b6, 0x00000021, 0x00000002, 0x00040047, 0x000000b6,
    0x00000022, 0x00000000, 0x00040047, 0x000000fd, 0x00000006, 0x00000004, 0x00030047, 0x000000fe,
    0x00000003, 0x00040048, 0x000000fe, 0x00000000, 0x00000019, 0x00050048, 0x000000fe, 0x00000000,
    0x00000023, 0x00000000, 0x00030047, 0x00000100, 0x00000019, 0x00040047, 0x00000100, 0x00000021,
    0x00000003, 0x00040047, 0x00000100, 0x00000022, 0x00000000, 0x00040047, 0x00000109, 0x0000000b,
    0x00000019, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002, 0x00040015, 0x00000006,
    0x00000020, 0x00000000, 0x00040017, 0x00000009, 0x00000006, 0x00000003, 0x00040020, 0x0000000a,
    0x00000001, 0x00000009, 0x0004003b, 0x0000000a, 0x0000000b, 0x00000001, 0x0004002b, 0x00000006,
    0x0000000c, 0x00000001, 0x00040020, 0x0000000d, 0x00000001, 0x00000006, 0x0004002b, 0x00000006,
    0x00000011, 0x00000000, 0x0004003b, 0x0000000a, 0x00000015, 0x00000001, 0x00030016, 0x0000001b,
    0x00000020, 0x0004002b, 0x0000001b, 0x0000001e, 0x00000000, 0x0007001e, 0x00000020, 0x00000006,
    0x00000006, 0x00000006, 0x00000006, 0x00000006, 0x00040020, 0x00000021, 0x00000009, 0x00000020,
    0x0004003b, 0x00000021, 0x00000022, 0x00000009, 0x00040015, 0x00000023, 0x00000020, 0x00000001,
    0x0004002b, 0x00000023, 0x00000024, 0x00000001, 0x00040020, 0x00000025, 0x00000009, 0x00000006,
    0x0004002b, 0x00000006, 0x00000028, 0x0000000f, 0x0004002b, 0x00000006, 0x0000002a, 0x00000010,
    0x00020014, 0x00000034, 0x0004001c, 0x00000040, 0x0000001b, 0x0000002a, 0x0004001c, 0x00000041,
    0x00000040, 0x0000002a, 0x00040020, 0x00000042, 0x00000004, 0x00000041, 0x0004003b, 0x00000042,
    0x00000043, 0x00000004, 0x0004002b, 0x00000023, 0x00000047, 0x00000000, 0x0003001d, 0x00000055,
    0x0000001b, 0x0003001e, 0x00000056, 0x00000055, 0x00040020, 0x00000057, 0x00000002, 0x00000056,
    0x0004003b, 0x00000057, 0x00000058, 0x00000002, 0x00040020, 0x0000005f, 0x00000002, 0x0000001b,
    0x00040020, 0x00000064, 0x00000004, 0x0000001b, 0x0004003b, 0x00000042, 0x00000066, 0x00000004,
    0x0004002b, 0x00000023, 0x00000070, 0x00000002, 0x0003001d, 0x00000078, 0x0000001b, 0x0003001e,
    0x00000079, 0x00000078, 0x00040020, 0x0000007a, 0x00000002, 0x00000079, 0x0004003b, 0x0000007a,
    0x0000007b, 0x00000002, 0x0004002b, 0x00000006, 0x00000087, 0x00000002, 0x0004002b, 0x00000006,
    0x00000088, 0x00000108, 0x0004002b, 0x00000023, 0x000000ad, 0x00000003, 0x0003001d, 0x000000b3,
    0x0000001b, 0x0003001e, 0x000000b4, 0x000000b3, 0x00040020, 0x000000b5, 0x00000002, 0x000000b4,
    0x0004003b, 0x000000b5, 0x000000b6, 0x00000002, 0x0004002b, 0x00000023, 0x000000c6, 0x00000004,
    0x0004002b, 0x0000001b, 0x000000d7, 0xc2b00000, 0x0004002b, 0x0000001b, 0x000000d8, 0x42b00000,
    0x0004002b, 0x0000001b, 0x000000db, 0x3f800000, 0x0004002b, 0x00000006, 0x000000e3, 0x00000003,
    0x0004002b, 0x0000001b, 0x000000e9, 0xc1a00000, 0x0004002b, 0x0000001b, 0x000000ea, 0x41a00000,
    0x0004002b, 0x00000006, 0x000000f1, 0x00000004, 0x0003001d, 0x000000fd, 0x0000001b, 0x0003001e,
    0x000000fe, 0x000000fd, 0x00040020, 0x000000ff, 0x00000002, 0x000000fe, 0x0004003b, 0x000000ff,
    0x00000100, 0x00000002, 0x0006002c, 0x00000009, 0x00000109, 0x0000002a, 0x0000002a, 0x0000000c,
    0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x00050041,
    0x0000000d, 0x0000000e, 0x0000000b, 0x0000000c, 0x0004003d, 0x00000006, 0x0000000f, 0x0000000e,
    0x00050041, 0x0000000d, 0x00000012, 0x0000000b, 0x00000011, 0x0004003d, 0x00000006, 0x00000013,
    0x00000012, 0x00050041, 0x0000000d, 0x00000016, 0x00000015, 0x00000011, 0x0004003d, 0x00000006,
    0x00000017, 0x00000016, 0x00050041, 0x0000000d, 0x00000019, 0x00000015, 0x0000000c, 0x0004003d,
    0x00000006, 0x0000001a, 0x00000019, 0x00050041, 0x00000025, 0x00000026, 0x00000022, 0x00000024,
    0x0004003d, 0x00000006, 0x00000027, 0x00000026, 0x00050080, 0x00000006, 0x00000029, 0x00000027,
    0x00000028, 0x00050086, 0x00000006, 0x0000002b, 0x00000029, 0x0000002a, 0x000200f9, 0x0000002d,
    0x000200f8, 0x0000002d, 0x000700f5, 0x0000001b, 0x0000010c, 0x0000001e, 0x00000005, 0x0000011b,
    0x00000030, 0x000700f5, 0x00000006, 0x0000010a, 0x00000011, 0x00000005, 0x0000009f, 0x00000030,
    0x000500b0, 0x00000034, 0x00000035, 0x0000010a, 0x0000002b, 0x000400f6, 0x0000002f, 0x00000030,
    0x00000000, 0x000400fa, 0x00000035, 0x0000002e, 0x0000002f, 0x000200f8, 0x0000002e, 0x00050084,
    0x00000006, 0x00000038, 0x0000010a, 0x0000002a, 0x00050080, 0x00000006, 0x0000003a, 0x00000038,
    0x00000017, 0x00050080, 0x00000006, 0x0000003f, 0x00000038, 0x0000001a, 0x00050041, 0x00000025,
    0x00000048, 0x00000022, 0x00000047, 0x0004003d, 0x00000006, 0x00000049, 0x00000048, 0x000500b0,
    0x00000034, 0x0000004a, 0x0000000f, 0x00000049, 0x000300f7, 0x0000004c, 0x00000000, 0x000400fa,
    0x0000004a, 0x0000004b, 0x0000004c, 0x000200f8, 0x0000004b, 0x000500b0, 0x00000034, 0x00000050,
    0x0000003a, 0x00000027, 0x000200f9, 0x0000004c, 0x000200f8, 0x0000004c, 0x000700f5, 0x00000034,
    0x00000051, 0x0000004a, 0x0000002e, 0x00000050, 0x0000004b, 0x000300f7, 0x00000054, 0x00000000,
    0x000400fa, 0x00000051, 0x00000053, 0x00000062, 0x000200f8, 0x00000053, 0x00050084, 0x00000006,
    0x0000005c, 0x0000000f, 0x00000027, 0x00050080, 0x00000006, 0x0000005e, 0x0000005c, 0x0000003a,
    0x00060041, 0x0000005f, 0x00000060, 0x00000058, 0x00000047, 0x0000005e, 0x0004003d, 0x0000001b,
    0x00000061, 0x00000060, 0x000200f9, 0x00000054, 0x000200f8, 0x00000062, 0x000200f9, 0x00000054,
    0x000200f8, 0x00000054, 0x000700f5, 0x0000001b, 0x00000113, 0x00000061, 0x00000053, 0x0000001e,
    0x00000062, 0x00060041, 0x00000064, 0x00000065, 0x00000043, 0x0000001a, 0x00000017, 0x0003003e,
    0x00000065, 0x00000113, 0x000500b0, 0x00000034, 0x0000006c, 0x0000003f, 0x00000027, 0x000300f7,
    0x0000006e, 0x00000000, 0x000400fa, 0x0000006c, 0x0000006d, 0x0000006e, 0x000200f8, 0x0000006d,
    0x00050041, 0x00000025, 0x00000071, 0x00000022, 0x00000070, 0x0004003d, 0x00000006, 0x00000072,
    0x00000071, 0x000500b0, 0x00000034, 0x00000073, 0x00000013, 0x00000072, 0x000200f9, 0x0000006e,
    0x000200f8, 0x0000006e, 0x000700f5, 0x00000034, 0x00000074, 0x0000006c, 0x00000054, 0x00000073,
    0x0000006d, 0x000300f7, 0x00000077, 0x00000000, 0x000400fa, 0x00000074, 0x00000076, 0x00000084,
    0x000200f8, 0x00000076, 0x00050041, 0x00000025, 0x0000007d, 0x00000022, 0x00000070, 0x0004003d,
    0x00000006, 0x0000007e, 0x0000007d, 0x00050084, 0x00000006, 0x0000007f, 0x0000003f, 0x0000007e,
    0x00050080, 0x00000006, 0x00000081, 0x0000007f, 0x00000013, 0x00060041, 0x0000005f, 0x00000082,
    0x0000007b, 0x00000047, 0x00000081, 0x0004003d, 0x0000001b, 0x00000083, 0x00000082, 0x000200f9,
    0x00000077, 0x000200f8, 0x00000084, 0x000200f9, 0x00000077, 0x000200f8, 0x00000077, 0x000700f5,
    0x0000001b, 0x00000114, 0x00000083, 0x00000076, 0x0000001e, 0x00000084, 0x00060041, 0x00000064,
    0x00000086, 0x00000066, 0x0000001a, 0x00000017, 0x0003003e, 0x00000086, 0x00000114, 0x000400e0,
    0x00000087, 0x00000087, 0x00000088, 0x000200f9, 0x0000008a, 0x000200f8, 0x0000008a, 0x000700f5,
    0x0000001b, 0x0000011b, 0x0000010c, 0x00000077, 0x0000009b, 0x0000008b, 0x000700f5, 0x00000006,
    0x00000115, 0x00000011, 0x00000077, 0x0000009d, 0x0000008b, 0x000500b0, 0x00000034, 0x00000090,
    0x00000115, 0x0000002a, 0x000400f6, 0x0000008c, 0x0000008b, 0x00000000, 0x000400fa, 0x00000090,
    0x0000008b, 0x0000008c, 0x000200f8, 0x0000008b, 0x00060041, 0x00000064, 0x00000093, 0x00000043,
    0x0000001a, 0x00000115, 0x0004003d, 0x0000001b, 0x00000094, 0x00000093, 0x00060041, 0x00000064,
    0x00000097, 0x00000066, 0x00000115, 0x00000017, 0x0004003d, 0x0000001b, 0x00000098, 0x00000097,
    0x00050085, 0x0000001b, 0x00000099, 0x00000094, 0x00000098, 0x00050081, 0x0000001b, 0x0000009b,
    0x0000011b, 0x00000099, 0x00050080, 0x00000006, 0x0000009d, 0x00000115, 0x00000024, 0x000200f9,
    0x0000008a, 0x000200f8, 0x0000008c, 0x000400e0, 0x00000087, 0x00000087, 0x00000088, 0x000200f9,
    0x00000030, 0x000200f8, 0x00000030, 0x00050080, 0x00000006, 0x0000009f, 0x0000010a, 0x00000024,
    0x000200f9, 0x0000002d, 0x000200f8, 0x0000002f, 0x00050041, 0x00000025, 0x000000a1, 0x00000022,
    0x00000047, 0x0004003d, 0x00000006, 0x000000a2, 0x000000a1, 0x000500b0, 0x00000034, 0x000000a3,
    0x0000000f, 0x000000a2, 0x000300f7, 0x000000a5, 0x00000000, 0x000400fa, 0x000000a3, 0x000000a4,
    0x000000a5, 0x000200f8, 0x000000a4, 0x00050041, 0x00000025, 0x000000a7, 0x00000022, 0x00000070,
    0x0004003d, 0x00000006, 0x000000a8, 0x000000a7, 0x000500b0, 0x00000034, 0x000000a9, 0x00000013,
    0x000000a8, 0x000200f9, 0x000000a5, 0x000200f8, 0x000000a5, 0x000700f5, 0x00000034, 0x000000aa,
    0x000000a3, 0x0000002f, 0x000000a9, 0x000000a4, 0x000300f7, 0x000000ac, 0x00000000, 0x000400fa,
    0x000000aa, 0x000000ab, 0x000000ac, 0x000200f8, 0x000000ab, 0x00050041, 0x00000025, 0x000000ae,
    0x00000022, 0x000000ad, 0x0004003d, 0x00000006, 0x000000af, 0x000000ae, 0x000500aa, 0x00000034,
    0x000000b0, 0x000000af, 0x0000000c, 0x000300f7, 0x000000b2, 0x00000000, 0x000400fa, 0x000000b0,
    0x000000b1, 0x000000bb, 0x000200f8, 0x000000b1, 0x00060041, 0x0000005f, 0x000000b7, 0x000000b6,
    0x00000047, 0x00000047, 0x0004003d, 0x0000001b, 0x000000b8, 0x000000b7, 0x00050081, 0x0000001b,
    0x000000ba, 0x0000010c, 0x000000b8, 0x000200f9, 0x000000b2, 0x000200f8, 0x000000bb, 0x000500ac,
    0x00000034, 0x000000be, 0x000000af, 0x0000000c, 0x000300f7, 0x000000c0, 0x00000000, 0x000400fa,
    0x000000be, 0x000000bf, 0x000000c0, 0x000200f8, 0x000000bf, 0x00060041, 0x0000005f, 0x000000c2,
    0x000000b6, 0x00000047, 0x00000013, 0x0004003d, 0x0000001b, 0x000000c3, 0x000000c2, 0x00050081,
    0x0000001b, 0x000000c5, 0x0000010c, 0x000000c3, 0x000200f9, 0x000000c0, 0x000200f8, 0x000000c0,
    0x000700f5, 0x0000001b, 0x0000010e, 0x0000010c, 0x000000bb, 0x000000c5, 0x000000bf, 0x000200f9,
    0x000000b2, 0x000200f8, 0x000000b2, 0x000700f5, 0x0000001b, 0x0000010d, 0x000000ba, 0x000000b1,
    0x0000010e, 0x000000c0, 0x00050041, 0x00000025, 0x000000c7, 0x00000022, 0x000000c6, 0x0004003d,
    0x00000006, 0x000000c8, 0x000000c7, 0x000500aa, 0x00000034, 0x000000c9, 0x000000c8, 0x0000000c,
    0x000300f7, 0x000000cb, 0x00000000, 0x000400fa, 0x000000c9, 0x000000ca, 0x000000ce, 0x000200f8,
    0x000000ca, 0x0007000c, 0x0000001b, 0x000000cd, 0x00000001, 0x00000028, 0x0000010d, 0x0000001e,
    0x000200f9, 0x000000cb, 0x000200f8, 0x000000ce, 0x000500aa, 0x00000034, 0x000000d1, 0x000000c8,
    0x00000087, 0x000300f7, 0x000000d3, 0x00000000, 0x000400fa, 0x000000d1, 0x000000d2, 0x000000e0,
    0x000200f8, 0x000000d2, 0x0004007f, 0x0000001b, 0x000000d6, 0x0000010d, 0x0008000c, 0x0000001b,
    0x000000d9, 0x00000001, 0x0000002b, 0x000000d6, 0x000000d7, 0x000000d8, 0x0006000c, 0x0000001b,
    0x000000dd, 0x00000001, 0x0000001b, 0x000000d9, 0x00050081, 0x0000001b, 0x000000de, 0x000000db,
    0x000000dd, 0x00050088, 0x0000001b, 0x000000df, 0x0000010d, 0x000000de, 0x000200f9, 0x000000d3,
    0x000200f8, 0x000000e0, 0x000500aa, 0x00000034, 0x000000e4, 0x000000c8, 0x000000e3, 0x000300f7,
    0x000000e6, 0x00000000, 0x000400fa, 0x000000e4, 0x000000e5, 0x000000ee, 0x000200f8, 0x000000e5,
    0x0008000c, 0x0000001b, 0x000000eb, 0x00000001, 0x0000002b, 0x0000010d, 0x000000e9, 0x000000ea,
    0x0006000c, 0x0000001b, 0x000000ed, 0x00000001, 0x00000015, 0x000000eb, 0x000200f9, 0x000000e6,
    0x000200f8, 0x000000ee, 0x000500aa, 0x00000034, 0x000000f2, 0x000000c8, 0x000000f1, 0x000300f7,
    0x000000f4, 0x00000000, 0x000400fa, 0x000000f2, 0x000000f3, 0x000000f4, 0x000200f8, 0x000000f3,
    0x0004007f, 0x0000001b, 0x000000f7, 0x0000010d, 0x0008000c, 0x0000001b, 0x000000f8, 0x00000001,
    0x0000002b, 0x000000f7, 0x000000d7, 0x000000d8, 0x0006000c, 0x0000001b, 0x000000fa, 0x00000001,
    0x0000001b, 0x000000f8, 0x00050081, 0x0000001b, 0x000000fb, 0x000000db, 0x000000fa, 0x00050088,
    0x0000001b, 0x000000fc, 0x000000db, 0x000000fb, 0x000200f9, 0x000000f4, 0x000200f8, 0x000000f4,
    0x000700f5, 0x0000001b, 0x00000112, 0x0000010d, 0x000000ee, 0x000000fc, 0x000000f3, 0x000200f9,
    0x000000e6, 0x000200f8, 0x000000e6, 0x000700f5, 0x0000001b, 0x00000111, 0x000000ed, 0x000000e5,
    0x00000112, 0x000000f4, 0x000200f9, 0x000000d3, 0x000200f8, 0x000000d3, 0x000700f5, 0x0000001b,
    0x00000110, 0x000000df, 0x000000d2, 0x00000111, 0x000000e6, 0x000200f9, 0x000000cb, 0x000200f8,
    0x000000cb, 0x000700f5, 0x0000001b, 0x0000010f, 0x000000cd, 0x000000ca, 0x00000110, 0x000000d3,
    0x00050041, 0x00000025, 0x00000102, 0x00000022, 0x00000070, 0x0004003d, 0x00000006, 0x00000103,
    0x00000102, 0x00050084, 0x00000006, 0x00000104, 0x0000000f, 0x00000103, 0x00050080, 0x00000006,
    0x00000106, 0x00000104, 0x00000013, 0x00060041, 0x0000005f, 0x00000108, 0x00000100, 0x00000047,
    0x00000106, 0x0003003e, 0x00000108, 0x0000010f, 0x000200f9, 0x000000ac, 0x000200f8, 0x000000ac,
    0x000100fd, 0x00010038,
];

/// Validated SPIR-V 1.0 binary words compiled from GLSL_ELEM_BIN_SHADER (`spirv-val --target-env vulkan1.0`).
pub const SPIRV_ELEM_BIN: &[u32] = &[
    0x07230203, 0x00010000, 0x000d000b, 0x00000062, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0006000f, 0x00000005, 0x00000004, 0x6e69616d, 0x00000000, 0x0000000b, 0x00060010, 0x00000004,
    0x00000011, 0x00000100, 0x00000001, 0x00000001, 0x00040047, 0x0000000b, 0x0000000b, 0x0000001c,
    0x00030047, 0x00000011, 0x00000002, 0x00050048, 0x00000011, 0x00000000, 0x00000023, 0x00000000,
    0x00050048, 0x00000011, 0x00000001, 0x00000023, 0x00000004, 0x00050048, 0x00000011, 0x00000002,
    0x00000023, 0x00000008, 0x00050048, 0x00000011, 0x00000003, 0x00000023, 0x0000000c, 0x00050048,
    0x00000011, 0x00000004, 0x00000023, 0x00000010, 0x00040047, 0x00000021, 0x00000006, 0x00000004,
    0x00030047, 0x00000022, 0x00000003, 0x00040048, 0x00000022, 0x00000000, 0x00000018, 0x00050048,
    0x00000022, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x00000024, 0x00000018, 0x00040047,
    0x00000024, 0x00000021, 0x00000000, 0x00040047, 0x00000024, 0x00000022, 0x00000000, 0x00040047,
    0x0000002a, 0x00000006, 0x00000004, 0x00030047, 0x0000002b, 0x00000003, 0x00040048, 0x0000002b,
    0x00000000, 0x00000018, 0x00050048, 0x0000002b, 0x00000000, 0x00000023, 0x00000000, 0x00030047,
    0x0000002d, 0x00000018, 0x00040047, 0x0000002d, 0x00000021, 0x00000001, 0x00040047, 0x0000002d,
    0x00000022, 0x00000000, 0x00040047, 0x00000037, 0x00000006, 0x00000004, 0x00030047, 0x00000038,
    0x00000003, 0x00040048, 0x00000038, 0x00000000, 0x00000019, 0x00050048, 0x00000038, 0x00000000,
    0x00000023, 0x00000000, 0x00030047, 0x0000003a, 0x00000019, 0x00040047, 0x0000003a, 0x00000021,
    0x00000003, 0x00040047, 0x0000003a, 0x00000022, 0x00000000, 0x00040047, 0x0000005f, 0x0000000b,
    0x00000019, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002, 0x00040015, 0x00000006,
    0x00000020, 0x00000000, 0x00040017, 0x00000009, 0x00000006, 0x00000003, 0x00040020, 0x0000000a,
    0x00000001, 0x00000009, 0x0004003b, 0x0000000a, 0x0000000b, 0x00000001, 0x0004002b, 0x00000006,
    0x0000000c, 0x00000000, 0x00040020, 0x0000000d, 0x00000001, 0x00000006, 0x0007001e, 0x00000011,
    0x00000006, 0x00000006, 0x00000006, 0x00000006, 0x00000006, 0x00040020, 0x00000012, 0x00000009,
    0x00000011, 0x0004003b, 0x00000012, 0x00000013, 0x00000009, 0x00040015, 0x00000014, 0x00000020,
    0x00000001, 0x0004002b, 0x00000014, 0x00000015, 0x00000000, 0x00040020, 0x00000016, 0x00000009,
    0x00000006, 0x00020014, 0x00000019, 0x00030016, 0x0000001e, 0x00000020, 0x0003001d, 0x00000021,
    0x0000001e, 0x0003001e, 0x00000022, 0x00000021, 0x00040020, 0x00000023, 0x00000002, 0x00000022,
    0x0004003b, 0x00000023, 0x00000024, 0x00000002, 0x00040020, 0x00000026, 0x00000002, 0x0000001e,
    0x0003001d, 0x0000002a, 0x0000001e, 0x0003001e, 0x0000002b, 0x0000002a, 0x00040020, 0x0000002c,
    0x00000002, 0x0000002b, 0x0004003b, 0x0000002c, 0x0000002d, 0x00000002, 0x0004002b, 0x00000014,
    0x00000031, 0x00000001, 0x0003001d, 0x00000037, 0x0000001e, 0x0003001e, 0x00000038, 0x00000037,
    0x00040020, 0x00000039, 0x00000002, 0x00000038, 0x0004003b, 0x00000039, 0x0000003a, 0x00000002,
    0x0004002b, 0x00000006, 0x00000043, 0x00000001, 0x0004002b, 0x00000006, 0x0000004f, 0x00000002,
    0x0004002b, 0x00000006, 0x0000005e, 0x00000100, 0x0006002c, 0x00000009, 0x0000005f, 0x0000005e,
    0x00000043, 0x00000043, 0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8,
    0x00000005, 0x000300f7, 0x00000060, 0x00000000, 0x000300fb, 0x0000000c, 0x00000061, 0x000200f8,
    0x00000061, 0x00050041, 0x0000000d, 0x0000000e, 0x0000000b, 0x0000000c, 0x0004003d, 0x00000006,
    0x0000000f, 0x0000000e, 0x00050041, 0x00000016, 0x00000017, 0x00000013, 0x00000015, 0x0004003d,
    0x00000006, 0x00000018, 0x00000017, 0x000500ae, 0x00000019, 0x0000001a, 0x0000000f, 0x00000018,
    0x000300f7, 0x0000001c, 0x00000000, 0x000400fa, 0x0000001a, 0x0000001b, 0x0000001c, 0x000200f8,
    0x0000001b, 0x000200f9, 0x00000060, 0x000200f8, 0x0000001c, 0x00060041, 0x00000026, 0x00000027,
    0x00000024, 0x00000015, 0x0000000f, 0x0004003d, 0x0000001e, 0x00000028, 0x00000027, 0x00060041,
    0x00000026, 0x0000002f, 0x0000002d, 0x00000015, 0x0000000f, 0x0004003d, 0x0000001e, 0x00000030,
    0x0000002f, 0x00050041, 0x00000016, 0x00000032, 0x00000013, 0x00000031, 0x0004003d, 0x00000006,
    0x00000033, 0x00000032, 0x000500aa, 0x00000019, 0x00000034, 0x00000033, 0x0000000c, 0x000300f7,
    0x00000036, 0x00000000, 0x000400fa, 0x00000034, 0x00000035, 0x00000040, 0x000200f8, 0x00000035,
    0x00050081, 0x0000001e, 0x0000003e, 0x00000028, 0x00000030, 0x00060041, 0x00000026, 0x0000003f,
    0x0000003a, 0x00000015, 0x0000000f, 0x0003003e, 0x0000003f, 0x0000003e, 0x000200f9, 0x00000036,
    0x000200f8, 0x00000040, 0x000500aa, 0x00000019, 0x00000044, 0x00000033, 0x00000043, 0x000300f7,
    0x00000046, 0x00000000, 0x000400fa, 0x00000044, 0x00000045, 0x0000004c, 0x000200f8, 0x00000045,
    0x00050083, 0x0000001e, 0x0000004a, 0x00000028, 0x00000030, 0x00060041, 0x00000026, 0x0000004b,
    0x0000003a, 0x00000015, 0x0000000f, 0x0003003e, 0x0000004b, 0x0000004a, 0x000200f9, 0x00000046,
    0x000200f8, 0x0000004c, 0x000500aa, 0x00000019, 0x00000050, 0x00000033, 0x0000004f, 0x000300f7,
    0x00000052, 0x00000000, 0x000400fa, 0x00000050, 0x00000051, 0x00000058, 0x000200f8, 0x00000051,
    0x00050085, 0x0000001e, 0x00000056, 0x00000028, 0x00000030, 0x00060041, 0x00000026, 0x00000057,
    0x0000003a, 0x00000015, 0x0000000f, 0x0003003e, 0x00000057, 0x00000056, 0x000200f9, 0x00000052,
    0x000200f8, 0x00000058, 0x00050088, 0x0000001e, 0x0000005c, 0x00000028, 0x00000030, 0x00060041,
    0x00000026, 0x0000005d, 0x0000003a, 0x00000015, 0x0000000f, 0x0003003e, 0x0000005d, 0x0000005c,
    0x000200f9, 0x00000052, 0x000200f8, 0x00000052, 0x000200f9, 0x00000046, 0x000200f8, 0x00000046,
    0x000200f9, 0x00000036, 0x000200f8, 0x00000036, 0x000200f9, 0x00000060, 0x000200f8, 0x00000060,
    0x000100fd, 0x00010038,
];

pub const CUDA_GPU_KERNEL_HEADER: &str = r#"// Generated by Mora GPU Backend (CUDA C++)
#include <cuda_runtime.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

__global__ void mora_cuda_matmul_fused_kernel(
    const float *A,
    const float *B,
    const float *Bias,
    float *C,
    uint32_t M,
    uint32_t K,
    uint32_t N,
    uint32_t bias_len,
    uint32_t act
) {
    __shared__ float tileA[16][16];
    __shared__ float tileB[16][16];

    uint32_t row = blockIdx.y * 16u + threadIdx.y;
    uint32_t col = blockIdx.x * 16u + threadIdx.x;
    uint32_t lx = threadIdx.x;
    uint32_t ly = threadIdx.y;

    float acc = 0.0f;
    uint32_t num_tiles = (K + 15u) / 16u;
    for (uint32_t t = 0u; t < num_tiles; ++t) {
        uint32_t a_col = t * 16u + lx;
        uint32_t b_row = t * 16u + ly;
        tileA[ly][lx] = (row < M && a_col < K) ? A[row * K + a_col] : 0.0f;
        tileB[ly][lx] = (b_row < K && col < N) ? B[b_row * N + col] : 0.0f;
        __syncthreads();
        for (uint32_t k = 0u; k < 16u; ++k) {
            acc += tileA[ly][k] * tileB[k][lx];
        }
        __syncthreads();
    }

    if (row < M && col < N) {
        if (bias_len == 1u) {
            acc += Bias[0];
        } else if (bias_len > 1u) {
            acc += Bias[col];
        }
        if (act == 1u) {
            acc = acc > 0.0f ? acc : 0.0f;
        } else if (act == 2u) {
            float xc = -acc;
            if (xc < -88.0f) xc = -88.0f;
            if (xc > 88.0f) xc = 88.0f;
            acc = acc / (1.0f + expf(xc));
        } else if (act == 3u) {
            float xc = acc;
            if (xc < -20.0f) xc = -20.0f;
            if (xc > 20.0f) xc = 20.0f;
            acc = tanhf(xc);
        } else if (act == 4u) {
            float xc = -acc;
            if (xc < -88.0f) xc = -88.0f;
            if (xc > 88.0f) xc = 88.0f;
            acc = 1.0f / (1.0f + expf(xc));
        }
        C[row * N + col] = acc;
    }
}

__global__ void mora_cuda_elem_bin_kernel(
    const float *A,
    const float *B,
    float *C,
    uint32_t len,
    uint32_t op
) {
    uint32_t i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= len) return;
    float a = A[i];
    float b = B[i];
    if (op == 0u) C[i] = a + b;
    else if (op == 1u) C[i] = a - b;
    else if (op == 2u) C[i] = a * b;
    else C[i] = a / b;
}
"#;

pub const METAL_GPU_KERNEL_SOURCE: &str = r#"// Generated by Mora GPU Backend (Metal Shading Language)
#include <metal_stdlib>
using namespace metal;

struct MoraMatmulParams {
    uint M;
    uint K;
    uint N;
    uint bias_len;
    uint act;
};

struct MoraElemParams {
    uint len;
    uint op;
};

kernel void mora_metal_matmul_fused(
    device const float *A [[buffer(0)]],
    device const float *B [[buffer(1)]],
    device const float *Bias [[buffer(2)]],
    device float *C [[buffer(3)]],
    constant MoraMatmulParams &pc [[buffer(4)]],
    uint2 gid [[thread_position_in_grid]],
    uint2 lid [[thread_position_in_threadgroup]]
) {
    threadgroup float tileA[16][16];
    threadgroup float tileB[16][16];

    uint row = gid.y;
    uint col = gid.x;
    uint lx = lid.x;
    uint ly = lid.y;

    float acc = 0.0f;
    uint num_tiles = (pc.K + 15u) / 16u;
    for (uint t = 0u; t < num_tiles; ++t) {
        uint a_col = t * 16u + lx;
        uint b_row = t * 16u + ly;
        tileA[ly][lx] = (row < pc.M && a_col < pc.K) ? A[row * pc.K + a_col] : 0.0f;
        tileB[ly][lx] = (b_row < pc.K && col < pc.N) ? B[b_row * pc.N + col] : 0.0f;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        for (uint k = 0u; k < 16u; ++k) {
            acc += tileA[ly][k] * tileB[k][lx];
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }

    if (row < pc.M && col < pc.N) {
        if (pc.bias_len == 1u) {
            acc += Bias[0];
        } else if (pc.bias_len > 1u) {
            acc += Bias[col];
        }
        if (pc.act == 1u) {
            acc = max(acc, 0.0f);
        } else if (pc.act == 2u) {
            float xc = clamp(-acc, -88.0f, 88.0f);
            acc = acc / (1.0f + exp(xc));
        } else if (pc.act == 3u) {
            float xc = clamp(acc, -20.0f, 20.0f);
            acc = tanh(xc);
        } else if (pc.act == 4u) {
            float xc = clamp(-acc, -88.0f, 88.0f);
            acc = 1.0f / (1.0f + exp(xc));
        }
        C[row * pc.N + col] = acc;
    }
}

kernel void mora_metal_elem_bin(
    device const float *A [[buffer(0)]],
    device const float *B [[buffer(1)]],
    device float *C [[buffer(3)]],
    constant MoraElemParams &pc [[buffer(4)]],
    uint i [[thread_position_in_grid]]
) {
    if (i >= pc.len) return;
    float a = A[i];
    float b = B[i];
    if (pc.op == 0u) C[i] = a + b;
    else if (pc.op == 1u) C[i] = a - b;
    else if (pc.op == 2u) C[i] = a * b;
    else C[i] = a / b;
}
"#;

pub fn emit_gpu_kernels(program: &IrProgram, target: GpuTarget) -> String {
    let mut summary = String::from("// Mora IR GPU Offload Summary\n");
    for func in &program.functions {
        let mut fused = 0usize;
        let mut mm = 0usize;
        let mut elem = 0usize;
        for instr in &func.instrs {
            match instr {
                IrInstr::GpuMatmulFused { .. } => fused += 1,
                IrInstr::Binary {
                    op: BinaryOp::MatMul,
                    lhs_ty: IrType::Tensor { rank: 2 },
                    rhs_ty: IrType::Tensor { rank: 2 },
                    out_ty: IrType::Tensor { rank: 2 },
                    ..
                } => mm += 1,
                IrInstr::Binary {
                    op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                    lhs_ty: IrType::Tensor { .. },
                    rhs_ty: IrType::Tensor { .. },
                    out_ty: IrType::Tensor { .. },
                    ..
                } => elem += 1,
                _ => {}
            }
        }
        if fused + mm + elem > 0 {
            summary.push_str(&format!(
                "//   fn {}: fused_matmul={}, standalone_matmul={}, elemwise={}\n",
                func.name, fused, mm, elem
            ));
        }
    }
    summary.push('\n');

    match target {
        GpuTarget::Cuda => format!(
            "{}{}\n{}",
            summary,
            CUDA_GPU_KERNEL_HEADER,
            CUDA_HOST_LAUNCH_STUB
        ),
        GpuTarget::Metal => format!("{}{}", summary, METAL_GPU_KERNEL_SOURCE),
        GpuTarget::Vulkan | GpuTarget::Auto | GpuTarget::None => format!(
            "{}// --- Compute Shader 1: matmul_fused.comp ---\n{}\n// --- Compute Shader 2: elem_bin.comp ---\n{}",
            summary, GLSL_MATMUL_FUSED_SHADER, GLSL_ELEM_BIN_SHADER
        ),
    }
}

const CUDA_HOST_LAUNCH_STUB: &str = r#"extern "C" void mora_cuda_launch_matmul_fused(
    const float *d_a,
    const float *d_b,
    const float *d_bias,
    float *d_c,
    uint32_t M,
    uint32_t K,
    uint32_t N,
    uint32_t bias_len,
    uint32_t act
) {
    dim3 block(16, 16, 1);
    dim3 grid((N + 15u) / 16u, (M + 15u) / 16u, 1);
    mora_cuda_matmul_fused_kernel<<<grid, block>>>(d_a, d_b, d_bias, d_c, M, K, N, bias_len, act);
}

extern "C" void mora_cuda_launch_elem_bin(
    const float *d_a,
    const float *d_b,
    float *d_c,
    uint32_t len,
    uint32_t op
) {
    dim3 block(256, 1, 1);
    dim3 grid((len + 255u) / 256u, 1, 1);
    mora_cuda_elem_bin_kernel<<<grid, block>>>(d_a, d_b, d_c, len, op);
}
"#;

fn format_spirv_c_array(name: &str, words: &[u32]) -> String {
    let mut out = format!("static const uint32_t {}[{}] = {{\n", name, words.len());
    for chunk in words.chunks(8) {
        out.push_str("    ");
        for (idx, w) in chunk.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("0x{:08x}u", w));
        }
        out.push_str(",\n");
    }
    out.push_str("};\n");
    out
}

pub fn emit_c99_vulkan_runtime() -> String {
    let mut out = String::with_capacity(16384);
    out.push_str(&format_spirv_c_array(
        "mora_spv_matmul_fused",
        SPIRV_MATMUL_FUSED,
    ));
    out.push('\n');
    out.push_str(&format_spirv_c_array("mora_spv_elem_bin", SPIRV_ELEM_BIN));
    out.push('\n');
    out.push_str(C99_VULKAN_RUNTIME_BODY);
    out
}

const C99_VULKAN_RUNTIME_BODY: &str = r#"#if !defined(_WIN32)
#include <dlfcn.h>
#endif

static MoraTensor mora_tensor_relu(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_silu(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_tanh(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_sigmoid(MoraArena *a, MoraTensor src);
static MoraTensor mora_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op);
static MoraTensor mora_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs);

#if !defined(_WIN32)
typedef uint32_t VkBool32;
typedef uint32_t VkFlags;
typedef uint64_t VkDeviceSize;
typedef int32_t VkResult;

typedef struct VkInstance_T *VkInstance;
typedef struct VkPhysicalDevice_T *VkPhysicalDevice;
typedef struct VkDevice_T *VkDevice;
typedef struct VkQueue_T *VkQueue;
typedef struct VkCommandBuffer_T *VkCommandBuffer;

typedef uint64_t VkDeviceMemory;
typedef uint64_t VkBuffer;
typedef uint64_t VkShaderModule;
typedef uint64_t VkPipelineLayout;
typedef uint64_t VkPipeline;
typedef uint64_t VkDescriptorSetLayout;
typedef uint64_t VkDescriptorPool;
typedef uint64_t VkDescriptorSet;
typedef uint64_t VkCommandPool;
typedef uint64_t VkFence;

typedef void (*PFN_vkVoidFunction)(void);

typedef struct {
    uint32_t sType;
    const void *pNext;
    const char *pApplicationName;
    uint32_t applicationVersion;
    const char *pEngineName;
    uint32_t engineVersion;
    uint32_t apiVersion;
} MoraVkApplicationInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    const MoraVkApplicationInfo *pApplicationInfo;
    uint32_t enabledLayerCount;
    const char * const *ppEnabledLayerNames;
    uint32_t enabledExtensionCount;
    const char * const *ppEnabledExtensionNames;
} MoraVkInstanceCreateInfo;

typedef struct {
    uint32_t queueFlags;
    uint32_t queueCount;
    uint32_t timestampValidBits;
    uint32_t minImageTransferGranularity[3];
} MoraVkQueueFamilyProperties;

typedef struct {
    uint32_t apiVersion;
    uint32_t driverVersion;
    uint32_t vendorID;
    uint32_t deviceID;
    uint32_t deviceType;
    char deviceName[256];
    uint8_t pipelineCacheUUID[16];
    uint8_t limits_and_sparse[2048];
} MoraVkPhysicalDeviceProperties;

typedef struct {
    VkFlags propertyFlags;
    uint32_t heapIndex;
} MoraVkMemoryType;

typedef struct {
    VkDeviceSize size;
    VkFlags flags;
} MoraVkMemoryHeap;

typedef struct {
    uint32_t memoryTypeCount;
    MoraVkMemoryType memoryTypes[32];
    uint32_t memoryHeapCount;
    MoraVkMemoryHeap memoryHeaps[16];
} MoraVkPhysicalDeviceMemoryProperties;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    uint32_t queueFamilyIndex;
    uint32_t queueCount;
    const float *pQueuePriorities;
} MoraVkDeviceQueueCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    uint32_t queueCreateInfoCount;
    const MoraVkDeviceQueueCreateInfo *pQueueCreateInfos;
    uint32_t enabledLayerCount;
    const char * const *ppEnabledLayerNames;
    uint32_t enabledExtensionCount;
    const char * const *ppEnabledExtensionNames;
    const void *pEnabledFeatures;
} MoraVkDeviceCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    VkDeviceSize size;
    VkFlags usage;
    uint32_t sharingMode;
    uint32_t queueFamilyIndexCount;
    const uint32_t *pQueueFamilyIndices;
} MoraVkBufferCreateInfo;

typedef struct {
    VkDeviceSize size;
    VkDeviceSize alignment;
    uint32_t memoryTypeBits;
} MoraVkMemoryRequirements;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDeviceSize allocationSize;
    uint32_t memoryTypeIndex;
} MoraVkMemoryAllocateInfo;

typedef struct {
    uint32_t binding;
    uint32_t descriptorType;
    uint32_t descriptorCount;
    VkFlags stageFlags;
    const void *pImmutableSamplers;
} MoraVkDescriptorSetLayoutBinding;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    uint32_t bindingCount;
    const MoraVkDescriptorSetLayoutBinding *pBindings;
} MoraVkDescriptorSetLayoutCreateInfo;

typedef struct {
    VkFlags stageFlags;
    uint32_t offset;
    uint32_t size;
} MoraVkPushConstantRange;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    uint32_t setLayoutCount;
    const VkDescriptorSetLayout *pSetLayouts;
    uint32_t pushConstantRangeCount;
    const MoraVkPushConstantRange *pPushConstantRanges;
} MoraVkPipelineLayoutCreateInfo;

typedef struct {
    uint32_t type;
    uint32_t descriptorCount;
} MoraVkDescriptorPoolSize;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    uint32_t maxSets;
    uint32_t poolSizeCount;
    const MoraVkDescriptorPoolSize *pPoolSizes;
} MoraVkDescriptorPoolCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDescriptorPool descriptorPool;
    uint32_t descriptorSetCount;
    const VkDescriptorSetLayout *pSetLayouts;
} MoraVkDescriptorSetAllocateInfo;

typedef struct {
    VkBuffer buffer;
    VkDeviceSize offset;
    VkDeviceSize range;
} MoraVkDescriptorBufferInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDescriptorSet dstSet;
    uint32_t dstBinding;
    uint32_t dstArrayElement;
    uint32_t descriptorCount;
    uint32_t descriptorType;
    const void *pImageInfo;
    const MoraVkDescriptorBufferInfo *pBufferInfo;
    const void *pTexelBufferView;
} MoraVkWriteDescriptorSet;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    size_t codeSize;
    const uint32_t *pCode;
} MoraVkShaderModuleCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    VkFlags stage;
    VkShaderModule module;
    const char *pName;
    const void *pSpecializationInfo;
} MoraVkPipelineShaderStageCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    MoraVkPipelineShaderStageCreateInfo stage;
    VkPipelineLayout layout;
    VkPipeline basePipelineHandle;
    int32_t basePipelineIndex;
} MoraVkComputePipelineCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    uint32_t queueFamilyIndex;
} MoraVkCommandPoolCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkCommandPool commandPool;
    uint32_t level;
    uint32_t commandBufferCount;
} MoraVkCommandBufferAllocateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
    const void *pInheritanceInfo;
} MoraVkCommandBufferBeginInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    uint32_t waitSemaphoreCount;
    const uint64_t *pWaitSemaphores;
    const VkFlags *pWaitDstStageMask;
    uint32_t commandBufferCount;
    const VkCommandBuffer *pCommandBuffers;
    uint32_t signalSemaphoreCount;
    const uint64_t *pSignalSemaphores;
} MoraVkSubmitInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags flags;
} MoraVkFenceCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFlags srcAccessMask;
    VkFlags dstAccessMask;
} MoraVkMemoryBarrier;

typedef PFN_vkVoidFunction (*PFN_vkGetInstanceProcAddr)(VkInstance, const char *);
typedef VkResult (*PFN_vkCreateInstance)(const MoraVkInstanceCreateInfo *, const void *, VkInstance *);
typedef void (*PFN_vkDestroyInstance)(VkInstance, const void *);
typedef VkResult (*PFN_vkEnumeratePhysicalDevices)(VkInstance, uint32_t *, VkPhysicalDevice *);
typedef void (*PFN_vkGetPhysicalDeviceProperties)(VkPhysicalDevice, MoraVkPhysicalDeviceProperties *);
typedef void (*PFN_vkGetPhysicalDeviceQueueFamilyProperties)(VkPhysicalDevice, uint32_t *, MoraVkQueueFamilyProperties *);
typedef void (*PFN_vkGetPhysicalDeviceMemoryProperties)(VkPhysicalDevice, MoraVkPhysicalDeviceMemoryProperties *);
typedef VkResult (*PFN_vkCreateDevice)(VkPhysicalDevice, const MoraVkDeviceCreateInfo *, const void *, VkDevice *);
typedef void (*PFN_vkDestroyDevice)(VkDevice, const void *);
typedef PFN_vkVoidFunction (*PFN_vkGetDeviceProcAddr)(VkDevice, const char *);
typedef void (*PFN_vkGetDeviceQueue)(VkDevice, uint32_t, uint32_t, VkQueue *);
typedef VkResult (*PFN_vkCreateBuffer)(VkDevice, const MoraVkBufferCreateInfo *, const void *, VkBuffer *);
typedef void (*PFN_vkDestroyBuffer)(VkDevice, VkBuffer, const void *);
typedef void (*PFN_vkGetBufferMemoryRequirements)(VkDevice, VkBuffer, MoraVkMemoryRequirements *);
typedef VkResult (*PFN_vkAllocateMemory)(VkDevice, const MoraVkMemoryAllocateInfo *, const void *, VkDeviceMemory *);
typedef void (*PFN_vkFreeMemory)(VkDevice, VkDeviceMemory, const void *);
typedef VkResult (*PFN_vkBindBufferMemory)(VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize);
typedef VkResult (*PFN_vkMapMemory)(VkDevice, VkDeviceMemory, VkDeviceSize, VkDeviceSize, VkFlags, void **);
typedef void (*PFN_vkUnmapMemory)(VkDevice, VkDeviceMemory);
typedef VkResult (*PFN_vkCreateDescriptorSetLayout)(VkDevice, const MoraVkDescriptorSetLayoutCreateInfo *, const void *, VkDescriptorSetLayout *);
typedef void (*PFN_vkDestroyDescriptorSetLayout)(VkDevice, VkDescriptorSetLayout, const void *);
typedef VkResult (*PFN_vkCreatePipelineLayout)(VkDevice, const MoraVkPipelineLayoutCreateInfo *, const void *, VkPipelineLayout *);
typedef void (*PFN_vkDestroyPipelineLayout)(VkDevice, VkPipelineLayout, const void *);
typedef VkResult (*PFN_vkCreateDescriptorPool)(VkDevice, const MoraVkDescriptorPoolCreateInfo *, const void *, VkDescriptorPool *);
typedef void (*PFN_vkDestroyDescriptorPool)(VkDevice, VkDescriptorPool, const void *);
typedef VkResult (*PFN_vkAllocateDescriptorSets)(VkDevice, const MoraVkDescriptorSetAllocateInfo *, VkDescriptorSet *);
typedef void (*PFN_vkUpdateDescriptorSets)(VkDevice, uint32_t, const MoraVkWriteDescriptorSet *, uint32_t, const void *);
typedef VkResult (*PFN_vkCreateShaderModule)(VkDevice, const MoraVkShaderModuleCreateInfo *, const void *, VkShaderModule *);
typedef void (*PFN_vkDestroyShaderModule)(VkDevice, VkShaderModule, const void *);
typedef VkResult (*PFN_vkCreateComputePipelines)(VkDevice, uint64_t, uint32_t, const MoraVkComputePipelineCreateInfo *, const void *, VkPipeline *);
typedef void (*PFN_vkDestroyPipeline)(VkDevice, VkPipeline, const void *);
typedef VkResult (*PFN_vkCreateCommandPool)(VkDevice, const MoraVkCommandPoolCreateInfo *, const void *, VkCommandPool *);
typedef void (*PFN_vkDestroyCommandPool)(VkDevice, VkCommandPool, const void *);
typedef VkResult (*PFN_vkAllocateCommandBuffers)(VkDevice, const MoraVkCommandBufferAllocateInfo *, VkCommandBuffer *);
typedef VkResult (*PFN_vkResetCommandBuffer)(VkCommandBuffer, VkFlags);
typedef VkResult (*PFN_vkBeginCommandBuffer)(VkCommandBuffer, const MoraVkCommandBufferBeginInfo *);
typedef VkResult (*PFN_vkEndCommandBuffer)(VkCommandBuffer);
typedef void (*PFN_vkCmdBindPipeline)(VkCommandBuffer, uint32_t, VkPipeline);
typedef void (*PFN_vkCmdBindDescriptorSets)(VkCommandBuffer, uint32_t, VkPipelineLayout, uint32_t, uint32_t, const VkDescriptorSet *, uint32_t, const uint32_t *);
typedef void (*PFN_vkCmdPushConstants)(VkCommandBuffer, VkPipelineLayout, VkFlags, uint32_t, uint32_t, const void *);
typedef void (*PFN_vkCmdDispatch)(VkCommandBuffer, uint32_t, uint32_t, uint32_t);
typedef void (*PFN_vkCmdPipelineBarrier)(VkCommandBuffer, VkFlags, VkFlags, VkFlags, uint32_t, const MoraVkMemoryBarrier *, uint32_t, const void *, uint32_t, const void *);
typedef VkResult (*PFN_vkCreateFence)(VkDevice, const MoraVkFenceCreateInfo *, const void *, VkFence *);
typedef void (*PFN_vkDestroyFence)(VkDevice, VkFence, const void *);
typedef VkResult (*PFN_vkResetFences)(VkDevice, uint32_t, const VkFence *);
typedef VkResult (*PFN_vkWaitForFences)(VkDevice, uint32_t, const VkFence *, VkBool32, uint64_t);
typedef VkResult (*PFN_vkQueueSubmit)(VkQueue, uint32_t, const MoraVkSubmitInfo *, VkFence);

typedef struct {
    VkBuffer buf;
    VkDeviceMemory mem;
    void *mapped;
    size_t cap;
} MoraVkBuf;

typedef struct {
    pthread_mutex_t mu;
    bool inited;
    bool available;
    bool trace;
    bool cleanup_done;
    bool atexit_registered;
    uint64_t min_matmul_ops;
    uint64_t min_elem_ops;
    uint64_t matmul_dispatches;
    uint64_t elem_dispatches;
    uint64_t cpu_fallbacks;
    char device_name[256];
    void *lib;
    VkInstance instance;
    VkPhysicalDevice phys;
    VkDevice device;
    VkQueue queue;
    uint32_t queue_family;
    uint32_t mem_type;
    VkDescriptorSetLayout dsl;
    VkPipelineLayout pipe_layout;
    VkDescriptorPool desc_pool;
    VkDescriptorSet desc_set;
    VkShaderModule sm_matmul;
    VkShaderModule sm_elem;
    VkPipeline pipe_matmul;
    VkPipeline pipe_elem;
    VkCommandPool cmd_pool;
    VkCommandBuffer cmd;
    VkFence fence;
    MoraVkBuf bufs[4];
    bool desc_dirty;

    PFN_vkGetInstanceProcAddr vkGetInstanceProcAddr;
    PFN_vkDestroyInstance vkDestroyInstance;
    PFN_vkDestroyDevice vkDestroyDevice;
    PFN_vkGetDeviceQueue vkGetDeviceQueue;
    PFN_vkCreateBuffer vkCreateBuffer;
    PFN_vkDestroyBuffer vkDestroyBuffer;
    PFN_vkGetBufferMemoryRequirements vkGetBufferMemoryRequirements;
    PFN_vkAllocateMemory vkAllocateMemory;
    PFN_vkFreeMemory vkFreeMemory;
    PFN_vkBindBufferMemory vkBindBufferMemory;
    PFN_vkMapMemory vkMapMemory;
    PFN_vkUnmapMemory vkUnmapMemory;
    PFN_vkCreateDescriptorSetLayout vkCreateDescriptorSetLayout;
    PFN_vkDestroyDescriptorSetLayout vkDestroyDescriptorSetLayout;
    PFN_vkCreatePipelineLayout vkCreatePipelineLayout;
    PFN_vkDestroyPipelineLayout vkDestroyPipelineLayout;
    PFN_vkCreateDescriptorPool vkCreateDescriptorPool;
    PFN_vkDestroyDescriptorPool vkDestroyDescriptorPool;
    PFN_vkAllocateDescriptorSets vkAllocateDescriptorSets;
    PFN_vkUpdateDescriptorSets vkUpdateDescriptorSets;
    PFN_vkCreateShaderModule vkCreateShaderModule;
    PFN_vkDestroyShaderModule vkDestroyShaderModule;
    PFN_vkCreateComputePipelines vkCreateComputePipelines;
    PFN_vkDestroyPipeline vkDestroyPipeline;
    PFN_vkCreateCommandPool vkCreateCommandPool;
    PFN_vkDestroyCommandPool vkDestroyCommandPool;
    PFN_vkAllocateCommandBuffers vkAllocateCommandBuffers;
    PFN_vkResetCommandBuffer vkResetCommandBuffer;
    PFN_vkBeginCommandBuffer vkBeginCommandBuffer;
    PFN_vkEndCommandBuffer vkEndCommandBuffer;
    PFN_vkCmdBindPipeline vkCmdBindPipeline;
    PFN_vkCmdBindDescriptorSets vkCmdBindDescriptorSets;
    PFN_vkCmdPushConstants vkCmdPushConstants;
    PFN_vkCmdDispatch vkCmdDispatch;
    PFN_vkCmdPipelineBarrier vkCmdPipelineBarrier;
    PFN_vkCreateFence vkCreateFence;
    PFN_vkDestroyFence vkDestroyFence;
    PFN_vkResetFences vkResetFences;
    PFN_vkWaitForFences vkWaitForFences;
    PFN_vkQueueSubmit vkQueueSubmit;
} MoraGpuCtx;

static MoraGpuCtx g_mora_gpu = {
    .mu = PTHREAD_MUTEX_INITIALIZER,
    .inited = false,
    .available = false,
    .trace = false,
    .cleanup_done = false,
    .atexit_registered = false,
    .min_matmul_ops = 131072ULL,
    .min_elem_ops = 65536ULL,
};

static uint64_t mora_gpu_parse_env_u64(const char *name, uint64_t def_val) {
    const char *v = getenv(name);
    if (!v || !v[0]) return def_val;
    char *end = NULL;
    unsigned long long parsed = strtoull(v, &end, 10);
    if (end == v || parsed == 0ULL) return def_val;
    return (uint64_t)parsed;
}

static void mora_gpu_free_buf(MoraGpuCtx *ctx, MoraVkBuf *b) {
    if (!ctx->device) return;
    if (b->mapped && ctx->vkUnmapMemory && b->mem) {
        ctx->vkUnmapMemory(ctx->device, b->mem);
        b->mapped = NULL;
    }
    if (b->buf && ctx->vkDestroyBuffer) {
        ctx->vkDestroyBuffer(ctx->device, b->buf, NULL);
        b->buf = 0;
    }
    if (b->mem && ctx->vkFreeMemory) {
        ctx->vkFreeMemory(ctx->device, b->mem, NULL);
        b->mem = 0;
    }
    b->cap = 0;
}

static void mora_gpu_destroy_locked(void) {
    MoraGpuCtx *ctx = &g_mora_gpu;
    if (ctx->cleanup_done) return;
    ctx->cleanup_done = true;

    if (ctx->trace && ctx->inited) {
        fprintf(
            stderr,
            "[mora-gpu] summary backend=vulkan available=%d device=\"%s\" matmul_dispatches=%llu elem_dispatches=%llu cpu_fallbacks=%llu\n",
            ctx->available ? 1 : 0,
            ctx->device_name[0] ? ctx->device_name : "none",
            (unsigned long long)ctx->matmul_dispatches,
            (unsigned long long)ctx->elem_dispatches,
            (unsigned long long)ctx->cpu_fallbacks
        );
    }

    if (ctx->device) {
        for (int i = 0; i < 4; i++) {
            mora_gpu_free_buf(ctx, &ctx->bufs[i]);
        }
        if (ctx->fence && ctx->vkDestroyFence) ctx->vkDestroyFence(ctx->device, ctx->fence, NULL);
        if (ctx->cmd_pool && ctx->vkDestroyCommandPool) ctx->vkDestroyCommandPool(ctx->device, ctx->cmd_pool, NULL);
        if (ctx->pipe_matmul && ctx->vkDestroyPipeline) ctx->vkDestroyPipeline(ctx->device, ctx->pipe_matmul, NULL);
        if (ctx->pipe_elem && ctx->vkDestroyPipeline) ctx->vkDestroyPipeline(ctx->device, ctx->pipe_elem, NULL);
        if (ctx->sm_matmul && ctx->vkDestroyShaderModule) ctx->vkDestroyShaderModule(ctx->device, ctx->sm_matmul, NULL);
        if (ctx->sm_elem && ctx->vkDestroyShaderModule) ctx->vkDestroyShaderModule(ctx->device, ctx->sm_elem, NULL);
        if (ctx->desc_pool && ctx->vkDestroyDescriptorPool) ctx->vkDestroyDescriptorPool(ctx->device, ctx->desc_pool, NULL);
        if (ctx->pipe_layout && ctx->vkDestroyPipelineLayout) ctx->vkDestroyPipelineLayout(ctx->device, ctx->pipe_layout, NULL);
        if (ctx->dsl && ctx->vkDestroyDescriptorSetLayout) ctx->vkDestroyDescriptorSetLayout(ctx->device, ctx->dsl, NULL);
        if (ctx->vkDestroyDevice) ctx->vkDestroyDevice(ctx->device, NULL);
        ctx->device = NULL;
    }
    if (ctx->instance && ctx->vkDestroyInstance) {
        ctx->vkDestroyInstance(ctx->instance, NULL);
        ctx->instance = NULL;
    }
    if (ctx->lib) {
        dlclose(ctx->lib);
        ctx->lib = NULL;
    }
    ctx->available = false;
}

static void mora_gpu_free(void) {
    pthread_mutex_lock(&g_mora_gpu.mu);
    mora_gpu_destroy_locked();
    pthread_mutex_unlock(&g_mora_gpu.mu);
}

static bool mora_gpu_ensure_buf(MoraGpuCtx *ctx, int idx, size_t min_bytes) {
    MoraVkBuf *b = &ctx->bufs[idx];
    if (min_bytes < 4096u) min_bytes = 4096u;
    if (b->cap >= min_bytes && b->buf && b->mapped) return true;

    size_t new_cap = b->cap == 0 ? 4096u : b->cap;
    while (new_cap < min_bytes) {
        if (new_cap > ((size_t)-1) / 2u) { new_cap = min_bytes; break; }
        new_cap *= 2u;
    }
    mora_gpu_free_buf(ctx, b);

    MoraVkBufferCreateInfo bci = {0};
    bci.sType = 12u;
    bci.size = (VkDeviceSize)new_cap;
    bci.usage = 0x00000020u;
    bci.sharingMode = 0u;
    if (ctx->vkCreateBuffer(ctx->device, &bci, NULL, &b->buf) != 0) return false;

    MoraVkMemoryRequirements req = {0};
    ctx->vkGetBufferMemoryRequirements(ctx->device, b->buf, &req);

    MoraVkPhysicalDeviceMemoryProperties mp_props = {0};
    /* Re-use already chosen mem_type if compatible, else pick matching HOST_VISIBLE|HOST_COHERENT */
    uint32_t mtype = ctx->mem_type;
    if ((req.memoryTypeBits & (1u << mtype)) == 0u) {
        PFN_vkGetPhysicalDeviceMemoryProperties get_mp =
            (PFN_vkGetPhysicalDeviceMemoryProperties)ctx->vkGetInstanceProcAddr(
                ctx->instance, "vkGetPhysicalDeviceMemoryProperties");
        if (!get_mp) { mora_gpu_free_buf(ctx, b); return false; }
        get_mp(ctx->phys, &mp_props);
        bool found = false;
        for (uint32_t t = 0; t < mp_props.memoryTypeCount; t++) {
            if ((req.memoryTypeBits & (1u << t)) &&
                (mp_props.memoryTypes[t].propertyFlags & 0x06u) == 0x06u) {
                mtype = t;
                found = true;
                break;
            }
        }
        if (!found) { mora_gpu_free_buf(ctx, b); return false; }
    }

    MoraVkMemoryAllocateInfo mai = {0};
    mai.sType = 5u;
    mai.allocationSize = req.size;
    mai.memoryTypeIndex = mtype;
    if (ctx->vkAllocateMemory(ctx->device, &mai, NULL, &b->mem) != 0) {
        mora_gpu_free_buf(ctx, b);
        return false;
    }
    if (ctx->vkBindBufferMemory(ctx->device, b->buf, b->mem, 0) != 0) {
        mora_gpu_free_buf(ctx, b);
        return false;
    }
    if (ctx->vkMapMemory(ctx->device, b->mem, 0, req.size, 0, &b->mapped) != 0) {
        mora_gpu_free_buf(ctx, b);
        return false;
    }
    b->cap = new_cap;
    ctx->desc_dirty = true;
    return true;
}

static void mora_gpu_sync_descriptors(MoraGpuCtx *ctx) {
    if (!ctx->desc_dirty) return;
    MoraVkDescriptorBufferInfo infos[4];
    MoraVkWriteDescriptorSet writes[4];
    for (uint32_t i = 0; i < 4; i++) {
        infos[i].buffer = ctx->bufs[i].buf;
        infos[i].offset = 0;
        infos[i].range = (~0ULL);
        memset(&writes[i], 0, sizeof(writes[i]));
        writes[i].sType = 35u;
        writes[i].dstSet = ctx->desc_set;
        writes[i].dstBinding = i;
        writes[i].descriptorCount = 1u;
        writes[i].descriptorType = 7u;
        writes[i].pBufferInfo = &infos[i];
    }
    ctx->vkUpdateDescriptorSets(ctx->device, 4u, writes, 0u, NULL);
    ctx->desc_dirty = false;
}

static bool mora_gpu_init_locked(void) {
    MoraGpuCtx *ctx = &g_mora_gpu;
    if (ctx->inited) return ctx->available;
    ctx->inited = true;

    const char *tr = getenv("MORA_GPU_TRACE");
    ctx->trace = (tr && tr[0] && tr[0] != '0');
    ctx->min_matmul_ops = mora_gpu_parse_env_u64("MORA_GPU_MIN_OPS", 131072ULL);
    ctx->min_elem_ops = mora_gpu_parse_env_u64("MORA_GPU_MIN_OPS", 65536ULL);
    if (!ctx->atexit_registered) {
        atexit(mora_gpu_free);
        ctx->atexit_registered = true;
    }

    const char *env_gpu = getenv("MORA_GPU");
    if (env_gpu && strcmp(env_gpu, "0") == 0) {
        if (ctx->trace) {
            fprintf(stderr, "[mora-gpu] disabled via MORA_GPU=0 (using CPU fallback)\n");
        }
        return false;
    }

    const char *candidates[] = {
#if defined(__APPLE__)
        "libvulkan.1.dylib",
        "libMoltenVK.dylib",
        "libvulkan.dylib",
#else
        "libvulkan.so.1",
        "libvulkan.so",
#endif
        NULL
    };
    for (int i = 0; candidates[i]; i++) {
        ctx->lib = dlopen(candidates[i], RTLD_LAZY);
        if (ctx->lib) break;
    }
    if (!ctx->lib) {
        if (ctx->trace) {
            fprintf(stderr, "[mora-gpu] Vulkan loader not found; using CPU fallback\n");
        }
        return false;
    }

    ctx->vkGetInstanceProcAddr = (PFN_vkGetInstanceProcAddr)dlsym(ctx->lib, "vkGetInstanceProcAddr");
    if (!ctx->vkGetInstanceProcAddr) goto fail;

    PFN_vkCreateInstance create_inst =
        (PFN_vkCreateInstance)ctx->vkGetInstanceProcAddr(NULL, "vkCreateInstance");
    if (!create_inst) goto fail;

    MoraVkApplicationInfo app = {0};
    app.sType = 0u;
    app.pApplicationName = "mora";
    app.pEngineName = "mora-ir-vulkan";
    app.apiVersion = (1u << 22);

    MoraVkInstanceCreateInfo ici = {0};
    ici.sType = 1u;
    ici.pApplicationInfo = &app;
    if (create_inst(&ici, NULL, &ctx->instance) != 0) goto fail;

    ctx->vkDestroyInstance = (PFN_vkDestroyInstance)ctx->vkGetInstanceProcAddr(ctx->instance, "vkDestroyInstance");
    PFN_vkEnumeratePhysicalDevices enum_phys =
        (PFN_vkEnumeratePhysicalDevices)ctx->vkGetInstanceProcAddr(ctx->instance, "vkEnumeratePhysicalDevices");
    PFN_vkGetPhysicalDeviceProperties get_props =
        (PFN_vkGetPhysicalDeviceProperties)ctx->vkGetInstanceProcAddr(ctx->instance, "vkGetPhysicalDeviceProperties");
    PFN_vkGetPhysicalDeviceQueueFamilyProperties get_qf =
        (PFN_vkGetPhysicalDeviceQueueFamilyProperties)ctx->vkGetInstanceProcAddr(ctx->instance, "vkGetPhysicalDeviceQueueFamilyProperties");
    PFN_vkGetPhysicalDeviceMemoryProperties get_mp =
        (PFN_vkGetPhysicalDeviceMemoryProperties)ctx->vkGetInstanceProcAddr(ctx->instance, "vkGetPhysicalDeviceMemoryProperties");
    PFN_vkCreateDevice create_dev =
        (PFN_vkCreateDevice)ctx->vkGetInstanceProcAddr(ctx->instance, "vkCreateDevice");
    PFN_vkGetDeviceProcAddr get_dev_proc =
        (PFN_vkGetDeviceProcAddr)ctx->vkGetInstanceProcAddr(ctx->instance, "vkGetDeviceProcAddr");
    if (!enum_phys || !get_props || !get_qf || !get_mp || !create_dev || !get_dev_proc) goto fail;

    uint32_t dev_count = 0;
    if (enum_phys(ctx->instance, &dev_count, NULL) != 0 || dev_count == 0) goto fail;
    if (dev_count > 16u) dev_count = 16u;
    VkPhysicalDevice devs[16];
    if (enum_phys(ctx->instance, &dev_count, devs) != 0 || dev_count == 0) goto fail;

    int best_score = -1;
    uint32_t best_qf = 0;
    uint32_t best_mt = 0;
    VkPhysicalDevice best_phys = NULL;
    char best_name[256] = {0};

    for (uint32_t d = 0; d < dev_count; d++) {
        MoraVkPhysicalDeviceProperties props = {0};
        get_props(devs[d], &props);

        uint32_t qf_count = 0;
        get_qf(devs[d], &qf_count, NULL);
        if (qf_count == 0) continue;
        if (qf_count > 16u) qf_count = 16u;
        MoraVkQueueFamilyProperties qfs[16];
        get_qf(devs[d], &qf_count, qfs);
        int chosen_qf = -1;
        for (uint32_t q = 0; q < qf_count; q++) {
            if ((qfs[q].queueFlags & 0x02u) && qfs[q].queueCount > 0) {
                chosen_qf = (int)q;
                break;
            }
        }
        if (chosen_qf < 0) continue;

        MoraVkPhysicalDeviceMemoryProperties mp = {0};
        get_mp(devs[d], &mp);
        int chosen_mt = -1;
        for (uint32_t t = 0; t < mp.memoryTypeCount; t++) {
            if ((mp.memoryTypes[t].propertyFlags & 0x07u) == 0x07u) {
                chosen_mt = (int)t;
                break;
            }
        }
        if (chosen_mt < 0) {
            for (uint32_t t = 0; t < mp.memoryTypeCount; t++) {
                if ((mp.memoryTypes[t].propertyFlags & 0x06u) == 0x06u) {
                    chosen_mt = (int)t;
                    break;
                }
            }
        }
        if (chosen_mt < 0) continue;

        int score = 10;
        if (props.deviceType == 2u) score = 100;
        else if (props.deviceType == 1u) score = 80;
        else if (props.deviceType == 3u) score = 40;
        if (score > best_score) {
            best_score = score;
            best_phys = devs[d];
            best_qf = (uint32_t)chosen_qf;
            best_mt = (uint32_t)chosen_mt;
            memcpy(best_name, props.deviceName, sizeof(best_name));
            best_name[255] = '\0';
        }
    }

    if (!best_phys) goto fail;
    ctx->phys = best_phys;
    ctx->queue_family = best_qf;
    ctx->mem_type = best_mt;
    memcpy(ctx->device_name, best_name, sizeof(ctx->device_name));

    float q_prio = 1.0f;
    MoraVkDeviceQueueCreateInfo dqci = {0};
    dqci.sType = 2u;
    dqci.queueFamilyIndex = ctx->queue_family;
    dqci.queueCount = 1u;
    dqci.pQueuePriorities = &q_prio;

    MoraVkDeviceCreateInfo dci = {0};
    dci.sType = 3u;
    dci.queueCreateInfoCount = 1u;
    dci.pQueueCreateInfos = &dqci;
    if (create_dev(ctx->phys, &dci, NULL, &ctx->device) != 0) goto fail;

    ctx->vkDestroyDevice = (PFN_vkDestroyDevice)get_dev_proc(ctx->device, "vkDestroyDevice");
    ctx->vkGetDeviceQueue = (PFN_vkGetDeviceQueue)get_dev_proc(ctx->device, "vkGetDeviceQueue");
    ctx->vkCreateBuffer = (PFN_vkCreateBuffer)get_dev_proc(ctx->device, "vkCreateBuffer");
    ctx->vkDestroyBuffer = (PFN_vkDestroyBuffer)get_dev_proc(ctx->device, "vkDestroyBuffer");
    ctx->vkGetBufferMemoryRequirements = (PFN_vkGetBufferMemoryRequirements)get_dev_proc(ctx->device, "vkGetBufferMemoryRequirements");
    ctx->vkAllocateMemory = (PFN_vkAllocateMemory)get_dev_proc(ctx->device, "vkAllocateMemory");
    ctx->vkFreeMemory = (PFN_vkFreeMemory)get_dev_proc(ctx->device, "vkFreeMemory");
    ctx->vkBindBufferMemory = (PFN_vkBindBufferMemory)get_dev_proc(ctx->device, "vkBindBufferMemory");
    ctx->vkMapMemory = (PFN_vkMapMemory)get_dev_proc(ctx->device, "vkMapMemory");
    ctx->vkUnmapMemory = (PFN_vkUnmapMemory)get_dev_proc(ctx->device, "vkUnmapMemory");
    ctx->vkCreateDescriptorSetLayout = (PFN_vkCreateDescriptorSetLayout)get_dev_proc(ctx->device, "vkCreateDescriptorSetLayout");
    ctx->vkDestroyDescriptorSetLayout = (PFN_vkDestroyDescriptorSetLayout)get_dev_proc(ctx->device, "vkDestroyDescriptorSetLayout");
    ctx->vkCreatePipelineLayout = (PFN_vkCreatePipelineLayout)get_dev_proc(ctx->device, "vkCreatePipelineLayout");
    ctx->vkDestroyPipelineLayout = (PFN_vkDestroyPipelineLayout)get_dev_proc(ctx->device, "vkDestroyPipelineLayout");
    ctx->vkCreateDescriptorPool = (PFN_vkCreateDescriptorPool)get_dev_proc(ctx->device, "vkCreateDescriptorPool");
    ctx->vkDestroyDescriptorPool = (PFN_vkDestroyDescriptorPool)get_dev_proc(ctx->device, "vkDestroyDescriptorPool");
    ctx->vkAllocateDescriptorSets = (PFN_vkAllocateDescriptorSets)get_dev_proc(ctx->device, "vkAllocateDescriptorSets");
    ctx->vkUpdateDescriptorSets = (PFN_vkUpdateDescriptorSets)get_dev_proc(ctx->device, "vkUpdateDescriptorSets");
    ctx->vkCreateShaderModule = (PFN_vkCreateShaderModule)get_dev_proc(ctx->device, "vkCreateShaderModule");
    ctx->vkDestroyShaderModule = (PFN_vkDestroyShaderModule)get_dev_proc(ctx->device, "vkDestroyShaderModule");
    ctx->vkCreateComputePipelines = (PFN_vkCreateComputePipelines)get_dev_proc(ctx->device, "vkCreateComputePipelines");
    ctx->vkDestroyPipeline = (PFN_vkDestroyPipeline)get_dev_proc(ctx->device, "vkDestroyPipeline");
    ctx->vkCreateCommandPool = (PFN_vkCreateCommandPool)get_dev_proc(ctx->device, "vkCreateCommandPool");
    ctx->vkDestroyCommandPool = (PFN_vkDestroyCommandPool)get_dev_proc(ctx->device, "vkDestroyCommandPool");
    ctx->vkAllocateCommandBuffers = (PFN_vkAllocateCommandBuffers)get_dev_proc(ctx->device, "vkAllocateCommandBuffers");
    ctx->vkResetCommandBuffer = (PFN_vkResetCommandBuffer)get_dev_proc(ctx->device, "vkResetCommandBuffer");
    ctx->vkBeginCommandBuffer = (PFN_vkBeginCommandBuffer)get_dev_proc(ctx->device, "vkBeginCommandBuffer");
    ctx->vkEndCommandBuffer = (PFN_vkEndCommandBuffer)get_dev_proc(ctx->device, "vkEndCommandBuffer");
    ctx->vkCmdBindPipeline = (PFN_vkCmdBindPipeline)get_dev_proc(ctx->device, "vkCmdBindPipeline");
    ctx->vkCmdBindDescriptorSets = (PFN_vkCmdBindDescriptorSets)get_dev_proc(ctx->device, "vkCmdBindDescriptorSets");
    ctx->vkCmdPushConstants = (PFN_vkCmdPushConstants)get_dev_proc(ctx->device, "vkCmdPushConstants");
    ctx->vkCmdDispatch = (PFN_vkCmdDispatch)get_dev_proc(ctx->device, "vkCmdDispatch");
    ctx->vkCmdPipelineBarrier = (PFN_vkCmdPipelineBarrier)get_dev_proc(ctx->device, "vkCmdPipelineBarrier");
    ctx->vkCreateFence = (PFN_vkCreateFence)get_dev_proc(ctx->device, "vkCreateFence");
    ctx->vkDestroyFence = (PFN_vkDestroyFence)get_dev_proc(ctx->device, "vkDestroyFence");
    ctx->vkResetFences = (PFN_vkResetFences)get_dev_proc(ctx->device, "vkResetFences");
    ctx->vkWaitForFences = (PFN_vkWaitForFences)get_dev_proc(ctx->device, "vkWaitForFences");
    ctx->vkQueueSubmit = (PFN_vkQueueSubmit)get_dev_proc(ctx->device, "vkQueueSubmit");

    if (!ctx->vkGetDeviceQueue || !ctx->vkCreateBuffer || !ctx->vkCreateComputePipelines || !ctx->vkQueueSubmit) goto fail;
    ctx->vkGetDeviceQueue(ctx->device, ctx->queue_family, 0u, &ctx->queue);

    MoraVkDescriptorSetLayoutBinding bindings[4];
    for (uint32_t i = 0; i < 4; i++) {
        bindings[i].binding = i;
        bindings[i].descriptorType = 7u;
        bindings[i].descriptorCount = 1u;
        bindings[i].stageFlags = 0x00000020u;
        bindings[i].pImmutableSamplers = NULL;
    }
    MoraVkDescriptorSetLayoutCreateInfo dsl_ci = {0};
    dsl_ci.sType = 32u;
    dsl_ci.bindingCount = 4u;
    dsl_ci.pBindings = bindings;
    if (ctx->vkCreateDescriptorSetLayout(ctx->device, &dsl_ci, NULL, &ctx->dsl) != 0) goto fail;

    MoraVkPushConstantRange pcr = {0};
    pcr.stageFlags = 0x00000020u;
    pcr.offset = 0u;
    pcr.size = 20u;
    MoraVkPipelineLayoutCreateInfo pl_ci = {0};
    pl_ci.sType = 30u;
    pl_ci.setLayoutCount = 1u;
    pl_ci.pSetLayouts = &ctx->dsl;
    pl_ci.pushConstantRangeCount = 1u;
    pl_ci.pPushConstantRanges = &pcr;
    if (ctx->vkCreatePipelineLayout(ctx->device, &pl_ci, NULL, &ctx->pipe_layout) != 0) goto fail;

    MoraVkDescriptorPoolSize pool_sz = {0};
    pool_sz.type = 7u;
    pool_sz.descriptorCount = 4u;
    MoraVkDescriptorPoolCreateInfo dp_ci = {0};
    dp_ci.sType = 33u;
    dp_ci.maxSets = 1u;
    dp_ci.poolSizeCount = 1u;
    dp_ci.pPoolSizes = &pool_sz;
    if (ctx->vkCreateDescriptorPool(ctx->device, &dp_ci, NULL, &ctx->desc_pool) != 0) goto fail;

    MoraVkDescriptorSetAllocateInfo ds_ai = {0};
    ds_ai.sType = 34u;
    ds_ai.descriptorPool = ctx->desc_pool;
    ds_ai.descriptorSetCount = 1u;
    ds_ai.pSetLayouts = &ctx->dsl;
    if (ctx->vkAllocateDescriptorSets(ctx->device, &ds_ai, &ctx->desc_set) != 0) goto fail;

    MoraVkShaderModuleCreateInfo sm_ci1 = {0};
    sm_ci1.sType = 16u;
    sm_ci1.codeSize = sizeof(mora_spv_matmul_fused);
    sm_ci1.pCode = mora_spv_matmul_fused;
    if (ctx->vkCreateShaderModule(ctx->device, &sm_ci1, NULL, &ctx->sm_matmul) != 0) goto fail;

    MoraVkShaderModuleCreateInfo sm_ci2 = {0};
    sm_ci2.sType = 16u;
    sm_ci2.codeSize = sizeof(mora_spv_elem_bin);
    sm_ci2.pCode = mora_spv_elem_bin;
    if (ctx->vkCreateShaderModule(ctx->device, &sm_ci2, NULL, &ctx->sm_elem) != 0) goto fail;

    MoraVkComputePipelineCreateInfo cp_ci = {0};
    cp_ci.sType = 29u;
    cp_ci.stage.sType = 18u;
    cp_ci.stage.stage = 0x00000020u;
    cp_ci.stage.module = ctx->sm_matmul;
    cp_ci.stage.pName = "main";
    cp_ci.layout = ctx->pipe_layout;
    cp_ci.basePipelineIndex = -1;
    if (ctx->vkCreateComputePipelines(ctx->device, 0, 1u, &cp_ci, NULL, &ctx->pipe_matmul) != 0) goto fail;

    cp_ci.stage.module = ctx->sm_elem;
    if (ctx->vkCreateComputePipelines(ctx->device, 0, 1u, &cp_ci, NULL, &ctx->pipe_elem) != 0) goto fail;

    MoraVkCommandPoolCreateInfo cpl_ci = {0};
    cpl_ci.sType = 39u;
    cpl_ci.flags = 0x02u;
    cpl_ci.queueFamilyIndex = ctx->queue_family;
    if (ctx->vkCreateCommandPool(ctx->device, &cpl_ci, NULL, &ctx->cmd_pool) != 0) goto fail;

    MoraVkCommandBufferAllocateInfo cb_ai = {0};
    cb_ai.sType = 40u;
    cb_ai.commandPool = ctx->cmd_pool;
    cb_ai.level = 0u;
    cb_ai.commandBufferCount = 1u;
    if (ctx->vkAllocateCommandBuffers(ctx->device, &cb_ai, &ctx->cmd) != 0) goto fail;

    MoraVkFenceCreateInfo f_ci = {0};
    f_ci.sType = 8u;
    if (ctx->vkCreateFence(ctx->device, &f_ci, NULL, &ctx->fence) != 0) goto fail;

    for (int i = 0; i < 4; i++) {
        if (!mora_gpu_ensure_buf(ctx, i, 4096u)) goto fail;
    }
    mora_gpu_sync_descriptors(ctx);

    ctx->available = true;
    if (ctx->trace) {
        fprintf(
            stderr,
            "[mora-gpu] init backend=vulkan device=\"%s\" queue_family=%u mem_type=%u\n",
            ctx->device_name,
            ctx->queue_family,
            ctx->mem_type
        );
    }
    return true;

fail:
    if (ctx->trace) {
        fprintf(stderr, "[mora-gpu] Vulkan initialization failed; using CPU fallback\n");
    }
    mora_gpu_destroy_locked();
    return false;
}

static bool mora_vk_dispatch(
    MoraGpuCtx *ctx,
    VkPipeline pipe,
    const uint32_t pc[5],
    uint32_t gx,
    uint32_t gy
) {
    mora_gpu_sync_descriptors(ctx);
    if (ctx->vkResetFences(ctx->device, 1u, &ctx->fence) != 0) return false;
    if (ctx->vkResetCommandBuffer(ctx->cmd, 0u) != 0) return false;

    MoraVkCommandBufferBeginInfo bi = {0};
    bi.sType = 42u;
    bi.flags = 0x01u;
    if (ctx->vkBeginCommandBuffer(ctx->cmd, &bi) != 0) return false;

    ctx->vkCmdBindPipeline(ctx->cmd, 1u, pipe);
    ctx->vkCmdBindDescriptorSets(ctx->cmd, 1u, ctx->pipe_layout, 0u, 1u, &ctx->desc_set, 0u, NULL);
    ctx->vkCmdPushConstants(ctx->cmd, ctx->pipe_layout, 0x00000020u, 0u, 20u, pc);
    ctx->vkCmdDispatch(ctx->cmd, gx, gy, 1u);

    MoraVkMemoryBarrier bar = {0};
    bar.sType = 46u;
    bar.srcAccessMask = 0x00000040u;
    bar.dstAccessMask = 0x00002000u;
    ctx->vkCmdPipelineBarrier(ctx->cmd, 0x00000800u, 0x00004000u, 0u, 1u, &bar, 0u, NULL, 0u, NULL);

    if (ctx->vkEndCommandBuffer(ctx->cmd) != 0) return false;

    MoraVkSubmitInfo si = {0};
    si.sType = 4u;
    si.commandBufferCount = 1u;
    si.pCommandBuffers = &ctx->cmd;
    if (ctx->vkQueueSubmit(ctx->queue, 1u, &si, ctx->fence) != 0) return false;
    if (ctx->vkWaitForFences(ctx->device, 1u, &ctx->fence, 1u, 10000000000ULL) != 0) return false;
    return true;
}

static MoraTensor mora_gpu_matmul_fused_cpu(
    MoraArena *a,
    MoraTensor lhs,
    MoraTensor rhs,
    const MoraTensor *bias,
    uint32_t act
) {
    MoraTensor out = mora_matmul_tensor(a, lhs, rhs);
    if (bias) {
        out = mora_broadcast_op(a, out, *bias, 0);
    }
    if (act == 1u) return mora_tensor_relu(a, out);
    if (act == 2u) return mora_tensor_silu(a, out);
    if (act == 3u) return mora_tensor_tanh(a, out);
    if (act == 4u) return mora_tensor_sigmoid(a, out);
    return out;
}

static MoraTensor mora_gpu_matmul_fused(
    MoraArena *a,
    MoraTensor lhs,
    MoraTensor rhs,
    const MoraTensor *bias,
    uint32_t act
) {
    if (lhs.rank != 2 || rhs.rank != 2 || lhs.dims[1] != rhs.dims[0]) {
        return mora_gpu_matmul_fused_cpu(a, lhs, rhs, bias, act);
    }
    uint64_t M = (uint64_t)lhs.dims[0];
    uint64_t K = (uint64_t)lhs.dims[1];
    uint64_t N = (uint64_t)rhs.dims[1];
    if (M == 0 || K == 0 || N == 0 || M > 0xFFFFFFFFULL || K > 0xFFFFFFFFULL || N > 0xFFFFFFFFULL) {
        return mora_gpu_matmul_fused_cpu(a, lhs, rhs, bias, act);
    }
    uint32_t bias_len = 0;
    if (bias) {
        if (bias->len == 1u || bias->len == (size_t)N) {
            bias_len = (uint32_t)bias->len;
        } else {
            return mora_gpu_matmul_fused_cpu(a, lhs, rhs, bias, act);
        }
    }

    pthread_mutex_lock(&g_mora_gpu.mu);
    bool ok = mora_gpu_init_locked();
    uint64_t work = M * K * N;
    if (!ok || work < g_mora_gpu.min_matmul_ops) {
        g_mora_gpu.cpu_fallbacks++;
        pthread_mutex_unlock(&g_mora_gpu.mu);
        return mora_gpu_matmul_fused_cpu(a, lhs, rhs, bias, act);
    }

    size_t bytes_a = (size_t)(M * K) * sizeof(float);
    size_t bytes_b = (size_t)(K * N) * sizeof(float);
    size_t bytes_bias = bias_len > 0 ? (size_t)bias_len * sizeof(float) : sizeof(float);
    size_t bytes_c = (size_t)(M * N) * sizeof(float);
    if (!mora_gpu_ensure_buf(&g_mora_gpu, 0, bytes_a) ||
        !mora_gpu_ensure_buf(&g_mora_gpu, 1, bytes_b) ||
        !mora_gpu_ensure_buf(&g_mora_gpu, 2, bytes_bias) ||
        !mora_gpu_ensure_buf(&g_mora_gpu, 3, bytes_c)) {
        g_mora_gpu.cpu_fallbacks++;
        pthread_mutex_unlock(&g_mora_gpu.mu);
        return mora_gpu_matmul_fused_cpu(a, lhs, rhs, bias, act);
    }

    memcpy(g_mora_gpu.bufs[0].mapped, lhs.data, bytes_a);
    memcpy(g_mora_gpu.bufs[1].mapped, rhs.data, bytes_b);
    if (bias && bias_len > 0) {
        memcpy(g_mora_gpu.bufs[2].mapped, bias->data, bytes_bias);
    }

    uint32_t pc[5] = { (uint32_t)M, (uint32_t)K, (uint32_t)N, bias_len, act };
    uint32_t gx = ((uint32_t)N + 15u) / 16u;
    uint32_t gy = ((uint32_t)M + 15u) / 16u;
    if (!mora_vk_dispatch(&g_mora_gpu, g_mora_gpu.pipe_matmul, pc, gx, gy)) {
        g_mora_gpu.cpu_fallbacks++;
        pthread_mutex_unlock(&g_mora_gpu.mu);
        return mora_gpu_matmul_fused_cpu(a, lhs, rhs, bias, act);
    }

    int64_t out_dims[2] = { lhs.dims[0], rhs.dims[1] };
    MoraTensor out = mora_tensor_alloc(a, 2, out_dims);
    memcpy(out.data, g_mora_gpu.bufs[3].mapped, bytes_c);
    g_mora_gpu.matmul_dispatches++;
    pthread_mutex_unlock(&g_mora_gpu.mu);
    return out;
}

static MoraTensor mora_gpu_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs) {
    if (lhs.rank == 2 && rhs.rank == 2) {
        return mora_gpu_matmul_fused(a, lhs, rhs, NULL, 0u);
    }
    return mora_matmul_tensor(a, lhs, rhs);
}

static MoraTensor mora_gpu_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op) {
    if (lhs.rank != rhs.rank || lhs.len == 0 || lhs.len > 0xFFFFFFFFULL) {
        return mora_broadcast_op(a, lhs, rhs, op);
    }
    for (size_t i = 0; i < lhs.rank; i++) {
        if (lhs.dims[i] != rhs.dims[i]) {
            return mora_broadcast_op(a, lhs, rhs, op);
        }
    }

    pthread_mutex_lock(&g_mora_gpu.mu);
    bool ok = mora_gpu_init_locked();
    if (!ok || (uint64_t)lhs.len < g_mora_gpu.min_elem_ops) {
        pthread_mutex_unlock(&g_mora_gpu.mu);
        return mora_broadcast_op(a, lhs, rhs, op);
    }

    size_t bytes = lhs.len * sizeof(float);
    if (!mora_gpu_ensure_buf(&g_mora_gpu, 0, bytes) ||
        !mora_gpu_ensure_buf(&g_mora_gpu, 1, bytes) ||
        !mora_gpu_ensure_buf(&g_mora_gpu, 3, bytes)) {
        g_mora_gpu.cpu_fallbacks++;
        pthread_mutex_unlock(&g_mora_gpu.mu);
        return mora_broadcast_op(a, lhs, rhs, op);
    }

    memcpy(g_mora_gpu.bufs[0].mapped, lhs.data, bytes);
    memcpy(g_mora_gpu.bufs[1].mapped, rhs.data, bytes);
    uint32_t pc[5] = { (uint32_t)lhs.len, (uint32_t)op, 0u, 0u, 0u };
    uint32_t gx = ((uint32_t)lhs.len + 255u) / 256u;
    if (!mora_vk_dispatch(&g_mora_gpu, g_mora_gpu.pipe_elem, pc, gx, 1u)) {
        g_mora_gpu.cpu_fallbacks++;
        pthread_mutex_unlock(&g_mora_gpu.mu);
        return mora_broadcast_op(a, lhs, rhs, op);
    }

    MoraTensor out = mora_tensor_alloc(a, lhs.rank, lhs.dims);
    memcpy(out.data, g_mora_gpu.bufs[3].mapped, bytes);
    g_mora_gpu.elem_dispatches++;
    pthread_mutex_unlock(&g_mora_gpu.mu);
    return out;
}
#else
static void mora_gpu_free(void) {}
static MoraTensor mora_gpu_matmul_fused(
    MoraArena *a,
    MoraTensor lhs,
    MoraTensor rhs,
    const MoraTensor *bias,
    uint32_t act
) {
    MoraTensor out = mora_matmul_tensor(a, lhs, rhs);
    if (bias) out = mora_broadcast_op(a, out, *bias, 0);
    if (act == 1u) return mora_tensor_relu(a, out);
    if (act == 2u) return mora_tensor_silu(a, out);
    if (act == 3u) return mora_tensor_tanh(a, out);
    if (act == 4u) return mora_tensor_sigmoid(a, out);
    return out;
}
static MoraTensor mora_gpu_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs) {
    return mora_matmul_tensor(a, lhs, rhs);
}
static MoraTensor mora_gpu_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op) {
    return mora_broadcast_op(a, lhs, rhs, op);
}
#endif
"#;

pub fn emit_cuda_gpu_runtime() -> String {
    format!(
        "{}\n{}",
        CUDA_GPU_KERNEL_HEADER,
        r#"static MoraTensor mora_tensor_relu(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_silu(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_tanh(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_sigmoid(MoraArena *a, MoraTensor src);
static MoraTensor mora_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op);
static MoraTensor mora_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs);

static float *g_mora_cu_a = NULL, *g_mora_cu_b = NULL, *g_mora_cu_bias = NULL, *g_mora_cu_c = NULL;
static size_t g_mora_cu_cap_a = 0, g_mora_cu_cap_b = 0, g_mora_cu_cap_bias = 0, g_mora_cu_cap_c = 0;

static void mora_gpu_free(void) {
    if (g_mora_cu_a) { cudaFree(g_mora_cu_a); g_mora_cu_a = NULL; g_mora_cu_cap_a = 0; }
    if (g_mora_cu_b) { cudaFree(g_mora_cu_b); g_mora_cu_b = NULL; g_mora_cu_cap_b = 0; }
    if (g_mora_cu_bias) { cudaFree(g_mora_cu_bias); g_mora_cu_bias = NULL; g_mora_cu_cap_bias = 0; }
    if (g_mora_cu_c) { cudaFree(g_mora_cu_c); g_mora_cu_c = NULL; g_mora_cu_cap_c = 0; }
}

static bool mora_cu_ensure(float **ptr, size_t *cap, size_t bytes) {
    if (bytes < 4096u) bytes = 4096u;
    if (*cap >= bytes && *ptr) return true;
    if (*ptr) cudaFree(*ptr);
    *ptr = NULL;
    *cap = 0;
    if (cudaMalloc((void **)ptr, bytes) != cudaSuccess) return false;
    *cap = bytes;
    return true;
}
static MoraTensor mora_cuda_matmul_fused_cpu(
    MoraArena *a, MoraTensor lhs, MoraTensor rhs, const MoraTensor *bias, uint32_t act
) {
    MoraTensor out = mora_matmul_tensor(a, lhs, rhs);
    if (bias) out = mora_broadcast_op(a, out, *bias, 0);
    if (act == 1u) return mora_tensor_relu(a, out);
    if (act == 2u) return mora_tensor_silu(a, out);
    if (act == 3u) return mora_tensor_tanh(a, out);
    if (act == 4u) return mora_tensor_sigmoid(a, out);
    return out;
}


static MoraTensor mora_gpu_matmul_fused(
    MoraArena *a,
    MoraTensor lhs,
    MoraTensor rhs,
    const MoraTensor *bias,
    uint32_t act
) {
    const char *env_gpu = getenv("MORA_GPU");
    if ((env_gpu && strcmp(env_gpu, "0") == 0) ||
        lhs.rank != 2 || rhs.rank != 2 || lhs.dims[1] != rhs.dims[0]) {
        return mora_cuda_matmul_fused_cpu(a, lhs, rhs, bias, act);
    }
    uint32_t M = (uint32_t)lhs.dims[0], K = (uint32_t)lhs.dims[1], N = (uint32_t)rhs.dims[1];
    uint32_t bias_len = bias ? (uint32_t)bias->len : 0u;
    size_t ba = (size_t)M * K * sizeof(float);
    size_t bb = (size_t)K * N * sizeof(float);
    size_t bbias = bias_len ? (size_t)bias_len * sizeof(float) : sizeof(float);
    size_t bc = (size_t)M * N * sizeof(float);
    if (!mora_cu_ensure(&g_mora_cu_a, &g_mora_cu_cap_a, ba) ||
        !mora_cu_ensure(&g_mora_cu_b, &g_mora_cu_cap_b, bb) ||
        !mora_cu_ensure(&g_mora_cu_bias, &g_mora_cu_cap_bias, bbias) ||
        !mora_cu_ensure(&g_mora_cu_c, &g_mora_cu_cap_c, bc)) {
        return mora_cuda_matmul_fused_cpu(a, lhs, rhs, bias, act);
    }
    cudaMemcpy(g_mora_cu_a, lhs.data, ba, cudaMemcpyHostToDevice);
    cudaMemcpy(g_mora_cu_b, rhs.data, bb, cudaMemcpyHostToDevice);
    if (bias && bias_len) cudaMemcpy(g_mora_cu_bias, bias->data, bbias, cudaMemcpyHostToDevice);
    dim3 block(16, 16, 1);
    dim3 grid((N + 15u) / 16u, (M + 15u) / 16u, 1);
    mora_cuda_matmul_fused_kernel<<<grid, block>>>(g_mora_cu_a, g_mora_cu_b, g_mora_cu_bias, g_mora_cu_c, M, K, N, bias_len, act);
    int64_t out_dims[2] = { lhs.dims[0], rhs.dims[1] };
    MoraTensor out = mora_tensor_alloc(a, 2, out_dims);
    cudaMemcpy(out.data, g_mora_cu_c, bc, cudaMemcpyDeviceToHost);
    return out;
}

static MoraTensor mora_gpu_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs) {
    if (lhs.rank == 2 && rhs.rank == 2) return mora_gpu_matmul_fused(a, lhs, rhs, NULL, 0u);
    return mora_matmul_tensor(a, lhs, rhs);
}

static MoraTensor mora_gpu_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op) {
    if (lhs.rank != rhs.rank || lhs.len < 65536u) return mora_broadcast_op(a, lhs, rhs, op);
    for (size_t i = 0; i < lhs.rank; i++) {
        if (lhs.dims[i] != rhs.dims[i]) return mora_broadcast_op(a, lhs, rhs, op);
    }
    size_t bytes = lhs.len * sizeof(float);
    if (!mora_cu_ensure(&g_mora_cu_a, &g_mora_cu_cap_a, bytes) ||
        !mora_cu_ensure(&g_mora_cu_b, &g_mora_cu_cap_b, bytes) ||
        !mora_cu_ensure(&g_mora_cu_c, &g_mora_cu_cap_c, bytes)) {
        return mora_broadcast_op(a, lhs, rhs, op);
    }
    cudaMemcpy(g_mora_cu_a, lhs.data, bytes, cudaMemcpyHostToDevice);
    cudaMemcpy(g_mora_cu_b, rhs.data, bytes, cudaMemcpyHostToDevice);
    uint32_t len = (uint32_t)lhs.len;
    dim3 block(256, 1, 1);
    dim3 grid((len + 255u) / 256u, 1, 1);
    mora_cuda_elem_bin_kernel<<<grid, block>>>(g_mora_cu_a, g_mora_cu_b, g_mora_cu_c, len, (uint32_t)op);
    MoraTensor out = mora_tensor_alloc(a, lhs.rank, lhs.dims);
    cudaMemcpy(out.data, g_mora_cu_c, bytes, cudaMemcpyDeviceToHost);
    return out;
}
"#
    )
}

pub fn emit_metal_gpu_runtime() -> String {
    let escaped = METAL_GPU_KERNEL_SOURCE
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n\"\n\"");
    format!(
        r#"// Generated by Mora GPU Backend (Objective-C++ / Metal)
#import <Metal/Metal.h>
#import <Foundation/Foundation.h>

static MoraTensor mora_tensor_relu(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_silu(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_tanh(MoraArena *a, MoraTensor src);
static MoraTensor mora_tensor_sigmoid(MoraArena *a, MoraTensor src);
static MoraTensor mora_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op);
static MoraTensor mora_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs);

static const char *MORA_MSL_SRC = "{}";
static id<MTLDevice> g_mtl_dev = nil;
static id<MTLCommandQueue> g_mtl_q = nil;
static id<MTLComputePipelineState> g_mtl_mm = nil;
static id<MTLComputePipelineState> g_mtl_elem = nil;
static bool g_mtl_inited = false;

static bool mora_mtl_init(void) {{
    if (g_mtl_inited) return g_mtl_mm != nil;
    g_mtl_inited = true;
    const char *env_gpu = getenv("MORA_GPU");
    if (env_gpu && strcmp(env_gpu, "0") == 0) return false;
    g_mtl_dev = MTLCreateSystemDefaultDevice();
    if (!g_mtl_dev) return false;
    g_mtl_q = [g_mtl_dev newCommandQueue];
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:MORA_MSL_SRC];
    id<MTLLibrary> lib = [g_mtl_dev newLibraryWithSource:src options:nil error:&err];
    if (!lib) return false;
    g_mtl_mm = [g_mtl_dev newComputePipelineStateWithFunction:[lib newFunctionWithName:@"mora_metal_matmul_fused"] error:&err];
    g_mtl_elem = [g_mtl_dev newComputePipelineStateWithFunction:[lib newFunctionWithName:@"mora_metal_elem_bin"] error:&err];
    return g_mtl_mm != nil && g_mtl_elem != nil;
}}

static void mora_gpu_free(void) {{
    g_mtl_mm = nil;
    g_mtl_elem = nil;
    g_mtl_q = nil;
    g_mtl_dev = nil;
}}

static MoraTensor mora_gpu_matmul_fused(
    MoraArena *a,
    MoraTensor lhs,
    MoraTensor rhs,
    const MoraTensor *bias,
    uint32_t act
) {{
    if (!mora_mtl_init() || lhs.rank != 2 || rhs.rank != 2 || lhs.dims[1] != rhs.dims[0]) {{
        MoraTensor out = mora_matmul_tensor(a, lhs, rhs);
        if (bias) out = mora_broadcast_op(a, out, *bias, 0);
        if (act == 1u) return mora_tensor_relu(a, out);
        if (act == 2u) return mora_tensor_silu(a, out);
        if (act == 3u) return mora_tensor_tanh(a, out);
        if (act == 4u) return mora_tensor_sigmoid(a, out);
        return out;
    }}
    uint32_t M = (uint32_t)lhs.dims[0], K = (uint32_t)lhs.dims[1], N = (uint32_t)rhs.dims[1];
    uint32_t bias_len = bias ? (uint32_t)bias->len : 0u;
    id<MTLBuffer> ba = [g_mtl_dev newBufferWithBytes:lhs.data length:(size_t)M*K*4 options:MTLResourceStorageModeShared];
    id<MTLBuffer> bb = [g_mtl_dev newBufferWithBytes:rhs.data length:(size_t)K*N*4 options:MTLResourceStorageModeShared];
    float dummy = 0.0f;
    id<MTLBuffer> bbias = [g_mtl_dev newBufferWithBytes:(bias_len ? bias->data : &dummy) length:(bias_len ? (size_t)bias_len*4 : 4) options:MTLResourceStorageModeShared];
    id<MTLBuffer> bc = [g_mtl_dev newBufferWithLength:(size_t)M*N*4 options:MTLResourceStorageModeShared];
    uint32_t pc[5] = {{ M, K, N, bias_len, act }};
    id<MTLCommandBuffer> cb = [g_mtl_q commandBuffer];
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    [enc setComputePipelineState:g_mtl_mm];
    [enc setBuffer:ba offset:0 atIndex:0];
    [enc setBuffer:bb offset:0 atIndex:1];
    [enc setBuffer:bbias offset:0 atIndex:2];
    [enc setBuffer:bc offset:0 atIndex:3];
    [enc setBytes:pc length:sizeof(pc) atIndex:4];
    [enc dispatchThreadgroups:MTLSizeMake((N+15)/16, (M+15)/16, 1) threadsPerThreadgroup:MTLSizeMake(16, 16, 1)];
    [enc endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    int64_t out_dims[2] = {{ lhs.dims[0], rhs.dims[1] }};
    MoraTensor out = mora_tensor_alloc(a, 2, out_dims);
    memcpy(out.data, [bc contents], (size_t)M*N*4);
    return out;
}}

static MoraTensor mora_gpu_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs) {{
    if (lhs.rank == 2 && rhs.rank == 2) return mora_gpu_matmul_fused(a, lhs, rhs, NULL, 0u);
    return mora_matmul_tensor(a, lhs, rhs);
}}

static MoraTensor mora_gpu_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op) {{
    if (!mora_mtl_init() || lhs.rank != rhs.rank || lhs.len < 65536u) return mora_broadcast_op(a, lhs, rhs, op);
    for (size_t i = 0; i < lhs.rank; i++) {{
        if (lhs.dims[i] != rhs.dims[i]) return mora_broadcast_op(a, lhs, rhs, op);
    }}
    id<MTLBuffer> ba = [g_mtl_dev newBufferWithBytes:lhs.data length:lhs.len*4 options:MTLResourceStorageModeShared];
    id<MTLBuffer> bb = [g_mtl_dev newBufferWithBytes:rhs.data length:lhs.len*4 options:MTLResourceStorageModeShared];
    id<MTLBuffer> bc = [g_mtl_dev newBufferWithLength:lhs.len*4 options:MTLResourceStorageModeShared];
    uint32_t pc[2] = {{ (uint32_t)lhs.len, (uint32_t)op }};
    id<MTLCommandBuffer> cb = [g_mtl_q commandBuffer];
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    [enc setComputePipelineState:g_mtl_elem];
    [enc setBuffer:ba offset:0 atIndex:0];
    [enc setBuffer:bb offset:0 atIndex:1];
    [enc setBuffer:bc offset:0 atIndex:3];
    [enc setBytes:pc length:sizeof(pc) atIndex:4];
    [enc dispatchThreadgroups:MTLSizeMake((lhs.len+255)/256, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
    [enc endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    MoraTensor out = mora_tensor_alloc(a, lhs.rank, lhs.dims);
    memcpy(out.data, [bc contents], lhs.len*4);
    return out;
}}
"#,
        escaped
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena_planner::plan_arenas;
    use crate::check_source;
    use crate::ir::lower_program;
    use crate::span::SourceFile;

    #[test]
    fn spirv_embedded_binaries_have_valid_headers() {
        assert!(SPIRV_MATMUL_FUSED.len() > 20);
        assert_eq!(SPIRV_MATMUL_FUSED[0], 0x07230203);
        assert!(SPIRV_MATMUL_FUSED[1] <= 0x00010000);
        assert!(SPIRV_MATMUL_FUSED[3] > 0);

        assert!(SPIRV_ELEM_BIN.len() > 20);
        assert_eq!(SPIRV_ELEM_BIN[0], 0x07230203);
        assert!(SPIRV_ELEM_BIN[1] <= 0x00010000);
        assert!(SPIRV_ELEM_BIN[3] > 0);
    }

    #[test]
    fn gpu_planner_fuses_mlp_matmul_bias_activation() {
        let code = r#"
fn mlp(x: f32[8, 16], w1: f32[16, 12], b1: f32[12], w2: f32[12, 4], b2: f32[4]) -> f32[8, 4] {
    let h = silu(x @ w1 + b1)
    return relu(h @ w2 + b2)
}
fn main() {
    let out = mlp(ones(8, 16), ones(16, 12), ones(12), ones(12, 4), ones(4))
    print(sum(out))
}
"#;
        let src = SourceFile::new("gpu_fuse.mr", code);
        let checked = check_source("gpu_fuse.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let stats = plan_gpu_offload(&mut ir, GpuTarget::Vulkan);
        assert_eq!(stats.fused_matmuls, 2);
        assert_eq!(stats.standalone_matmuls, 0);
        let arena_stats = plan_arenas(&mut ir);
        assert!(arena_stats.promoted_returns > 0);
        let rendered = format!("{}", ir);
        assert!(rendered.contains("GPU_MATMUL_FUSED("));
        assert!(rendered.contains("act=silu"));
        assert!(rendered.contains("act=relu"));
    }

    #[test]
    fn gpu_planner_preserves_unfused_ops_when_autograd_active() {
        let code = r#"
fn main() {
    let x = autograd.track(ones(4, 4))
    let w = autograd.track(ones(4, 2))
    let y = relu(x @ w)
    let loss = sum(y)
    autograd.backward(loss)
    print(sum(autograd.grad(w)))
}
"#;
        let src = SourceFile::new("gpu_ag.mr", code);
        let checked = check_source("gpu_ag.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let stats = plan_gpu_offload(&mut ir, GpuTarget::Auto);
        assert_eq!(stats.fused_matmuls, 0);
        assert_eq!(stats.standalone_matmuls, 1);
    }

    #[test]
    fn gpu_planner_respects_multi_use_registers() {
        let code = r#"
fn main() {
    let x = ones(4, 8)
    let w = ones(8, 4)
    let mm = x @ w
    let a = relu(mm)
    print(sum(mm) + sum(a))
}
"#;
        let src = SourceFile::new("gpu_multiuse.mr", code);
        let checked = check_source("gpu_multiuse.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let stats = plan_gpu_offload(&mut ir, GpuTarget::Vulkan);
        assert_eq!(stats.fused_matmuls, 0);
        assert_eq!(stats.standalone_matmuls, 1);
    }

    #[test]
    fn gpu_kernel_emitters_cover_vulkan_cuda_and_metal() {
        let code = r#"
fn main() {
    let out = relu(ones(4, 4) @ ones(4, 4))
    print(sum(out))
}
"#;
        let src = SourceFile::new("gpu_emit.mr", code);
        let checked = check_source("gpu_emit.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_gpu_offload(&mut ir, GpuTarget::Vulkan);

        let vk = emit_gpu_kernels(&ir, GpuTarget::Vulkan);
        assert!(vk.contains("#version 450"));
        assert!(vk.contains("local_size_x = 16"));

        let cu = emit_gpu_kernels(&ir, GpuTarget::Cuda);
        assert!(cu.contains("__global__"));
        assert!(cu.contains("__shared__"));

        let mtl = emit_gpu_kernels(&ir, GpuTarget::Metal);
        assert!(mtl.contains("#include <metal_stdlib>"));
        assert!(mtl.contains("threadgroup"));
    }
}
