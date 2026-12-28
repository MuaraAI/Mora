// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::ir::{IrEnum, IrFn, IrInstr, IrLValueStep, IrProgram, IrSchema, IrType};

pub(super) fn c_type_mode(ty: &IrType, uses_autograd: bool) -> String {
    match ty {
        IrType::I64 => "int64_t".to_string(),
        IrType::F32 => if uses_autograd { "MoraAgFloat" } else { "float" }.to_string(),
        IrType::F64 => "double".to_string(),
        IrType::Bool => "bool".to_string(),
        IrType::Str => "const char *".to_string(),
        IrType::Void => "void".to_string(),
        IrType::Ptr => "void *".to_string(),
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
        IrType::Task(_) => "MoraTask *".to_string(),
        IrType::Chan(_) => "MoraChan *".to_string(),
        IrType::Mutex(_) => "MoraMutex *".to_string(),
        IrType::RwLock(_) => "MoraRwLock *".to_string(),
        IrType::AtomicI64 => "MoraAtomicI64 *".to_string(),
        IrType::AtomicBool => "MoraAtomicBool *".to_string(),
        IrType::AtomicF64 => "MoraAtomicF64 *".to_string(),
        IrType::UnixListener => "MoraUnixListener *".to_string(),
        IrType::UnixStream => "MoraUnixStream *".to_string(),
        IrType::TcpListener => "MoraTcpListener *".to_string(),
        IrType::TcpStream => "MoraTcpStream *".to_string(),
        IrType::UdpSocket => "MoraUdpSocket *".to_string(),
        IrType::WsListener => "MoraWsListener *".to_string(),
        IrType::WsConn => "MoraWsConn *".to_string(),
        IrType::ChildProc => "MoraChildProc *".to_string(),
        IrType::Bytes => "MoraBytes".to_string(),
        IrType::Fn(_, _) => "MoraClosure".to_string(),
    }
}

pub(super) fn c_type(ty: &IrType) -> String {
    c_type_mode(ty, false)
}

pub(super) fn c_zero_init_mode(ty: &IrType, uses_autograd: bool) -> &'static str {
    match ty {
        IrType::I64 => "0",
        IrType::F32 => if uses_autograd { "{0.0f, -1, 0u}" } else { "0.0f" },
        IrType::F64 => "0.0",
        IrType::Bool => "false",
        IrType::Fn(_, _) => "{NULL, NULL}",
        IrType::Str => "\"\"",
        IrType::Void => "",
        IrType::Ptr
        | IrType::Task(_)
        | IrType::Chan(_)
        | IrType::Mutex(_)
        | IrType::RwLock(_)
        | IrType::AtomicI64
        | IrType::AtomicBool
        | IrType::AtomicF64
        | IrType::UnixListener
        | IrType::UnixStream
        | IrType::TcpListener
        | IrType::TcpStream
        | IrType::UdpSocket
        | IrType::WsListener
        | IrType::WsConn
        | IrType::ChildProc => "NULL",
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
        IrType::Bytes => "{NULL, 0u, 0u}",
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
            '\0' => out.push_str("\\000"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\{:03o}", c as u8);
            }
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
            IrInstr::ConstF64 { dst, .. } => types[dst.0] = IrType::F64,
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
            IrInstr::TensorReshape { dst, dims, .. } => {
                types[dst.0] = IrType::Tensor { rank: dims.len() };
            }
            IrInstr::TensorPermute { dst, axes, .. } => {
                types[dst.0] = IrType::Tensor { rank: axes.len() };
            }
            IrInstr::TensorConcat { dst, a, .. } => {
                types[dst.0] = types[a.0].clone();
            }
            IrInstr::TensorSplit { dst, src, .. } => {
                types[dst.0] = IrType::List(Box::new(types[src.0].clone()));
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
            IrInstr::CastF64 { dst, .. } => types[dst.0] = IrType::F64,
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
            IrInstr::StrOp { dst, out_ty, .. }
            | IrInstr::FsOp { dst, out_ty, .. }
            | IrInstr::TermOp { dst, out_ty, .. }
            | IrInstr::PtyOp { dst, out_ty, .. }
            | IrInstr::SysAiOp { dst, out_ty, .. }
            | IrInstr::BytesOp { dst, out_ty, .. } => {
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
            IrInstr::IoReadExact { dst, .. } => {
                types[dst.0] = IrType::Option(Box::new(IrType::Bytes));
            }
            IrInstr::IoWriteBytes { dst, .. } => {
                types[dst.0] = IrType::I64;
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
            | IrInstr::MathOp {
                dst,
                out_ty: ret_ty,
                ..
            }
            | IrInstr::CryptoOp {
                dst,
                out_ty: ret_ty,
                ..
            }
            | IrInstr::RegexOp {
                dst,
                out_ty: ret_ty,
                ..
            }
            | IrInstr::ArchiveOp {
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
            IrInstr::FfiOp { dst, op, .. } => {
                types[dst.0] = match op {
                    crate::ir::FfiOpKind::Null
                    | crate::ir::FfiOpKind::FromInt
                    | crate::ir::FfiOpKind::DlOpen
                    | crate::ir::FfiOpKind::DlSym
                    | crate::ir::FfiOpKind::BytesPtr
                    | crate::ir::FfiOpKind::Alloc
                    | crate::ir::FfiOpKind::ReadPtr => IrType::Ptr,
                    crate::ir::FfiOpKind::IsNull => IrType::Bool,
                    crate::ir::FfiOpKind::ToInt
                    | crate::ir::FfiOpKind::ReadI64
                    | crate::ir::FfiOpKind::ReadU32
                    | crate::ir::FfiOpKind::ReadU8 => IrType::I64,
                    crate::ir::FfiOpKind::ReadF32 => IrType::F32,
                    crate::ir::FfiOpKind::DlClose
                    | crate::ir::FfiOpKind::Free
                    | crate::ir::FfiOpKind::WriteI64
                    | crate::ir::FfiOpKind::WriteF32
                    | crate::ir::FfiOpKind::WriteU32
                    | crate::ir::FfiOpKind::WriteU8
                    | crate::ir::FfiOpKind::WritePtr => IrType::Void,
                    crate::ir::FfiOpKind::BytesFromPtr => IrType::Bytes,
                };
            }
            IrInstr::FfiCallback { dst, .. } => {
                types[dst.0] = IrType::Ptr;
            }
            IrInstr::MakeClosure { dst, fn_ty, .. } => {
                types[dst.0] = fn_ty.clone();
            }
            IrInstr::CallClosure { dst, ret_ty, .. } => {
                types[dst.0] = ret_ty.clone();
            }
            IrInstr::HttpQueryParam { dst, .. } => {
                types[dst.0] = IrType::Option(Box::new(IrType::Str));
            }
            IrInstr::HttpBinaryOp { dst, out_ty, .. } => {
                types[dst.0] = out_ty.clone();
            }
            IrInstr::TensorTopk { dst, .. } => {
                types[dst.0] = IrType::List(Box::new(IrType::I64));
            }
            IrInstr::JsonStringify { dst, .. } | IrInstr::McpDispatchJsonrpc { dst, .. } => {
                types[dst.0] = IrType::Str;
            }
            IrInstr::HttpHeaderGet { dst, all, .. } => {
                types[dst.0] = if *all {
                    IrType::List(Box::new(IrType::Str))
                } else {
                    IrType::Str
                };
            }
            IrInstr::TensorIndex { dst, .. } => {
                types[dst.0] = IrType::F32;
            }
            IrInstr::HttpMakeResponse { dst, .. } | IrInstr::HttpSseResponse { dst, .. } => {
                types[dst.0] = IrType::Response;
            }
            IrInstr::ConfigToJson { dst, .. } => {
                types[dst.0] = IrType::Str;
            }
            IrInstr::JsonParse { dst, target_ty, try_mode: true, .. } => {
                types[dst.0] = IrType::Result(Box::new(target_ty.clone()), Box::new(IrType::Str));
            }
            IrInstr::JsonParse { dst, target_ty, .. } if *target_ty != IrType::Void => {
                types[dst.0] = target_ty.clone();
            }
            IrInstr::Spawn { dst, ret_ty, .. } => {
                types[dst.0] = IrType::Task(Box::new(ret_ty.clone()));
            }
            IrInstr::Join { dst, ret_ty, .. } if *ret_ty != IrType::Void => {
                types[dst.0] = ret_ty.clone();
            }
            IrInstr::ChanNew { dst, elem_ty, .. } => {
                types[dst.0] = IrType::Chan(Box::new(elem_ty.clone()));
            }
            IrInstr::ChanSend { dst, .. } | IrInstr::ChanIsClosed { dst, .. } => {
                types[dst.0] = IrType::Bool;
            }
            IrInstr::ChanLen { dst, .. } => {
                types[dst.0] = IrType::I64;
            }
            IrInstr::ChanRecv { dst, elem_ty, .. } => {
                types[dst.0] = IrType::Option(Box::new(elem_ty.clone()));
            }
            IrInstr::MutexNew { dst, elem_ty, .. } => {
                types[dst.0] = IrType::Mutex(Box::new(elem_ty.clone()));
            }
            IrInstr::RwLockNew { dst, elem_ty, .. } => {
                types[dst.0] = IrType::RwLock(Box::new(elem_ty.clone()));
            }
            IrInstr::RwLockOp {
                dst, op, elem_ty, ..
            } => {
                types[dst.0] = match op {
                    crate::ir::RwLockOpKind::Get | crate::ir::RwLockOpKind::Swap => elem_ty.clone(),
                    crate::ir::RwLockOpKind::WriteTryLock | crate::ir::RwLockOpKind::ReadTryLock => IrType::Bool,
                    _ => IrType::Void,
                };
            }
            IrInstr::AtomicNew { dst, kind, .. } => {
                types[dst.0] = match kind {
                    crate::ir::AtomicKind::I64 => IrType::AtomicI64,
                    crate::ir::AtomicKind::Bool => IrType::AtomicBool,
                    crate::ir::AtomicKind::F64 => IrType::AtomicF64,
                };
            }
            IrInstr::AtomicOp { dst, op, kind, .. } => {
                types[dst.0] = match op {
                    crate::ir::AtomicOpKind::Store => IrType::Void,
                    crate::ir::AtomicOpKind::CompareExchange => IrType::Bool,
                    _ => match kind {
                        crate::ir::AtomicKind::I64 => IrType::I64,
                        crate::ir::AtomicKind::Bool => IrType::Bool,
                        crate::ir::AtomicKind::F64 => IrType::F64,
                    },
                };
            }
            IrInstr::MutexOp {
                dst, op, elem_ty, ..
            } => {
                types[dst.0] = match op {
                    crate::ir::MutexOpKind::Get | crate::ir::MutexOpKind::Swap => elem_ty.clone(),
                    crate::ir::MutexOpKind::TryLock => IrType::Bool,
                    crate::ir::MutexOpKind::Set
                    | crate::ir::MutexOpKind::Lock
                    | crate::ir::MutexOpKind::Unlock => IrType::Void,
                };
            }
            IrInstr::SelectWait { winner_dst, arms } => {
                types[winner_dst.0] = IrType::I64;
                for arm in arms {
                    match arm {
                        crate::ir::IrSelectArm::ChanRecv {
                            out_dst, elem_ty, ..
                        } => {
                            types[out_dst.0] = IrType::Option(Box::new(elem_ty.clone()));
                        }
                        crate::ir::IrSelectArm::UnixAccept { out_dst, .. } => {
                            types[out_dst.0] = IrType::Option(Box::new(IrType::UnixStream));
                        }
                        crate::ir::IrSelectArm::TcpAccept { out_dst, .. } => {
                            types[out_dst.0] = IrType::Option(Box::new(IrType::TcpStream));
                        }
                        crate::ir::IrSelectArm::WsAccept { out_dst, .. } => {
                            types[out_dst.0] = IrType::Option(Box::new(IrType::WsConn));
                        }
                        crate::ir::IrSelectArm::WsRecv { out_dst, .. } => {
                            types[out_dst.0] = IrType::Option(Box::new(IrType::Bytes));
                        }
                        crate::ir::IrSelectArm::UnixReadLine { out_dst, .. }
                        | crate::ir::IrSelectArm::TcpReadLine { out_dst, .. }
                        | crate::ir::IrSelectArm::ChildReadLine { out_dst, .. } => {
                            types[out_dst.0] = IrType::Option(Box::new(IrType::Str));
                        }
                        crate::ir::IrSelectArm::Timeout { .. }
                        | crate::ir::IrSelectArm::Default => {}
                    }
                }
            }
            IrInstr::UnixListen { dst, .. } => {
                types[dst.0] = IrType::UnixListener;
            }
            IrInstr::UnixConnect { dst, .. } => {
                types[dst.0] = IrType::UnixStream;
            }
            IrInstr::UnixOp { dst, out_ty, .. } if *out_ty != IrType::Void => {
                types[dst.0] = out_ty.clone();
            }
            IrInstr::NetOp { dst, out_ty, .. } if *out_ty != IrType::Void => {
                types[dst.0] = out_ty.clone();
            }
            IrInstr::OsSignalChan { dst, .. } => {
                types[dst.0] = IrType::Chan(Box::new(IrType::Str));
            }
            IrInstr::ProcSpawn { dst, .. } => {
                types[dst.0] = IrType::ChildProc;
            }
            IrInstr::ChildProcOp { dst, out_ty, .. } if *out_ty != IrType::Void => {
                types[dst.0] = out_ty.clone();
            }
            IrInstr::HttpClientRequest {
                dst,
                return_response,
                ..
            } => {
                types[dst.0] = if *return_response {
                    IrType::Response
                } else {
                    IrType::Str
                };
            }
            _ => {}
        }
    }
    types
}


pub(super) fn is_c_abi_type(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    allow_void: bool,
) -> bool {
    let mut visiting = HashSet::new();
    is_c_abi_type_rec(ty, schema_map, allow_void, &mut visiting)
}

fn is_c_abi_type_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    allow_void: bool,
    visiting: &mut HashSet<String>,
) -> bool {
    match ty {
        IrType::I64
        | IrType::F32
        | IrType::F64
        | IrType::Bool
        | IrType::Str
        | IrType::Ptr
        | IrType::Tensor { .. } => true,
        IrType::Void => allow_void,
        IrType::Schema(name) => {
            if !visiting.insert(name.clone()) {
                return false;
            }
            let ok = schema_map.get(name).is_some_and(|s| {
                s.fields
                    .iter()
                    .all(|(_, ft)| is_c_abi_type_rec(ft, schema_map, false, visiting))
            });
            visiting.remove(name);
            ok
        }
        _ => false,
    }
}

pub(super) fn ir_type_mangle(ty: &IrType) -> String {
    match ty {
        IrType::I64 => "i64".to_string(),
        IrType::F32 => "f32".to_string(),
        IrType::F64 => "f64".to_string(),
        IrType::Bool => "bool".to_string(),
        IrType::Str => "str".to_string(),
        IrType::Void => "void".to_string(),
        IrType::Ptr => "ptr".to_string(),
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
        IrType::Task(inner) => format!("T_{}_E", ir_type_mangle(inner)),
        IrType::Chan(inner) => format!("C_{}_E", ir_type_mangle(inner)),
        IrType::Mutex(inner) => format!("X_{}_E", ir_type_mangle(inner)),
        IrType::RwLock(inner) => format!("W_{}_E", ir_type_mangle(inner)),
        IrType::AtomicI64 => "atomic_i64".to_string(),
        IrType::AtomicBool => "atomic_bool".to_string(),
        IrType::AtomicF64 => "atomic_f64".to_string(),
        IrType::UnixListener => "unix_listener".to_string(),
        IrType::UnixStream => "unix_stream".to_string(),
        IrType::TcpListener => "tcp_listener".to_string(),
        IrType::TcpStream => "tcp_stream".to_string(),
        IrType::UdpSocket => "udp_socket".to_string(),
        IrType::WsListener => "ws_listener".to_string(),
        IrType::WsConn => "ws_conn".to_string(),
        IrType::ChildProc => "child_proc".to_string(),
        IrType::Bytes => "bytes".to_string(),
        IrType::Fn(ps, r) => {
            let p_str: Vec<String> = ps.iter().map(ir_type_mangle).collect();
            format!("FN_{}_R_{}_E", p_str.join("_"), ir_type_mangle(r))
        }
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
        IrType::List(_) | IrType::Map(_, _) | IrType::Bytes | IrType::Request | IrType::Response => true,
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
                | IrInstr::TermOp { .. }
                | IrInstr::PtyOp { .. }
                | IrInstr::OsArgs { .. }
                | IrInstr::OsExit { .. }
                | IrInstr::OsPid { .. }
                | IrInstr::OsChmod { .. }
                | IrInstr::ProcRun { .. }
                | IrInstr::ProcSpawn { .. }
                | IrInstr::ChildProcOp { .. }
                | IrInstr::Eprint { .. }
                | IrInstr::IoReadLine { .. }
                | IrInstr::IoReadExact { .. }
                | IrInstr::IoWriteBytes { .. } => return true,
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
            | IrType::Bytes
            | IrType::Option(_)
            | IrType::Result(_, _)
            | IrType::Enum(_)
            | IrType::Task(_)
            | IrType::Chan(_)
            | IrType::Mutex(_)
            | IrType::RwLock(_)
            | IrType::AtomicI64
            | IrType::AtomicBool
            | IrType::AtomicF64
            | IrType::UnixListener
            | IrType::UnixStream
            | IrType::TcpListener
            | IrType::TcpStream
            | IrType::UdpSocket
            | IrType::WsListener
            | IrType::WsConn
            | IrType::ChildProc
    )
}

pub(super) fn program_uses_conc(program: &IrProgram) -> bool {
    fn uses_conc_ty(ty: &IrType) -> bool {
        match ty {
            IrType::Task(_)
            | IrType::Chan(_)
            | IrType::Mutex(_)
            | IrType::RwLock(_)
            | IrType::AtomicI64
            | IrType::AtomicBool
            | IrType::AtomicF64
            | IrType::TcpListener
            | IrType::TcpStream
            | IrType::WsListener
            | IrType::WsConn => true,
            IrType::List(i) | IrType::Option(i) => uses_conc_ty(i),
            IrType::Map(k, v) | IrType::Result(k, v) => uses_conc_ty(k) || uses_conc_ty(v),
            _ => false,
        }
    }
    for func in &program.functions {
        if uses_conc_ty(&func.ret_ty)
            || func.params.iter().any(|(_, t)| uses_conc_ty(t))
            || func.locals.iter().any(|v| uses_conc_ty(&v.ty))
        {
            return true;
        }
        for instr in &func.instrs {
            if matches!(
                instr,
                IrInstr::Spawn { .. }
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
                    | IrInstr::OsSignalChan { .. }
                    | IrInstr::ProcSpawn { .. }
                    | IrInstr::ChildProcOp { .. }
                    | IrInstr::HttpBinaryOp {
                        op: crate::ir::HttpBinaryOpKind::Sse,
                        ..
                    }
                    | IrInstr::HttpSseResponse { .. }
                    | IrInstr::FsOp {
                        op: crate::ir::FsOpKind::Watch,
                        ..
                    }
                    | IrInstr::PtyOp {
                        op: crate::ir::PtyOpKind::Output,
                        ..
                    }
            ) {
                return true;
            }
        }
    }
    false
}

pub(super) fn program_uses_unix(program: &IrProgram) -> bool {
    fn uses_unix_ty(ty: &IrType) -> bool {
        match ty {
            IrType::UnixListener | IrType::UnixStream | IrType::ChildProc => true,
            IrType::List(i) | IrType::Option(i) | IrType::Task(i) | IrType::Chan(i) | IrType::Mutex(i) | IrType::RwLock(i) => uses_unix_ty(i),
            IrType::Map(k, v) | IrType::Result(k, v) => uses_unix_ty(k) || uses_unix_ty(v),
            _ => false,
        }
    }
    for func in &program.functions {
        if uses_unix_ty(&func.ret_ty)
            || func.params.iter().any(|(_, t)| uses_unix_ty(t))
            || func.locals.iter().any(|v| uses_unix_ty(&v.ty))
        {
            return true;
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::UnixListen { .. }
                | IrInstr::UnixConnect { .. }
                | IrInstr::UnixOp { .. } => return true,
                IrInstr::SelectWait { arms, .. }
                    if arms.iter().any(|a| {
                        matches!(
                            a,
                            crate::ir::IrSelectArm::UnixAccept { .. }
                                | crate::ir::IrSelectArm::UnixReadLine { .. }
                                | crate::ir::IrSelectArm::ChildReadLine { .. }
                        )
                    }) =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

pub(super) fn program_uses_net(program: &IrProgram) -> bool {
    fn uses_net_ty(ty: &IrType) -> bool {
        match ty {
            IrType::TcpListener
            | IrType::TcpStream
            | IrType::UdpSocket
            | IrType::WsListener
            | IrType::WsConn => true,
            IrType::List(i) | IrType::Option(i) | IrType::Task(i) | IrType::Chan(i) | IrType::Mutex(i) | IrType::RwLock(i) => uses_net_ty(i),
            IrType::Map(k, v) | IrType::Result(k, v) => uses_net_ty(k) || uses_net_ty(v),
            _ => false,
        }
    }
    for func in &program.functions {
        if uses_net_ty(&func.ret_ty)
            || func.params.iter().any(|(_, t)| uses_net_ty(t))
            || func.locals.iter().any(|v| uses_net_ty(&v.ty))
        {
            return true;
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::NetOp { .. } => return true,
                IrInstr::SelectWait { arms, .. }
                    if arms.iter().any(|a| {
                        matches!(
                            a,
                            crate::ir::IrSelectArm::TcpAccept { .. }
                                | crate::ir::IrSelectArm::TcpReadLine { .. }
                                | crate::ir::IrSelectArm::WsAccept { .. }
                                | crate::ir::IrSelectArm::WsRecv { .. }
                        )
                    }) =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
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
                    | IrInstr::HttpSseResponse { .. }
                    | IrInstr::FsOp {
                        op: crate::ir::FsOpKind::Watch,
                        ..
                    }
                    | IrInstr::PtyOp {
                        op: crate::ir::PtyOpKind::Output,
                        ..
                    }
                    | IrInstr::HttpServe { .. }
                    | IrInstr::HttpClientRequest { .. }
                    | IrInstr::HttpBinaryOp { .. }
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
                    | IrInstr::SysAiOp { .. }
                    | IrInstr::RegexOp { .. }
                    | IrInstr::ArchiveOp { .. }
                    | IrInstr::HttpQueryParam { .. }
                    | IrInstr::HttpBinaryOp { .. }
                    | IrInstr::HttpMakeResponse {
                        body_json_ty: Some(_),
                        ..
                    }
                    | IrInstr::TensorCosineSim { .. }
                    | IrInstr::TensorL2Norm { .. }
                    | IrInstr::TensorTopk { .. }
                    | IrInstr::JsonStringify { .. }
                    | IrInstr::ConfigToJson { .. }
                    | IrInstr::JsonParse { .. }
                    | IrInstr::DbOp { .. }
            )
        })
    })
}

pub(super) fn program_uses_dl(program: &IrProgram) -> bool {
    program.functions.iter().any(|func| {
        func.instrs.iter().any(|instr| {
            matches!(
                instr,
                IrInstr::FfiOp {
                    op: crate::ir::FfiOpKind::DlOpen
                        | crate::ir::FfiOpKind::DlSym
                        | crate::ir::FfiOpKind::DlClose,
                    ..
                }
            )
        })
    })
}

pub(super) fn program_uses_sys(program: &IrProgram) -> bool {
    if program_uses_os(program)
        || program_uses_http(program)
        || program_uses_mcp(program)
        || program_uses_prod(program)
        || program_uses_conc(program)
        || program_uses_unix(program)
        || program_uses_net(program)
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
                | IrInstr::BytesOp { .. }
                | IrInstr::BytesSet { .. }
                | IrInstr::BytesMutOp { .. }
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
                IrInstr::FfiCallback { ret_ty, .. } if *ret_ty == IrType::Str => {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

pub(super) fn collect_program_root_types(program: &IrProgram) -> Vec<IrType> {
    let mut roots = Vec::new();
    for ef in &program.extern_fns {
        for pty in &ef.params {
            roots.push(pty.clone());
        }
        if ef.ret_ty != IrType::Void {
            roots.push(ef.ret_ty.clone());
        }
    }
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
                IrInstr::StrOp { out_ty, .. }
                | IrInstr::FsOp { out_ty, .. }
                | IrInstr::TermOp { out_ty, .. }
                | IrInstr::PtyOp { out_ty, .. }
                | IrInstr::SysAiOp { out_ty, .. }
                | IrInstr::BytesOp { out_ty, .. } => {
                    roots.push(out_ty.clone());
                }
                IrInstr::BytesSet { .. } | IrInstr::BytesMutOp { .. } => {
                    roots.push(IrType::Bytes);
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
                IrInstr::IoReadExact { .. } => {
                    roots.push(IrType::Option(Box::new(IrType::Bytes)));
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
                IrInstr::HttpBinaryOp { out_ty, .. } => {
                    roots.push(out_ty.clone());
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
                IrInstr::JsonParse { target_ty, try_mode, .. } => {
                    roots.push(target_ty.clone());
                    if *try_mode {
                        roots.push(IrType::Result(Box::new(target_ty.clone()), Box::new(IrType::Str)));
                    }
                }
                IrInstr::TimeOp { out_ty, .. }
                | IrInstr::MathOp { out_ty, .. }
                | IrInstr::CryptoOp { out_ty, .. }
                | IrInstr::RegexOp { out_ty, .. }
                | IrInstr::ArchiveOp { out_ty, .. }
                | IrInstr::TensorCosineSim { out_ty, .. }
                | IrInstr::TensorL2Norm { out_ty, .. }
                | IrInstr::DbOp { out_ty, .. }
                    if *out_ty != IrType::Void =>
                {
                    roots.push(out_ty.clone());
                }
                IrInstr::Spawn {
                    arg_tys, ret_ty, ..
                } => {
                    for at in arg_tys {
                        roots.push(at.clone());
                    }
                    if *ret_ty != IrType::Void {
                        roots.push(ret_ty.clone());
                    }
                    roots.push(IrType::Task(Box::new(ret_ty.clone())));
                }
                IrInstr::Join { ret_ty, .. } => {
                    if *ret_ty != IrType::Void {
                        roots.push(ret_ty.clone());
                    }
                }
                IrInstr::ChanNew { elem_ty, .. } | IrInstr::ChanSend { elem_ty, .. } => {
                    roots.push(elem_ty.clone());
                    roots.push(IrType::Chan(Box::new(elem_ty.clone())));
                }
                IrInstr::ChanRecv { elem_ty, .. } => {
                    roots.push(IrType::Option(Box::new(elem_ty.clone())));
                }
                IrInstr::MutexNew { elem_ty, .. } | IrInstr::MutexOp { elem_ty, .. } => {
                    roots.push(elem_ty.clone());
                    roots.push(IrType::Mutex(Box::new(elem_ty.clone())));
                }
                IrInstr::RwLockNew { elem_ty, .. } | IrInstr::RwLockOp { elem_ty, .. } => {
                    roots.push(elem_ty.clone());
                    roots.push(IrType::RwLock(Box::new(elem_ty.clone())));
                }
                IrInstr::AtomicNew { kind, .. } => {
                    roots.push(match kind {
                        crate::ir::AtomicKind::I64 => IrType::AtomicI64,
                        crate::ir::AtomicKind::Bool => IrType::AtomicBool,
                        crate::ir::AtomicKind::F64 => IrType::AtomicF64,
                    });
                }
                IrInstr::AtomicOp { kind, .. } => {
                    roots.push(match kind {
                        crate::ir::AtomicKind::I64 => IrType::AtomicI64,
                        crate::ir::AtomicKind::Bool => IrType::AtomicBool,
                        crate::ir::AtomicKind::F64 => IrType::AtomicF64,
                    });
                }
                IrInstr::SelectWait { arms, .. } => {
                    for arm in arms {
                        match arm {
                            crate::ir::IrSelectArm::ChanRecv { elem_ty, .. } => {
                                roots.push(IrType::Option(Box::new(elem_ty.clone())));
                            }
                            crate::ir::IrSelectArm::UnixAccept { .. } => {
                                roots.push(IrType::Option(Box::new(IrType::UnixStream)));
                            }
                            crate::ir::IrSelectArm::TcpAccept { .. } => {
                                roots.push(IrType::Option(Box::new(IrType::TcpStream)));
                            }
                            crate::ir::IrSelectArm::WsAccept { .. } => {
                                roots.push(IrType::Option(Box::new(IrType::WsConn)));
                            }
                            crate::ir::IrSelectArm::WsRecv { .. } => {
                                roots.push(IrType::Option(Box::new(IrType::Bytes)));
                            }
                            crate::ir::IrSelectArm::UnixReadLine { .. }
                            | crate::ir::IrSelectArm::TcpReadLine { .. }
                            | crate::ir::IrSelectArm::ChildReadLine { .. } => {
                                roots.push(IrType::Option(Box::new(IrType::Str)));
                            }
                            crate::ir::IrSelectArm::Timeout { .. }
                            | crate::ir::IrSelectArm::Default => {}
                        }
                    }
                }
                IrInstr::UnixListen { .. } => {
                    roots.push(IrType::UnixListener);
                }
                IrInstr::UnixConnect { .. } => {
                    roots.push(IrType::UnixStream);
                }
                IrInstr::UnixOp { out_ty, .. } if *out_ty != IrType::Void => {
                    roots.push(out_ty.clone());
                }
                IrInstr::NetOp { out_ty, .. } if *out_ty != IrType::Void => {
                    roots.push(out_ty.clone());
                }
                IrInstr::OsSignalChan { .. } => {
                    roots.push(IrType::Chan(Box::new(IrType::Str)));
                }
                IrInstr::ProcSpawn { .. } => {
                    roots.push(IrType::ChildProc);
                }
                IrInstr::ChildProcOp { out_ty, .. } if *out_ty != IrType::Void => {
                    roots.push(out_ty.clone());
                }
                IrInstr::HttpClientRequest {
                    headers,
                    return_response,
                    ..
                } => {
                    if headers.is_some() {
                        roots.push(IrType::Map(
                            Box::new(IrType::Str),
                            Box::new(IrType::Str),
                        ));
                    }
                    if *return_response {
                        roots.push(IrType::Response);
                    }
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
                    let _ = writeln!(out, "#ifndef MORA_SCHEMA_{}_DEFINED", s.name);
                    let _ = writeln!(out, "#define MORA_SCHEMA_{}_DEFINED", s.name);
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
                    let _ = writeln!(out, "}} MoraSchema_{};", s.name);
                    let _ = writeln!(out, "#endif\n");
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

pub(super) fn collect_ir_type_rec(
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

fn collect_c_header_schemas_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    if let IrType::Schema(name) = ty {
        if seen.contains(name) {
            return;
        }
        seen.insert(name.clone());
        if let Some(s) = schema_map.get(name) {
            for (_, ft) in &s.fields {
                collect_c_header_schemas_rec(ft, schema_map, seen, out);
            }
            if is_c_abi_type(ty, schema_map, false) {
                out.push(name.clone());
            }
        }
    }
}

pub(super) fn emit_c_header_schema_typedefs(
    out: &mut String,
    program: &IrProgram,
    schema_map: &BTreeMap<String, &IrSchema>,
) {
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    for ef in &program.extern_fns {
        for pt in &ef.params {
            collect_c_header_schemas_rec(pt, schema_map, &mut seen, &mut order);
        }
        collect_c_header_schemas_rec(&ef.ret_ty, schema_map, &mut seen, &mut order);
    }
    for func in &program.functions {
        if func.name == "main" || func.name.contains("::") {
            continue;
        }
        if func.params.iter().all(|(_, ty)| is_c_abi_type(ty, schema_map, false))
            && is_c_abi_type(&func.ret_ty, schema_map, true)
        {
            for (_, pt) in &func.params {
                collect_c_header_schemas_rec(pt, schema_map, &mut seen, &mut order);
            }
            collect_c_header_schemas_rec(&func.ret_ty, schema_map, &mut seen, &mut order);
        }
    }
    for name in order {
        if let Some(s) = schema_map.get(&name) {
            let _ = writeln!(out, "#ifndef MORA_SCHEMA_{}_DEFINED", s.name);
            let _ = writeln!(out, "#define MORA_SCHEMA_{}_DEFINED", s.name);
            let _ = writeln!(out, "typedef struct MoraSchema_{} {{", s.name);
            if s.fields.is_empty() {
                let _ = writeln!(out, "    int _empty;");
            } else {
                for (fname, fty) in &s.fields {
                    let _ = writeln!(out, "    {} f_{};", c_type(fty), fname);
                }
            }
            let _ = writeln!(out, "}} MoraSchema_{};", s.name);
            let _ = writeln!(out, "#endif\n");
        }
    }
}

