// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;
use std::fmt;

use crate::ast::*;
use crate::checker::CheckedProgram;
use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};
use crate::types::{broadcast_shape, matmul_shape, Dim, MatmulResult, Type};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reg(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VarId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LabelId(pub usize);

impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "r{}", self.0)
    }
}

impl fmt::Display for VarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}", self.0)
    }
}

impl fmt::Display for LabelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "L{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaRegion {
    Frame,
    Caller,
}

impl fmt::Display for ArenaRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArenaRegion::Frame => write!(f, "frame"),
            ArenaRegion::Caller => write!(f, "caller"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuActivation {
    None,
    Relu,
    Silu,
    Tanh,
    Sigmoid,
}

impl GpuActivation {
    pub fn code(self) -> u32 {
        match self {
            GpuActivation::None => 0,
            GpuActivation::Relu => 1,
            GpuActivation::Silu => 2,
            GpuActivation::Tanh => 3,
            GpuActivation::Sigmoid => 4,
        }
    }
}

impl fmt::Display for GpuActivation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuActivation::None => write!(f, "none"),
            GpuActivation::Relu => write!(f, "relu"),
            GpuActivation::Silu => write!(f, "silu"),
            GpuActivation::Tanh => write!(f, "tanh"),
            GpuActivation::Sigmoid => write!(f, "sigmoid"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrType {
    I64,
    F32,
    Bool,
    Str,
    Void,
    Tensor { rank: usize },
    ShapeList,
    Schema(String),
}

impl fmt::Display for IrType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrType::I64 => write!(f, "i64"),
            IrType::F32 => write!(f, "f32"),
            IrType::Bool => write!(f, "bool"),
            IrType::Str => write!(f, "str"),
            IrType::Void => write!(f, "void"),
            IrType::Tensor { rank } => write!(f, "tensor<{}>", rank),
            IrType::ShapeList => write!(f, "shape"),
            IrType::Schema(name) => write!(f, "schema<{}>", name),
        }
    }
}

#[derive(Debug, Clone)]
pub struct IrSchema {
    pub name: String,
    pub fields: Vec<(String, IrType)>,
}

#[derive(Debug, Clone)]
pub struct IrVar {
    pub id: VarId,
    pub name: String,
    pub ty: IrType,
}

#[derive(Debug, Clone)]
pub struct IrFn {
    pub name: String,
    pub params: Vec<(VarId, IrType)>,
    pub locals: Vec<IrVar>,
    pub ret_ty: IrType,
    pub instrs: Vec<IrInstr>,
    pub num_regs: usize,
}

#[derive(Debug, Clone)]
pub struct IrExternFn {
    pub name: String,
    pub params: Vec<IrType>,
    pub ret_ty: IrType,
}

#[derive(Debug, Clone)]
pub struct IrProgram {
    pub schemas: Vec<IrSchema>,
    pub extern_fns: Vec<IrExternFn>,
    pub functions: Vec<IrFn>,
}

#[derive(Debug, Clone)]
pub enum IrInstr {
    ArenaMark {
        id: usize,
        region: ArenaRegion,
    },
    ArenaReset {
        id: usize,
        region: ArenaRegion,
    },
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
    ConstBool {
        dst: Reg,
        val: bool,
    },
    ConstStr {
        dst: Reg,
        val: String,
    },
    LoadVar {
        dst: Reg,
        var: VarId,
        ty: IrType,
    },
    StoreVar {
        var: VarId,
        src: Reg,
        ty: IrType,
    },
    Unary {
        dst: Reg,
        op: UnaryOp,
        src: Reg,
        ty: IrType,
        region: ArenaRegion,
    },
    Binary {
        dst: Reg,
        op: BinaryOp,
        lhs: Reg,
        rhs: Reg,
        lhs_ty: IrType,
        rhs_ty: IrType,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorZeros {
        dst: Reg,
        dims: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorOnes {
        dst: Reg,
        dims: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorRand {
        dst: Reg,
        dims: Vec<Reg>,
        region: ArenaRegion,
    },
    TensorRelu {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorTranspose {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorExp {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorLog {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorSigmoid {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorTanh {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorSoftmax {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    TensorSilu {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    GpuMatmulFused {
        dst: Reg,
        lhs: Reg,
        rhs: Reg,
        bias: Option<Reg>,
        act: GpuActivation,
        region: ArenaRegion,
    },
    TensorRmsNorm {
        dst: Reg,
        x: Reg,
        weight: Reg,
        eps: Reg,
        region: ArenaRegion,
    },
    TensorEmbed {
        dst: Reg,
        table: Reg,
        id: Reg,
        region: ArenaRegion,
    },
    TensorRope {
        dst: Reg,
        x: Reg,
        pos: Reg,
        theta: Reg,
        region: ArenaRegion,
    },
    TensorCacheWrite {
        dst: Reg,
        cache: Reg,
        pos: Reg,
        row: Reg,
        region: ArenaRegion,
    },
    TensorKvAttention {
        dst: Reg,
        q: Reg,
        k_cache: Reg,
        v_cache: Reg,
        kv_len: Reg,
        region: ArenaRegion,
    },
    TensorCausalAttention {
        dst: Reg,
        q: Reg,
        k: Reg,
        v: Reg,
        region: ArenaRegion,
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
        region: ArenaRegion,
    },
    EnvGetOr {
        dst: Reg,
        key: Reg,
        default: Reg,
        region: ArenaRegion,
    },
    GgufMeta {
        dst: Reg,
        path: Reg,
        key: Reg,
        region: ArenaRegion,
    },
    GgufLoad {
        dst: Reg,
        path: Reg,
        name: Reg,
        region: ArenaRegion,
    },
    TensorConst {
        dst: Reg,
        shape: Vec<usize>,
        data: Vec<f32>,
        region: ArenaRegion,
    },
    AutogradReset,
    AutogradTrack {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    AutogradDetach {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    AutogradBackward {
        loss: Reg,
    },
    AutogradGrad {
        dst: Reg,
        src: Reg,
        region: ArenaRegion,
    },
    AssertTensorShape {
        src: Reg,
        expected_dims: Vec<Option<usize>>,
    },
    CastInt {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
    },
    CastFloat {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
    },
    ToStr {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
        region: ArenaRegion,
    },
    StructInit {
        dst: Reg,
        schema: String,
        fields: Vec<(String, Reg, IrType)>,
    },
    FieldGet {
        dst: Reg,
        obj: Reg,
        schema: String,
        field: String,
        ty: IrType,
    },
    FieldSet {
        var: VarId,
        root_schema: String,
        path: Vec<(String, String)>, // (owner_schema, field_name)
        val: Reg,
        ty: IrType,
    },
    Call {
        dst: Reg,
        func: String,
        args: Vec<(Reg, IrType)>,
        ret_ty: IrType,
        region: ArenaRegion,
    },
    ExternCall {
        dst: Reg,
        func: String,
        args: Vec<(Reg, IrType)>,
        ret_ty: IrType,
    },
    Print {
        src: Reg,
        ty: IrType,
    },
    LoopStart {
        id: usize,
        header: LabelId,
        cont: LabelId,
        exit: LabelId,
    },
    LoopEnd {
        id: usize,
    },
    Label(LabelId),
    Jump(LabelId),
    JumpIfFalse {
        cond: Reg,
        target: LabelId,
    },
    Return(Option<(Reg, IrType)>),
}

impl fmt::Display for IrProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for s in &self.schemas {
            writeln!(f, "schema {} {{", s.name)?;
            for (fname, fty) in &s.fields {
                writeln!(f, "    {}: {}", fname, fty)?;
            }
            writeln!(f, "}}\n")?;
        }
        for ef in &self.extern_fns {
            let params: Vec<String> = ef.params.iter().map(|t| t.to_string()).collect();
            writeln!(f, "extern fn {}({}) -> {}\n", ef.name, params.join(", "), ef.ret_ty)?;
        }
        for func in &self.functions {
            let params: Vec<String> = func
                .params
                .iter()
                .map(|(v, t)| format!("{}: {}", v, t))
                .collect();
            writeln!(f, "fn {}({}) -> {} {{", func.name, params.join(", "), func.ret_ty)?;
            for instr in &func.instrs {
                writeln!(f, "    {}", instr)?;
            }
            writeln!(f, "}}\n")?;
        }
        Ok(())
    }
}

impl fmt::Display for IrInstr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrInstr::ArenaMark { id, region } => write!(f, "ARENA_MARK #{} [{}]", id, region),
            IrInstr::ArenaReset { id, region } => write!(f, "ARENA_RESET #{} [{}]", id, region),
            IrInstr::PromoteTensor { dst, src } => {
                write!(f, "{} = PROMOTE_TO_CALLER {}", dst, src)
            }
            IrInstr::PromoteStr { dst, src } => {
                write!(f, "{} = PROMOTE_STR_TO_CALLER {}", dst, src)
            }
            IrInstr::ConstInt { dst, val } => write!(f, "{} = CONST_I64 {}", dst, val),
            IrInstr::ConstFloat { dst, val } => write!(f, "{} = CONST_F32 {}", dst, val),
            IrInstr::ConstBool { dst, val } => write!(f, "{} = CONST_BOOL {}", dst, val),
            IrInstr::ConstStr { dst, val } => write!(f, "{} = CONST_STR {:?}", dst, val),
            IrInstr::LoadVar { dst, var, ty } => write!(f, "{} = LOAD {} : {}", dst, var, ty),
            IrInstr::StoreVar { var, src, ty } => write!(f, "STORE {} = {} : {}", var, src, ty),
            IrInstr::Unary {
                dst,
                op,
                src,
                ty,
                region,
            } => write!(f, "{} = UNARY {:?} {} : {} [{}]", dst, op, src, ty, region),
            IrInstr::Binary {
                dst,
                op,
                lhs,
                rhs,
                out_ty,
                region,
                ..
            } => write!(
                f,
                "{} = BIN {:?} {}, {} : {} [{}]",
                dst, op, lhs, rhs, out_ty, region
            ),
            IrInstr::TensorZeros { dst, dims, region } => {
                let d: Vec<String> = dims.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_ZEROS [{}] [{}]", dst, d.join(", "), region)
            }
            IrInstr::TensorOnes { dst, dims, region } => {
                let d: Vec<String> = dims.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_ONES [{}] [{}]", dst, d.join(", "), region)
            }
            IrInstr::TensorRand { dst, dims, region } => {
                let d: Vec<String> = dims.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_RAND [{}] [{}]", dst, d.join(", "), region)
            }
            IrInstr::TensorRelu { dst, src, region } => {
                write!(f, "{} = TENSOR_RELU {} [{}]", dst, src, region)
            }
            IrInstr::TensorTranspose { dst, src, region } => {
                write!(f, "{} = TENSOR_TRANSPOSE {} [{}]", dst, src, region)
            }
            IrInstr::TensorExp { dst, src, region } => {
                write!(f, "{} = TENSOR_EXP {} [{}]", dst, src, region)
            }
            IrInstr::TensorLog { dst, src, region } => {
                write!(f, "{} = TENSOR_LOG {} [{}]", dst, src, region)
            }
            IrInstr::TensorSigmoid { dst, src, region } => {
                write!(f, "{} = TENSOR_SIGMOID {} [{}]", dst, src, region)
            }
            IrInstr::TensorTanh { dst, src, region } => {
                write!(f, "{} = TENSOR_TANH {} [{}]", dst, src, region)
            }
            IrInstr::TensorSoftmax { dst, src, region } => {
                write!(f, "{} = TENSOR_SOFTMAX {} [{}]", dst, src, region)
            }
            IrInstr::TensorSilu { dst, src, region } => {
                write!(f, "{} = TENSOR_SILU {} [{}]", dst, src, region)
            }
            IrInstr::GpuMatmulFused {
                dst,
                lhs,
                rhs,
                bias,
                act,
                region,
            } => {
                if let Some(b) = bias {
                    write!(
                        f,
                        "{} = GPU_MATMUL_FUSED({} @ {} + {}, act={}) [{}]",
                        dst, lhs, rhs, b, act, region
                    )
                } else {
                    write!(
                        f,
                        "{} = GPU_MATMUL_FUSED({} @ {}, act={}) [{}]",
                        dst, lhs, rhs, act, region
                    )
                }
            }
            IrInstr::TensorRmsNorm {
                dst,
                x,
                weight,
                eps,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_RMSNORM {}, {}, {} [{}]",
                    dst, x, weight, eps, region
                )
            }
            IrInstr::TensorEmbed {
                dst,
                table,
                id,
                region,
            } => {
                write!(f, "{} = TENSOR_EMBED {}, {} [{}]", dst, table, id, region)
            }
            IrInstr::TensorRope {
                dst,
                x,
                pos,
                theta,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_ROPE {}, {}, {} [{}]",
                    dst, x, pos, theta, region
                )
            }
            IrInstr::TensorCacheWrite {
                dst,
                cache,
                pos,
                row,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_CACHE_WRITE {}, {}, {} [{}]",
                    dst, cache, pos, row, region
                )
            }
            IrInstr::TensorKvAttention {
                dst,
                q,
                k_cache,
                v_cache,
                kv_len,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_KV_ATTN {}, {}, {}, {} [{}]",
                    dst, q, k_cache, v_cache, kv_len, region
                )
            }
            IrInstr::TensorCausalAttention {
                dst,
                q,
                k,
                v,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_CAUSAL_ATTN {}, {}, {} [{}]",
                    dst, q, k, v, region
                )
            }
            IrInstr::TensorArgmax { dst, src } => write!(f, "{} = TENSOR_ARGMAX {}", dst, src),
            IrInstr::TensorSum { dst, src } => write!(f, "{} = TENSOR_SUM {}", dst, src),
            IrInstr::TensorMean { dst, src } => write!(f, "{} = TENSOR_MEAN {}", dst, src),
            IrInstr::TensorMseLoss { dst, pred, target } => {
                write!(f, "{} = TENSOR_MSE_LOSS {}, {}", dst, pred, target)
            }
            IrInstr::TensorCrossEntropy {
                dst,
                logits,
                targets,
            } => write!(f, "{} = TENSOR_CROSS_ENTROPY {}, {}", dst, logits, targets),
            IrInstr::TensorShape { dst, src } => write!(f, "{} = TENSOR_SHAPE {}", dst, src),
            IrInstr::ShapeLen { dst, src } => write!(f, "{} = SHAPE_LEN {}", dst, src),
            IrInstr::ShapeIndex { dst, src, idx } => {
                write!(f, "{} = SHAPE_INDEX {}[{}]", dst, src, idx)
            }
            IrInstr::StrLen { dst, src } => write!(f, "{} = STR_LEN {}", dst, src),
            IrInstr::EnvGet { dst, key, region } => {
                write!(f, "{} = ENV_GET {} [{}]", dst, key, region)
            }
            IrInstr::EnvGetOr {
                dst,
                key,
                default,
                region,
            } => {
                write!(f, "{} = ENV_GET_OR {}, {} [{}]", dst, key, default, region)
            }
            IrInstr::GgufMeta {
                dst,
                path,
                key,
                region,
            } => {
                write!(f, "{} = GGUF_META {}, {} [{}]", dst, path, key, region)
            }
            IrInstr::GgufLoad {
                dst,
                path,
                name,
                region,
            } => {
                write!(f, "{} = GGUF_LOAD {}, {} [{}]", dst, path, name, region)
            }
            IrInstr::TensorConst {
                dst,
                shape,
                data,
                region,
            } => {
                let s: Vec<String> = shape.iter().map(|d| d.to_string()).collect();
                write!(
                    f,
                    "{} = TENSOR_CONST [{}]({} elems) [{}]",
                    dst,
                    s.join(", "),
                    data.len(),
                    region
                )
            }
            IrInstr::AutogradReset => write!(f, "AUTOGRAD_RESET"),
            IrInstr::AutogradTrack { dst, src, region } => {
                write!(f, "{} = AUTOGRAD_TRACK {} [{}]", dst, src, region)
            }
            IrInstr::AutogradDetach { dst, src, region } => {
                write!(f, "{} = AUTOGRAD_DETACH {} [{}]", dst, src, region)
            }
            IrInstr::AutogradBackward { loss } => {
                write!(f, "AUTOGRAD_BACKWARD {}", loss)
            }
            IrInstr::AutogradGrad { dst, src, region } => {
                write!(f, "{} = AUTOGRAD_GRAD {} [{}]", dst, src, region)
            }
            IrInstr::AssertTensorShape { src, expected_dims } => {
                let parts: Vec<String> = expected_dims
                    .iter()
                    .map(|d| match d {
                        Some(v) => v.to_string(),
                        None => "?".to_string(),
                    })
                    .collect();
                write!(f, "ASSERT_SHAPE {}, [{}]", src, parts.join(", "))
            }
            IrInstr::CastInt { dst, src, .. } => write!(f, "{} = CAST_I64 {}", dst, src),
            IrInstr::CastFloat { dst, src, .. } => write!(f, "{} = CAST_F32 {}", dst, src),
            IrInstr::ToStr {
                dst, src, region, ..
            } => write!(f, "{} = TO_STR {} [{}]", dst, src, region),
            IrInstr::StructInit { dst, schema, .. } => {
                write!(f, "{} = STRUCT_INIT {}", dst, schema)
            }
            IrInstr::FieldGet {
                dst, obj, field, ..
            } => write!(f, "{} = FIELD_GET {}.{}", dst, obj, field),
            IrInstr::FieldSet { var, path, val, .. } => {
                let p: Vec<&str> = path.iter().map(|(_, f)| f.as_str()).collect();
                write!(f, "FIELD_SET {}.{} = {}", var, p.join("."), val)
            }
            IrInstr::Call {
                dst,
                func,
                args,
                ret_ty,
                region,
            } => {
                let a: Vec<String> = args.iter().map(|(r, _)| r.to_string()).collect();
                write!(
                    f,
                    "{} = CALL {}({}) -> {} [{}]",
                    dst,
                    func,
                    a.join(", "),
                    ret_ty,
                    region
                )
            }
            IrInstr::ExternCall {
                dst,
                func,
                args,
                ret_ty,
            } => {
                let a: Vec<String> = args.iter().map(|(r, _)| r.to_string()).collect();
                write!(f, "{} = EXTERN_CALL {}({}) -> {}", dst, func, a.join(", "), ret_ty)
            }
            IrInstr::Print { src, ty } => write!(f, "PRINT {} : {}", src, ty),
            IrInstr::LoopStart { id, .. } => write!(f, "LOOP_START #{}", id),
            IrInstr::LoopEnd { id } => write!(f, "LOOP_END #{}", id),
            IrInstr::Label(l) => write!(f, "{}:", l),
            IrInstr::Jump(l) => write!(f, "JMP {}", l),
            IrInstr::JumpIfFalse { cond, target } => write!(f, "JZ {}, {}", cond, target),
            IrInstr::Return(Some((r, t))) => write!(f, "RET {} : {}", r, t),
            IrInstr::Return(None) => write!(f, "RET void"),
        }
    }
}

pub fn lower_program(
    source: &SourceFile,
    checked: &CheckedProgram,
) -> Result<IrProgram, Vec<Diagnostic>> {
    let mut lowerer = Lowerer {
        source,
        checked,
        errors: Vec::new(),
    };
    let prog = lowerer.lower();
    if lowerer.errors.is_empty() {
        Ok(prog)
    } else {
        Err(lowerer.errors)
    }
}

struct Lowerer<'a> {
    source: &'a SourceFile,
    checked: &'a CheckedProgram,
    errors: Vec<Diagnostic>,
}

impl<'a> Lowerer<'a> {
    fn unsupported(&mut self, span: Span, what: &str) {
        self.errors.push(Diagnostic::from_source(
            codes::E0501_NATIVE_UNSUPPORTED,
            "native",
            format!("fitur '{}' belum didukung oleh backend native AOT (--native)", what),
            self.source,
            span,
            Some(
                "fitur ini memakai runtime penuh; gunakan 'mora run' atau 'mora build' (tanpa --native)"
                    .to_string(),
            ),
        ));
    }

    fn type_to_ir(&mut self, ty: &Type, span: Span) -> IrType {
        match ty {
            Type::I64 => IrType::I64,
            Type::F32 => IrType::F32,
            Type::Bool => IrType::Bool,
            Type::Str => IrType::Str,
            Type::Void => IrType::Void,
            Type::Tensor(dims) => IrType::Tensor { rank: dims.len() },
            Type::Schema(name) => IrType::Schema(name.clone()),
            other => {
                self.unsupported(span, &format!("tipe {}", other));
                IrType::Void
            }
        }
    }

    fn lower(&mut self) -> IrProgram {
        let mut schemas = Vec::new();
        for item in &self.checked.program.items {
            if let Item::Schema(sd) = item {
                if let Some(def) = self.checked.schemas.get(&sd.name) {
                    let mut fields = Vec::with_capacity(def.fields.len());
                    let mut supported = true;
                    for (fname, fty) in &def.fields {
                        match fty {
                            Type::List(_)
                            | Type::Map(_, _)
                            | Type::Task(_)
                            | Type::Request
                            | Type::Response
                            | Type::ProcResult
                            | Type::Error => {
                                supported = false;
                            }
                            _ => {
                                fields.push((fname.clone(), self.type_to_ir(fty, sd.span)));
                            }
                        }
                    }
                    if supported {
                        schemas.push(IrSchema {
                            name: sd.name.clone(),
                            fields,
                        });
                    }
                }
            }
        }

        let mut extern_fns = Vec::new();
        for item in &self.checked.program.items {
            if let Item::ExternFn(ef) = item {
                if let Some(sig) = self.checked.functions.get(&ef.name) {
                    let params = sig
                        .params
                        .iter()
                        .map(|(_, pty)| self.type_to_ir(pty, ef.span))
                        .collect();
                    let ret_ty = self.type_to_ir(&sig.return_type, ef.span);
                    extern_fns.push(IrExternFn {
                        name: ef.name.clone(),
                        params,
                        ret_ty,
                    });
                }
            }
        }

        let mut functions = Vec::new();
        for item in &self.checked.program.items {
            if let Item::Fn(f) = item {
                if let Some(sig) = self.checked.functions.get(&f.name) {
                    let ir_fn = self.lower_fn(f, sig);
                    functions.push(ir_fn);
                }
            }
        }

        IrProgram {
            schemas,
            extern_fns,
            functions,
        }
    }

    fn lower_fn(&mut self, decl: &FnDecl, sig: &crate::checker::FnSig) -> IrFn {
        let mut fn_low = FnLowerer {
            parent: self,
            next_reg: 0,
            next_var: 0,
            next_label: 0,
            next_loop: 0,
            locals: Vec::new(),
            scopes: vec![HashMap::new()],
            loop_stack: Vec::new(),
            instrs: Vec::new(),
            sig_syms: HashMap::new(),
        };

        let mut params = Vec::with_capacity(sig.params.len());
        for (pname, pty) in &sig.params {
            if let Type::Tensor(dims) = pty {
                for d in dims {
                    if let Dim::Sym(s) = d {
                        fn_low.sig_syms.insert(s.clone(), d.clone());
                    }
                }
            }
            let ir_ty = fn_low.parent.type_to_ir(pty, decl.span);
            let var_id = fn_low.alloc_var(pname, ir_ty.clone(), pty.clone());
            params.push((var_id, ir_ty));
        }

        let ret_ty = fn_low.parent.type_to_ir(&sig.return_type, decl.span);
        fn_low.lower_block(&decl.body, false);

        IrFn {
            name: decl.name.clone(),
            params,
            locals: fn_low.locals,
            ret_ty,
            instrs: fn_low.instrs,
            num_regs: fn_low.next_reg,
        }
    }
}

struct LoopTargets {
    cont: LabelId,
    exit: LabelId,
}

#[derive(Clone)]
struct VarInfo {
    id: VarId,
    ir_ty: IrType,
    semantic_ty: Type,
}

struct FnLowerer<'a, 'b> {
    parent: &'a mut Lowerer<'b>,
    next_reg: usize,
    next_var: usize,
    next_label: usize,
    next_loop: usize,
    locals: Vec<IrVar>,
    scopes: Vec<HashMap<String, VarInfo>>,
    loop_stack: Vec<LoopTargets>,
    instrs: Vec<IrInstr>,
    sig_syms: HashMap<String, Dim>,
}

impl<'a, 'b> FnLowerer<'a, 'b> {
    fn alloc_reg(&mut self) -> Reg {
        let r = Reg(self.next_reg);
        self.next_reg += 1;
        r
    }

    fn alloc_label(&mut self) -> LabelId {
        let l = LabelId(self.next_label);
        self.next_label += 1;
        l
    }

    fn alloc_var(&mut self, name: &str, ir_ty: IrType, semantic_ty: Type) -> VarId {
        let id = VarId(self.next_var);
        self.next_var += 1;
        self.locals.push(IrVar {
            id,
            name: name.to_string(),
            ty: ir_ty.clone(),
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                VarInfo {
                    id,
                    ir_ty,
                    semantic_ty,
                },
            );
        }
        id
    }

    fn lookup_var(&self, name: &str) -> Option<VarInfo> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    fn lower_block(&mut self, block: &Block, push_scope: bool) {
        if push_scope {
            self.scopes.push(HashMap::new());
        }
        for stmt in &block.stmts {
            self.lower_stmt(stmt);
        }
        if push_scope {
            self.scopes.pop();
        }
    }

    fn resolve_type_ann(&mut self, ann: &TypeAnn) -> Type {
        match ann {
            TypeAnn::I64(_) => Type::I64,
            TypeAnn::F32(_) => Type::F32,
            TypeAnn::Bool(_) => Type::Bool,
            TypeAnn::Str(_) => Type::Str,
            TypeAnn::Request(_) => Type::Request,
            TypeAnn::Response(_) => Type::Response,
            TypeAnn::ProcResult(_) => Type::ProcResult,
            TypeAnn::List(inner, _) => Type::List(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Map(k, v, _) => Type::Map(
                Box::new(self.resolve_type_ann(k)),
                Box::new(self.resolve_type_ann(v)),
            ),
            TypeAnn::Task(inner, _) => Type::Task(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Named(n, _) => Type::Schema(n.clone()),
            TypeAnn::Tensor(dims, _) => {
                let d = dims
                    .iter()
                    .map(|da| match da {
                        DimAnn::Lit(n, _) => Dim::Lit(*n),
                        DimAnn::Sym(s, _) => Dim::Sym(s.clone()),
                        DimAnn::Runtime(s, _) => Dim::Runtime(s.clone()),
                    })
                    .collect();
                Type::Tensor(d)
            }
        }
    }

    fn lower_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let {
                name, ty, value, span, ..
            } => {
                let (reg, inferred_ty) = self.lower_expr(value);
                if let Some(TypeAnn::Tensor(ann_dims, _)) = ty {
                    let needs_runtime_assert = matches!(inferred_ty, Type::UncheckedTensor { .. })
                        || matches!(
                            &inferred_ty,
                            Type::Tensor(idims) if idims.iter().any(|d| matches!(d, Dim::Runtime(_)))
                        );
                    if needs_runtime_assert {
                        let expected_dims: Vec<Option<usize>> = ann_dims
                            .iter()
                            .map(|d| match d {
                                DimAnn::Lit(n, _) => Some(*n),
                                _ => None,
                            })
                            .collect();
                        self.instrs.push(IrInstr::AssertTensorShape {
                            src: reg,
                            expected_dims,
                        });
                    }
                }
                let final_sem_ty = ty
                    .as_ref()
                    .map(|a| self.resolve_type_ann(a))
                    .unwrap_or(inferred_ty);
                let ir_ty = if matches!(final_sem_ty, Type::List(ref inner) if **inner == Type::I64)
                {
                    if matches!(
                        value.kind,
                        ExprKind::Field { ref field, .. } if field == "shape"
                    ) {
                        IrType::ShapeList
                    } else {
                        self.parent.type_to_ir(&final_sem_ty, *span)
                    }
                } else {
                    self.parent.type_to_ir(&final_sem_ty, *span)
                };
                let vid = self.alloc_var(name, ir_ty.clone(), final_sem_ty);
                self.instrs.push(IrInstr::StoreVar {
                    var: vid,
                    src: reg,
                    ty: ir_ty,
                });
            }
            Stmt::Assign { target, value, span } => {
                let (val_reg, val_sem_ty) = self.lower_expr(value);
                match target {
                    AssignTarget::Var { name, .. } => {
                        if let Some(info) = self.lookup_var(name) {
                            self.instrs.push(IrInstr::StoreVar {
                                var: info.id,
                                src: val_reg,
                                ty: info.ir_ty,
                            });
                        }
                    }
                    AssignTarget::Index { .. } => {
                        self.parent.unsupported(*span, "mutasi elemen list[T]");
                    }
                    AssignTarget::Field {
                        object, field, span: fspan, ..
                    } => {
                        let mut rev_fields = vec![field.clone()];
                        let mut cur = object;
                        let root_name = loop {
                            match &cur.kind {
                                ExprKind::Ident(n) => break Some(n.clone()),
                                ExprKind::Field { object: inner, field: f, .. } => {
                                    rev_fields.push(f.clone());
                                    cur = inner;
                                }
                                _ => {
                                    self.parent.unsupported(*fspan, "target assignment kompleks");
                                    break None;
                                }
                            }
                        };
                        if let Some(rname) = root_name {
                            if let Some(info) = self.lookup_var(&rname) {
                                rev_fields.reverse();
                                if let Type::Schema(mut cur_schema) = info.semantic_ty.clone() {
                                    let mut typed_path = Vec::new();
                                    for fname in rev_fields {
                                        typed_path.push((cur_schema.clone(), fname.clone()));
                                        if let Some(def) = self.parent.checked.schemas.get(&cur_schema) {
                                            if let Some(Type::Schema(next_s)) = def.field_map.get(&fname) {
                                                cur_schema = next_s.clone();
                                            }
                                        }
                                    }
                                    let field_ir_ty = self.parent.type_to_ir(&val_sem_ty, *span);
                                    self.instrs.push(IrInstr::FieldSet {
                                        var: info.id,
                                        root_schema: match info.semantic_ty {
                                            Type::Schema(s) => s,
                                            _ => String::new(),
                                        },
                                        path: typed_path,
                                        val: val_reg,
                                        ty: field_ir_ty,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                let (cond_reg, _) = self.lower_expr(cond);
                let else_lbl = self.alloc_label();
                let end_lbl = self.alloc_label();
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_reg,
                    target: if else_branch.is_some() {
                        else_lbl
                    } else {
                        end_lbl
                    },
                });
                self.lower_block(then_block, true);
                if let Some(eb) = else_branch {
                    self.instrs.push(IrInstr::Jump(end_lbl));
                    self.instrs.push(IrInstr::Label(else_lbl));
                    match eb {
                        ElseBranch::Block(b) => self.lower_block(b, true),
                        ElseBranch::If(nested) => self.lower_stmt(nested),
                    }
                }
                self.instrs.push(IrInstr::Label(end_lbl));
            }
            Stmt::ForRange {
                var,
                start,
                end,
                body,
                ..
            } => {
                let (start_reg, _) = self.lower_expr(start);
                let (end_reg, _) = self.lower_expr(end);
                self.scopes.push(HashMap::new());
                let loop_var = self.alloc_var(var, IrType::I64, Type::I64);
                let end_var = self.alloc_var("__loop_end", IrType::I64, Type::I64);
                self.instrs.push(IrInstr::StoreVar {
                    var: loop_var,
                    src: start_reg,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: end_var,
                    src: end_reg,
                    ty: IrType::I64,
                });

                let loop_id = self.next_loop;
                self.next_loop += 1;
                let header = self.alloc_label();
                let cont = self.alloc_label();
                let exit = self.alloc_label();

                self.instrs.push(IrInstr::LoopStart {
                    id: loop_id,
                    header,
                    cont,
                    exit,
                });
                self.instrs.push(IrInstr::Label(header));
                let cur_r = self.alloc_reg();
                let end_r = self.alloc_reg();
                let cond_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: cur_r,
                    var: loop_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::LoadVar {
                    dst: end_r,
                    var: end_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Binary {
                    dst: cond_r,
                    op: BinaryOp::Lt,
                    lhs: cur_r,
                    rhs: end_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_r,
                    target: exit,
                });

                self.loop_stack.push(LoopTargets { cont, exit });
                self.lower_block(body, false);
                self.loop_stack.pop();

                self.instrs.push(IrInstr::Label(cont));
                let cur_inc = self.alloc_reg();
                let one_r = self.alloc_reg();
                let next_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: cur_inc,
                    var: loop_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::ConstInt {
                    dst: one_r,
                    val: 1,
                });
                self.instrs.push(IrInstr::Binary {
                    dst: next_r,
                    op: BinaryOp::Add,
                    lhs: cur_inc,
                    rhs: one_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::I64,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: loop_var,
                    src: next_r,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Jump(header));
                self.instrs.push(IrInstr::Label(exit));
                self.instrs.push(IrInstr::LoopEnd { id: loop_id });
                self.scopes.pop();
            }
            Stmt::While { cond, body, .. } => {
                let loop_id = self.next_loop;
                self.next_loop += 1;
                let header = self.alloc_label();
                let exit = self.alloc_label();
                self.instrs.push(IrInstr::LoopStart {
                    id: loop_id,
                    header,
                    cont: header,
                    exit,
                });
                self.instrs.push(IrInstr::Label(header));
                let (cond_r, _) = self.lower_expr(cond);
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_r,
                    target: exit,
                });

                self.loop_stack.push(LoopTargets { cont: header, exit });
                self.lower_block(body, true);
                self.loop_stack.pop();

                self.instrs.push(IrInstr::Jump(header));
                self.instrs.push(IrInstr::Label(exit));
                self.instrs.push(IrInstr::LoopEnd { id: loop_id });
            }
            Stmt::ForIn { span, .. } => {
                self.parent.unsupported(*span, "for .. in list[T]");
            }
            Stmt::TryCatch { span, .. } => {
                self.parent.unsupported(*span, "try / catch");
            }
            Stmt::Break(_) => {
                if let Some(t) = self.loop_stack.last() {
                    self.instrs.push(IrInstr::Jump(t.exit));
                }
            }
            Stmt::Continue(_) => {
                if let Some(t) = self.loop_stack.last() {
                    self.instrs.push(IrInstr::Jump(t.cont));
                }
            }
            Stmt::Return(expr_opt, span) => {
                if let Some(e) = expr_opt {
                    let (r, ty) = self.lower_expr(e);
                    let ir_ty = self.parent.type_to_ir(&ty, *span);
                    self.instrs.push(IrInstr::Return(Some((r, ir_ty))));
                } else {
                    self.instrs.push(IrInstr::Return(None));
                }
            }
            Stmt::ExprStmt(e, _) => {
                let _ = self.lower_expr(e);
            }
        }
    }

    fn lower_expr(&mut self, expr: &Expr) -> (Reg, Type) {
        match &expr.kind {
            ExprKind::IntLit(v) => {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt { dst: r, val: *v });
                (r, Type::I64)
            }
            ExprKind::FloatLit(v) => {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstFloat { dst: r, val: *v });
                (r, Type::F32)
            }
            ExprKind::BoolLit(v) => {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstBool { dst: r, val: *v });
                (r, Type::Bool)
            }
            ExprKind::StrLit(s) => {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstStr {
                    dst: r,
                    val: s.clone(),
                });
                (r, Type::Str)
            }
            ExprKind::Ident(name) => {
                if let Some(info) = self.lookup_var(name) {
                    let r = self.alloc_reg();
                    self.instrs.push(IrInstr::LoadVar {
                        dst: r,
                        var: info.id,
                        ty: info.ir_ty,
                    });
                    (r, info.semantic_ty)
                } else {
                    (self.alloc_reg(), Type::Void)
                }
            }
            ExprKind::ListLit(_) => {
                self.parent.unsupported(expr.span, "list literal");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::MapLit(_) => {
                self.parent.unsupported(expr.span, "map literal");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::TypeArg(_) => {
                self.parent.unsupported(expr.span, "type argument");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::Spawn(_) => {
                self.parent.unsupported(expr.span, "spawn / Task");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::StructLit { name, fields, .. } => {
                let mut lowered_fields = Vec::with_capacity(fields.len());
                for (fname, _, fexpr) in fields {
                    let (fr, fty) = self.lower_expr(fexpr);
                    let f_ir_ty = self.parent.type_to_ir(&fty, fexpr.span);
                    lowered_fields.push((fname.clone(), fr, f_ir_ty));
                }
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::StructInit {
                    dst: r,
                    schema: name.clone(),
                    fields: lowered_fields,
                });
                (r, Type::Schema(name.clone()))
            }
            ExprKind::Unary { op, expr: inner } => {
                let (src, ty) = self.lower_expr(inner);
                let ir_ty = self.parent.type_to_ir(&ty, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::Unary {
                    dst,
                    op: *op,
                    src,
                    ty: ir_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::And || *op == BinaryOp::Or {
                    let res_var = self.alloc_var("__sc", IrType::Bool, Type::Bool);
                    let (lr, _) = self.lower_expr(left);
                    self.instrs.push(IrInstr::StoreVar {
                        var: res_var,
                        src: lr,
                        ty: IrType::Bool,
                    });
                    let rhs_lbl = self.alloc_label();
                    let end_lbl = self.alloc_label();
                    if *op == BinaryOp::And {
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: lr,
                            target: end_lbl,
                        });
                    } else {
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: lr,
                            target: rhs_lbl,
                        });
                        self.instrs.push(IrInstr::Jump(end_lbl));
                        self.instrs.push(IrInstr::Label(rhs_lbl));
                    }
                    let (rr, _) = self.lower_expr(right);
                    self.instrs.push(IrInstr::StoreVar {
                        var: res_var,
                        src: rr,
                        ty: IrType::Bool,
                    });
                    self.instrs.push(IrInstr::Label(end_lbl));
                    let out = self.alloc_reg();
                    self.instrs.push(IrInstr::LoadVar {
                        dst: out,
                        var: res_var,
                        ty: IrType::Bool,
                    });
                    return (out, Type::Bool);
                }

                let (lhs, lt) = self.lower_expr(left);
                let (rhs, rt) = self.lower_expr(right);
                let out_ty = match (*op, &lt, &rt) {
                    (BinaryOp::MatMul, Type::Tensor(l), Type::Tensor(r)) => {
                        match matmul_shape(l, r) {
                            Ok(MatmulResult::Tensor(dims)) => Type::Tensor(dims),
                            Ok(MatmulResult::Scalar) => Type::F32,
                            Err(_) => Type::F32,
                        }
                    }
                    (
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                        Type::Tensor(l),
                        Type::Tensor(r),
                    ) => Type::Tensor(broadcast_shape(l, r).unwrap_or_default()),
                    (
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                        Type::Tensor(_),
                        Type::F32,
                    ) => lt.clone(),
                    (
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                        Type::F32,
                        Type::Tensor(_),
                    ) => rt.clone(),
                    (
                        BinaryOp::Eq
                        | BinaryOp::NotEq
                        | BinaryOp::Lt
                        | BinaryOp::LtEq
                        | BinaryOp::Gt
                        | BinaryOp::GtEq,
                        _,
                        _,
                    ) => Type::Bool,
                    _ => lt.clone(),
                };

                let lhs_ir = self.parent.type_to_ir(&lt, left.span);
                let rhs_ir = self.parent.type_to_ir(&rt, right.span);
                let out_ir = self.parent.type_to_ir(&out_ty, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::Binary {
                    dst,
                    op: *op,
                    lhs,
                    rhs,
                    lhs_ty: lhs_ir,
                    rhs_ty: rhs_ir,
                    out_ty: out_ir,
                    region: ArenaRegion::Frame,
                });
                (dst, out_ty)
            }
            ExprKind::Field { object, field, .. } => {
                let (obj_reg, obj_ty) = self.lower_expr(object);
                match obj_ty {
                    Type::Tensor(_) if field == "shape" => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::TensorShape { dst, src: obj_reg });
                        (dst, Type::List(Box::new(Type::I64)))
                    }
                    Type::Schema(sname) => {
                        let fty = self
                            .parent
                            .checked
                            .schemas
                            .get(&sname)
                            .and_then(|d| d.field_map.get(field))
                            .cloned()
                            .unwrap_or(Type::Void);
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: sname,
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
                    }
                    _ => {
                        self.parent.unsupported(expr.span, &format!("field .{}", field));
                        (self.alloc_reg(), Type::Void)
                    }
                }
            }
            ExprKind::Index { object, index } => {
                if let ExprKind::Field { field, .. } = &object.kind {
                    if field == "shape" {
                        let (src_reg, _) = self.lower_expr(object);
                        let (idx_reg, _) = self.lower_expr(index);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ShapeIndex {
                            dst,
                            src: src_reg,
                            idx: idx_reg,
                        });
                        return (dst, Type::I64);
                    }
                }
                // Check if object is a ShapeList variable
                if let ExprKind::Ident(vname) = &object.kind {
                    if let Some(info) = self.lookup_var(vname) {
                        if info.ir_ty == IrType::ShapeList {
                            let (src_reg, _) = self.lower_expr(object);
                            let (idx_reg, _) = self.lower_expr(index);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::ShapeIndex {
                                dst,
                                src: src_reg,
                                idx: idx_reg,
                            });
                            return (dst, Type::I64);
                        }
                    }
                }
                self.parent.unsupported(expr.span, "indexing list[T]");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::Call { callee, args } => self.lower_call(callee, args, expr.span),
        }
    }

    fn lower_call(&mut self, callee: &Expr, args: &[Expr], span: Span) -> (Reg, Type) {
        if let ExprKind::Field { object, field, .. } = &callee.kind {
            if let ExprKind::Ident(ns) = &object.kind {
                if self.lookup_var(ns).is_none() {
                    match (ns.as_str(), field.as_str()) {
                        ("env", "get") => {
                            let (key, _) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::EnvGet {
                                dst,
                                key,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("env", "get_or") => {
                            let (key, _) = self.lower_expr(&args[0]);
                            let (default, _) = self.lower_expr(&args[1]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::EnvGetOr {
                                dst,
                                key,
                                default,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("gguf", "meta") => {
                            let (path, _) = self.lower_expr(&args[0]);
                            let (key, _) = self.lower_expr(&args[1]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::GgufMeta {
                                dst,
                                path,
                                key,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("gguf", "load") => {
                            let (path, _) = self.lower_expr(&args[0]);
                            let (name, _) = self.lower_expr(&args[1]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::GgufLoad {
                                dst,
                                path,
                                name,
                                region: ArenaRegion::Frame,
                            });
                            return (
                                dst,
                                Type::UncheckedTensor {
                                    rank: None,
                                    source: "gguf.load".to_string(),
                                },
                            );
                        }
                        ("autograd", "reset") => {
                            self.instrs.push(IrInstr::AutogradReset);
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("autograd", "track") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AutogradTrack {
                                dst,
                                src,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, ty);
                        }
                        ("autograd", "detach") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AutogradDetach {
                                dst,
                                src,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, ty);
                        }
                        ("autograd", "backward") => {
                            let (loss, _) = self.lower_expr(&args[0]);
                            self.instrs.push(IrInstr::AutogradBackward { loss });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("autograd", "grad") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AutogradGrad {
                                dst,
                                src,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, ty);
                        }
                        ("json", "parse") => {
                            if args.len() == 2 {
                                if let (
                                    ExprKind::StrLit(raw),
                                    ExprKind::TypeArg(TypeAnn::Tensor(dim_anns, _)),
                                ) = (&args[0].kind, &args[1].kind)
                                {
                                    match crate::runtime::parse_json_tensor_literal(
                                        raw,
                                        dim_anns.len(),
                                    ) {
                                        Ok(tensor) => {
                                            let mut shape_ok = true;
                                            for (axis, (ann, &actual)) in
                                                dim_anns.iter().zip(tensor.shape.iter()).enumerate()
                                            {
                                                if let DimAnn::Lit(expected, _) = ann {
                                                    if actual != *expected {
                                                        self.parent.errors.push(
                                                            Diagnostic::from_source(
                                                                codes::E0402_SHAPE_RUNTIME,
                                                                "shape",
                                                                format!(
                                                                    "dimensi tensor literal json.parse pada axis {} tidak cocok: mengharapkan {}, ditemukan {}",
                                                                    axis, expected, actual
                                                                ),
                                                                self.parent.source,
                                                                args[0].span,
                                                                None,
                                                            ),
                                                        );
                                                        shape_ok = false;
                                                        break;
                                                    }
                                                }
                                            }
                                            if !shape_ok {
                                                return (self.alloc_reg(), Type::Void);
                                            }
                                            let out_ty = Type::Tensor(
                                                tensor
                                                    .shape
                                                    .iter()
                                                    .map(|&d| Dim::Lit(d))
                                                    .collect(),
                                            );
                                            let dst = self.alloc_reg();
                                            self.instrs.push(IrInstr::TensorConst {
                                                dst,
                                                shape: tensor.shape,
                                                data: tensor.data,
                                                region: ArenaRegion::Frame,
                                            });
                                            return (dst, out_ty);
                                        }
                                        Err(e) => {
                                            let code = if e.kind == "shape" {
                                                codes::E0402_SHAPE_RUNTIME
                                            } else {
                                                codes::E0403_JSON
                                            };
                                            self.parent.errors.push(Diagnostic::from_source(
                                                code,
                                                &e.kind,
                                                e.message,
                                                self.parent.source,
                                                args[0].span,
                                                None,
                                            ));
                                            return (self.alloc_reg(), Type::Void);
                                        }
                                    }
                                }
                            }
                            self.parent.unsupported(span, "json.parse()");
                            return (self.alloc_reg(), Type::Void);
                        }
                        _ if matches!(
                            ns.as_str(),
                            "llm"
                                | "http"
                                | "json"
                                | "env"
                                | "fs"
                                | "gguf"
                                | "py"
                                | "mcp"
                                | "io"
                                | "db"
                                | "str"
                                | "time"
                        ) =>
                        {
                            self.parent
                                .unsupported(span, &format!("{}.{}()", ns, field));
                            return (self.alloc_reg(), Type::Void);
                        }
                        _ => {}
                    }
                }
            }
            if field == "len" {
                let (obj_reg, obj_ty) = self.lower_expr(object);
                let dst = self.alloc_reg();
                match obj_ty {
                    Type::Str => {
                        self.instrs.push(IrInstr::StrLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    Type::List(ref inner) if **inner == Type::I64 => {
                        // ShapeList if lowered from .shape
                        self.instrs.push(IrInstr::ShapeLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    _ => {}
                }
            }
            self.parent.unsupported(span, &format!("method .{}()", field));
            return (self.alloc_reg(), Type::Void);
        }

        let ExprKind::Ident(fn_name) = &callee.kind else {
            self.parent.unsupported(span, "pemanggilan ekspresi dinamis");
            return (self.alloc_reg(), Type::Void);
        };

        match fn_name.as_str() {
            "print" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = if ty == Type::List(Box::new(Type::I64)) {
                    IrType::ShapeList
                } else {
                    self.parent.type_to_ir(&ty, args[0].span)
                };
                self.instrs.push(IrInstr::Print { src, ty: ir_ty });
                (self.alloc_reg(), Type::Void)
            }
            "len" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                if ty == Type::Str {
                    self.instrs.push(IrInstr::StrLen { dst, src });
                    (dst, Type::I64)
                } else {
                    self.instrs.push(IrInstr::ShapeLen { dst, src });
                    (dst, Type::I64)
                }
            }
            "str" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = if ty == Type::List(Box::new(Type::I64)) {
                    IrType::ShapeList
                } else {
                    self.parent.type_to_ir(&ty, args[0].span)
                };
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::ToStr {
                    dst,
                    src,
                    src_ty: ir_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::Str)
            }
            "int" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = self.parent.type_to_ir(&ty, args[0].span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::CastInt {
                    dst,
                    src,
                    src_ty: ir_ty,
                });
                (dst, Type::I64)
            }
            "float" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = self.parent.type_to_ir(&ty, args[0].span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::CastFloat {
                    dst,
                    src,
                    src_ty: ir_ty,
                });
                (dst, Type::F32)
            }
            "zeros" | "ones" | "rand" => {
                let mut dim_regs = Vec::with_capacity(args.len());
                let mut dims = Vec::with_capacity(args.len());
                for (idx, a) in args.iter().enumerate() {
                    let (dr, _) = self.lower_expr(a);
                    dim_regs.push(dr);
                    if let ExprKind::IntLit(n) = a.kind {
                        dims.push(Dim::Lit(n as usize));
                    } else {
                        dims.push(Dim::Runtime(format!("d{}", idx)));
                    }
                }
                let dst = self.alloc_reg();
                let instr = match fn_name.as_str() {
                    "zeros" => IrInstr::TensorZeros {
                        dst,
                        dims: dim_regs,
                        region: ArenaRegion::Frame,
                    },
                    "ones" => IrInstr::TensorOnes {
                        dst,
                        dims: dim_regs,
                        region: ArenaRegion::Frame,
                    },
                    _ => IrInstr::TensorRand {
                        dst,
                        dims: dim_regs,
                        region: ArenaRegion::Frame,
                    },
                };
                self.instrs.push(instr);
                (dst, Type::Tensor(dims))
            }
            "relu" | "exp" | "log" | "sigmoid" | "silu" | "tanh" | "softmax" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                let instr = match fn_name.as_str() {
                    "relu" => IrInstr::TensorRelu {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "exp" => IrInstr::TensorExp {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "log" => IrInstr::TensorLog {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "sigmoid" => IrInstr::TensorSigmoid {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "silu" => IrInstr::TensorSilu {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "tanh" => IrInstr::TensorTanh {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    _ => IrInstr::TensorSoftmax {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                };
                self.instrs.push(instr);
                (dst, ty)
            }
            "rmsnorm" => {
                let (x, ty) = self.lower_expr(&args[0]);
                let (weight, _) = self.lower_expr(&args[1]);
                let (eps, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorRmsNorm {
                    dst,
                    x,
                    weight,
                    eps,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "embed" => {
                let (table, tbl_ty) = self.lower_expr(&args[0]);
                let (id, _) = self.lower_expr(&args[1]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorEmbed {
                    dst,
                    table,
                    id,
                    region: ArenaRegion::Frame,
                });
                let out_ty = match tbl_ty {
                    Type::Tensor(d) if d.len() == 2 => Type::Tensor(vec![d[1].clone()]),
                    other => other,
                };
                (dst, out_ty)
            }
            "rope" => {
                let (x, ty) = self.lower_expr(&args[0]);
                let (pos, _) = self.lower_expr(&args[1]);
                let (theta, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorRope {
                    dst,
                    x,
                    pos,
                    theta,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "cache_write" => {
                let (cache, ty) = self.lower_expr(&args[0]);
                let (pos, _) = self.lower_expr(&args[1]);
                let (row, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCacheWrite {
                    dst,
                    cache,
                    pos,
                    row,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "kv_attention" => {
                let (q, ty) = self.lower_expr(&args[0]);
                let (k_cache, _) = self.lower_expr(&args[1]);
                let (v_cache, _) = self.lower_expr(&args[2]);
                let (kv_len, _) = self.lower_expr(&args[3]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorKvAttention {
                    dst,
                    q,
                    k_cache,
                    v_cache,
                    kv_len,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "causal_attention" => {
                let (q, ty) = self.lower_expr(&args[0]);
                let (k, _) = self.lower_expr(&args[1]);
                let (v, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCausalAttention {
                    dst,
                    q,
                    k,
                    v,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "transpose" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorTranspose {
                    dst,
                    src,
                    region: ArenaRegion::Frame,
                });
                let out_ty = match ty {
                    Type::Tensor(d) if d.len() == 2 => {
                        Type::Tensor(vec![d[1].clone(), d[0].clone()])
                    }
                    other => other,
                };
                (dst, out_ty)
            }
            "argmax" => {
                let (src, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorArgmax { dst, src });
                (dst, Type::I64)
            }
            "sum" => {
                let (src, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorSum { dst, src });
                (dst, Type::F32)
            }
            "mean" => {
                let (src, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorMean { dst, src });
                (dst, Type::F32)
            }
            "mse_loss" => {
                let (pred, _) = self.lower_expr(&args[0]);
                let (target, _) = self.lower_expr(&args[1]);
                let dst = self.alloc_reg();
                self.instrs
                    .push(IrInstr::TensorMseLoss { dst, pred, target });
                (dst, Type::F32)
            }
            "cross_entropy" => {
                let (logits, _) = self.lower_expr(&args[0]);
                let (targets, _) = self.lower_expr(&args[1]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCrossEntropy {
                    dst,
                    logits,
                    targets,
                });
                (dst, Type::F32)
            }
            "env" => {
                let (key, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::EnvGet {
                    dst,
                    key,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::Str)
            }
            "append"
            | "join"
            | "assert"
            | "assert_eq"
            | "assert_near"
            | "topk"
            | "l2_norm"
            | "cosine_sim" => {
                self.parent.unsupported(span, &format!("{}()", fn_name));
                (self.alloc_reg(), Type::Void)
            }
            _ => {
                let sig = self.parent.checked.functions.get(fn_name).cloned();
                let Some(sig) = sig else {
                    self.parent.unsupported(span, fn_name);
                    return (self.alloc_reg(), Type::Void);
                };
                let mut sym_map: HashMap<String, Dim> = HashMap::new();
                let mut lowered_args = Vec::with_capacity(args.len());
                for ((_, pty), a) in sig.params.iter().zip(args.iter()) {
                    let (ar, aty) = self.lower_expr(a);
                    if let (Type::Tensor(pd), Type::Tensor(ad)) = (pty, &aty) {
                        for (p_dim, a_dim) in pd.iter().zip(ad.iter()) {
                            if let Dim::Sym(s) = p_dim {
                                sym_map.insert(s.clone(), a_dim.clone());
                            }
                        }
                    }
                    let ir_ty = self.parent.type_to_ir(&aty, a.span);
                    lowered_args.push((ar, ir_ty));
                }
                let ret_sem = substitute_dims(&sig.return_type, &sym_map);
                let ret_ir = self.parent.type_to_ir(&ret_sem, span);
                let dst = self.alloc_reg();
                if sig.is_extern {
                    self.instrs.push(IrInstr::ExternCall {
                        dst,
                        func: fn_name.clone(),
                        args: lowered_args,
                        ret_ty: ret_ir,
                    });
                } else {
                    self.instrs.push(IrInstr::Call {
                        dst,
                        func: fn_name.clone(),
                        args: lowered_args,
                        ret_ty: ret_ir,
                        region: ArenaRegion::Frame,
                    });
                }
                (dst, ret_sem)
            }
        }
    }
}

fn substitute_dims(ty: &Type, map: &HashMap<String, Dim>) -> Type {
    match ty {
        Type::Tensor(dims) => Type::Tensor(
            dims.iter()
                .map(|d| match d {
                    Dim::Sym(s) => map.get(s).cloned().unwrap_or_else(|| d.clone()),
                    other => other.clone(),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}
