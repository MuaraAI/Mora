// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::Write;
use std::rc::Rc;

use crate::ast::{BinaryOp, UnaryOp};
use crate::autograd::{AutogradTape, GradRef, TapeOp};
use crate::diagnostic::RuntimeError;
use crate::ir::{BytesOpKind, GpuActivation, IrInstr, IrProgram, IrType, LabelId, Reg, VarId};
use crate::span::Span;
use crate::tensor::{ElementwiseOp, MatmulOut, Tensor};

#[derive(Debug, Clone)]
pub enum VmVal {
    Int(i64),
    Float(f32, Option<GradRef>),
    F64(f64),
    Bool(bool),
    Str(Rc<String>),
    Tensor(Rc<Tensor>),
    ShapeList(Vec<i64>),
    Schema {
        name: String,
        fields: Rc<BTreeMap<String, VmVal>>,
    },
    Bytes(Rc<Vec<u8>>),
    Void,
}

impl PartialEq for VmVal {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (VmVal::Int(a), VmVal::Int(b)) => a == b,
            (VmVal::Float(a, _), VmVal::Float(b, _)) => a == b,
            (VmVal::F64(a), VmVal::F64(b)) => a == b,
            (VmVal::Bool(a), VmVal::Bool(b)) => a == b,
            (VmVal::Str(a), VmVal::Str(b)) => a == b,
            (VmVal::Tensor(a), VmVal::Tensor(b)) => a == b,
            (VmVal::Bytes(a), VmVal::Bytes(b)) => a == b,
            (VmVal::ShapeList(a), VmVal::ShapeList(b)) => a == b,
            (
                VmVal::Schema {
                    name: na,
                    fields: fa,
                },
                VmVal::Schema {
                    name: nb,
                    fields: fb,
                },
            ) => na == nb && fa == fb,
            (VmVal::Void, VmVal::Void) => true,
            _ => false,
        }
    }
}

impl fmt::Display for VmVal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VmVal::Int(v) => write!(f, "{}", v),
            VmVal::Float(v, _) => write!(f, "{}", v),
            VmVal::F64(v) => write!(f, "{}", v),
            VmVal::Bool(v) => write!(f, "{}", v),
            VmVal::Str(s) => write!(f, "{}", s),
            VmVal::Bytes(b) => write!(f, "Bytes(len={})", b.len()),
            VmVal::ShapeList(dims) => {
                write!(f, "[")?;
                for (i, d) in dims.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", d)?;
                }
                write!(f, "]")
            }
            VmVal::Tensor(t) => {
                let dims: Vec<String> = t.shape.iter().map(|d| d.to_string()).collect();
                let preview_len = t.data.len().min(6);
                let preview: Vec<String> = t.data[..preview_len]
                    .iter()
                    .map(|v| format!("{:.4}", v))
                    .collect();
                let ellipsis = if t.data.len() > preview_len {
                    ", ..."
                } else {
                    ""
                };
                write!(
                    f,
                    "f32[{}]([{}{}])",
                    dims.join(", "),
                    preview.join(", "),
                    ellipsis
                )
            }
            VmVal::Schema { name, fields } => {
                write!(f, "{} {{ ", name)?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match v {
                        VmVal::Str(s) => write!(f, "{}: {:?}", k, s.as_str())?,
                        other => write!(f, "{}: {}", k, other)?,
                    }
                }
                write!(f, " }}")
            }
            VmVal::Void => write!(f, "()"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum VmOp {
    ArenaMark,
    ArenaReset,
    PromoteTensor {
        dst: Reg,
        src: Reg,
    },
    PromoteStr {
        dst: Reg,
        src: Reg,
    },
    ConstInt {
        dst: Reg,
        val: i64,
    },
    ConstFloat {
        dst: Reg,
        val: f32,
    },
    ConstF64 {
        dst: Reg,
        val: f64,
    },
    ConstBool {
        dst: Reg,
        val: bool,
    },
    ConstStr {
        dst: Reg,
        val: Rc<String>,
    },
    LoadVar {
        dst: Reg,
        var: VarId,
    },
    StoreVar {
        var: VarId,
        src: Reg,
    },
    Unary {
        dst: Reg,
        op: UnaryOp,
        src: Reg,
    },
    Binary {
        dst: Reg,
        op: BinaryOp,
        lhs: Reg,
        rhs: Reg,
    },
    TensorZeros {
        dst: Reg,
        dims: Vec<Reg>,
    },
    TensorOnes {
        dst: Reg,
        dims: Vec<Reg>,
    },
    TensorRand {
        dst: Reg,
        dims: Vec<Reg>,
    },
    TensorRelu {
        dst: Reg,
        src: Reg,
    },
    TensorTranspose {
        dst: Reg,
        src: Reg,
    },
    TensorReshape {
        dst: Reg,
        src: Reg,
        dims: Vec<Reg>,
    },
    TensorPermute {
        dst: Reg,
        src: Reg,
        axes: Vec<Reg>,
    },
    TensorConcat {
        dst: Reg,
        a: Reg,
        b: Reg,
        axis: Reg,
    },
    TensorSplit {
        dst: Reg,
        src: Reg,
        axis: Reg,
        chunks: Reg,
    },
    TensorExp {
        dst: Reg,
        src: Reg,
    },
    TensorLog {
        dst: Reg,
        src: Reg,
    },
    TensorSigmoid {
        dst: Reg,
        src: Reg,
    },
    TensorTanh {
        dst: Reg,
        src: Reg,
    },
    TensorSoftmax {
        dst: Reg,
        src: Reg,
    },
    TensorSilu {
        dst: Reg,
        src: Reg,
    },
    TensorL2Norm {
        dst: Reg,
        src: Reg,
    },
    ScalarSqrt {
        dst: Reg,
        src: Reg,
    },
    GpuMatmulFused {
        dst: Reg,
        lhs: Reg,
        rhs: Reg,
        bias: Option<Reg>,
        act: GpuActivation,
    },
    TensorRmsNorm {
        dst: Reg,
        x: Reg,
        weight: Reg,
        eps: Reg,
    },
    TensorEmbed {
        dst: Reg,
        table: Reg,
        id: Reg,
    },
    TensorRope {
        dst: Reg,
        x: Reg,
        pos: Reg,
        theta: Reg,
    },
    TensorCacheWrite {
        dst: Reg,
        cache: Reg,
        pos: Reg,
        row: Reg,
    },
    TensorKvAttention {
        dst: Reg,
        q: Reg,
        k_cache: Reg,
        v_cache: Reg,
        kv_len: Reg,
    },
    TensorCausalAttention {
        dst: Reg,
        q: Reg,
        k: Reg,
        v: Reg,
    },
    TensorArgmax {
        dst: Reg,
        src: Reg,
    },
    TensorSum {
        dst: Reg,
        src: Reg,
    },
    TensorMean {
        dst: Reg,
        src: Reg,
    },
    TensorMseLoss {
        dst: Reg,
        pred: Reg,
        target: Reg,
    },
    TensorCrossEntropy {
        dst: Reg,
        logits: Reg,
        targets: Reg,
    },
    TensorShape {
        dst: Reg,
        src: Reg,
    },
    ShapeLen {
        dst: Reg,
        src: Reg,
    },
    ShapeIndex {
        dst: Reg,
        src: Reg,
        idx: Reg,
    },
    StrLen {
        dst: Reg,
        src: Reg,
    },
    EnvGet {
        dst: Reg,
        key: Reg,
    },
    EnvGetOr {
        dst: Reg,
        key: Reg,
        default: Reg,
    },
    GgufMeta {
        dst: Reg,
        path: Reg,
        key: Reg,
    },
    GgufLoad {
        dst: Reg,
        path: Reg,
        name: Reg,
    },
    TensorConst {
        dst: Reg,
        shape: Vec<usize>,
        data: Vec<f32>,
    },
    AutogradReset,
    AutogradTrack {
        dst: Reg,
        src: Reg,
    },
    AutogradDetach {
        dst: Reg,
        src: Reg,
    },
    AutogradBackward {
        loss: Reg,
    },
    AutogradGrad {
        dst: Reg,
        src: Reg,
    },
    AssertTensorShape {
        src: Reg,
        expected_dims: Vec<Option<usize>>,
    },
    Assert {
        cond: Reg,
        message: Option<Reg>,
    },
    AssertEq {
        lhs: Reg,
        rhs: Reg,
    },
    AssertNear {
        lhs: Reg,
        rhs: Reg,
        tol: Reg,
    },
    BytesOp {
        dst: Reg,
        op: BytesOpKind,
        args: Vec<Reg>,
    },
    CastInt {
        dst: Reg,
        src: Reg,
    },
    CastFloat {
        dst: Reg,
        src: Reg,
    },
    CastF64 {
        dst: Reg,
        src: Reg,
    },
    ToStr {
        dst: Reg,
        src: Reg,
    },
    StructInit {
        dst: Reg,
        schema: String,
        fields: Vec<(String, Reg)>,
    },
    FieldGet {
        dst: Reg,
        obj: Reg,
        field: String,
    },
    FieldSet {
        var: VarId,
        path: Vec<String>,
        val: Reg,
    },
    Call {
        dst: Reg,
        fn_idx: usize,
        args: Vec<Reg>,
        has_ret: bool,
    },
    CallMutSelf {
        dst: Reg,
        fn_idx: usize,
        var: VarId,
        path: Vec<String>,
        args: Vec<Reg>,
        has_ret: bool,
    },
    Print {
        src: Reg,
    },
    Jump(usize),
    JumpIfFalse {
        cond: Reg,
        target: usize,
    },
    PushDefer(usize),
    PopDefer,
    HandlerEnd,
    Ret(Option<Reg>),
}

#[derive(Debug, Clone)]
pub struct BytecodeFn {
    pub name: String,
    pub mut_self: bool,
    pub param_vars: Vec<VarId>,
    pub num_locals: usize,
    pub num_regs: usize,
    pub code: Vec<VmOp>,
    pub instr_spans: Vec<Option<Span>>,
}

#[derive(Debug, Clone)]
pub struct BytecodeProgram {
    pub functions: Vec<BytecodeFn>,
    pub fn_indices: HashMap<String, usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VmStats {
    pub instructions_executed: u64,
    pub arena_marks: u64,
    pub arena_resets: u64,
    pub promoted_returns: u64,
}

pub fn compile_bytecode(ir: &IrProgram) -> Result<BytecodeProgram, RuntimeError> {
    let mut fn_indices = HashMap::new();
    for (idx, func) in ir.functions.iter().enumerate() {
        fn_indices.insert(func.name.clone(), idx);
    }

    let mut functions = Vec::with_capacity(ir.functions.len());
    for func in &ir.functions {
        // Pre-resolve label targets to bytecode offsets before lowering jump instructions.
        let mut label_pcs: HashMap<LabelId, usize> = HashMap::new();
        let mut pc = 0usize;
        for instr in &func.instrs {
            match instr {
                IrInstr::Label(lbl) => {
                    label_pcs.insert(*lbl, pc);
                }
                IrInstr::LoopStart { .. } | IrInstr::LoopEnd { .. } => {}
                _ => {
                    pc += 1;
                }
            }
        }

        let mut code = Vec::with_capacity(pc);
        let mut instr_spans = Vec::with_capacity(pc);
        for (index, instr) in func.instrs.iter().enumerate() {
            let span = func.instr_spans.get(index).copied().flatten();
            match instr {
                IrInstr::Label(_) | IrInstr::LoopStart { .. } | IrInstr::LoopEnd { .. } => {}
                IrInstr::ArenaMark { .. } => code.push(VmOp::ArenaMark),
                IrInstr::ArenaReset { .. } => code.push(VmOp::ArenaReset),
                IrInstr::PromoteTensor { dst, src } => {
                    code.push(VmOp::PromoteTensor {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::PromoteStr { dst, src } => {
                    code.push(VmOp::PromoteStr {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::ConstInt { dst, val } => code.push(VmOp::ConstInt {
                    dst: *dst,
                    val: *val,
                }),
                IrInstr::ConstFloat { dst, val } => code.push(VmOp::ConstFloat {
                    dst: *dst,
                    val: *val,
                }),
                IrInstr::ConstF64 { dst, val } => code.push(VmOp::ConstF64 {
                    dst: *dst,
                    val: *val,
                }),
                IrInstr::ConstBool { dst, val } => code.push(VmOp::ConstBool {
                    dst: *dst,
                    val: *val,
                }),
                IrInstr::ConstStr { dst, val } => code.push(VmOp::ConstStr {
                    dst: *dst,
                    val: Rc::new(val.clone()),
                }),
                IrInstr::LoadVar { dst, var, .. } => {
                    code.push(VmOp::LoadVar {
                        dst: *dst,
                        var: *var,
                    });
                }
                IrInstr::StoreVar { var, src, .. } => {
                    code.push(VmOp::StoreVar {
                        var: *var,
                        src: *src,
                    });
                }
                IrInstr::Unary { dst, op, src, .. } => code.push(VmOp::Unary {
                    dst: *dst,
                    op: *op,
                    src: *src,
                }),
                IrInstr::Binary {
                    dst, op, lhs, rhs, ..
                } => code.push(VmOp::Binary {
                    dst: *dst,
                    op: *op,
                    lhs: *lhs,
                    rhs: *rhs,
                }),
                IrInstr::TensorZeros { dst, dims, .. } => code.push(VmOp::TensorZeros {
                    dst: *dst,
                    dims: dims.clone(),
                }),
                IrInstr::TensorOnes { dst, dims, .. } => code.push(VmOp::TensorOnes {
                    dst: *dst,
                    dims: dims.clone(),
                }),
                IrInstr::TensorRand { dst, dims, .. } => code.push(VmOp::TensorRand {
                    dst: *dst,
                    dims: dims.clone(),
                }),
                IrInstr::TensorRelu { dst, src, .. } => {
                    code.push(VmOp::TensorRelu {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorTranspose { dst, src, .. } => {
                    code.push(VmOp::TensorTranspose {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorReshape { dst, src, dims, .. } => {
                    code.push(VmOp::TensorReshape {
                        dst: *dst,
                        src: *src,
                        dims: dims.clone(),
                    });
                }
                IrInstr::TensorPermute { dst, src, axes, .. } => {
                    code.push(VmOp::TensorPermute {
                        dst: *dst,
                        src: *src,
                        axes: axes.clone(),
                    });
                }
                IrInstr::TensorConcat {
                    dst, a, b, axis, ..
                } => {
                    code.push(VmOp::TensorConcat {
                        dst: *dst,
                        a: *a,
                        b: *b,
                        axis: *axis,
                    });
                }
                IrInstr::TensorSplit {
                    dst,
                    src,
                    axis,
                    chunks,
                    ..
                } => {
                    code.push(VmOp::TensorSplit {
                        dst: *dst,
                        src: *src,
                        axis: *axis,
                        chunks: *chunks,
                    });
                }
                IrInstr::TensorExp { dst, src, .. } => {
                    code.push(VmOp::TensorExp {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorLog { dst, src, .. } => {
                    code.push(VmOp::TensorLog {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorSigmoid { dst, src, .. } => {
                    code.push(VmOp::TensorSigmoid {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorTanh { dst, src, .. } => {
                    code.push(VmOp::TensorTanh {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorSoftmax { dst, src, .. } => {
                    code.push(VmOp::TensorSoftmax {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorSilu { dst, src, .. } => {
                    code.push(VmOp::TensorSilu {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorL2Norm { dst, src, .. } => {
                    code.push(VmOp::TensorL2Norm {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::MathOp {
                    dst,
                    op: crate::ir::MathOpKind::Sqrt,
                    args,
                    ..
                } => {
                    code.push(VmOp::ScalarSqrt {
                        dst: *dst,
                        src: args[0],
                    });
                }
                IrInstr::GpuMatmulFused {
                    dst,
                    lhs,
                    rhs,
                    bias,
                    act,
                    ..
                } => {
                    code.push(VmOp::GpuMatmulFused {
                        dst: *dst,
                        lhs: *lhs,
                        rhs: *rhs,
                        bias: *bias,
                        act: *act,
                    });
                }
                IrInstr::TensorRmsNorm {
                    dst,
                    x,
                    weight,
                    eps,
                    ..
                } => {
                    code.push(VmOp::TensorRmsNorm {
                        dst: *dst,
                        x: *x,
                        weight: *weight,
                        eps: *eps,
                    });
                }
                IrInstr::TensorEmbed { dst, table, id, .. } => {
                    code.push(VmOp::TensorEmbed {
                        dst: *dst,
                        table: *table,
                        id: *id,
                    });
                }
                IrInstr::TensorRope {
                    dst, x, pos, theta, ..
                } => {
                    code.push(VmOp::TensorRope {
                        dst: *dst,
                        x: *x,
                        pos: *pos,
                        theta: *theta,
                    });
                }
                IrInstr::TensorCacheWrite {
                    dst,
                    cache,
                    pos,
                    row,
                    ..
                } => {
                    code.push(VmOp::TensorCacheWrite {
                        dst: *dst,
                        cache: *cache,
                        pos: *pos,
                        row: *row,
                    });
                }
                IrInstr::TensorKvAttention {
                    dst,
                    q,
                    k_cache,
                    v_cache,
                    kv_len,
                    ..
                } => {
                    code.push(VmOp::TensorKvAttention {
                        dst: *dst,
                        q: *q,
                        k_cache: *k_cache,
                        v_cache: *v_cache,
                        kv_len: *kv_len,
                    });
                }
                IrInstr::TensorCausalAttention { dst, q, k, v, .. } => {
                    code.push(VmOp::TensorCausalAttention {
                        dst: *dst,
                        q: *q,
                        k: *k,
                        v: *v,
                    });
                }
                IrInstr::TensorArgmax { dst, src } => {
                    code.push(VmOp::TensorArgmax {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorSum { dst, src } => {
                    code.push(VmOp::TensorSum {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorMean { dst, src } => {
                    code.push(VmOp::TensorMean {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::TensorMseLoss { dst, pred, target } => {
                    code.push(VmOp::TensorMseLoss {
                        dst: *dst,
                        pred: *pred,
                        target: *target,
                    });
                }
                IrInstr::TensorCrossEntropy {
                    dst,
                    logits,
                    targets,
                } => {
                    code.push(VmOp::TensorCrossEntropy {
                        dst: *dst,
                        logits: *logits,
                        targets: *targets,
                    });
                }
                IrInstr::TensorShape { dst, src } => {
                    code.push(VmOp::TensorShape {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::ShapeLen { dst, src } => {
                    code.push(VmOp::ShapeLen {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::ShapeIndex { dst, src, idx } => {
                    code.push(VmOp::ShapeIndex {
                        dst: *dst,
                        src: *src,
                        idx: *idx,
                    });
                }
                IrInstr::StrLen { dst, src } => {
                    code.push(VmOp::StrLen {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::EnvGet { dst, key, .. } => {
                    code.push(VmOp::EnvGet {
                        dst: *dst,
                        key: *key,
                    });
                }
                IrInstr::EnvGetOr {
                    dst, key, default, ..
                } => {
                    code.push(VmOp::EnvGetOr {
                        dst: *dst,
                        key: *key,
                        default: *default,
                    });
                }
                IrInstr::GgufMeta { dst, path, key, .. } => {
                    code.push(VmOp::GgufMeta {
                        dst: *dst,
                        path: *path,
                        key: *key,
                    });
                }
                IrInstr::GgufLoad {
                    dst, path, name, ..
                } => {
                    code.push(VmOp::GgufLoad {
                        dst: *dst,
                        path: *path,
                        name: *name,
                    });
                }
                IrInstr::GgufSave { .. } | IrInstr::GgufSetMeta { .. } => {
                    return Err(RuntimeError::new(
                        "vm",
                        "gguf.save / gguf.set_meta tidak didukung di VM tensor",
                    ));
                }
                IrInstr::TensorConst {
                    dst, shape, data, ..
                } => {
                    code.push(VmOp::TensorConst {
                        dst: *dst,
                        shape: shape.clone(),
                        data: data.clone(),
                    });
                }
                IrInstr::AutogradReset => {
                    code.push(VmOp::AutogradReset);
                }
                IrInstr::AutogradTrack { dst, src, .. } => {
                    code.push(VmOp::AutogradTrack {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::AutogradDetach { dst, src, .. } => {
                    code.push(VmOp::AutogradDetach {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::AutogradBackward { loss } => {
                    code.push(VmOp::AutogradBackward { loss: *loss });
                }
                IrInstr::AutogradGrad { dst, src, .. } => {
                    code.push(VmOp::AutogradGrad {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::AssertTensorShape { src, expected_dims } => {
                    code.push(VmOp::AssertTensorShape {
                        src: *src,
                        expected_dims: expected_dims.clone(),
                    });
                }
                IrInstr::Assert { cond, message } => {
                    code.push(VmOp::Assert {
                        cond: *cond,
                        message: *message,
                    });
                }
                IrInstr::AssertEq { lhs, rhs, .. } => {
                    code.push(VmOp::AssertEq {
                        lhs: *lhs,
                        rhs: *rhs,
                    });
                }
                IrInstr::AssertNear { lhs, rhs, tol } => {
                    code.push(VmOp::AssertNear {
                        lhs: *lhs,
                        rhs: *rhs,
                        tol: *tol,
                    });
                }
                IrInstr::BytesOp { dst, op, args, .. } => match op {
                    BytesOpKind::FromList | BytesOpKind::ToList | BytesOpKind::Get => {
                        return Err(RuntimeError::new(
                            "native",
                            "bytes.from_list/to_list/get membutuhkan list/Option dan belum didukung di --vm; gunakan interpreter atau --native",
                        ));
                    }
                    _ => {
                        code.push(VmOp::BytesOp {
                            dst: *dst,
                            op: *op,
                            args: args.clone(),
                        });
                    }
                },
                IrInstr::CastInt { dst, src, .. } => {
                    code.push(VmOp::CastInt {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::CastFloat { dst, src, .. } => {
                    code.push(VmOp::CastFloat {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::CastF64 { dst, src, .. } => {
                    code.push(VmOp::CastF64 {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::ToStr { dst, src, .. } => {
                    code.push(VmOp::ToStr {
                        dst: *dst,
                        src: *src,
                    });
                }
                IrInstr::StructInit {
                    dst,
                    schema,
                    fields,
                } => {
                    code.push(VmOp::StructInit {
                        dst: *dst,
                        schema: schema.clone(),
                        fields: fields.iter().map(|(n, r, _)| (n.clone(), *r)).collect(),
                    });
                }
                IrInstr::FieldGet {
                    dst,
                    obj,
                    schema,
                    field,
                    ..
                } => {
                    if schema == "ProcResult" {
                        return Err(RuntimeError::new(
                            "native",
                            "fitur ProcResult belum didukung di --vm; gunakan interpreter atau --native",
                        ));
                    }
                    code.push(VmOp::FieldGet {
                        dst: *dst,
                        obj: *obj,
                        field: field.clone(),
                    });
                }
                IrInstr::FieldSet { var, path, val, .. } => {
                    let mut field_names = Vec::with_capacity(path.len());
                    for step in path {
                        match step {
                            crate::ir::IrLValueStep::Field { field, .. } => {
                                field_names.push(field.clone());
                            }
                            crate::ir::IrLValueStep::Index { .. }
                            | crate::ir::IrLValueStep::MapIndex { .. } => {
                                return Err(RuntimeError::new(
                                    "native",
                                    "mutasi elemen list[T] / map[K, V] belum didukung di --vm; gunakan interpreter atau --native",
                                ));
                            }
                        }
                    }
                    code.push(VmOp::FieldSet {
                        var: *var,
                        path: field_names,
                        val: *val,
                    });
                }
                IrInstr::ListNew { .. }
                | IrInstr::ListLen { .. }
                | IrInstr::ListGet { .. }
                | IrInstr::ListSet { .. }
                | IrInstr::ListPush { .. }
                | IrInstr::ListAppend { .. }
                | IrInstr::ShapeToList { .. }
                | IrInstr::StrOp { .. }
                | IrInstr::MapNew { .. }
                | IrInstr::MapLen { .. }
                | IrInstr::MapGet { .. }
                | IrInstr::MapGetOr { .. }
                | IrInstr::MapHas { .. }
                | IrInstr::MapSet { .. }
                | IrInstr::MapRemove { .. }
                | IrInstr::MapKeys { .. }
                | IrInstr::MapValues { .. }
                | IrInstr::FsOp { .. }
                | IrInstr::TermOp { .. }
                | IrInstr::PtyOp { .. }
                | IrInstr::SysAiOp { .. }
                | IrInstr::OsArgs { .. }
                | IrInstr::OsExit { .. }
                | IrInstr::OsPid { .. }
                | IrInstr::OsChmod { .. }
                | IrInstr::ProcRun { .. }
                | IrInstr::Eprint { .. }
                | IrInstr::IoReadLine { .. }
                | IrInstr::IoReadExact { .. }
                | IrInstr::IoWriteBytes { .. }
                | IrInstr::TimeOp { .. }
                | IrInstr::MathOp { .. }
                | IrInstr::CryptoOp { .. }
                | IrInstr::RegexOp { .. }
                | IrInstr::ArchiveOp { .. }
                | IrInstr::OsSignalChan { .. }
                | IrInstr::ProcSpawn { .. }
                | IrInstr::ChildProcOp { .. }
                | IrInstr::FfiOp { .. }
                | IrInstr::HttpQueryParam { .. }
                | IrInstr::HttpBinaryOp { .. }
                | IrInstr::TensorCosineSim { .. }
                | IrInstr::TensorTopk { .. }
                | IrInstr::JsonStringify { .. }
                | IrInstr::ConfigToJson { .. }
                | IrInstr::JsonParse { .. }
                | IrInstr::DbOp { .. }
                | IrInstr::TensorIndex { .. }
                | IrInstr::HttpHeaderGet { .. }
                | IrInstr::HttpMakeResponse { .. }
                | IrInstr::HttpSseResponse { .. }
                | IrInstr::HttpServe { .. }
                | IrInstr::McpRegisterTool { .. }
                | IrInstr::McpDispatchJsonrpc { .. }
                | IrInstr::McpServeStdio { .. }
                | IrInstr::McpServeHttp { .. } => {
                    return Err(RuntimeError::new(
                        "native",
                        "fitur list[T] / map[K, V] / str.* / fs.* / os.* / proc.* / io.* belum didukung di --vm; gunakan interpreter atau --native",
                    ));
                }
                IrInstr::OptionSome { .. }
                | IrInstr::OptionNone { .. }
                | IrInstr::ResultOk { .. }
                | IrInstr::ResultErr { .. }
                | IrInstr::EnumInit { .. }
                | IrInstr::SumTag { .. }
                | IrInstr::SumField { .. } => {
                    return Err(RuntimeError::new(
                        "native",
                        "fitur enum / Option / Result / match / '?' belum didukung di --vm; gunakan interpreter atau --native",
                    ));
                }
                IrInstr::Call {
                    dst,
                    func: callee,
                    args,
                    ret_ty,
                    ..
                } => {
                    let &fn_idx = fn_indices.get(callee).ok_or_else(|| {
                        RuntimeError::new("runtime", format!("fungsi '{}' tidak ada di VM", callee))
                    })?;
                    code.push(VmOp::Call {
                        dst: *dst,
                        fn_idx,
                        args: args.iter().map(|(r, _)| *r).collect(),
                        has_ret: *ret_ty != IrType::Void,
                    });
                }
                IrInstr::CallMutSelf {
                    dst,
                    func: callee,
                    target_var,
                    target_path,
                    args,
                    ret_ty,
                    ..
                } => {
                    let &fn_idx = fn_indices.get(callee).ok_or_else(|| {
                        RuntimeError::new("runtime", format!("fungsi '{}' tidak ada di VM", callee))
                    })?;
                    let mut field_names = Vec::with_capacity(target_path.len());
                    for step in target_path {
                        match step {
                            crate::ir::IrLValueStep::Field { field, .. } => {
                                field_names.push(field.clone());
                            }
                            crate::ir::IrLValueStep::Index { .. }
                            | crate::ir::IrLValueStep::MapIndex { .. } => {
                                return Err(RuntimeError::new(
                                    "native",
                                    "mutasi elemen list[T] / map[K, V] belum didukung di --vm; gunakan interpreter atau --native",
                                ));
                            }
                        }
                    }
                    code.push(VmOp::CallMutSelf {
                        dst: *dst,
                        fn_idx,
                        var: *target_var,
                        path: field_names,
                        args: args.iter().map(|(r, _)| *r).collect(),
                        has_ret: *ret_ty != IrType::Void,
                    });
                }
                IrInstr::ExternCall { func: callee, .. } => {
                    return Err(RuntimeError::new(
                        "runtime",
                        format!(
                            "fungsi extern '{}' hanya dapat dijalankan lewat `mora build --native` atau `--shared`",
                            callee
                        ),
                    ));
                }
                IrInstr::FfiCallback { func: cb_fn, .. } => {
                    return Err(RuntimeError::new(
                        "native",
                        format!(
                            "'ffi.callback({})' hanya dapat dijalankan lewat `mora build --native` atau `--shared`",
                            cb_fn
                        ),
                    ));
                }
                IrInstr::Print { src, .. } => code.push(VmOp::Print { src: *src }),
                IrInstr::Jump(lbl) => {
                    let &target = label_pcs.get(lbl).ok_or_else(|| {
                        RuntimeError::new(
                            "runtime",
                            format!("label '{}' tidak ditemukan di VM", lbl),
                        )
                    })?;
                    code.push(VmOp::Jump(target));
                }
                IrInstr::JumpIfFalse { cond, target: lbl } => {
                    let &target = label_pcs.get(lbl).ok_or_else(|| {
                        RuntimeError::new(
                            "runtime",
                            format!("label '{}' tidak ditemukan di VM", lbl),
                        )
                    })?;
                    code.push(VmOp::JumpIfFalse {
                        cond: *cond,
                        target,
                    });
                }
                IrInstr::PushDefer(lbl) => {
                    let &target = label_pcs.get(lbl).ok_or_else(|| {
                        RuntimeError::new(
                            "runtime",
                            format!("label handler defer {} tidak ditemukan", lbl.0),
                        )
                    })?;
                    code.push(VmOp::PushDefer(target));
                }
                IrInstr::PopDefer => code.push(VmOp::PopDefer),
                IrInstr::HandlerEnd => code.push(VmOp::HandlerEnd),
                IrInstr::Return(opt) => code.push(VmOp::Ret(opt.as_ref().map(|(r, _)| *r))),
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
                | IrInstr::UnixListen { .. }
                | IrInstr::UnixConnect { .. }
                | IrInstr::UnixOp { .. }
                | IrInstr::NetOp { .. }
                | IrInstr::HttpClientRequest { .. }
                | IrInstr::BytesSet { .. }
                | IrInstr::BytesMutOp { .. } => {
                    return Err(RuntimeError::new(
                        "native",
                        "operasi konkurensi/IPC/HTTP client/Bytes tidak didukung di VM tensor sinkron",
                    ));
                }
                IrInstr::MakeClosure { .. } | IrInstr::CallClosure { .. } => {
                    let err = RuntimeError::new(
                        "native",
                        "closure belum didukung di --vm; gunakan `mora run` atau `--native`",
                    );
                    return Err(match span {
                        Some(span) => err.with_span(span),
                        None => err,
                    });
                }
            }
            instr_spans.resize(code.len(), span);
        }

        functions.push(BytecodeFn {
            name: func.name.clone(),
            mut_self: func.mut_self,
            param_vars: func.params.iter().map(|(v, _)| *v).collect(),
            num_locals: func.locals.len(),
            num_regs: func.num_regs,
            code,
            instr_spans,
        });
    }

    Ok(BytecodeProgram {
        functions,
        fn_indices,
    })
}

fn read_vm_lvalue<'a>(mut cur: &'a VmVal, path: &[String]) -> Result<&'a VmVal, RuntimeError> {
    for fname in path {
        let VmVal::Schema { name, fields } = cur else {
            return Err(RuntimeError::new("runtime", "akses field VM butuh schema"));
        };
        cur = fields.get(fname).ok_or_else(|| {
            RuntimeError::new(
                "runtime",
                format!("schema '{}' tidak memiliki field '{}'", name, fname),
            )
        })?;
    }
    Ok(cur)
}

fn write_back_vm_lvalue(
    locals: &mut [VmVal],
    var: VarId,
    path: &[String],
    new_val: VmVal,
) -> Result<(), RuntimeError> {
    if path.is_empty() {
        locals[var.0] = new_val;
        return Ok(());
    }
    let mut cur = &mut locals[var.0];
    for (i, fname) in path.iter().enumerate() {
        let VmVal::Schema {
            ref name,
            ref mut fields,
        } = cur
        else {
            return Err(RuntimeError::new("runtime", "field set VM butuh schema"));
        };
        let map = Rc::make_mut(fields);
        if i + 1 == path.len() {
            map.insert(fname.clone(), new_val);
            return Ok(());
        } else {
            let sname = name.clone();
            cur = map.get_mut(fname).ok_or_else(|| {
                RuntimeError::new(
                    "runtime",
                    format!("schema '{}' tidak memiliki field '{}'", sname, fname),
                )
            })?;
        }
    }
    Ok(())
}

struct VmFrame {
    fn_idx: usize,
    pc: usize,
    regs: Vec<VmVal>,
    locals: Vec<VmVal>,
    ret_dst: Option<Reg>,
    mut_self_target: Option<(VarId, Vec<String>)>,
    handlers: Vec<usize>,
}

pub fn run_vm_stdout(prog: &BytecodeProgram) -> Result<VmStats, RuntimeError> {
    let mut out = std::io::stdout().lock();
    run_vm(prog, &mut out)
}

pub fn run_vm(prog: &BytecodeProgram, output: &mut dyn Write) -> Result<VmStats, RuntimeError> {
    let mut span = None;
    run_vm_inner(prog, output, &mut span).map_err(|err| match span {
        Some(span) => err.with_span(span),
        None => err,
    })
}

fn run_vm_inner(
    prog: &BytecodeProgram,
    output: &mut dyn Write,
    current_span: &mut Option<Span>,
) -> Result<VmStats, RuntimeError> {
    let &main_idx = prog.fn_indices.get("main").ok_or_else(|| {
        RuntimeError::new("runtime", "fungsi 'main()' tidak ditemukan untuk VM")
            .with_help("tambahkan `fn main() { ... }`")
    })?;

    let main_fn = &prog.functions[main_idx];
    let mut frames = vec![VmFrame {
        fn_idx: main_idx,
        pc: 0,
        regs: vec![VmVal::Void; main_fn.num_regs],
        locals: vec![VmVal::Void; main_fn.num_locals],
        ret_dst: None,
        mut_self_target: None,
        handlers: Vec::new(),
    }];
    let mut stats = VmStats::default();
    let mut tape = AutogradTape::new();

    match run_vm_loop(
        prog,
        &mut frames,
        &mut stats,
        &mut tape,
        output,
        current_span,
        false,
    ) {
        Ok(_) => Ok(stats),
        Err(original) => {
            let error_span = *current_span;
            if original.exit_code.is_none() {
                unwind_frames(
                    prog,
                    &mut frames,
                    &mut stats,
                    &mut tape,
                    output,
                    current_span,
                );
            }
            Err(match error_span {
                Some(span) => original.with_span(span),
                None => original,
            })
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VmLoopEnd {
    Program,
    Handler,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VmOpFlow {
    Normal,
    Exit,
    HandlerEnd,
}

fn run_vm_loop(
    prog: &BytecodeProgram,
    frames: &mut Vec<VmFrame>,
    stats: &mut VmStats,
    tape: &mut AutogradTape,
    output: &mut dyn Write,
    current_span: &mut Option<Span>,
    stop_on_handler_end: bool,
) -> Result<VmLoopEnd, RuntimeError> {
    while !frames.is_empty() {
        let idx = frames.len() - 1;
        let func = &prog.functions[frames[idx].fn_idx];
        if frames[idx].pc >= func.code.len() {
            let popped = frames
                .pop()
                .ok_or_else(|| RuntimeError::new("runtime", "call stack VM kosong"))?;
            if let Some((caller_var, path)) = popped.mut_self_target {
                let updated_self = prog.functions[popped.fn_idx]
                    .param_vars
                    .first()
                    .and_then(|vid| popped.locals.get(vid.0))
                    .cloned();
                if let (Some(caller), Some(new_self)) = (frames.last_mut(), updated_self) {
                    write_back_vm_lvalue(&mut caller.locals, caller_var, &path, new_self)?;
                }
            }
            continue;
        }

        *current_span = func.instr_spans.get(frames[idx].pc).copied().flatten();
        let op = func.code[frames[idx].pc].clone();
        frames[idx].pc += 1;
        stats.instructions_executed += 1;
        match execute_vm_op(prog, frames, idx, stats, tape, output, op)? {
            VmOpFlow::Normal => {}
            VmOpFlow::Exit => return Ok(VmLoopEnd::Program),
            VmOpFlow::HandlerEnd => {
                return Ok(if stop_on_handler_end {
                    VmLoopEnd::Handler
                } else {
                    VmLoopEnd::Program
                });
            }
        }
    }
    Ok(VmLoopEnd::Program)
}

fn unwind_frames(
    prog: &BytecodeProgram,
    frames: &mut Vec<VmFrame>,
    stats: &mut VmStats,
    tape: &mut AutogradTape,
    output: &mut dyn Write,
    current_span: &mut Option<Span>,
) {
    loop {
        let Some(idx) = frames.len().checked_sub(1) else {
            return;
        };
        match frames[idx].handlers.pop() {
            Some(pc) => {
                frames[idx].pc = pc;
                let _ = run_vm_loop(prog, frames, stats, tape, output, current_span, true);
            }
            None => {
                frames.pop();
            }
        }
    }
}

fn execute_vm_op(
    prog: &BytecodeProgram,
    frames: &mut Vec<VmFrame>,
    idx: usize,
    stats: &mut VmStats,
    tape: &mut AutogradTape,
    output: &mut dyn Write,
    op: VmOp,
) -> Result<VmOpFlow, RuntimeError> {
    let frame = &mut frames[idx];
        match op {
            VmOp::ArenaMark => stats.arena_marks += 1,
            VmOp::ArenaReset => stats.arena_resets += 1,
            VmOp::PromoteTensor { dst, src } => {
                stats.promoted_returns += 1;
                frame.regs[dst.0] = frame.regs[src.0].clone();
            }
            VmOp::PromoteStr { dst, src } => {
                stats.promoted_returns += 1;
                frame.regs[dst.0] = frame.regs[src.0].clone();
            }
            VmOp::ConstInt { dst, val } => frame.regs[dst.0] = VmVal::Int(val),
            VmOp::ConstFloat { dst, val } => frame.regs[dst.0] = VmVal::Float(val, None),
            VmOp::ConstF64 { dst, val } => frame.regs[dst.0] = VmVal::F64(val),
            VmOp::ConstBool { dst, val } => frame.regs[dst.0] = VmVal::Bool(val),
            VmOp::ConstStr { dst, val } => frame.regs[dst.0] = VmVal::Str(val),
            VmOp::LoadVar { dst, var } => frame.regs[dst.0] = frame.locals[var.0].clone(),
            VmOp::StoreVar { var, src } => frame.locals[var.0] = frame.regs[src.0].clone(),
            VmOp::Unary { dst, op, src } => {
                let res = match (op, &frame.regs[src.0]) {
                    (UnaryOp::Neg, VmVal::Int(n)) => VmVal::Int(-n),
                    (UnaryOp::Neg, VmVal::Float(f, gf)) => {
                        let out_g = tape
                            .active_node(*gf)
                            .map(|na| tape.record_scalar(TapeOp::ScalarNeg { a: Some(na) }));
                        VmVal::Float(-f, out_g)
                    }
                    (UnaryOp::Neg, VmVal::F64(f)) => VmVal::F64(-f),
                    (UnaryOp::Neg, VmVal::Tensor(t)) => {
                        let mut out = t.neg();
                        if let Some(na) = tape.active_node(t.grad) {
                            let gref =
                                tape.record_tensor(out.shape.clone(), TapeOp::Neg { a: Some(na) });
                            out.grad = Some(gref);
                        }
                        VmVal::Tensor(Rc::new(out))
                    }
                    (UnaryOp::Not, VmVal::Bool(b)) => VmVal::Bool(!b),
                    (UnaryOp::BitNot, VmVal::Int(n)) => VmVal::Int(!n),
                    _ => return Err(RuntimeError::new("runtime", "operasi unary VM tidak valid")),
                };
                frame.regs[dst.0] = res;
            }
            VmOp::Binary { dst, op, lhs, rhs } => {
                let lv = frame.regs[lhs.0].clone();
                let rv = frame.regs[rhs.0].clone();
                frame.regs[dst.0] = vm_binary(op, lv, rv, tape)?;
            }
            VmOp::TensorZeros { dst, ref dims }
            | VmOp::TensorOnes { dst, ref dims }
            | VmOp::TensorRand { dst, ref dims } => {
                let mut shape = Vec::with_capacity(dims.len());
                for r in dims {
                    let VmVal::Int(d) = frame.regs[r.0] else {
                        return Err(RuntimeError::new("runtime", "dimensi tensor VM bukan i64"));
                    };
                    if d < 0 {
                        return Err(RuntimeError::new(
                            "shape",
                            format!("dimensi tensor tidak boleh negatif: {}", d),
                        ));
                    }
                    shape.push(d as usize);
                }
                let t = match op {
                    VmOp::TensorZeros { .. } => Tensor::zeros(shape)?,
                    VmOp::TensorOnes { .. } => Tensor::ones(shape)?,
                    _ => Tensor::rand(shape)?,
                };
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(t));
            }
            VmOp::TensorRelu { dst, src }
            | VmOp::TensorTranspose { dst, src }
            | VmOp::TensorExp { dst, src }
            | VmOp::TensorLog { dst, src }
            | VmOp::TensorSigmoid { dst, src }
            | VmOp::TensorTanh { dst, src }
            | VmOp::TensorSoftmax { dst, src }
            | VmOp::TensorSilu { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "operasi tensor VM butuh tensor",
                    ));
                };
                let mut out = match op {
                    VmOp::TensorRelu { .. } => t.relu(),
                    VmOp::TensorTranspose { .. } => t.transpose()?,
                    VmOp::TensorExp { .. } => t.exp(),
                    VmOp::TensorLog { .. } => t.log()?,
                    VmOp::TensorSigmoid { .. } => t.sigmoid(),
                    VmOp::TensorTanh { .. } => t.tanh(),
                    VmOp::TensorSoftmax { .. } => t.softmax()?,
                    VmOp::TensorSilu { .. } => t.silu(),
                    _ => unreachable!(),
                };
                if let Some(na) = tape.active_node(t.grad) {
                    let tape_op = match op {
                        VmOp::TensorRelu { .. } => TapeOp::Relu {
                            a: Some(na),
                            a_val: (**t).clone(),
                        },
                        VmOp::TensorTranspose { .. } => TapeOp::Transpose { a: Some(na) },
                        VmOp::TensorExp { .. } => TapeOp::Exp {
                            a: Some(na),
                            out_val: out.clone(),
                        },
                        VmOp::TensorLog { .. } => TapeOp::Log {
                            a: Some(na),
                            a_val: (**t).clone(),
                        },
                        VmOp::TensorSigmoid { .. } => TapeOp::Sigmoid {
                            a: Some(na),
                            out_val: out.clone(),
                        },
                        VmOp::TensorTanh { .. } => TapeOp::Tanh {
                            a: Some(na),
                            out_val: out.clone(),
                        },
                        VmOp::TensorSoftmax { .. } => TapeOp::Softmax {
                            a: Some(na),
                            out_val: out.clone(),
                        },
                        VmOp::TensorSilu { .. } => TapeOp::Silu {
                            a: Some(na),
                            a_val: (**t).clone(),
                        },
                        _ => unreachable!(),
                    };
                    let gref = tape.record_tensor(out.shape.clone(), tape_op);
                    out.grad = Some(gref);
                }
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorReshape { dst, src, dims } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "reshape VM butuh tensor"));
                };
                let mut shape = Vec::with_capacity(dims.len());
                for r in dims {
                    let VmVal::Int(d) = frame.regs[r.0] else {
                        return Err(RuntimeError::new("runtime", "dimensi reshape harus i64"));
                    };
                    if d <= 0 {
                        return Err(RuntimeError::new(
                            "shape",
                            format!("dimensi reshape harus > 0, ditemukan {}", d),
                        ));
                    }
                    shape.push(d as usize);
                }
                let mut out = t.reshape(shape)?;
                if let Some(na) = tape.active_node(t.grad) {
                    out.grad = Some(
                        tape.record_tensor(out.shape.clone(), TapeOp::Reshape { a: Some(na) }),
                    );
                }
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorPermute { dst, src, axes } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "permute VM butuh tensor"));
                };
                let mut ax_vec = Vec::with_capacity(axes.len());
                for r in axes {
                    let VmVal::Int(ax) = frame.regs[r.0] else {
                        return Err(RuntimeError::new("runtime", "sumbu permute harus i64"));
                    };
                    if ax < 0 {
                        return Err(RuntimeError::new(
                            "shape",
                            format!("sumbu permute negatif: {}", ax),
                        ));
                    }
                    ax_vec.push(ax as usize);
                }
                let out = t.permute(&ax_vec)?;
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorConcat { dst, a, b, axis } => {
                let (VmVal::Tensor(ref ta), VmVal::Tensor(ref tb), VmVal::Int(ax)) =
                    (&frame.regs[a.0], &frame.regs[b.0], &frame.regs[axis.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "concat VM butuh (tensor, tensor, i64)",
                    ));
                };
                if *ax < 0 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!("axis concat negatif: {}", ax),
                    ));
                }
                let mut out = Tensor::concat(ta, tb, *ax as usize)?;
                let na = tape.active_node(ta.grad);
                let nb = tape.active_node(tb.grad);
                if na.is_some() || nb.is_some() {
                    out.grad = Some(tape.record_tensor(
                        out.shape.clone(),
                        TapeOp::Concat {
                            a: na,
                            b: nb,
                            a_shape: ta.shape.clone(),
                            b_shape: tb.shape.clone(),
                            axis: *ax as usize,
                        },
                    ));
                }
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorSplit { .. } => {
                return Err(RuntimeError::new(
                    "runtime",
                    "error[E0501]: 'split' mengembalikan list[Tensor] dan belum didukung di --vm; gunakan `mora run` atau `--native`",
                ));
            }
            VmOp::GpuMatmulFused {
                dst,
                lhs,
                rhs,
                bias,
                act,
            } => {
                let (VmVal::Tensor(ref lt), VmVal::Tensor(ref rt)) =
                    (&frame.regs[lhs.0], &frame.regs[rhs.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "gpu_matmul_fused VM butuh tensor lhs dan rhs",
                    ));
                };
                let mut out = match lt.matmul(rt)? {
                    MatmulOut::Tensor(t) => t,
                    MatmulOut::Scalar(f) => Tensor::from_vec(vec![1], vec![f])?,
                };
                if let Some(b_reg) = bias {
                    let VmVal::Tensor(ref bt) = frame.regs[b_reg.0] else {
                        return Err(RuntimeError::new(
                            "runtime",
                            "gpu_matmul_fused VM butuh tensor bias",
                        ));
                    };
                    out = out.broadcast_op(bt, ElementwiseOp::Add)?;
                }
                out = match act {
                    GpuActivation::None => out,
                    GpuActivation::Relu => out.relu(),
                    GpuActivation::Silu => out.silu(),
                    GpuActivation::Tanh => out.tanh(),
                    GpuActivation::Sigmoid => out.sigmoid(),
                };
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorRmsNorm {
                dst,
                x,
                weight,
                eps,
            } => {
                let (VmVal::Tensor(ref xt), VmVal::Tensor(ref wt), VmVal::Float(ev, _)) =
                    (&frame.regs[x.0], &frame.regs[weight.0], &frame.regs[eps.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "rmsnorm VM membutuhkan (tensor, tensor, f32)",
                    ));
                };
                let mut out = xt.rmsnorm(wt, *ev)?;
                let nx = tape.active_node(xt.grad);
                let nw = tape.active_node(wt.grad);
                if nx.is_some() || nw.is_some() {
                    out.grad = Some(tape.record_tensor(
                        out.shape.clone(),
                        TapeOp::RmsNorm {
                            x: nx,
                            w: nw,
                            x_val: (**xt).clone(),
                            w_val: (**wt).clone(),
                            eps: *ev,
                        },
                    ));
                }
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorEmbed { dst, table, id } => {
                let (VmVal::Tensor(ref tbl), VmVal::Int(idx)) =
                    (&frame.regs[table.0], &frame.regs[id.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "embed VM membutuhkan (tensor, i64)",
                    ));
                };
                let mut out = tbl.embed(*idx)?;
                if let Some(nt) = tape.active_node(tbl.grad) {
                    out.grad = Some(tape.record_tensor(
                        out.shape.clone(),
                        TapeOp::Embed {
                            tbl: Some(nt),
                            vocab: tbl.shape[0],
                            dim: tbl.shape[1],
                            id: *idx as usize,
                        },
                    ));
                }
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorRope { dst, x, pos, theta } => {
                let (VmVal::Tensor(ref xt), VmVal::Int(p), VmVal::Float(th, _)) =
                    (&frame.regs[x.0], &frame.regs[pos.0], &frame.regs[theta.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "rope VM membutuhkan (tensor, i64, f32)",
                    ));
                };
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(xt.rope(*p, *th)?));
            }
            VmOp::TensorCacheWrite {
                dst,
                cache,
                pos,
                row,
            } => {
                let (VmVal::Tensor(ref ct), VmVal::Int(p), VmVal::Tensor(ref rt)) =
                    (&frame.regs[cache.0], &frame.regs[pos.0], &frame.regs[row.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "cache_write VM membutuhkan (tensor, i64, tensor)",
                    ));
                };
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(ct.cache_write(*p, rt)?));
            }
            VmOp::TensorKvAttention {
                dst,
                q,
                k_cache,
                v_cache,
                kv_len,
            } => {
                let (
                    VmVal::Tensor(ref qt),
                    VmVal::Tensor(ref kt),
                    VmVal::Tensor(ref vt),
                    VmVal::Int(len),
                ) = (
                    &frame.regs[q.0],
                    &frame.regs[k_cache.0],
                    &frame.regs[v_cache.0],
                    &frame.regs[kv_len.0],
                )
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "kv_attention VM membutuhkan (tensor, tensor, tensor, i64)",
                    ));
                };
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(qt.kv_attention(kt, vt, *len)?));
            }
            VmOp::TensorCausalAttention { dst, q, k, v } => {
                let (VmVal::Tensor(ref qt), VmVal::Tensor(ref kt), VmVal::Tensor(ref vt)) =
                    (&frame.regs[q.0], &frame.regs[k.0], &frame.regs[v.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "causal_attention VM membutuhkan (tensor, tensor, tensor)",
                    ));
                };
                let mut out = qt.causal_attention(kt, vt)?;
                let nq = tape.active_node(qt.grad);
                let nk = tape.active_node(kt.grad);
                let nv = tape.active_node(vt.grad);
                if nq.is_some() || nk.is_some() || nv.is_some() {
                    out.grad = Some(tape.record_tensor(
                        out.shape.clone(),
                        TapeOp::CausalAttention {
                            q: nq,
                            k: nk,
                            v: nv,
                            q_val: (**qt).clone(),
                            k_val: (**kt).clone(),
                            v_val: (**vt).clone(),
                        },
                    ));
                }
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
            }
            VmOp::TensorL2Norm { dst, src } => {
                let VmVal::Tensor(t) = &frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "l2_norm VM butuh tensor"));
                };
                if t.shape.len() == 1 {
                    let n = t.l2_norm_scalar()?;
                    let grad = tape.active_node(t.grad).map(|na| {
                        tape.record_scalar(TapeOp::L2NormScalar {
                            a: Some(na),
                            a_val: (**t).clone(),
                            out_val: n,
                        })
                    });
                    frame.regs[dst.0] = VmVal::Float(n, grad);
                } else {
                    let mut out = t.l2_norm_rows()?;
                    if let Some(na) = tape.active_node(t.grad) {
                        out.grad = Some(tape.record_tensor(
                            out.shape.clone(),
                            TapeOp::L2NormRows {
                                a: Some(na),
                                a_val: (**t).clone(),
                                out_val: out.clone(),
                            },
                        ));
                    }
                    frame.regs[dst.0] = VmVal::Tensor(Rc::new(out));
                }
            }
            VmOp::ScalarSqrt { dst, src } => {
                let VmVal::Float(value, grad) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "math.sqrt VM butuh f32"));
                };
                let out = value.sqrt();
                let out_grad = tape.active_node(grad).map(|na| {
                    tape.record_scalar(TapeOp::ScalarSqrt {
                        a: Some(na),
                        out_val: out,
                    })
                });
                frame.regs[dst.0] = VmVal::Float(out, out_grad);
            }
            VmOp::TensorArgmax { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "argmax butuh tensor"));
                };
                frame.regs[dst.0] = VmVal::Int(t.argmax()?);
            }
            VmOp::TensorSum { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "sum butuh tensor"));
                };
                let val = t.sum();
                let out_g = tape.active_node(t.grad).map(|na| {
                    tape.record_scalar(TapeOp::Sum {
                        a: Some(na),
                        a_shape: t.shape.clone(),
                    })
                });
                frame.regs[dst.0] = VmVal::Float(val, out_g);
            }
            VmOp::TensorMean { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "mean butuh tensor"));
                };
                let val = t.mean()?;
                let out_g = tape.active_node(t.grad).map(|na| {
                    tape.record_scalar(TapeOp::Mean {
                        a: Some(na),
                        a_shape: t.shape.clone(),
                    })
                });
                frame.regs[dst.0] = VmVal::Float(val, out_g);
            }
            VmOp::TensorMseLoss { dst, pred, target } => {
                let (VmVal::Tensor(ref p), VmVal::Tensor(ref t)) =
                    (&frame.regs[pred.0], &frame.regs[target.0])
                else {
                    return Err(RuntimeError::new("runtime", "mse_loss butuh dua tensor"));
                };
                let loss = p.mse_loss(t)?;
                let np = tape.active_node(p.grad);
                let nt = tape.active_node(t.grad);
                let out_g = if np.is_some() || nt.is_some() {
                    Some(tape.record_scalar(TapeOp::MseLoss {
                        pred: np,
                        target: nt,
                        pred_val: (**p).clone(),
                        target_val: (**t).clone(),
                    }))
                } else {
                    None
                };
                frame.regs[dst.0] = VmVal::Float(loss, out_g);
            }
            VmOp::TensorCrossEntropy {
                dst,
                logits,
                targets,
            } => {
                let (VmVal::Tensor(ref l), VmVal::Tensor(ref t)) =
                    (&frame.regs[logits.0], &frame.regs[targets.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "cross_entropy butuh dua tensor",
                    ));
                };
                let (loss, probs, log_probs) = l.cross_entropy_with_cache(t)?;
                let nl = tape.active_node(l.grad);
                let nt = tape.active_node(t.grad);
                let out_g = if nl.is_some() || nt.is_some() {
                    Some(tape.record_scalar(TapeOp::CrossEntropy {
                        logits: nl,
                        targets: nt,
                        probs,
                        log_probs,
                        targets_val: (**t).clone(),
                    }))
                } else {
                    None
                };
                frame.regs[dst.0] = VmVal::Float(loss, out_g);
            }
            VmOp::TensorShape { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "shape butuh tensor"));
                };
                let dims = t.shape.iter().map(|&d| d as i64).collect();
                frame.regs[dst.0] = VmVal::ShapeList(dims);
            }
            VmOp::ShapeLen { dst, src } => {
                let VmVal::ShapeList(ref dims) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "len shape tidak valid"));
                };
                frame.regs[dst.0] = VmVal::Int(dims.len() as i64);
            }
            VmOp::ShapeIndex { dst, src, idx } => {
                let (VmVal::ShapeList(ref dims), VmVal::Int(i)) =
                    (&frame.regs[src.0], &frame.regs[idx.0])
                else {
                    return Err(RuntimeError::new("runtime", "shape indexing tidak valid"));
                };
                if *i < 0 || (*i as usize) >= dims.len() {
                    return Err(RuntimeError::new(
                        "runtime",
                        format!(
                            "indeks list {} di luar batas untuk panjang {}",
                            i,
                            dims.len()
                        ),
                    ));
                }
                frame.regs[dst.0] = VmVal::Int(dims[*i as usize]);
            }
            VmOp::StrLen { dst, src } => {
                let VmVal::Str(ref s) = frame.regs[src.0] else {
                    return Err(RuntimeError::new("runtime", "len str tidak valid"));
                };
                frame.regs[dst.0] = VmVal::Int(s.chars().count() as i64);
            }
            VmOp::EnvGet { dst, key } => {
                let VmVal::Str(ref k) = frame.regs[key.0] else {
                    return Err(RuntimeError::new("runtime", "nama env var harus str"));
                };
                let val = std::env::var(k.as_str()).map_err(|_| {
                    RuntimeError::new(
                        "runtime",
                        format!("environment variable '{}' tidak ditemukan", k),
                    )
                })?;
                frame.regs[dst.0] = VmVal::Str(Rc::new(val));
            }
            VmOp::EnvGetOr { dst, key, default } => {
                let (VmVal::Str(ref k), VmVal::Str(ref d)) =
                    (&frame.regs[key.0], &frame.regs[default.0])
                else {
                    return Err(RuntimeError::new("runtime", "argumen env.get_or harus str"));
                };
                let val = std::env::var(k.as_str()).unwrap_or_else(|_| d.as_str().to_string());
                frame.regs[dst.0] = VmVal::Str(Rc::new(val));
            }
            VmOp::GgufMeta { dst, path, key } => {
                let (VmVal::Str(ref p), VmVal::Str(ref k)) =
                    (&frame.regs[path.0], &frame.regs[key.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "argumen gguf.meta harus (str, str)",
                    ));
                };
                let file = crate::gguf::GgufFile::open(p.as_str())?;
                let val = file.meta_string(k.as_str())?;
                frame.regs[dst.0] = VmVal::Str(Rc::new(val));
            }
            VmOp::GgufLoad { dst, path, name } => {
                let (VmVal::Str(ref p), VmVal::Str(ref n)) =
                    (&frame.regs[path.0], &frame.regs[name.0])
                else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "argumen gguf.load harus (str, str)",
                    ));
                };
                let file = crate::gguf::GgufFile::open(p.as_str())?;
                let tensor = file.load_tensor(n.as_str())?;
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(tensor));
            }
            VmOp::TensorConst { dst, shape, data } => {
                let tensor = Tensor::from_vec(shape, data)?;
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(tensor));
            }
            VmOp::AutogradReset => {
                tape.reset();
            }
            VmOp::AutogradTrack { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new(
                        "autograd",
                        "autograd.track mengharapkan tensor",
                    ));
                };
                let tracked = tape.track_tensor(t);
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(tracked));
            }
            VmOp::AutogradDetach { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new(
                        "autograd",
                        "autograd.detach mengharapkan tensor",
                    ));
                };
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(t.detached()));
            }
            VmOp::AutogradBackward { loss } => {
                let VmVal::Float(_, gref_opt) = frame.regs[loss.0] else {
                    return Err(RuntimeError::new(
                        "autograd",
                        "autograd.backward mengharapkan f32",
                    ));
                };
                let Some(gref) = gref_opt else {
                    return Err(RuntimeError::new(
                        "autograd",
                        "nilai loss tidak terhubung ke graf autograd (gunakan autograd.track pada parameter)",
                    ));
                };
                tape.backward_scalar(gref)?;
            }
            VmOp::AutogradGrad { dst, src } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new(
                        "autograd",
                        "autograd.grad mengharapkan tensor",
                    ));
                };
                let grad = tape.get_tensor_grad(t)?;
                frame.regs[dst.0] = VmVal::Tensor(Rc::new(grad));
            }
            VmOp::AssertTensorShape { src, expected_dims } => {
                let VmVal::Tensor(ref t) = frame.regs[src.0] else {
                    return Err(RuntimeError::new(
                        "shape",
                        "AssertTensorShape mengharapkan tensor",
                    ));
                };
                if t.shape.len() != expected_dims.len() {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "rank tensor GGUF/runtime tidak cocok dengan anotasi (diharapkan {}, ditemukan {})",
                            expected_dims.len(),
                            t.shape.len()
                        ),
                    ));
                }
                for (axis, (exp, &actual)) in expected_dims.iter().zip(t.shape.iter()).enumerate() {
                    if let Some(e) = exp {
                        if *e != actual {
                            return Err(RuntimeError::new(
                                "shape",
                                format!(
                                    "dimensi axis ke-{} tidak cocok (diharapkan {}, ditemukan {})",
                                    axis, e, actual
                                ),
                            ));
                        }
                    }
                }
            }
            VmOp::Assert { cond, message } => {
                let VmVal::Bool(c) = frame.regs[cond.0] else {
                    return Err(RuntimeError::new(
                        "assertion",
                        "argumen ke-1 'assert' harus bool",
                    ));
                };
                if !c {
                    let msg = match message {
                        Some(m) => match &frame.regs[m.0] {
                            VmVal::Str(s) => (**s).clone(),
                            other => format!("assertion failed: {}", other),
                        },
                        None => "kondisi assertion bernilai false".to_string(),
                    };
                    return Err(RuntimeError::new("assertion", msg));
                }
            }
            VmOp::AssertEq { lhs, rhs } => {
                if frame.regs[lhs.0] != frame.regs[rhs.0] {
                    return Err(RuntimeError::new(
                        "assertion",
                        format!(
                            "assert_eq gagal: kiri = {}, kanan = {}",
                            frame.regs[lhs.0], frame.regs[rhs.0]
                        ),
                    ));
                }
            }
            VmOp::AssertNear { lhs, rhs, tol } => {
                let (VmVal::Float(a, _), VmVal::Float(b, _), VmVal::Float(t, _)) = (
                    &frame.regs[lhs.0],
                    &frame.regs[rhs.0],
                    &frame.regs[tol.0],
                ) else {
                    return Err(RuntimeError::new(
                        "assertion",
                        "argumen 'assert_near' harus f32",
                    ));
                };
                let diff = (a - b).abs();
                if !a.is_finite() || !b.is_finite() || !t.is_finite() || *t < 0.0 || diff > *t {
                    return Err(RuntimeError::new(
                        "assertion",
                        format!(
                            "assert_near gagal: |{} - {}| = {} (toleransi {})",
                            a, b, diff, t
                        ),
                    ));
                }
            }
            VmOp::BytesOp { dst, op, args } => {
                let v = vm_bytes_op(op, &args, &frame.regs)?;
                frame.regs[dst.0] = v;
            }
            VmOp::CastInt { dst, src } => {
                let v = match &frame.regs[src.0] {
                    VmVal::Int(n) => *n,
                    VmVal::Float(f, _) => *f as i64,
                    VmVal::F64(f) => *f as i64,
                    VmVal::Bool(b) => {
                        if *b {
                            1
                        } else {
                            0
                        }
                    }
                    VmVal::Str(s) => s.trim().parse::<i64>().map_err(|_| {
                        RuntimeError::new("runtime", format!("gagal konversi '{}' ke i64", s))
                    })?,
                    _ => return Err(RuntimeError::new("runtime", "konversi int VM gagal")),
                };
                frame.regs[dst.0] = VmVal::Int(v);
            }
            VmOp::CastFloat { dst, src } => {
                let v = match &frame.regs[src.0] {
                    VmVal::Float(f, _) => *f,
                    VmVal::F64(f) => *f as f32,
                    VmVal::Int(n) => *n as f32,
                    VmVal::Str(s) => s.trim().parse::<f32>().map_err(|_| {
                        RuntimeError::new("runtime", format!("gagal konversi '{}' ke f32", s))
                    })?,
                    _ => return Err(RuntimeError::new("runtime", "konversi float VM gagal")),
                };
                frame.regs[dst.0] = VmVal::Float(v, None);
            }
            VmOp::CastF64 { dst, src } => {
                let v = match &frame.regs[src.0] {
                    VmVal::F64(f) => *f,
                    VmVal::Float(f, _) => *f as f64,
                    VmVal::Int(n) => *n as f64,
                    VmVal::Str(s) => s.trim().parse::<f64>().map_err(|_| {
                        RuntimeError::new("runtime", format!("gagal konversi '{}' ke f64", s))
                    })?,
                    _ => return Err(RuntimeError::new("runtime", "konversi f64 VM gagal")),
                };
                frame.regs[dst.0] = VmVal::F64(v);
            }
            VmOp::ToStr { dst, src } => {
                frame.regs[dst.0] = VmVal::Str(Rc::new(format!("{}", frame.regs[src.0])));
            }
            VmOp::StructInit {
                dst,
                schema,
                fields,
            } => {
                let mut map = BTreeMap::new();
                for (fname, r) in fields {
                    map.insert(fname, frame.regs[r.0].clone());
                }
                frame.regs[dst.0] = VmVal::Schema {
                    name: schema,
                    fields: Rc::new(map),
                };
            }
            VmOp::FieldGet { dst, obj, field } => {
                let VmVal::Schema {
                    ref name,
                    ref fields,
                } = frame.regs[obj.0]
                else {
                    return Err(RuntimeError::new("runtime", "field get VM butuh schema"));
                };
                let v = fields.get(&field).cloned().ok_or_else(|| {
                    RuntimeError::new(
                        "runtime",
                        format!("schema '{}' tidak memiliki field '{}'", name, field),
                    )
                })?;
                frame.regs[dst.0] = v;
            }
            VmOp::FieldSet { var, path, val } => {
                let new_val = frame.regs[val.0].clone();
                write_back_vm_lvalue(&mut frame.locals, var, &path, new_val)?;
            }
            VmOp::Call {
                dst,
                fn_idx,
                args,
                has_ret,
            } => {
                let callee = &prog.functions[fn_idx];
                let mut child_locals = vec![VmVal::Void; callee.num_locals];
                for (vid, arg_reg) in callee.param_vars.iter().zip(args.iter()) {
                    child_locals[vid.0] = frame.regs[arg_reg.0].clone();
                }
                if frames.len() >= 4096 {
                    return Err(RuntimeError::new("runtime", "stack overflow di Mora VM"));
                }
                frames.push(VmFrame {
                    fn_idx,
                    pc: 0,
                    regs: vec![VmVal::Void; callee.num_regs],
                    locals: child_locals,
                    ret_dst: if has_ret { Some(dst) } else { None },
                    mut_self_target: None,
                    handlers: Vec::new(),
                });
            }
            VmOp::CallMutSelf {
                dst,
                fn_idx,
                var,
                path,
                args,
                has_ret,
            } => {
                let callee = &prog.functions[fn_idx];
                let mut child_locals = vec![VmVal::Void; callee.num_locals];
                let self_val = read_vm_lvalue(&frame.locals[var.0], &path)?.clone();
                let mut param_iter = callee.param_vars.iter();
                if let Some(self_vid) = param_iter.next() {
                    child_locals[self_vid.0] = self_val;
                }
                for (vid, arg_reg) in param_iter.zip(args.iter()) {
                    child_locals[vid.0] = frame.regs[arg_reg.0].clone();
                }
                if frames.len() >= 4096 {
                    return Err(RuntimeError::new("runtime", "stack overflow di Mora VM"));
                }
                frames.push(VmFrame {
                    fn_idx,
                    pc: 0,
                    regs: vec![VmVal::Void; callee.num_regs],
                    locals: child_locals,
                    ret_dst: if has_ret { Some(dst) } else { None },
                    mut_self_target: Some((var, path)),
                    handlers: Vec::new(),
                });
            }
            VmOp::Print { src } => {
                let _ = writeln!(output, "{}", frame.regs[src.0]);
            }
            VmOp::Jump(target) => frame.pc = target,
            VmOp::JumpIfFalse { cond, target } => {
                let VmVal::Bool(b) = frame.regs[cond.0] else {
                    return Err(RuntimeError::new("runtime", "kondisi branch VM bukan bool"));
                };
                if !b {
                    frame.pc = target;
                }
            }
            VmOp::Ret(opt_reg) => {
                let ret_val = opt_reg
                    .map(|r| frame.regs[r.0].clone())
                    .unwrap_or(VmVal::Void);
                let popped = frames
                    .pop()
                    .ok_or_else(|| RuntimeError::new("runtime", "call stack VM kosong"))?;
                let mut_self_target = popped.mut_self_target;
                let updated_self = if mut_self_target.is_some() {
                    prog.functions[popped.fn_idx]
                        .param_vars
                        .first()
                        .and_then(|vid| popped.locals.get(vid.0))
                        .cloned()
                } else {
                    None
                };
                if let Some(caller) = frames.last_mut() {
                    if let Some((caller_var, path)) = mut_self_target {
                        if let Some(new_self) = updated_self {
                            write_back_vm_lvalue(&mut caller.locals, caller_var, &path, new_self)?;
                        }
                    }
                    if let Some(dst) = popped.ret_dst {
                        caller.regs[dst.0] = ret_val;
                    }
                } else {
                    return Ok(VmOpFlow::Exit);
                }
            }
            VmOp::PushDefer(handler) => frame.handlers.push(handler),
            VmOp::PopDefer => {
                frame.handlers.pop();
            }
            VmOp::HandlerEnd => return Ok(VmOpFlow::HandlerEnd),
        }
    Ok(VmOpFlow::Normal)
}

fn vm_to_ew_op(op: BinaryOp) -> Option<ElementwiseOp> {
    match op {
        BinaryOp::Add => Some(ElementwiseOp::Add),
        BinaryOp::Sub => Some(ElementwiseOp::Sub),
        BinaryOp::Mul => Some(ElementwiseOp::Mul),
        BinaryOp::Div => Some(ElementwiseOp::Div),
        _ => None,
    }
}

fn vm_binary(
    op: BinaryOp,
    lv: VmVal,
    rv: VmVal,
    tape: &mut AutogradTape,
) -> Result<VmVal, RuntimeError> {
    match (op, lv, rv) {
        (BinaryOp::Add, VmVal::Int(a), VmVal::Int(b)) => a
            .checked_add(b)
            .map(VmVal::Int)
            .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '+'")),
        (BinaryOp::Sub, VmVal::Int(a), VmVal::Int(b)) => a
            .checked_sub(b)
            .map(VmVal::Int)
            .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '-'")),
        (BinaryOp::Mul, VmVal::Int(a), VmVal::Int(b)) => a
            .checked_mul(b)
            .map(VmVal::Int)
            .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '*'")),
        (BinaryOp::Div, VmVal::Int(a), VmVal::Int(b)) => {
            if b == 0 {
                Err(RuntimeError::new("runtime", "pembagian integer dengan 0"))
            } else {
                a.checked_div(b)
                    .map(VmVal::Int)
                    .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '/'"))
            }
        }
        (BinaryOp::Mod, VmVal::Int(a), VmVal::Int(b)) => {
            if b == 0 {
                Err(RuntimeError::new("runtime", "modulo integer dengan 0"))
            } else {
                a.checked_rem(b)
                    .map(VmVal::Int)
                    .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '%'"))
            }
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            VmVal::Float(a, ga),
            VmVal::Float(b, gb),
        ) => {
            let ew = vm_to_ew_op(op).ok_or_else(|| {
                RuntimeError::new("runtime", "operator elementwise VM tidak didukung")
            })?;
            let res = match ew {
                ElementwiseOp::Add => a + b,
                ElementwiseOp::Sub => a - b,
                ElementwiseOp::Mul => a * b,
                ElementwiseOp::Div => a / b,
            };
            let na = tape.active_node(ga);
            let nb = tape.active_node(gb);
            let out_g = if na.is_some() || nb.is_some() {
                Some(tape.record_scalar(TapeOp::ScalarScalarBin {
                    op: ew,
                    a: na,
                    b: nb,
                    a_val: a,
                    b_val: b,
                }))
            } else {
                None
            };
            Ok(VmVal::Float(res, out_g))
        }
        (BinaryOp::Add, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::F64(a + b)),
        (BinaryOp::Sub, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::F64(a - b)),
        (BinaryOp::Mul, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::F64(a * b)),
        (BinaryOp::Div, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::F64(a / b)),
        (BinaryOp::BitAnd, VmVal::Int(a), VmVal::Int(b)) => Ok(VmVal::Int(a & b)),
        (BinaryOp::BitOr, VmVal::Int(a), VmVal::Int(b)) => Ok(VmVal::Int(a | b)),
        (BinaryOp::BitXor, VmVal::Int(a), VmVal::Int(b)) => Ok(VmVal::Int(a ^ b)),
        (BinaryOp::Shl, VmVal::Int(a), VmVal::Int(b)) => {
            if !(0..64).contains(&b) {
                Err(RuntimeError::new(
                    "runtime",
                    format!("shift count {} di luar rentang 0..63", b),
                ))
            } else {
                Ok(VmVal::Int(a.wrapping_shl(b as u32)))
            }
        }
        (BinaryOp::Shr, VmVal::Int(a), VmVal::Int(b)) => {
            if !(0..64).contains(&b) {
                Err(RuntimeError::new(
                    "runtime",
                    format!("shift count {} di luar rentang 0..63", b),
                ))
            } else {
                Ok(VmVal::Int(a >> b))
            }
        }
        (BinaryOp::Add, VmVal::Bytes(a), VmVal::Bytes(b)) => {
            let mut out = Vec::with_capacity(a.len() + b.len());
            out.extend_from_slice(&a);
            out.extend_from_slice(&b);
            Ok(VmVal::Bytes(Rc::new(out)))
        }
        (BinaryOp::Add, VmVal::Str(a), VmVal::Str(b)) => {
            Ok(VmVal::Str(Rc::new(format!("{}{}", a, b))))
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            VmVal::Tensor(a),
            VmVal::Tensor(b),
        ) => {
            let ew = vm_to_ew_op(op).ok_or_else(|| {
                RuntimeError::new("runtime", "operator elementwise VM tidak didukung")
            })?;
            let mut out = a.broadcast_op(&b, ew)?;
            let na = tape.active_node(a.grad);
            let nb = tape.active_node(b.grad);
            if na.is_some() || nb.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::ElemBin {
                        op: ew,
                        a: na,
                        b: nb,
                        a_val: (*a).clone(),
                        b_val: (*b).clone(),
                    },
                );
                out.grad = Some(gref);
            }
            Ok(VmVal::Tensor(Rc::new(out)))
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            VmVal::Tensor(a),
            VmVal::Float(s, gs),
        ) => {
            let ew = vm_to_ew_op(op).ok_or_else(|| {
                RuntimeError::new("runtime", "operator elementwise VM tidak didukung")
            })?;
            let mut out = a.scalar_op(s, false, ew);
            let nt = tape.active_node(a.grad);
            let ns = tape.active_node(gs);
            if nt.is_some() || ns.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::ScalarBin {
                        op: ew,
                        t: nt,
                        s: ns,
                        t_val: (*a).clone(),
                        s_val: s,
                        scalar_left: false,
                    },
                );
                out.grad = Some(gref);
            }
            Ok(VmVal::Tensor(Rc::new(out)))
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            VmVal::Float(s, gs),
            VmVal::Tensor(b),
        ) => {
            let ew = vm_to_ew_op(op).ok_or_else(|| {
                RuntimeError::new("runtime", "operator elementwise VM tidak didukung")
            })?;
            let mut out = b.scalar_op(s, true, ew);
            let nt = tape.active_node(b.grad);
            let ns = tape.active_node(gs);
            if nt.is_some() || ns.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::ScalarBin {
                        op: ew,
                        t: nt,
                        s: ns,
                        t_val: (*b).clone(),
                        s_val: s,
                        scalar_left: true,
                    },
                );
                out.grad = Some(gref);
            }
            Ok(VmVal::Tensor(Rc::new(out)))
        }
        (BinaryOp::MatMul, VmVal::Tensor(a), VmVal::Tensor(b)) => match a.matmul(&b)? {
            MatmulOut::Tensor(mut t) => {
                let na = tape.active_node(a.grad);
                let nb = tape.active_node(b.grad);
                if na.is_some() || nb.is_some() {
                    let gref = tape.record_tensor(
                        t.shape.clone(),
                        TapeOp::MatMul {
                            a: na,
                            b: nb,
                            a_val: (*a).clone(),
                            b_val: (*b).clone(),
                        },
                    );
                    t.grad = Some(gref);
                }
                Ok(VmVal::Tensor(Rc::new(t)))
            }
            MatmulOut::Scalar(f) => {
                let na = tape.active_node(a.grad);
                let nb = tape.active_node(b.grad);
                let out_g = if na.is_some() || nb.is_some() {
                    Some(tape.record_scalar(TapeOp::MatMul {
                        a: na,
                        b: nb,
                        a_val: (*a).clone(),
                        b_val: (*b).clone(),
                    }))
                } else {
                    None
                };
                Ok(VmVal::Float(f, out_g))
            }
        },
        (BinaryOp::Eq, a, b) => Ok(VmVal::Bool(a == b)),
        (BinaryOp::NotEq, a, b) => Ok(VmVal::Bool(a != b)),
        (BinaryOp::Lt, VmVal::Int(a), VmVal::Int(b)) => Ok(VmVal::Bool(a < b)),
        (BinaryOp::LtEq, VmVal::Int(a), VmVal::Int(b)) => Ok(VmVal::Bool(a <= b)),
        (BinaryOp::Gt, VmVal::Int(a), VmVal::Int(b)) => Ok(VmVal::Bool(a > b)),
        (BinaryOp::GtEq, VmVal::Int(a), VmVal::Int(b)) => Ok(VmVal::Bool(a >= b)),
        (BinaryOp::Lt, VmVal::Float(a, _), VmVal::Float(b, _)) => Ok(VmVal::Bool(a < b)),
        (BinaryOp::LtEq, VmVal::Float(a, _), VmVal::Float(b, _)) => Ok(VmVal::Bool(a <= b)),
        (BinaryOp::Gt, VmVal::Float(a, _), VmVal::Float(b, _)) => Ok(VmVal::Bool(a > b)),
        (BinaryOp::GtEq, VmVal::Float(a, _), VmVal::Float(b, _)) => Ok(VmVal::Bool(a >= b)),
        (BinaryOp::Lt, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::Bool(a < b)),
        (BinaryOp::LtEq, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::Bool(a <= b)),
        (BinaryOp::Gt, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::Bool(a > b)),
        (BinaryOp::GtEq, VmVal::F64(a), VmVal::F64(b)) => Ok(VmVal::Bool(a >= b)),
        (BinaryOp::Lt, VmVal::Str(a), VmVal::Str(b)) => Ok(VmVal::Bool(a < b)),
        (BinaryOp::LtEq, VmVal::Str(a), VmVal::Str(b)) => Ok(VmVal::Bool(a <= b)),
        (BinaryOp::Gt, VmVal::Str(a), VmVal::Str(b)) => Ok(VmVal::Bool(a > b)),
        (BinaryOp::GtEq, VmVal::Str(a), VmVal::Str(b)) => Ok(VmVal::Bool(a >= b)),
        _ => Err(RuntimeError::new("runtime", "operasi biner VM tidak valid")),
    }
}

fn vm_bytes_arg(regs: &[VmVal], r: Reg) -> Result<Rc<Vec<u8>>, RuntimeError> {
    match &regs[r.0] {
        VmVal::Bytes(b) => Ok(b.clone()),
        _ => Err(RuntimeError::new("runtime", "argumen VM harus Bytes")),
    }
}

fn vm_int_arg(regs: &[VmVal], r: Reg) -> Result<i64, RuntimeError> {
    match &regs[r.0] {
        VmVal::Int(n) => Ok(*n),
        _ => Err(RuntimeError::new("runtime", "argumen VM harus i64")),
    }
}

fn vm_str_arg(regs: &[VmVal], r: Reg) -> Result<String, RuntimeError> {
    match &regs[r.0] {
        VmVal::Str(s) => Ok((**s).clone()),
        _ => Err(RuntimeError::new("runtime", "argumen VM harus str")),
    }
}

fn vm_bytes_hex_decode(raw: &str) -> Result<Vec<u8>, RuntimeError> {
    let b = raw.as_bytes();
    if !b.len().is_multiple_of(2) {
        return Err(RuntimeError::new("runtime", "panjang string hex harus genap"));
    }
    let mut out = Vec::with_capacity(b.len() / 2);
    for chunk in b.as_chunks::<2>().0 {
        let hi = (chunk[0] as char).to_digit(16);
        let lo = (chunk[1] as char).to_digit(16);
        match (hi, lo) {
            (Some(h), Some(l)) => out.push(((h << 4) | l) as u8),
            _ => {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "karakter hex tidak valid pada '{}'",
                        std::str::from_utf8(chunk).unwrap_or("?")
                    ),
                ));
            }
        }
    }
    Ok(out)
}

fn vm_bytes_hex_encode(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for &b in data {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn vm_b64_val(b: u8, url_safe: bool) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' if !url_safe => Some(62),
        b'/' if !url_safe => Some(63),
        b'-' if url_safe => Some(62),
        b'_' if url_safe => Some(63),
        _ => None,
    }
}

fn vm_bytes_b64_decode(raw: &str, url_safe: bool) -> Result<Vec<u8>, RuntimeError> {
    let err = |m: &str| RuntimeError::new("runtime", m.to_string());
    let clean: Vec<u8> = raw.bytes().filter(|&b| b != b'\r' && b != b'\n').collect();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let pad = clean.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 || (url_safe && pad > 0 && !clean.len().is_multiple_of(4)) {
        return Err(err("padding base64 tidak valid"));
    }
    let data = &clean[..clean.len() - pad];
    if data.contains(&b'=') {
        return Err(err("karakter '=' base64 tidak pada posisi akhir"));
    }
    if !url_safe && !clean.len().is_multiple_of(4) {
        return Err(err("panjang string base64 harus kelipatan 4"));
    }
    if data.len() % 4 == 1 {
        return Err(err("panjang string base64 tidak valid"));
    }
    let mut vals = Vec::with_capacity(data.len());
    for &b in data {
        match vm_b64_val(b, url_safe) {
            Some(v) => vals.push(v),
            None => {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("karakter base64 tidak valid: '{}'", b as char),
                ));
            }
        }
    }
    let mut out = Vec::with_capacity((vals.len() * 3) / 4);
    let mut i = 0;
    while i + 4 <= vals.len() {
        let n = ((vals[i] as u32) << 18)
            | ((vals[i + 1] as u32) << 12)
            | ((vals[i + 2] as u32) << 6)
            | (vals[i + 3] as u32);
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
        i += 4;
    }
    match vals.len() - i {
        2 => {
            let n = ((vals[i] as u32) << 18) | ((vals[i + 1] as u32) << 12);
            out.push(((n >> 16) & 0xff) as u8);
        }
        3 => {
            let n = ((vals[i] as u32) << 18)
                | ((vals[i + 1] as u32) << 12)
                | ((vals[i + 2] as u32) << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        }
        _ => {}
    }
    Ok(out)
}

fn vm_bytes_b64_encode(data: &[u8], url_safe: bool) -> String {
    const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let alpha = if url_safe { URL } else { STD };
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(alpha[((n >> 18) & 63) as usize] as char);
        out.push(alpha[((n >> 12) & 63) as usize] as char);
        out.push(alpha[((n >> 6) & 63) as usize] as char);
        out.push(alpha[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(alpha[((n >> 18) & 63) as usize] as char);
        out.push(alpha[((n >> 12) & 63) as usize] as char);
        if !url_safe {
            out.push('=');
            out.push('=');
        }
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(alpha[((n >> 18) & 63) as usize] as char);
        out.push(alpha[((n >> 12) & 63) as usize] as char);
        out.push(alpha[((n >> 6) & 63) as usize] as char);
        if !url_safe {
            out.push('=');
        }
    }
    out
}

fn vm_bytes_read_var(b: &[u8], off: i64, max_bytes: usize, fname: &str) -> Result<i64, RuntimeError> {
    if off < 0 || (off as usize) >= b.len() {
        return Err(RuntimeError::new(
            "runtime",
            format!("{} offset {} di luar batas {}", fname, off, b.len()),
        ));
    }
    let start = off as usize;
    let mut result: u64 = 0;
    let mut shift = 0u32;
    let mut consumed = 0usize;
    loop {
        if start + consumed >= b.len() {
            return Err(RuntimeError::new(
                "runtime",
                format!("{} terpotong pada offset {}", fname, off),
            ));
        }
        if consumed >= max_bytes {
            return Err(RuntimeError::new(
                "runtime",
                format!("{} melebihi {} byte pada offset {}", fname, max_bytes, off),
            ));
        }
        let byte = b[start + consumed];
        consumed += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            break;
        }
        if consumed >= max_bytes {
            return Err(RuntimeError::new(
                "runtime",
                format!("{} continuation melebihi {} byte pada offset {}", fname, max_bytes, off),
            ));
        }
    }
    Ok(((result >> 1) as i64) ^ -((result & 1) as i64))
}

fn vm_bytes_op(op: BytesOpKind, args: &[Reg], regs: &[VmVal]) -> Result<VmVal, RuntimeError> {
    let to_bytes = |v: Vec<u8>| Ok(VmVal::Bytes(Rc::new(v)));
    match op {
        BytesOpKind::Alloc => {
            let n = vm_int_arg(regs, args[0])?;
            if n < 0 {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("ukuran bytes.alloc tidak boleh negatif: {}", n),
                ));
            }
            to_bytes(vec![0u8; n as usize])
        }
        BytesOpKind::FromStr => to_bytes(vm_str_arg(regs, args[0])?.into_bytes()),
        BytesOpKind::FromList | BytesOpKind::ToList | BytesOpKind::Get => Err(RuntimeError::new(
            "native",
            "bytes.from_list/to_list/get belum didukung di --vm",
        )),
        BytesOpKind::FromHex => to_bytes(vm_bytes_hex_decode(&vm_str_arg(regs, args[0])?)?),
        BytesOpKind::FromBase64 => to_bytes(vm_bytes_b64_decode(&vm_str_arg(regs, args[0])?, false)?),
        BytesOpKind::FromBase64Url => to_bytes(vm_bytes_b64_decode(&vm_str_arg(regs, args[0])?, true)?),
        BytesOpKind::Len => Ok(VmVal::Int(vm_bytes_arg(regs, args[0])?.len() as i64)),
        BytesOpKind::Index => {
            let b = vm_bytes_arg(regs, args[0])?;
            let idx = vm_int_arg(regs, args[1])?;
            if idx < 0 || (idx as usize) >= b.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("indeks Bytes {} di luar batas untuk panjang {}", idx, b.len()),
                ));
            }
            Ok(VmVal::Int(b[idx as usize] as i64))
        }
        BytesOpKind::Slice => {
            let b = vm_bytes_arg(regs, args[0])?;
            let start = vm_int_arg(regs, args[1])?;
            let end = vm_int_arg(regs, args[2])?;
            if start < 0 || end < start || (end as usize) > b.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "rentang slice {}..{} tidak valid untuk Bytes panjang {}",
                        start,
                        end,
                        b.len()
                    ),
                ));
            }
            to_bytes(b[start as usize..end as usize].to_vec())
        }
        BytesOpKind::Concat => {
            let a = vm_bytes_arg(regs, args[0])?;
            let b = vm_bytes_arg(regs, args[1])?;
            let mut out = Vec::with_capacity(a.len() + b.len());
            out.extend_from_slice(&a);
            out.extend_from_slice(&b);
            to_bytes(out)
        }
        BytesOpKind::ToStr => Ok(VmVal::Str(Rc::new(
            String::from_utf8_lossy(&vm_bytes_arg(regs, args[0])?).into_owned(),
        ))),
        BytesOpKind::ToHex => Ok(VmVal::Str(Rc::new(vm_bytes_hex_encode(
            &vm_bytes_arg(regs, args[0])?,
        )))),
        BytesOpKind::ToBase64 => Ok(VmVal::Str(Rc::new(vm_bytes_b64_encode(
            &vm_bytes_arg(regs, args[0])?,
            false,
        )))),
        BytesOpKind::ToBase64Url => Ok(VmVal::Str(Rc::new(vm_bytes_b64_encode(
            &vm_bytes_arg(regs, args[0])?,
            true,
        )))),
        BytesOpKind::WriteVarint | BytesOpKind::WriteVarlong => {
            let v = vm_int_arg(regs, args[0])?;
            let mut u = ((v << 1) ^ (v >> 63)) as u64;
            let mut out = Vec::new();
            loop {
                let mut byte = (u & 0x7f) as u8;
                u >>= 7;
                if u != 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if u == 0 {
                    break;
                }
            }
            to_bytes(out)
        }
        BytesOpKind::ReadVarint => {
            let b = vm_bytes_arg(regs, args[0])?;
            let off = vm_int_arg(regs, args[1])?;
            Ok(VmVal::Int(vm_bytes_read_var(&b, off, 5, "bytes.read_varint")?))
        }
        BytesOpKind::ReadVarlong => {
            let b = vm_bytes_arg(regs, args[0])?;
            let off = vm_int_arg(regs, args[1])?;
            Ok(VmVal::Int(vm_bytes_read_var(&b, off, 10, "bytes.read_varlong")?))
        }
        BytesOpKind::ReadU8
        | BytesOpKind::ReadU16Le
        | BytesOpKind::ReadU16Be
        | BytesOpKind::ReadU32Le
        | BytesOpKind::ReadU32Be
        | BytesOpKind::ReadU64Le
        | BytesOpKind::ReadU64Be => {
            let (width, be, fname) = match op {
                BytesOpKind::ReadU8 => (1usize, false, "bytes.read_u8"),
                BytesOpKind::ReadU16Le => (2, false, "bytes.read_u16_le"),
                BytesOpKind::ReadU16Be => (2, true, "bytes.read_u16_be"),
                BytesOpKind::ReadU32Le => (4, false, "bytes.read_u32_le"),
                BytesOpKind::ReadU32Be => (4, true, "bytes.read_u32_be"),
                BytesOpKind::ReadU64Le => (8, false, "bytes.read_u64_le"),
                _ => (8, true, "bytes.read_u64_be"),
            };
            let b = vm_bytes_arg(regs, args[0])?;
            let off = vm_int_arg(regs, args[1])?;
            if off < 0 || (off as usize).saturating_add(width) > b.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("{} offset {} di luar batas {}", fname, off, b.len()),
                ));
            }
            let s = &b[off as usize..off as usize + width];
            let val: u64 = match (width, be) {
                (1, _) => s[0] as u64,
                (2, false) => u16::from_le_bytes([s[0], s[1]]) as u64,
                (2, true) => u16::from_be_bytes([s[0], s[1]]) as u64,
                (4, false) => u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as u64,
                (4, true) => u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as u64,
                (8, false) => u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]),
                _ => u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]),
            };
            Ok(VmVal::Int(val as i64))
        }
        BytesOpKind::WriteU16Le
        | BytesOpKind::WriteU16Be
        | BytesOpKind::WriteU32Le
        | BytesOpKind::WriteU32Be
        | BytesOpKind::WriteU64Le
        | BytesOpKind::WriteU64Be => {
            let v = vm_int_arg(regs, args[0])?;
            let buf = match op {
                BytesOpKind::WriteU16Le => (v as u16).to_le_bytes().to_vec(),
                BytesOpKind::WriteU16Be => (v as u16).to_be_bytes().to_vec(),
                BytesOpKind::WriteU32Le => (v as u32).to_le_bytes().to_vec(),
                BytesOpKind::WriteU32Be => (v as u32).to_be_bytes().to_vec(),
                BytesOpKind::WriteU64Le => (v as u64).to_le_bytes().to_vec(),
                _ => (v as u64).to_be_bytes().to_vec(),
            };
            to_bytes(buf)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena_planner::plan_arenas;
    use crate::check_source;
    use crate::interpreter::run_program_capturing;
    use crate::ir::lower_program;
    use crate::runtime::RuntimeConfig;
    use crate::span::SourceFile;

    #[test]
    fn vm_executes_linear_relu_and_mlp_loop_matching_interpreter() {
        let code = r#"
schema Metrics {
    steps: i64
    score: f32
}

fn step_mlp(x: f32[4, 8], w1: f32[8, 6], b1: f32[6], w2: f32[6, 3]) -> f32[4, 3] {
    let h = relu(x @ w1 + b1)
    return softmax(tanh(h @ w2))
}

fn main() {
    let x = ones(4, 8)
    let w1 = zeros(8, 6) + 0.25
    let b1 = zeros(6) + 0.1
    let w2 = zeros(6, 3) + 0.5
    var m = Metrics { steps: 0, score: 0.0 }
    var last = zeros(4, 3)
    for i in 0..5 {
        let out = step_mlp(x, w1, b1, w2)
        m.steps = m.steps + 1
        m.score = mean(out)
        last = out
    }
    print(last.shape)
    print(str(m.steps) + "|" + str(m.score))
    print(mse_loss(last, ones(4, 3) * 0.3))
}
"#;
        let checked = check_source("vm_test.mr", code).unwrap();
        let interp_lines = run_program_capturing(
            &checked,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .unwrap();

        let src = SourceFile::new("vm_test.mr", code);
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let bc = compile_bytecode(&ir).unwrap();
        let mut buf = Vec::new();
        let stats = run_vm(&bc, &mut buf).unwrap();
        let vm_lines: Vec<String> = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(ToString::to_string)
            .collect();

        assert_eq!(vm_lines, interp_lines);
        assert!(stats.arena_marks > 0);
        assert!(stats.arena_resets > 0);
        assert!(stats.promoted_returns > 0);
    }

    #[test]
    fn vm_executes_autograd_xor_matching_interpreter() {
        let code = include_str!("../examples/train_xor.mr");
        let checked = check_source("examples/train_xor.mr", code).unwrap();
        let interp_lines = run_program_capturing(
            &checked,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .unwrap();

        let src = SourceFile::new("examples/train_xor.mr", code);
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let bc = compile_bytecode(&ir).unwrap();
        let mut buf = Vec::new();
        run_vm(&bc, &mut buf).unwrap();
        let vm_lines: Vec<String> = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(ToString::to_string)
            .collect();

        assert_eq!(vm_lines, interp_lines);
        assert!(vm_lines[1].starts_with("final_loss="));
        let final_loss: f32 = vm_lines[1]
            .trim_start_matches("final_loss=")
            .parse()
            .unwrap();
        assert!(
            final_loss < 0.01,
            "expected convergence < 0.01, got {}",
            final_loss
        );
    }
}
