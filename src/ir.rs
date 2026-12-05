// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::ast::*;
use crate::checker::CheckedProgram;
use crate::diagnostic::{codes, Diagnostic};
use crate::hybrid::{HybridExportDesc, HybridValKind};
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
    List(Box<IrType>),
    Map(Box<IrType>, Box<IrType>),
    Schema(String),
    ProcResult,
    Request,
    Response,
    Option(Box<IrType>),
    Result(Box<IrType>, Box<IrType>),
    Enum(String),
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
            IrType::List(inner) => write!(f, "list<{}>", inner),
            IrType::Map(k, v) => write!(f, "map<{}, {}>", k, v),
            IrType::Schema(name) => write!(f, "schema<{}>", name),
            IrType::ProcResult => write!(f, "proc_result"),
            IrType::Request => write!(f, "request"),
            IrType::Response => write!(f, "response"),
            IrType::Option(inner) => write!(f, "option<{}>", inner),
            IrType::Result(ok, err) => write!(f, "result<{}, {}>", ok, err),
            IrType::Enum(name) => write!(f, "enum<{}>", name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrLValueStep {
    Field {
        owner_schema: String,
        field: String,
    },
    Index {
        idx: Reg,
        elem_ty: IrType,
    },
    MapIndex {
        key: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsOpKind {
    Read,
    Write,
    Exists,
    ListDir,
    Mkdir,
    Remove,
    IsDir,
}

impl fmt::Display for FsOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FsOpKind::Read => write!(f, "READ"),
            FsOpKind::Write => write!(f, "WRITE"),
            FsOpKind::Exists => write!(f, "EXISTS"),
            FsOpKind::ListDir => write!(f, "LIST_DIR"),
            FsOpKind::Mkdir => write!(f, "MKDIR"),
            FsOpKind::Remove => write!(f, "REMOVE"),
            FsOpKind::IsDir => write!(f, "IS_DIR"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrOpKind {
    Split,
    Contains,
    StartsWith,
    EndsWith,
    Lower,
    Upper,
    Trim,
    Replace,
    Slice,
    Join,
    ByteAt,
    FromByte,
}

impl fmt::Display for StrOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StrOpKind::Split => write!(f, "SPLIT"),
            StrOpKind::Contains => write!(f, "CONTAINS"),
            StrOpKind::StartsWith => write!(f, "STARTS_WITH"),
            StrOpKind::EndsWith => write!(f, "ENDS_WITH"),
            StrOpKind::Lower => write!(f, "LOWER"),
            StrOpKind::Upper => write!(f, "UPPER"),
            StrOpKind::Trim => write!(f, "TRIM"),
            StrOpKind::Replace => write!(f, "REPLACE"),
            StrOpKind::Slice => write!(f, "SLICE"),
            StrOpKind::Join => write!(f, "JOIN"),
            StrOpKind::ByteAt => write!(f, "BYTE_AT"),
            StrOpKind::FromByte => write!(f, "FROM_BYTE"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeOpKind {
    NowMs,
    NowIso,
    SleepMs,
}

impl fmt::Display for TimeOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TimeOpKind::NowMs => write!(f, "NOW_MS"),
            TimeOpKind::NowIso => write!(f, "NOW_ISO"),
            TimeOpKind::SleepMs => write!(f, "SLEEP_MS"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoOpKind {
    Sha256,
    CtEq,
    RandomHex,
    Uuid4,
}

impl fmt::Display for CryptoOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CryptoOpKind::Sha256 => write!(f, "SHA256"),
            CryptoOpKind::CtEq => write!(f, "CT_EQ"),
            CryptoOpKind::RandomHex => write!(f, "RANDOM_HEX"),
            CryptoOpKind::Uuid4 => write!(f, "UUID4"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbOpKind {
    Exec,
    ExecParams,
    Query,
    QueryParams,
    PutVec,
    GetVec,
    LoadVecs,
    LoadVecsByKeys,
    VecKeys,
    DeleteVec,
}

impl fmt::Display for DbOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbOpKind::Exec => write!(f, "EXEC"),
            DbOpKind::ExecParams => write!(f, "EXEC_PARAMS"),
            DbOpKind::Query => write!(f, "QUERY"),
            DbOpKind::QueryParams => write!(f, "QUERY_PARAMS"),
            DbOpKind::PutVec => write!(f, "PUT_VEC"),
            DbOpKind::GetVec => write!(f, "GET_VEC"),
            DbOpKind::LoadVecs => write!(f, "LOAD_VECS"),
            DbOpKind::LoadVecsByKeys => write!(f, "LOAD_VECS_BY_KEYS"),
            DbOpKind::VecKeys => write!(f, "VEC_KEYS"),
            DbOpKind::DeleteVec => write!(f, "DELETE_VEC"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct IrSchema {
    pub name: String,
    pub fields: Vec<(String, IrType)>,
}

#[derive(Debug, Clone)]
pub struct IrEnum {
    pub name: String,
    pub variants: Vec<(String, Vec<IrType>)>,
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
    pub mut_self: bool,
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
    pub enums: Vec<IrEnum>,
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
        path: Vec<IrLValueStep>,
        val: Reg,
        ty: IrType,
    },
    ListNew {
        dst: Reg,
        elem_ty: IrType,
        items: Vec<Reg>,
    },
    ListLen {
        dst: Reg,
        src: Reg,
    },
    ListGet {
        dst: Reg,
        list: Reg,
        idx: Reg,
        elem_ty: IrType,
    },
    ListSet {
        var: VarId,
        path: Vec<IrLValueStep>,
        idx: Reg,
        val: Reg,
        elem_ty: IrType,
    },
    ListPush {
        var: VarId,
        path: Vec<IrLValueStep>,
        val: Reg,
        elem_ty: IrType,
    },
    ListAppend {
        dst: Reg,
        list: Reg,
        val: Reg,
        elem_ty: IrType,
    },
    ShapeToList {
        dst: Reg,
        src: Reg,
    },
    StrOp {
        dst: Reg,
        op: StrOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    MapNew {
        dst: Reg,
        key_ty: IrType,
        val_ty: IrType,
        entries: Vec<(Reg, Reg)>,
    },
    MapLen {
        dst: Reg,
        src: Reg,
    },
    MapGet {
        dst: Reg,
        map: Reg,
        key: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapGetOr {
        dst: Reg,
        map: Reg,
        key: Reg,
        default: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapHas {
        dst: Reg,
        map: Reg,
        key: Reg,
        key_ty: IrType,
    },
    MapSet {
        var: VarId,
        path: Vec<IrLValueStep>,
        key: Reg,
        val: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapRemove {
        dst: Reg,
        var: VarId,
        path: Vec<IrLValueStep>,
        key: Reg,
        key_ty: IrType,
        val_ty: IrType,
    },
    MapKeys {
        dst: Reg,
        map: Reg,
        key_ty: IrType,
    },
    MapValues {
        dst: Reg,
        map: Reg,
        val_ty: IrType,
    },
    FsOp {
        dst: Reg,
        op: FsOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    OsArgs {
        dst: Reg,
    },
    OsExit {
        code: Reg,
    },
    OsPid {
        dst: Reg,
    },
    OsChmod {
        path: Reg,
        mode: Reg,
    },
    ProcRun {
        dst: Reg,
        cmd: Reg,
        args: Reg,
        env: Option<Reg>,
        region: ArenaRegion,
    },
    Eprint {
        src: Reg,
        ty: IrType,
    },
    IoReadLine {
        dst: Reg,
        region: ArenaRegion,
    },
    OptionSome {
        dst: Reg,
        val: Reg,
        inner_ty: IrType,
    },
    OptionNone {
        dst: Reg,
        inner_ty: IrType,
    },
    ResultOk {
        dst: Reg,
        val: Reg,
        ok_ty: IrType,
        err_ty: IrType,
    },
    ResultErr {
        dst: Reg,
        val: Reg,
        ok_ty: IrType,
        err_ty: IrType,
    },
    EnumInit {
        dst: Reg,
        enum_name: String,
        tag: usize,
        fields: Vec<(Reg, IrType)>,
    },
    SumTag {
        dst: Reg,
        src: Reg,
        sum_ty: IrType,
    },
    SumField {
        dst: Reg,
        src: Reg,
        sum_ty: IrType,
        tag: usize,
        field_idx: usize,
        field_ty: IrType,
    },
    Call {
        dst: Reg,
        func: String,
        args: Vec<(Reg, IrType)>,
        ret_ty: IrType,
        region: ArenaRegion,
    },
    CallMutSelf {
        dst: Reg,
        func: String,
        target_var: VarId,
        target_path: Vec<IrLValueStep>,
        target_ty: IrType,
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
    TimeOp {
        dst: Reg,
        op: TimeOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    CryptoOp {
        dst: Reg,
        op: CryptoOpKind,
        args: Vec<Reg>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    HttpQueryParam {
        dst: Reg,
        query: Reg,
        key: Reg,
        region: ArenaRegion,
    },
    TensorCosineSim {
        dst: Reg,
        a: Reg,
        b: Reg,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorL2Norm {
        dst: Reg,
        src: Reg,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorTopk {
        dst: Reg,
        scores: Reg,
        k: Reg,
        region: ArenaRegion,
    },
    JsonStringify {
        dst: Reg,
        src: Reg,
        src_ty: IrType,
        region: ArenaRegion,
    },
    JsonParse {
        dst: Reg,
        raw: Reg,
        target_ty: IrType,
        expected_dims: Vec<i64>,
        region: ArenaRegion,
    },
    DbOp {
        dst: Reg,
        op: DbOpKind,
        args: Vec<Reg>,
        schema: Option<String>,
        out_ty: IrType,
        region: ArenaRegion,
    },
    TensorIndex {
        dst: Reg,
        src: Reg,
        idx: Reg,
    },
    HttpHeaderGet {
        dst: Reg,
        src: Reg,
        is_response: bool,
        name: Reg,
        region: ArenaRegion,
    },
    HttpMakeResponse {
        dst: Reg,
        status: Reg,
        content_type: Option<Reg>,
        body: Reg,
        body_json_ty: Option<IrType>,
        headers: Option<Reg>,
        region: ArenaRegion,
    },
    HttpServe {
        addr: Reg,
        handler_fn: String,
        workers: Option<Reg>,
    },
    McpRegisterTool {
        name: Reg,
        description: Reg,
        handler_fn: String,
        input_schema: Option<String>,
        input_json_schema: String,
        ret_ty: IrType,
    },
    McpDispatchJsonrpc {
        dst: Reg,
        body: Reg,
        server_name: Reg,
        server_version: Reg,
        region: ArenaRegion,
    },
    McpServeStdio {
        server_name: Reg,
        server_version: Reg,
    },
    McpServeHttp {
        addr: Reg,
        server_name: Reg,
        server_version: Reg,
        workers: Option<Reg>,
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
        for e in &self.enums {
            writeln!(f, "enum {} {{", e.name)?;
            for (vname, fts) in &e.variants {
                if fts.is_empty() {
                    writeln!(f, "    {}", vname)?;
                } else {
                    let ps: Vec<String> = fts.iter().map(|t| t.to_string()).collect();
                    writeln!(f, "    {}({})", vname, ps.join(", "))?;
                }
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
                .enumerate()
                .map(|(idx, (v, t))| {
                    if idx == 0 && func.mut_self {
                        format!("var {}: {}", v, t)
                    } else {
                        format!("{}: {}", v, t)
                    }
                })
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
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx, .. } => format!("[{}]", idx),
                        IrLValueStep::MapIndex { key, .. } => format!("[{}]", key),
                    })
                    .collect();
                write!(f, "FIELD_SET {}{} = {}", var, p.join(""), val)
            }
            IrInstr::ListNew { dst, elem_ty, items } => {
                let args: Vec<String> = items.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = LIST_NEW<{}> [{}]", dst, elem_ty, args.join(", "))
            }
            IrInstr::ListLen { dst, src } => write!(f, "{} = LIST_LEN {}", dst, src),
            IrInstr::ListGet {
                dst,
                list,
                idx,
                elem_ty,
            } => {
                write!(f, "{} = LIST_GET<{}> {}[{}]", dst, elem_ty, list, idx)
            }
            IrInstr::ListSet {
                var,
                path,
                idx,
                val,
                elem_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key, .. } => format!("[{}]", key),
                    })
                    .collect();
                write!(f, "LIST_SET<{}> {}{}[{}] = {}", elem_ty, var, p.join(""), idx, val)
            }
            IrInstr::ListPush {
                var,
                path,
                val,
                elem_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key, .. } => format!("[{}]", key),
                    })
                    .collect();
                write!(f, "LIST_PUSH<{}> {}{}.push({})", elem_ty, var, p.join(""), val)
            }
            IrInstr::ListAppend {
                dst,
                list,
                val,
                elem_ty,
            } => {
                write!(f, "{} = LIST_APPEND<{}>({}, {})", dst, elem_ty, list, val)
            }
            IrInstr::ShapeToList { dst, src } => write!(f, "{} = SHAPE_TO_LIST {}", dst, src),
            IrInstr::StrOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = STR_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::MapNew {
                dst,
                key_ty,
                val_ty,
                entries,
            } => {
                let es: Vec<String> = entries.iter().map(|(k, v)| format!("{}: {}", k, v)).collect();
                write!(
                    f,
                    "{} = MAP_NEW<{}, {}> {{{}}}",
                    dst,
                    key_ty,
                    val_ty,
                    es.join(", ")
                )
            }
            IrInstr::MapLen { dst, src } => write!(f, "{} = MAP_LEN {}", dst, src),
            IrInstr::MapGet {
                dst,
                map,
                key,
                key_ty,
                val_ty,
            } => write!(f, "{} = MAP_GET<{}, {}> {}[{}]", dst, key_ty, val_ty, map, key),
            IrInstr::MapGetOr {
                dst,
                map,
                key,
                default,
                key_ty,
                val_ty,
            } => write!(
                f,
                "{} = MAP_GET_OR<{}, {}>({}, {}, {})",
                dst, key_ty, val_ty, map, key, default
            ),
            IrInstr::MapHas {
                dst,
                map,
                key,
                key_ty,
            } => write!(f, "{} = MAP_HAS<{}>({}, {})", dst, key_ty, map, key),
            IrInstr::MapSet {
                var,
                path,
                key,
                val,
                key_ty,
                val_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                write!(
                    f,
                    "MAP_SET<{}, {}> {}{}[{}] = {}",
                    key_ty,
                    val_ty,
                    var,
                    p.join(""),
                    key,
                    val
                )
            }
            IrInstr::MapRemove {
                dst,
                var,
                path,
                key,
                key_ty,
                val_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                write!(
                    f,
                    "{} = MAP_REMOVE<{}, {}> {}{}.remove({})",
                    dst,
                    key_ty,
                    val_ty,
                    var,
                    p.join(""),
                    key
                )
            }
            IrInstr::MapKeys { dst, map, key_ty } => {
                write!(f, "{} = MAP_KEYS<{}>({})", dst, key_ty, map)
            }
            IrInstr::MapValues { dst, map, val_ty } => {
                write!(f, "{} = MAP_VALUES<{}>({})", dst, val_ty, map)
            }
            IrInstr::FsOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = FS_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::OsArgs { dst } => write!(f, "{} = OS_ARGS()", dst),
            IrInstr::OsExit { code } => write!(f, "OS_EXIT {}", code),
            IrInstr::OsPid { dst } => write!(f, "{} = OS_PID()", dst),
            IrInstr::OsChmod { path, mode } => write!(f, "OS_CHMOD {}, {}", path, mode),
            IrInstr::ProcRun {
                dst,
                cmd,
                args,
                env,
                region,
            } => {
                if let Some(e) = env {
                    write!(f, "{} = PROC_RUN({}, {}, {}) [{}]", dst, cmd, args, e, region)
                } else {
                    write!(f, "{} = PROC_RUN({}, {}) [{}]", dst, cmd, args, region)
                }
            }
            IrInstr::Eprint { src, ty } => write!(f, "EPRINT {} : {}", src, ty),
            IrInstr::IoReadLine { dst, region } => {
                write!(f, "{} = IO_READ_LINE() [{}]", dst, region)
            }
            IrInstr::TimeOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TIME_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::CryptoOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = CRYPTO_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::HttpQueryParam {
                dst,
                query,
                key,
                region,
            } => write!(f, "{} = HTTP_QUERY_PARAM({}, {}) [{}]", dst, query, key, region),
            IrInstr::TensorCosineSim {
                dst,
                a,
                b,
                out_ty,
                region,
            } => write!(f, "{} = COSINE_SIM<{}>({}, {}) [{}]", dst, out_ty, a, b, region),
            IrInstr::TensorL2Norm {
                dst,
                src,
                out_ty,
                region,
            } => write!(f, "{} = L2_NORM<{}>({}) [{}]", dst, out_ty, src, region),
            IrInstr::TensorTopk {
                dst,
                scores,
                k,
                region,
            } => write!(f, "{} = TOPK({}, {}) [{}]", dst, scores, k, region),
            IrInstr::JsonStringify {
                dst,
                src,
                src_ty,
                region,
            } => write!(f, "{} = JSON_STRINGIFY<{}>({}) [{}]", dst, src_ty, src, region),
            IrInstr::JsonParse {
                dst,
                raw,
                target_ty,
                region,
                ..
            } => write!(f, "{} = JSON_PARSE<{}>({}) [{}]", dst, target_ty, raw, region),
            IrInstr::DbOp {
                dst,
                op,
                args,
                schema,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                if let Some(s) = schema {
                    write!(f, "{} = DB_{}<{}>({}) [{}]", dst, op, s, a.join(", "), region)
                } else {
                    write!(f, "{} = DB_{}({}) [{}]", dst, op, a.join(", "), region)
                }
            }
            IrInstr::TensorIndex { dst, src, idx } => {
                write!(f, "{} = TENSOR_INDEX({}, {})", dst, src, idx)
            }
            IrInstr::HttpHeaderGet {
                dst,
                src,
                name,
                region,
                ..
            } => write!(f, "{} = HTTP_HEADER_GET({}, {}) [{}]", dst, src, name, region),
            IrInstr::HttpMakeResponse {
                dst,
                status,
                body,
                region,
                ..
            } => write!(f, "{} = HTTP_MAKE_RESPONSE({}, {}) [{}]", dst, status, body, region),
            IrInstr::HttpServe {
                addr, handler_fn, ..
            } => write!(f, "HTTP_SERVE({}, {})", addr, handler_fn),
            IrInstr::McpRegisterTool {
                name, handler_fn, ..
            } => write!(f, "MCP_REGISTER_TOOL({}, {})", name, handler_fn),
            IrInstr::McpDispatchJsonrpc {
                dst,
                body,
                server_name,
                server_version,
                region,
            } => write!(
                f,
                "{} = MCP_DISPATCH_JSONRPC({}, {}, {}) [{}]",
                dst, body, server_name, server_version, region
            ),
            IrInstr::McpServeStdio {
                server_name,
                server_version,
            } => write!(f, "MCP_SERVE_STDIO({}, {})", server_name, server_version),
            IrInstr::McpServeHttp {
                addr,
                server_name,
                server_version,
                ..
            } => write!(f, "MCP_SERVE_HTTP({}, {}, {})", addr, server_name, server_version),
            IrInstr::OptionSome { dst, val, inner_ty } => {
                write!(f, "{} = OPTION_SOME<{}>({})", dst, inner_ty, val)
            }
            IrInstr::OptionNone { dst, inner_ty } => {
                write!(f, "{} = OPTION_NONE<{}>", dst, inner_ty)
            }
            IrInstr::ResultOk {
                dst,
                val,
                ok_ty,
                err_ty,
            } => write!(f, "{} = RESULT_OK<{}, {}>({})", dst, ok_ty, err_ty, val),
            IrInstr::ResultErr {
                dst,
                val,
                ok_ty,
                err_ty,
            } => write!(f, "{} = RESULT_ERR<{}, {}>({})", dst, ok_ty, err_ty, val),
            IrInstr::EnumInit {
                dst,
                enum_name,
                tag,
                fields,
            } => {
                let fs: Vec<String> = fields.iter().map(|(r, _)| r.to_string()).collect();
                write!(f, "{} = ENUM_INIT {}#{}({})", dst, enum_name, tag, fs.join(", "))
            }
            IrInstr::SumTag { dst, src, sum_ty } => {
                write!(f, "{} = SUM_TAG<{}>({})", dst, sum_ty, src)
            }
            IrInstr::SumField {
                dst,
                src,
                sum_ty,
                tag,
                field_idx,
                ..
            } => {
                write!(f, "{} = SUM_FIELD<{}>({}#{}[{}])", dst, sum_ty, src, tag, field_idx)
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
            IrInstr::CallMutSelf {
                dst,
                func,
                target_var,
                target_path,
                args,
                ret_ty,
                region,
                ..
            } => {
                let p: Vec<String> = target_path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                let a: Vec<String> = args.iter().map(|(r, _)| r.to_string()).collect();
                write!(
                    f,
                    "{} = CALL_MUT_SELF {}({}{}; {}) -> {} [{}]",
                    dst,
                    func,
                    target_var,
                    p.join(""),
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

fn ir_type_to_hybrid_kind(ty: &IrType) -> Option<HybridValKind> {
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
            | IrInstr::FsOp { .. }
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
            | IrInstr::CallMutSelf { .. }
            | IrInstr::TimeOp { .. }
            | IrInstr::CryptoOp { .. }
            | IrInstr::HttpQueryParam { .. }
            | IrInstr::TensorTopk { .. }
            | IrInstr::JsonStringify { .. }
            | IrInstr::JsonParse { .. }
            | IrInstr::DbOp { .. }
            | IrInstr::HttpHeaderGet { .. }
            | IrInstr::HttpMakeResponse { .. }
            | IrInstr::HttpServe { .. }
            | IrInstr::McpRegisterTool { .. }
            | IrInstr::McpDispatchJsonrpc { .. }
            | IrInstr::McpServeStdio { .. }
            | IrInstr::McpServeHttp { .. }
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

    fn has_direct_value_cycle(&self, ty: &Type, visiting: &mut HashSet<String>) -> bool {
        match ty {
            Type::List(_) | Type::Map(_, _) => false,
            Type::Option(inner) => self.has_direct_value_cycle(inner, visiting),
            Type::Result(ok, err) => {
                self.has_direct_value_cycle(ok, visiting)
                    || self.has_direct_value_cycle(err, visiting)
            }
            Type::Schema(name) => {
                let key = format!("S:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let cyclic = self.checked.schemas.get(name).is_some_and(|d| {
                    d.fields
                        .iter()
                        .any(|(_, ft)| self.has_direct_value_cycle(ft, visiting))
                });
                visiting.remove(&key);
                cyclic
            }
            Type::Enum(name) => {
                let key = format!("E:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let cyclic = self.checked.enums.get(name).is_some_and(|d| {
                    d.variants.iter().any(|(_, fts)| {
                        fts.iter()
                            .any(|ft| self.has_direct_value_cycle(ft, visiting))
                    })
                });
                visiting.remove(&key);
                cyclic
            }
            _ => false,
        }
    }

    fn type_to_ir(&mut self, ty: &Type, span: Span) -> IrType {
        match ty {
            Type::I64 => IrType::I64,
            Type::F32 => IrType::F32,
            Type::Bool => IrType::Bool,
            Type::Str => IrType::Str,
            Type::Void => IrType::Void,
            Type::Tensor(dims) => IrType::Tensor { rank: dims.len() },
            Type::UncheckedTensor { rank, .. } => IrType::Tensor {
                rank: rank.unwrap_or(1),
            },
            Type::List(inner) => IrType::List(Box::new(self.type_to_ir(inner, span))),
            Type::Map(k, v) => IrType::Map(
                Box::new(self.type_to_ir(k, span)),
                Box::new(self.type_to_ir(v, span)),
            ),
            Type::Option(inner) => IrType::Option(Box::new(self.type_to_ir(inner, span))),
            Type::Result(ok, err) => IrType::Result(
                Box::new(self.type_to_ir(ok, span)),
                Box::new(self.type_to_ir(err, span)),
            ),
            Type::Schema(name) => {
                if self.has_direct_value_cycle(ty, &mut HashSet::new()) {
                    self.unsupported(
                        span,
                        &format!(
                            "schema rekursif langsung by-value '{}' (bungkus dengan list[{}])",
                            name, name
                        ),
                    );
                    return IrType::Void;
                }
                IrType::Schema(name.clone())
            }
            Type::Enum(name) => {
                if self.has_direct_value_cycle(ty, &mut HashSet::new()) {
                    self.unsupported(
                        span,
                        &format!(
                            "enum rekursif langsung by-value '{}' (bungkus dengan list[{}])",
                            name, name
                        ),
                    );
                    return IrType::Void;
                }
                IrType::Enum(name.clone())
            }
            Type::ProcResult => IrType::ProcResult,
            Type::Request => IrType::Request,
            Type::Response => IrType::Response,
            other => {
                self.unsupported(span, &format!("tipe {}", other));
                IrType::Void
            }
        }
    }

    fn type_is_native(&self, ty: &Type, visiting: &mut HashSet<String>) -> bool {
        match ty {
            Type::I64
            | Type::F32
            | Type::Bool
            | Type::Str
            | Type::Tensor(_)
            | Type::UncheckedTensor { .. }
            | Type::ProcResult
            | Type::Request
            | Type::Response => {
                true
            }
            Type::List(inner) | Type::Option(inner) => self.type_is_native(inner, visiting),
            Type::Map(k, v) | Type::Result(k, v) => {
                self.type_is_native(k, visiting) && self.type_is_native(v, visiting)
            }
            Type::Schema(name) => {
                let key = format!("S:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let ok = self.checked.schemas.get(name).is_some_and(|d| {
                    d.fields
                        .iter()
                        .all(|(_, ft)| self.type_is_native(ft, visiting))
                });
                visiting.remove(&key);
                ok
            }
            Type::Enum(name) => {
                let key = format!("E:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let ok = self.checked.enums.get(name).is_some_and(|d| {
                    d.variants.iter().all(|(_, fts)| {
                        fts.iter().all(|ft| self.type_is_native(ft, visiting))
                    })
                });
                visiting.remove(&key);
                ok
            }
            _ => false,
        }
    }

    fn collect_native_schemas(&mut self) -> Vec<IrSchema> {
        let mut schemas = Vec::new();
        for item in &self.checked.program.items {
            if let Item::Schema(sd) = item {
                if self.has_direct_value_cycle(&Type::Schema(sd.name.clone()), &mut HashSet::new())
                {
                    continue;
                }
                if let Some(def) = self.checked.schemas.get(&sd.name) {
                    let mut fields = Vec::with_capacity(def.fields.len());
                    let mut supported = true;
                    let mut visiting = HashSet::new();
                    for (fname, fty) in &def.fields {
                        if !self.type_is_native(fty, &mut visiting) {
                            supported = false;
                            break;
                        }
                        fields.push((fname.clone(), self.type_to_ir(fty, sd.span)));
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
        schemas
    }

    fn collect_native_enums(&mut self) -> Vec<IrEnum> {
        let mut enums = Vec::new();
        for item in &self.checked.program.items {
            if let Item::Enum(ed) = item {
                if self.has_direct_value_cycle(&Type::Enum(ed.name.clone()), &mut HashSet::new()) {
                    continue;
                }
                if let Some(def) = self.checked.enums.get(&ed.name) {
                    let mut variants = Vec::with_capacity(def.variants.len());
                    let mut supported = true;
                    let mut visiting = HashSet::new();
                    for (vname, fts) in &def.variants {
                        let mut ir_fts = Vec::with_capacity(fts.len());
                        for ft in fts {
                            if !self.type_is_native(ft, &mut visiting) {
                                supported = false;
                                break;
                            }
                            ir_fts.push(self.type_to_ir(ft, ed.span));
                        }
                        if !supported {
                            break;
                        }
                        variants.push((vname.clone(), ir_fts));
                    }
                    if supported {
                        enums.push(IrEnum {
                            name: ed.name.clone(),
                            variants,
                        });
                    }
                }
            }
        }
        enums
    }

    fn lower(&mut self) -> IrProgram {
        let schemas = self.collect_native_schemas();
        let enums = self.collect_native_enums();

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
            match item {
                Item::Fn(f) => {
                    if let Some(sig) = self.checked.functions.get(&f.name) {
                        functions.push(self.lower_fn(f, sig));
                    }
                }
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        let key = impl_method_key(&imp.target, &m.func.name);
                        if let Some(sig) = self.checked.functions.get(&key) {
                            functions.push(self.lower_impl_method(
                                &key,
                                &imp.target,
                                m.self_kind == SelfKind::MutValue,
                                &m.func,
                                sig,
                            ));
                        }
                    }
                }
                _ => {}
            }
        }

        IrProgram {
            schemas,
            enums,
            extern_fns,
            functions,
        }
    }

    fn lower_fn(&mut self, decl: &FnDecl, sig: &crate::checker::FnSig) -> IrFn {
        self.lower_fn_common(decl.name.clone(), None, false, decl, sig)
    }

    fn lower_impl_method(
        &mut self,
        ir_name: &str,
        target: &str,
        mut_self: bool,
        decl: &FnDecl,
        sig: &crate::checker::FnSig,
    ) -> IrFn {
        self.lower_fn_common(
            ir_name.to_string(),
            Some(target.to_string()),
            mut_self,
            decl,
            sig,
        )
    }

    fn lower_fn_common(
        &mut self,
        ir_name: String,
        impl_target: Option<String>,
        mut_self: bool,
        decl: &FnDecl,
        sig: &crate::checker::FnSig,
    ) -> IrFn {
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
            ret_sem_ty: sig.return_type.clone(),
            reg_is_shape_list: HashSet::new(),
            impl_target,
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
            name: ir_name,
            mut_self,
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
    ret_sem_ty: Type,
    reg_is_shape_list: HashSet<Reg>,
    impl_target: Option<String>,
}

impl<'a, 'b> FnLowerer<'a, 'b> {
    fn resolve_target_name<'t>(&'t self, raw: &'t str) -> &'t str {
        if raw == "Self" {
            self.impl_target.as_deref().unwrap_or(raw)
        } else {
            raw
        }
    }

    fn infer_lvalue_type(&self, expr: &Expr) -> Option<Type> {
        match &expr.kind {
            ExprKind::Ident(name) => self.lookup_var(name).map(|v| v.semantic_ty),
            ExprKind::Field { object, field, .. } => match self.infer_lvalue_type(object)? {
                Type::Schema(sname) => self
                    .parent
                    .checked
                    .schemas
                    .get(&sname)
                    .and_then(|d| d.field_map.get(field))
                    .cloned(),
                _ => None,
            },
            ExprKind::Index { object, .. } => match self.infer_lvalue_type(object)? {
                Type::List(inner) => Some(*inner),
                Type::Map(_, val) => Some(*val),
                Type::Tensor(_) => Some(Type::F32),
                _ => None,
            },
            _ => None,
        }
    }
    fn coerce_shape_to_list(&mut self, reg: Reg) -> Reg {
        if !self.reg_is_shape_list.contains(&reg) {
            return reg;
        }
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::ShapeToList { dst, src: reg });
        dst
    }

    fn lower_lvalue_path(
        &mut self,
        expr: &Expr,
    ) -> Option<(VarId, Type, Vec<IrLValueStep>, String)> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                let info = self.lookup_var(name)?;
                let root_schema = match &info.semantic_ty {
                    Type::Schema(s) => s.clone(),
                    _ => String::new(),
                };
                Some((info.id, info.semantic_ty, Vec::new(), root_schema))
            }
            ExprKind::Field {
                object,
                field,
                field_span,
                ..
            } => {
                let (var, obj_ty, mut steps, root_schema) = self.lower_lvalue_path(object)?;
                let Type::Schema(sname) = obj_ty else {
                    self.parent.unsupported(*field_span, "target assignment bukan schema");
                    return None;
                };
                let fty = self
                    .parent
                    .checked
                    .schemas
                    .get(&sname)
                    .and_then(|d| d.field_map.get(field))
                    .cloned()
                    .unwrap_or(Type::Void);
                steps.push(IrLValueStep::Field {
                    owner_schema: sname,
                    field: field.clone(),
                });
                Some((var, fty, steps, root_schema))
            }
            ExprKind::Index { object, index } => {
                let (var, obj_ty, mut steps, root_schema) = self.lower_lvalue_path(object)?;
                match obj_ty {
                    Type::List(elem_ty) => {
                        let elem_ir = self.parent.type_to_ir(&elem_ty, expr.span);
                        let (idx_r, _) = self.lower_expr(index);
                        steps.push(IrLValueStep::Index {
                            idx: idx_r,
                            elem_ty: elem_ir,
                        });
                        Some((var, *elem_ty, steps, root_schema))
                    }
                    Type::Map(k_ty, v_ty) => {
                        let k_ir = self.parent.type_to_ir(&k_ty, expr.span);
                        let v_ir = self.parent.type_to_ir(&v_ty, expr.span);
                        let (key_r, _) = self.lower_expr_expected(index, Some(&k_ty));
                        steps.push(IrLValueStep::MapIndex {
                            key: key_r,
                            key_ty: k_ir,
                            val_ty: v_ir,
                        });
                        Some((var, *v_ty, steps, root_schema))
                    }
                    _ => {
                        self.parent
                            .unsupported(expr.span, "target assignment bukan list[T] atau map[K, V]");
                        None
                    }
                }
            }
            _ => {
                self.parent.unsupported(expr.span, "target assignment kompleks");
                None
            }
        }
    }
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
            TypeAnn::ChildProc(_) => Type::ChildProc,
            TypeAnn::UnixListener(_) => Type::UnixListener,
            TypeAnn::UnixStream(_) => Type::UnixStream,
            TypeAnn::List(inner, _) => Type::List(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Map(k, v, _) => Type::Map(
                Box::new(self.resolve_type_ann(k)),
                Box::new(self.resolve_type_ann(v)),
            ),
            TypeAnn::Task(inner, _) => Type::Task(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Chan(inner, _) => Type::Chan(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Option(inner, _) => Type::Option(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Result(ok, err, _) => Type::Result(
                Box::new(self.resolve_type_ann(ok)),
                Box::new(self.resolve_type_ann(err)),
            ),
            TypeAnn::Named(n, _) => {
                if self.parent.checked.enums.contains_key(n) {
                    Type::Enum(n.clone())
                } else {
                    Type::Schema(n.clone())
                }
            }
            TypeAnn::Tensor(dims, _) => {
                let d = dims.iter().map(dim_ann_to_dim).collect();
                Type::Tensor(d)
            }
        }
    }

    fn resolve_ir_type_arg(&mut self, arg: &Expr) -> Option<Type> {
        if let Some(ty) = self
            .parent
            .checked
            .resolved_type_args
            .get(&(arg.span.start, arg.span.end))
        {
            return Some(ty.clone());
        }
        match &arg.kind {
            ExprKind::TypeArg(ann) => Some(self.resolve_type_ann(ann)),
            ExprKind::Ident(name) => {
                if self.parent.checked.schemas.contains_key(name) {
                    Some(Type::Schema(name.clone()))
                } else if self.parent.checked.enums.contains_key(name) {
                    Some(Type::Enum(name.clone()))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn lower_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let {
                name,
                ty,
                value,
                span,
                ..
            } => {
                let expected_ann = ty.as_ref().map(|a| self.resolve_type_ann(a));
                let (mut reg, inferred_ty) =
                    self.lower_expr_expected(value, expected_ann.as_ref());
                if let Some(TypeAnn::Tensor(ann_dims, _)) = ty {
                    let resolved_dims: Vec<Dim> = ann_dims.iter().map(dim_ann_to_dim).collect();
                    let needs_runtime_assert = matches!(inferred_ty, Type::UncheckedTensor { .. })
                        || resolved_dims.iter().any(Dim::has_runtime)
                        || matches!(
                            &inferred_ty,
                            Type::Tensor(idims) if idims.iter().any(Dim::has_runtime)
                        );
                    if needs_runtime_assert {
                        let expected_dims: Vec<Option<usize>> = resolved_dims
                            .iter()
                            .map(|d| match d {
                                Dim::Lit(n) => Some(*n),
                                _ => None,
                            })
                            .collect();
                        self.instrs.push(IrInstr::AssertTensorShape {
                            src: reg,
                            expected_dims,
                        });
                    }
                }
                let final_sem_ty = expected_ann.unwrap_or(inferred_ty);
                let keep_shape_list = ty.is_none()
                    && self.reg_is_shape_list.contains(&reg)
                    && matches!(final_sem_ty, Type::List(ref inner) if **inner == Type::I64);
                let ir_ty = if keep_shape_list {
                    IrType::ShapeList
                } else {
                    if self.reg_is_shape_list.contains(&reg) {
                        reg = self.coerce_shape_to_list(reg);
                    }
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
                match target {
                    AssignTarget::Var { name, .. } => {
                        let info = self.lookup_var(name);
                        let expected = info.as_ref().map(|i| i.semantic_ty.clone());
                        let (mut val_reg, _) = self.lower_expr_expected(value, expected.as_ref());
                        if let Some(info) = info {
                            if info.ir_ty != IrType::ShapeList {
                                val_reg = self.coerce_shape_to_list(val_reg);
                            }
                            self.instrs.push(IrInstr::StoreVar {
                                var: info.id,
                                src: val_reg,
                                ty: info.ir_ty,
                            });
                        }
                    }
                    AssignTarget::Index { object, index, .. } => {
                        let lval = self.lower_lvalue_path(object);
                        let key_sem = lval.as_ref().and_then(|(_, obj_ty, _, _)| match obj_ty {
                            Type::Map(k, _) => Some((**k).clone()),
                            _ => None,
                        });
                        let (idx_r, _) = self.lower_expr_expected(index, key_sem.as_ref());
                        let elem_sem = lval.as_ref().and_then(|(_, obj_ty, _, _)| match obj_ty {
                            Type::List(inner) | Type::Map(_, inner) => Some((**inner).clone()),
                            _ => None,
                        });
                        let (mut val_r, val_ty) = self.lower_expr_expected(value, elem_sem.as_ref());
                        val_r = self.coerce_shape_to_list(val_r);
                        if let Some((var_id, obj_ty, steps, _)) = lval {
                            match obj_ty {
                                Type::Map(k_ty, v_ty) => {
                                    let k_ir = self.parent.type_to_ir(&k_ty, *span);
                                    let v_ir = self.parent.type_to_ir(&v_ty, *span);
                                    self.instrs.push(IrInstr::MapSet {
                                        var: var_id,
                                        path: steps,
                                        key: idx_r,
                                        val: val_r,
                                        key_ty: k_ir,
                                        val_ty: v_ir,
                                    });
                                }
                                Type::List(inner) => {
                                    let elem_ir = self.parent.type_to_ir(&inner, *span);
                                    self.instrs.push(IrInstr::ListSet {
                                        var: var_id,
                                        path: steps,
                                        idx: idx_r,
                                        val: val_r,
                                        elem_ty: elem_ir,
                                    });
                                }
                                _ => {
                                    let elem_ir = self.parent.type_to_ir(&val_ty, *span);
                                    self.instrs.push(IrInstr::ListSet {
                                        var: var_id,
                                        path: steps,
                                        idx: idx_r,
                                        val: val_r,
                                        elem_ty: elem_ir,
                                    });
                                }
                            }
                        }
                    }
                    AssignTarget::Field {
                        object,
                        field,
                        field_span,
                        ..
                    } => {
                        let lval = self.lower_lvalue_path(object);
                        let field_sem = lval.as_ref().and_then(|(_, obj_ty, _, _)| match obj_ty {
                            Type::Schema(sname) => self
                                .parent
                                .checked
                                .schemas
                                .get(sname)
                                .and_then(|d| d.field_map.get(field))
                                .cloned(),
                            _ => None,
                        });
                        let (mut val_reg, val_sem_ty) =
                            self.lower_expr_expected(value, field_sem.as_ref());
                        val_reg = self.coerce_shape_to_list(val_reg);
                        if let Some((var_id, obj_ty, mut steps, root_schema)) = lval {
                            if let Type::Schema(sname) = obj_ty {
                                steps.push(IrLValueStep::Field {
                                    owner_schema: sname,
                                    field: field.clone(),
                                });
                                let field_ir_ty = self.parent.type_to_ir(&val_sem_ty, *span);
                                self.instrs.push(IrInstr::FieldSet {
                                    var: var_id,
                                    root_schema,
                                    path: steps,
                                    val: val_reg,
                                    ty: field_ir_ty,
                                });
                            } else {
                                self.parent.unsupported(*field_span, "target assignment bukan schema");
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
            Stmt::ForIn {
                var,
                iter,
                body,
                span,
                ..
            } => {
                let (raw_iter, iter_ty) = self.lower_expr(iter);
                let iter_reg = self.coerce_shape_to_list(raw_iter);
                let Type::List(elem_sem_ty) = iter_ty else {
                    self.parent.unsupported(*span, "for .. in non-list");
                    return;
                };
                let elem_ir_ty = self.parent.type_to_ir(&elem_sem_ty, *span);
                let list_ir_ty = IrType::List(Box::new(elem_ir_ty.clone()));

                self.scopes.push(HashMap::new());
                let list_var = self.alloc_var(
                    "__iter_list",
                    list_ir_ty.clone(),
                    Type::List(elem_sem_ty.clone()),
                );
                self.instrs.push(IrInstr::StoreVar {
                    var: list_var,
                    src: iter_reg,
                    ty: list_ir_ty.clone(),
                });

                let idx_var = self.alloc_var("__iter_idx", IrType::I64, Type::I64);
                let zero_r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt { dst: zero_r, val: 0 });
                self.instrs.push(IrInstr::StoreVar {
                    var: idx_var,
                    src: zero_r,
                    ty: IrType::I64,
                });

                let len_var = self.alloc_var("__iter_len", IrType::I64, Type::I64);
                let len_r = self.alloc_reg();
                self.instrs.push(IrInstr::ListLen {
                    dst: len_r,
                    src: iter_reg,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: len_var,
                    src: len_r,
                    ty: IrType::I64,
                });

                let elem_var = self.alloc_var(var, elem_ir_ty.clone(), *elem_sem_ty);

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
                let cur_idx_r = self.alloc_reg();
                let len_load_r = self.alloc_reg();
                let cond_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: cur_idx_r,
                    var: idx_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::LoadVar {
                    dst: len_load_r,
                    var: len_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Binary {
                    dst: cond_r,
                    op: BinaryOp::Lt,
                    lhs: cur_idx_r,
                    rhs: len_load_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_r,
                    target: exit,
                });

                let list_load_r = self.alloc_reg();
                let elem_idx_r = self.alloc_reg();
                let elem_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: list_load_r,
                    var: list_var,
                    ty: list_ir_ty,
                });
                self.instrs.push(IrInstr::LoadVar {
                    dst: elem_idx_r,
                    var: idx_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::ListGet {
                    dst: elem_r,
                    list: list_load_r,
                    idx: elem_idx_r,
                    elem_ty: elem_ir_ty.clone(),
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: elem_var,
                    src: elem_r,
                    ty: elem_ir_ty,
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
                    var: idx_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::ConstInt { dst: one_r, val: 1 });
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
                    var: idx_var,
                    src: next_r,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Jump(header));
                self.instrs.push(IrInstr::Label(exit));
                self.instrs.push(IrInstr::LoopEnd { id: loop_id });
                self.scopes.pop();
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
                    let expected_ret = self.ret_sem_ty.clone();
                    let (mut r, ty) = self.lower_expr_expected(e, Some(&expected_ret));
                    r = self.coerce_shape_to_list(r);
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
        self.lower_expr_expected(expr, None)
    }

    fn lower_expr_expected(&mut self, expr: &Expr, expected: Option<&Type>) -> (Reg, Type) {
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
                    if info.ir_ty == IrType::ShapeList {
                        self.reg_is_shape_list.insert(r);
                    }
                    self.instrs.push(IrInstr::LoadVar {
                        dst: r,
                        var: info.id,
                        ty: info.ir_ty,
                    });
                    (r, info.semantic_ty)
                } else if name == "None" {
                    self.lower_option_none(expr.span, expected)
                } else {
                    (self.alloc_reg(), Type::Void)
                }
            }
            ExprKind::ListLit(items) => {
                let expected_elem = match expected {
                    Some(Type::List(inner)) => Some((**inner).clone()),
                    _ => None,
                };
                if items.is_empty() {
                    let Some(elem_sem) = expected_elem else {
                        self.parent.unsupported(expr.span, "list kosong tanpa tipe");
                        return (self.alloc_reg(), Type::Void);
                    };
                    let elem_ir = self.parent.type_to_ir(&elem_sem, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::ListNew {
                        dst,
                        elem_ty: elem_ir,
                        items: Vec::new(),
                    });
                    return (dst, Type::List(Box::new(elem_sem)));
                }
                let mut item_regs = Vec::with_capacity(items.len());
                let mut elem_sem_opt = expected_elem.clone();
                for it in items {
                    let (mut r, it_ty) = self.lower_expr_expected(it, elem_sem_opt.as_ref());
                    r = self.coerce_shape_to_list(r);
                    if elem_sem_opt.is_none() {
                        elem_sem_opt = Some(it_ty);
                    }
                    item_regs.push(r);
                }
                let elem_sem = elem_sem_opt.unwrap_or(Type::Void);
                let elem_ir = self.parent.type_to_ir(&elem_sem, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::ListNew {
                    dst,
                    elem_ty: elem_ir,
                    items: item_regs,
                });
                (dst, Type::List(Box::new(elem_sem)))
            }
            ExprKind::MapLit(entries) => {
                let (expected_k, expected_v) = match expected {
                    Some(Type::Map(k, v)) => (Some((**k).clone()), Some((**v).clone())),
                    _ => (None, None),
                };
                if entries.is_empty() {
                    let (Some(k_sem), Some(v_sem)) = (expected_k, expected_v) else {
                        self.parent.unsupported(expr.span, "map kosong tanpa tipe");
                        return (self.alloc_reg(), Type::Void);
                    };
                    let k_ir = self.parent.type_to_ir(&k_sem, expr.span);
                    let v_ir = self.parent.type_to_ir(&v_sem, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::MapNew {
                        dst,
                        key_ty: k_ir,
                        val_ty: v_ir,
                        entries: Vec::new(),
                    });
                    return (dst, Type::Map(Box::new(k_sem), Box::new(v_sem)));
                }
                let mut lowered_entries = Vec::with_capacity(entries.len());
                let mut k_sem_opt = expected_k;
                let mut v_sem_opt = expected_v;
                for (kexpr, vexpr) in entries {
                    let (kr, kty) = self.lower_expr_expected(kexpr, k_sem_opt.as_ref());
                    let (mut vr, vty) = self.lower_expr_expected(vexpr, v_sem_opt.as_ref());
                    vr = self.coerce_shape_to_list(vr);
                    if k_sem_opt.is_none() {
                        k_sem_opt = Some(kty);
                    }
                    if v_sem_opt.is_none() {
                        v_sem_opt = Some(vty);
                    }
                    lowered_entries.push((kr, vr));
                }
                let k_sem = k_sem_opt.unwrap_or(Type::Void);
                let v_sem = v_sem_opt.unwrap_or(Type::Void);
                let k_ir = self.parent.type_to_ir(&k_sem, expr.span);
                let v_ir = self.parent.type_to_ir(&v_sem, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::MapNew {
                    dst,
                    key_ty: k_ir,
                    val_ty: v_ir,
                    entries: lowered_entries,
                });
                (dst, Type::Map(Box::new(k_sem), Box::new(v_sem)))
            }
            ExprKind::TypeArg(_) => {
                self.parent.unsupported(expr.span, "type argument");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::Spawn(_) => {
                self.parent.unsupported(expr.span, "spawn / Task");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::EnumCtor {
                enum_name,
                variant,
                args,
                ..
            } => self.lower_enum_ctor(enum_name, variant, args, expr.span, expected),
            ExprKind::Match { scrutinee, arms } => {
                self.lower_match(scrutinee, arms, expr.span, expected)
            }
            ExprKind::Select { .. } => {
                self.parent.unsupported(expr.span, "select");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::TryOp(inner) => self.lower_try_op(inner, expr.span, expected),
            ExprKind::StructLit { name, fields, .. } => {
                let target_name = self.resolve_target_name(name).to_string();
                let schema_fields = self
                    .parent
                    .checked
                    .schemas
                    .get(&target_name)
                    .map(|d| d.field_map.clone());
                let mut lowered_fields = Vec::with_capacity(fields.len());
                for (fname, _, fexpr) in fields {
                    let f_exp = schema_fields.as_ref().and_then(|fm| fm.get(fname));
                    let (mut fr, fty) = self.lower_expr_expected(fexpr, f_exp);
                    fr = self.coerce_shape_to_list(fr);
                    let f_ir_ty = self.parent.type_to_ir(&fty, fexpr.span);
                    lowered_fields.push((fname.clone(), fr, f_ir_ty));
                }
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::StructInit {
                    dst: r,
                    schema: target_name.clone(),
                    fields: lowered_fields,
                });
                (r, Type::Schema(target_name))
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

                let (mut lhs, lt, mut rhs, rt) = if matches!(*op, BinaryOp::Eq | BinaryOp::NotEq) {
                    let left_needs_ctx =
                        matches!(&left.kind, ExprKind::ListLit(items) if items.is_empty())
                            || matches!(&left.kind, ExprKind::MapLit(entries) if entries.is_empty())
                            || is_untyped_variant_ctor(left);
                    if left_needs_ctx {
                        let (rr, rt) = self.lower_expr(right);
                        let (lr, lt) = self.lower_expr_expected(left, Some(&rt));
                        (lr, lt, rr, rt)
                    } else {
                        let (lr, lt) = self.lower_expr(left);
                        let (rr, rt) = self.lower_expr_expected(right, Some(&lt));
                        (lr, lt, rr, rt)
                    }
                } else {
                    let (lr, lt) = self.lower_expr(left);
                    let (rr, rt) = self.lower_expr(right);
                    (lr, lt, rr, rt)
                };
                if self.reg_is_shape_list.contains(&lhs) || self.reg_is_shape_list.contains(&rhs) {
                    lhs = self.coerce_shape_to_list(lhs);
                    rhs = self.coerce_shape_to_list(rhs);
                }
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
                        self.reg_is_shape_list.insert(dst);
                        (dst, Type::List(Box::new(Type::I64)))
                    }
                    Type::ProcResult => {
                        let fty = match field.as_str() {
                            "status" => Type::I64,
                            "stdout" | "stderr" => Type::Str,
                            _ => {
                                self.parent
                                    .unsupported(expr.span, &format!("ProcResult.{}", field));
                                return (self.alloc_reg(), Type::Void);
                            }
                        };
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: "ProcResult".to_string(),
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
                    }
                    Type::Request => {
                        let fty = match field.as_str() {
                            "method" | "path" | "query" | "body" => Type::Str,
                            "headers" => Type::Map(Box::new(Type::Str), Box::new(Type::Str)),
                            _ => {
                                self.parent
                                    .unsupported(expr.span, &format!("Request.{}", field));
                                return (self.alloc_reg(), Type::Void);
                            }
                        };
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: "Request".to_string(),
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
                    }
                    Type::Response => {
                        let fty = match field.as_str() {
                            "status" => Type::I64,
                            "body" | "content_type" => Type::Str,
                            "headers" => Type::Map(Box::new(Type::Str), Box::new(Type::Str)),
                            _ => {
                                self.parent
                                    .unsupported(expr.span, &format!("Response.{}", field));
                                return (self.alloc_reg(), Type::Void);
                            }
                        };
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: "Response".to_string(),
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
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
                let (obj_reg, obj_ty) = self.lower_expr(object);
                if let Type::Map(k_ty, v_ty) = obj_ty {
                    let (key_reg, _) = self.lower_expr_expected(index, Some(&k_ty));
                    let k_ir = self.parent.type_to_ir(&k_ty, expr.span);
                    let v_ir = self.parent.type_to_ir(&v_ty, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::MapGet {
                        dst,
                        map: obj_reg,
                        key: key_reg,
                        key_ty: k_ir,
                        val_ty: v_ir,
                    });
                    return (dst, *v_ty);
                }
                let (idx_reg, _) = self.lower_expr(index);
                if self.reg_is_shape_list.contains(&obj_reg) {
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::ShapeIndex {
                        dst,
                        src: obj_reg,
                        idx: idx_reg,
                    });
                    return (dst, Type::I64);
                }
                if let Type::List(elem_ty) = obj_ty {
                    let elem_ir = self.parent.type_to_ir(&elem_ty, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::ListGet {
                        dst,
                        list: obj_reg,
                        idx: idx_reg,
                        elem_ty: elem_ir,
                    });
                    return (dst, *elem_ty);
                }
                if matches!(obj_ty, Type::Tensor(ref d) if d.len() == 1)
                    || matches!(obj_ty, Type::UncheckedTensor { rank: Some(1), .. })
                {
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::TensorIndex {
                        dst,
                        src: obj_reg,
                        idx: idx_reg,
                    });
                    return (dst, Type::F32);
                }
                self.parent.unsupported(expr.span, "indexing non-list/non-map");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::Call { callee, args } => self.lower_call(callee, args, expr.span, expected),
        }
    }

    fn lower_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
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
                                                if let Dim::Lit(expected) = dim_ann_to_dim(ann) {
                                                    if actual != expected {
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
                                if let Some(target_sem_ty) = self.resolve_ir_type_arg(&args[1]) {
                                    let expected_dims = match &target_sem_ty {
                                        Type::Tensor(dims) => dims
                                            .iter()
                                            .map(|d| match d {
                                                Dim::Lit(n) => *n as i64,
                                                _ => -1,
                                            })
                                            .collect(),
                                        _ => Vec::new(),
                                    };
                                    if expected_dims.len() > 2 {
                                        self.parent.unsupported(span, "json.parse() tensor rank > 2");
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                    let (raw, _) =
                                        self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let target_ty =
                                        self.parent.type_to_ir(&target_sem_ty, args[1].span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::JsonParse {
                                        dst,
                                        raw,
                                        target_ty,
                                        expected_dims,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, target_sem_ty);
                                }
                            }
                            self.parent.unsupported(span, "json.parse()");
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("json", "stringify") => {
                            let (mut src, src_sem_ty) = self.lower_expr(&args[0]);
                            src = self.coerce_shape_to_list(src);
                            let src_ty = self.parent.type_to_ir(&src_sem_ty, args[0].span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::JsonStringify {
                                dst,
                                src,
                                src_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("str", member) => {
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            let (op, out_sem, arg_expected): (StrOpKind, Type, Vec<Option<Type>>) =
                                match member {
                                    "split" => (StrOpKind::Split, str_list_ty.clone(), vec![None, None]),
                                    "contains" => (StrOpKind::Contains, Type::Bool, vec![None, None]),
                                    "starts_with" => (StrOpKind::StartsWith, Type::Bool, vec![None, None]),
                                    "ends_with" => (StrOpKind::EndsWith, Type::Bool, vec![None, None]),
                                    "lower" => (StrOpKind::Lower, Type::Str, vec![None]),
                                    "upper" => (StrOpKind::Upper, Type::Str, vec![None]),
                                    "trim" => (StrOpKind::Trim, Type::Str, vec![None]),
                                    "replace" => (StrOpKind::Replace, Type::Str, vec![None, None, None]),
                                    "slice" => (StrOpKind::Slice, Type::Str, vec![None, None, None]),
                                    "join" => (StrOpKind::Join, Type::Str, vec![Some(str_list_ty), None]),
                                    "byte_at" => (StrOpKind::ByteAt, Type::I64, vec![None, None]),
                                    "from_byte" => (StrOpKind::FromByte, Type::Str, vec![None]),
                                    _ => {
                                        self.parent.unsupported(span, &format!("str.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for (idx, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(idx).and_then(|o| o.as_ref());
                                let (ar, _) = self.lower_expr_expected(a, exp);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::StrOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("fs", member) => {
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            let (op, out_sem) = match member {
                                "read" => (FsOpKind::Read, Type::Str),
                                "write" => (FsOpKind::Write, Type::Void),
                                "exists" => (FsOpKind::Exists, Type::Bool),
                                "list_dir" => (FsOpKind::ListDir, str_list_ty),
                                "mkdir" => (FsOpKind::Mkdir, Type::Void),
                                "remove" => (FsOpKind::Remove, Type::Void),
                                "is_dir" => (FsOpKind::IsDir, Type::Bool),
                                _ => {
                                    self.parent.unsupported(span, &format!("fs.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for a in args {
                                let (ar, _) = self.lower_expr(a);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::FsOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("os", "args") => {
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::OsArgs { dst });
                            return (dst, Type::List(Box::new(Type::Str)));
                        }
                        ("os", "exit") => {
                            let (code, _) = self.lower_expr(&args[0]);
                            self.instrs.push(IrInstr::OsExit { code });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("os", "pid") => {
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::OsPid { dst });
                            return (dst, Type::I64);
                        }
                        ("os", "chmod") => {
                            let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (mode, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                            self.instrs.push(IrInstr::OsChmod { path, mode });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("proc", "run") => {
                            let (cmd, _) = self.lower_expr(&args[0]);
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            let (mut raw_args, _) =
                                self.lower_expr_expected(&args[1], Some(&str_list_ty));
                            raw_args = self.coerce_shape_to_list(raw_args);
                            let env = if args.len() == 3 {
                                let env_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                                let (er, _) = self.lower_expr_expected(&args[2], Some(&env_ty));
                                Some(er)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::ProcRun {
                                dst,
                                cmd,
                                args: raw_args,
                                env,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::ProcResult);
                        }
                        ("io", "eprint") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let ir_ty = if self.reg_is_shape_list.contains(&src) {
                                IrType::ShapeList
                            } else {
                                self.parent.type_to_ir(&ty, args[0].span)
                            };
                            self.instrs.push(IrInstr::Eprint { src, ty: ir_ty });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("io", "read_line") => {
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::IoReadLine {
                                dst,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("time", member) => {
                            let (op, out_sem, arg_expected): (TimeOpKind, Type, Vec<Option<Type>>) =
                                match member {
                                    "now_ms" => (TimeOpKind::NowMs, Type::I64, vec![]),
                                    "now_iso" => (TimeOpKind::NowIso, Type::Str, vec![]),
                                    "sleep_ms" => (TimeOpKind::SleepMs, Type::Void, vec![Some(Type::I64)]),
                                    _ => {
                                        self.parent
                                            .unsupported(span, &format!("time.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let mut arg_regs = Vec::with_capacity(args.len());
                            for (i, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(i).and_then(|e| e.as_ref());
                                let (r, _) = self.lower_expr_expected(a, exp);
                                arg_regs.push(r);
                            }
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::TimeOp {
                                dst,
                                op,
                                args: arg_regs,
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("crypto", member) => {
                            let (op, out_sem, arg_expected): (CryptoOpKind, Type, Vec<Option<Type>>) =
                                match member {
                                    "sha256" => (CryptoOpKind::Sha256, Type::Str, vec![Some(Type::Str)]),
                                    "ct_eq" => (
                                        CryptoOpKind::CtEq,
                                        Type::Bool,
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "random_hex" => {
                                        (CryptoOpKind::RandomHex, Type::Str, vec![Some(Type::I64)])
                                    }
                                    "uuid4" => (CryptoOpKind::Uuid4, Type::Str, vec![]),
                                    _ => {
                                        self.parent
                                            .unsupported(span, &format!("crypto.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let mut arg_regs = Vec::with_capacity(args.len());
                            for (i, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(i).and_then(|e| e.as_ref());
                                let (r, _) = self.lower_expr_expected(a, exp);
                                arg_regs.push(r);
                            }
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::CryptoOp {
                                dst,
                                op,
                                args: arg_regs,
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("http", "query_param") => {
                            let (query, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (key, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpQueryParam {
                                dst,
                                query,
                                key,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Option(Box::new(Type::Str)));
                        }
                        ("http", "text") => {
                            let (status, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let (body, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpMakeResponse {
                                dst,
                                status,
                                content_type: None,
                                body,
                                body_json_ty: None,
                                headers: None,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "json") => {
                            let (status, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let (mut body, val_sem) = self.lower_expr(&args[1]);
                            body = self.coerce_shape_to_list(body);
                            let val_ir = self.parent.type_to_ir(&val_sem, args[1].span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpMakeResponse {
                                dst,
                                status,
                                content_type: None,
                                body,
                                body_json_ty: Some(val_ir),
                                headers: None,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "response") => {
                            let (status, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let (ct, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (body, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                            let hdr_map_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let headers = if args.len() == 4 {
                                let (hr, _) = self.lower_expr_expected(&args[3], Some(&hdr_map_ty));
                                Some(hr)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpMakeResponse {
                                dst,
                                status,
                                content_type: Some(ct),
                                body,
                                body_json_ty: None,
                                headers,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "serve") => {
                            let ExprKind::Ident(handler_fn) = &args[1].kind else {
                                self.parent.unsupported(span, "http.serve()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let workers = if args.len() == 3 {
                                let (wr, _) = self.lower_expr_expected(&args[2], Some(&Type::I64));
                                Some(wr)
                            } else {
                                None
                            };
                            self.instrs.push(IrInstr::HttpServe {
                                addr,
                                handler_fn: handler_fn.clone(),
                                workers,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("mcp", "tool") => {
                            let ExprKind::Ident(handler_fn) = &args[2].kind else {
                                self.parent.unsupported(span, "mcp.tool()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let Some(sig) = self.parent.checked.functions.get(handler_fn).cloned() else {
                                self.parent.unsupported(span, "mcp.tool()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let input_schema = sig.params.first().and_then(|(_, pt)| match pt {
                                Type::Schema(s) => Some(s.clone()),
                                _ => None,
                            });
                            let input_json_schema = if let Some(ref sname) = input_schema {
                                match crate::runtime::schema_to_json_schema(
                                    sname,
                                    &self.parent.checked.schemas,
                                ) {
                                    Ok(v) => {
                                        serde_json::to_string(&v).unwrap_or_else(|_| "{}".to_string())
                                    }
                                    Err(_) => {
                                        self.parent
                                            .unsupported(span, &format!("mcp.tool({})", sname));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                }
                            } else {
                                serde_json::json!({
                                    "type": "object",
                                    "properties": {},
                                    "additionalProperties": false
                                })
                                .to_string()
                            };
                            let ret_ty = self.parent.type_to_ir(&sig.return_type, span);
                            let (name, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (description, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            self.instrs.push(IrInstr::McpRegisterTool {
                                name,
                                description,
                                handler_fn: handler_fn.clone(),
                                input_schema,
                                input_json_schema,
                                ret_ty,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("mcp", "dispatch_jsonrpc") => {
                            let (body, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (server_name, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (server_version, _) =
                                self.lower_expr_expected(&args[2], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::McpDispatchJsonrpc {
                                dst,
                                body,
                                server_name,
                                server_version,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("mcp", "serve_stdio") => {
                            let (server_name, _) =
                                self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (server_version, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            self.instrs.push(IrInstr::McpServeStdio {
                                server_name,
                                server_version,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("mcp", "serve_http") => {
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (server_name, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (server_version, _) =
                                self.lower_expr_expected(&args[2], Some(&Type::Str));
                            let workers = if args.len() == 4 {
                                let (wr, _) = self.lower_expr_expected(&args[3], Some(&Type::I64));
                                Some(wr)
                            } else {
                                None
                            };
                            self.instrs.push(IrInstr::McpServeHttp {
                                addr,
                                server_name,
                                server_version,
                                workers,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("db", member) => {
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            match member {
                                "exec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::Exec,
                                        args: vec![path, sql],
                                        schema: None,
                                        out_ty: IrType::I64,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::I64);
                                }
                                "exec_params" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (mut params, _) =
                                        self.lower_expr_expected(&args[2], Some(&str_list_ty));
                                    params = self.coerce_shape_to_list(params);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::ExecParams,
                                        args: vec![path, sql, params],
                                        schema: None,
                                        out_ty: IrType::I64,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::I64);
                                }
                                "query" => {
                                    let Some(Type::Schema(sname)) = self.resolve_ir_type_arg(&args[2]) else {
                                        self.parent.unsupported(span, "db.query()");
                                        return (self.alloc_reg(), Type::Void);
                                    };
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let out_sem = Type::List(Box::new(Type::Schema(sname.clone())));
                                    let out_ty = self.parent.type_to_ir(&out_sem, span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::Query,
                                        args: vec![path, sql],
                                        schema: Some(sname),
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, out_sem);
                                }
                                "query_params" => {
                                    let Some(Type::Schema(sname)) = self.resolve_ir_type_arg(&args[3]) else {
                                        self.parent.unsupported(span, "db.query_params()");
                                        return (self.alloc_reg(), Type::Void);
                                    };
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (mut params, _) =
                                        self.lower_expr_expected(&args[2], Some(&str_list_ty));
                                    params = self.coerce_shape_to_list(params);
                                    let out_sem = Type::List(Box::new(Type::Schema(sname.clone())));
                                    let out_ty = self.parent.type_to_ir(&out_sem, span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::QueryParams,
                                        args: vec![path, sql, params],
                                        schema: Some(sname),
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, out_sem);
                                }
                                "put_vec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (key, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                                    let (vec_r, _) = self.lower_expr(&args[3]);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::PutVec,
                                        args: vec![path, table, key, vec_r],
                                        schema: None,
                                        out_ty: IrType::Void,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::Void);
                                }
                                "get_vec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (key, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    let out_ty = IrType::Tensor { rank: 1 };
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::GetVec,
                                        args: vec![path, table, key],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (
                                        dst,
                                        Type::UncheckedTensor {
                                            rank: Some(1),
                                            source: "db.get_vec".to_string(),
                                        },
                                    );
                                }
                                "load_vecs" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    let out_ty = IrType::Tensor { rank: 2 };
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::LoadVecs,
                                        args: vec![path, table],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (
                                        dst,
                                        Type::UncheckedTensor {
                                            rank: Some(2),
                                            source: "db.load_vecs".to_string(),
                                        },
                                    );
                                }
                                "load_vecs_by_keys" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (mut keys, _) =
                                        self.lower_expr_expected(&args[2], Some(&str_list_ty));
                                    keys = self.coerce_shape_to_list(keys);
                                    let dst = self.alloc_reg();
                                    let out_ty = IrType::Tensor { rank: 2 };
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::LoadVecsByKeys,
                                        args: vec![path, table, keys],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (
                                        dst,
                                        Type::UncheckedTensor {
                                            rank: Some(2),
                                            source: "db.load_vecs_by_keys".to_string(),
                                        },
                                    );
                                }
                                "vec_keys" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let out_sem = str_list_ty;
                                    let out_ty = self.parent.type_to_ir(&out_sem, span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::VecKeys,
                                        args: vec![path, table],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, out_sem);
                                }
                                "delete_vec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (key, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::DeleteVec,
                                        args: vec![path, table, key],
                                        schema: None,
                                        out_ty: IrType::Bool,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::Bool);
                                }
                                _ => {
                                    self.parent
                                        .unsupported(span, &format!("db.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            }
                        }
                        _ if matches!(
                            ns.as_str(),
                            "llm"
                                | "http"
                                | "toml"
                                | "env"
                                | "fs"
                                | "gguf"
                                | "py"
                                | "io"
                                | "os"
                                | "proc"
                                | "chan"
                                | "unix"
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
            if let Some(Type::Schema(tname) | Type::Enum(tname)) = self.infer_lvalue_type(object) {
                let mkey = impl_method_key(&tname, field);
                if let Some(sig) = self.parent.checked.functions.get(&mkey).cloned() {
                    if self.parent.checked.method_receivers.get(&mkey).copied()
                        == Some(SelfKind::MutValue)
                    {
                        if let Some((var_id, target_sem_ty, steps, _)) =
                            self.lower_lvalue_path(object)
                        {
                            let target_ir = self.parent.type_to_ir(&target_sem_ty, span);
                            return self.lower_fn_sig_call(
                                &mkey,
                                &sig,
                                Some(target_sem_ty),
                                None,
                                args,
                                span,
                                Some((var_id, steps, target_ir)),
                            );
                        }
                        return (self.alloc_reg(), Type::Void);
                    }
                    let (obj_reg, obj_ty) = self.lower_expr(object);
                    return self.lower_fn_sig_call(
                        &mkey,
                        &sig,
                        Some(obj_ty),
                        Some(obj_reg),
                        args,
                        span,
                        None,
                    );
                }
            }
            if field == "push" && matches!(self.infer_lvalue_type(object), Some(Type::List(_))) {
                if let Some((var_id, Type::List(elem_sem), steps, _)) =
                    self.lower_lvalue_path(object)
                {
                    let (mut val_reg, _) = self.lower_expr_expected(&args[0], Some(&elem_sem));
                    val_reg = self.coerce_shape_to_list(val_reg);
                    let elem_ir = self.parent.type_to_ir(&elem_sem, span);
                    self.instrs.push(IrInstr::ListPush {
                        var: var_id,
                        path: steps,
                        val: val_reg,
                        elem_ty: elem_ir,
                    });
                    return (self.alloc_reg(), Type::Void);
                }
            }
            if field == "remove" && matches!(self.infer_lvalue_type(object), Some(Type::Map(_, _))) {
                if let Some((var_id, Type::Map(k_sem, v_sem), steps, _)) =
                    self.lower_lvalue_path(object)
                {
                    let (key_r, _) = self.lower_expr_expected(&args[0], Some(&k_sem));
                    let key_ir = self.parent.type_to_ir(&k_sem, span);
                    let val_ir = self.parent.type_to_ir(&v_sem, span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::MapRemove {
                        dst,
                        var: var_id,
                        path: steps,
                        key: key_r,
                        key_ty: key_ir,
                        val_ty: val_ir,
                    });
                    return (dst, Type::Bool);
                }
            }
            if matches!(
                field.as_str(),
                "len"
                    | "get"
                    | "has"
                    | "keys"
                    | "values"
                    | "is_some"
                    | "is_none"
                    | "is_ok"
                    | "is_err"
                    | "unwrap_or"
                    | "ok"
                    | "err"
                    | "header"
            ) {
                let (obj_reg, obj_ty) = self.lower_expr(object);
                if let Type::Schema(ref tname) | Type::Enum(ref tname) = obj_ty {
                    let mkey = impl_method_key(tname, field);
                    if let Some(sig) = self.parent.checked.functions.get(&mkey).cloned() {
                        return self.lower_fn_sig_call(
                            &mkey,
                            &sig,
                            Some(obj_ty),
                            Some(obj_reg),
                            args,
                            span,
                            None,
                        );
                    }
                }
                match (field.as_str(), obj_ty) {
                    ("len", Type::Str) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::StrLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::List(_)) if self.reg_is_shape_list.contains(&obj_reg) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ShapeLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::List(_)) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ListLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::Map(_, _)) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("header", ref hdr_ty @ (Type::Request | Type::Response)) => {
                        let is_response = matches!(hdr_ty, Type::Response);
                        let (name_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::HttpHeaderGet {
                            dst,
                            src: obj_reg,
                            is_response,
                            name: name_r,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("get", Type::Map(k_sem, v_sem)) => {
                        let (key_r, _) = self.lower_expr_expected(&args[0], Some(&k_sem));
                        let (mut def_r, _) = self.lower_expr_expected(&args[1], Some(&v_sem));
                        def_r = self.coerce_shape_to_list(def_r);
                        let key_ir = self.parent.type_to_ir(&k_sem, span);
                        let val_ir = self.parent.type_to_ir(&v_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapGetOr {
                            dst,
                            map: obj_reg,
                            key: key_r,
                            default: def_r,
                            key_ty: key_ir,
                            val_ty: val_ir,
                        });
                        return (dst, *v_sem);
                    }
                    ("has", Type::Map(k_sem, _)) => {
                        let (key_r, _) = self.lower_expr_expected(&args[0], Some(&k_sem));
                        let key_ir = self.parent.type_to_ir(&k_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapHas {
                            dst,
                            map: obj_reg,
                            key: key_r,
                            key_ty: key_ir,
                        });
                        return (dst, Type::Bool);
                    }
                    ("keys", Type::Map(k_sem, _)) => {
                        let key_ir = self.parent.type_to_ir(&k_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapKeys {
                            dst,
                            map: obj_reg,
                            key_ty: key_ir,
                        });
                        return (dst, Type::List(k_sem));
                    }
                    ("values", Type::Map(_, v_sem)) => {
                        let val_ir = self.parent.type_to_ir(&v_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapValues {
                            dst,
                            map: obj_reg,
                            val_ty: val_ir,
                        });
                        return (dst, Type::List(v_sem));
                    }
                    ("is_some" | "is_none", obj_ty @ Type::Option(_)) => {
                        let target_tag = if field == "is_some" { 1i64 } else { 0i64 };
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: target_tag,
                        });
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Bool);
                    }
                    ("is_ok" | "is_err", obj_ty @ Type::Result(_, _)) => {
                        let target_tag = if field == "is_ok" { 0i64 } else { 1i64 };
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: target_tag,
                        });
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Bool);
                    }
                    ("unwrap_or", obj_ty @ (Type::Option(_) | Type::Result(_, _))) => {
                        let (ok_sem, ok_tag) = match &obj_ty {
                            Type::Option(inner) => (inner.as_ref().clone(), 1usize),
                            Type::Result(ok, _) => (ok.as_ref().clone(), 0usize),
                            _ => unreachable!(),
                        };
                        let (mut def_r, _) = self.lower_expr_expected(&args[0], Some(&ok_sem));
                        def_r = self.coerce_shape_to_list(def_r);
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let ok_ir = self.parent.type_to_ir(&ok_sem, span);
                        let res_var = self.alloc_temp_var("__unwrap_or", ok_ir.clone());
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: def_r,
                            ty: ok_ir.clone(),
                        });
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir.clone(),
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: ok_tag as i64,
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        let done_lbl = self.alloc_label();
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: done_lbl,
                        });
                        let val_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumField {
                            dst: val_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                            tag: ok_tag,
                            field_idx: 0,
                            field_ty: ok_ir.clone(),
                        });
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: val_r,
                            ty: ok_ir.clone(),
                        });
                        self.instrs.push(IrInstr::Label(done_lbl));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::LoadVar {
                            dst,
                            var: res_var,
                            ty: ok_ir,
                        });
                        return (dst, ok_sem);
                    }
                    ("ok" | "err", obj_ty @ Type::Result(_, _)) => {
                        let (target_tag, out_sem) = match &obj_ty {
                            Type::Result(ok_sem, err_sem) if field == "ok" => {
                                (0usize, ok_sem.as_ref().clone())
                            }
                            Type::Result(_, err_sem) => (1usize, err_sem.as_ref().clone()),
                            _ => unreachable!(),
                        };
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let out_ir = self.parent.type_to_ir(&out_sem, span);
                        let opt_ir = IrType::Option(Box::new(out_ir.clone()));
                        let res_var = self.alloc_temp_var("__res_opt", opt_ir.clone());
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir.clone(),
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: target_tag as i64,
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        let none_lbl = self.alloc_label();
                        let done_lbl = self.alloc_label();
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: none_lbl,
                        });
                        let val_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumField {
                            dst: val_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                            tag: target_tag,
                            field_idx: 0,
                            field_ty: out_ir.clone(),
                        });
                        let some_r = self.alloc_reg();
                        self.instrs.push(IrInstr::OptionSome {
                            dst: some_r,
                            val: val_r,
                            inner_ty: out_ir.clone(),
                        });
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: some_r,
                            ty: opt_ir.clone(),
                        });
                        self.instrs.push(IrInstr::Jump(done_lbl));
                        self.instrs.push(IrInstr::Label(none_lbl));
                        let none_r = self.alloc_reg();
                        self.instrs.push(IrInstr::OptionNone {
                            dst: none_r,
                            inner_ty: out_ir,
                        });
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: none_r,
                            ty: opt_ir.clone(),
                        });
                        self.instrs.push(IrInstr::Label(done_lbl));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::LoadVar {
                            dst,
                            var: res_var,
                            ty: opt_ir,
                        });
                        return (dst, Type::Option(Box::new(out_sem)));
                    }
                    _ => {}
                }
                self.parent.unsupported(span, &format!("method .{}()", field));
                return (self.alloc_reg(), Type::Void);
            }
            let (obj_reg, obj_ty) = self.lower_expr(object);
            if let Type::Schema(ref tname) | Type::Enum(ref tname) = obj_ty {
                let mkey = impl_method_key(tname, field);
                if let Some(sig) = self.parent.checked.functions.get(&mkey).cloned() {
                    return self.lower_fn_sig_call(
                        &mkey,
                        &sig,
                        Some(obj_ty),
                        Some(obj_reg),
                        args,
                        span,
                        None,
                    );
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
            "Some" => self.lower_option_some(&args[0], span, expected),
            "Ok" => self.lower_result_ok(&args[0], span, expected),
            "Err" => self.lower_result_err(&args[0], span, expected),
            "print" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = if self.reg_is_shape_list.contains(&src) {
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
                match ty {
                    Type::Str => {
                        self.instrs.push(IrInstr::StrLen { dst, src });
                        (dst, Type::I64)
                    }
                    Type::List(_) if self.reg_is_shape_list.contains(&src) => {
                        self.instrs.push(IrInstr::ShapeLen { dst, src });
                        (dst, Type::I64)
                    }
                    Type::List(_) => {
                        self.instrs.push(IrInstr::ListLen { dst, src });
                        (dst, Type::I64)
                    }
                    Type::Map(_, _) => {
                        self.instrs.push(IrInstr::MapLen { dst, src });
                        (dst, Type::I64)
                    }
                    _ => {
                        self.instrs.push(IrInstr::ShapeLen { dst, src });
                        (dst, Type::I64)
                    }
                }
            }
            "str" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = if self.reg_is_shape_list.contains(&src) {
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
            "append" => {
                let (raw_list, list_ty) = self.lower_expr(&args[0]);
                let list_reg = self.coerce_shape_to_list(raw_list);
                let Type::List(elem_sem) = list_ty else {
                    self.parent.unsupported(span, "append()");
                    return (self.alloc_reg(), Type::Void);
                };
                let (mut val_reg, _) = self.lower_expr_expected(&args[1], Some(&elem_sem));
                val_reg = self.coerce_shape_to_list(val_reg);
                let elem_ir = self.parent.type_to_ir(&elem_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::ListAppend {
                    dst,
                    list: list_reg,
                    val: val_reg,
                    elem_ty: elem_ir,
                });
                (dst, Type::List(elem_sem))
            }
            "l2_norm" => {
                let (src, src_ty) = self.lower_expr(&args[0]);
                let out_sem = match &src_ty {
                    Type::Tensor(dims) if dims.len() == 2 => Type::Tensor(vec![dims[0].clone()]),
                    Type::UncheckedTensor { rank: Some(2), .. } => Type::UncheckedTensor {
                        rank: Some(1),
                        source: "l2_norm".to_string(),
                    },
                    _ => Type::F32,
                };
                let out_ty = self.parent.type_to_ir(&out_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorL2Norm {
                    dst,
                    src,
                    out_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, out_sem)
            }
            "cosine_sim" => {
                let (a, a_ty) = self.lower_expr(&args[0]);
                let (b, b_ty) = self.lower_expr(&args[1]);
                let ra = match &a_ty {
                    Type::Tensor(d) => Some(d.len()),
                    Type::UncheckedTensor { rank, .. } => *rank,
                    _ => None,
                };
                let rb = match &b_ty {
                    Type::Tensor(d) => Some(d.len()),
                    Type::UncheckedTensor { rank, .. } => *rank,
                    _ => None,
                };
                let out_sem = match (ra, rb) {
                    (Some(2), Some(2)) => match (&a_ty, &b_ty) {
                        (Type::Tensor(ad), Type::Tensor(bd)) => {
                            Type::Tensor(vec![ad[0].clone(), bd[0].clone()])
                        }
                        _ => Type::UncheckedTensor {
                            rank: Some(2),
                            source: "cosine_sim".to_string(),
                        },
                    },
                    (Some(2), Some(1)) => match &a_ty {
                        Type::Tensor(ad) => Type::Tensor(vec![ad[0].clone()]),
                        _ => Type::UncheckedTensor {
                            rank: Some(1),
                            source: "cosine_sim".to_string(),
                        },
                    },
                    _ => Type::F32,
                };
                let out_ty = self.parent.type_to_ir(&out_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCosineSim {
                    dst,
                    a,
                    b,
                    out_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, out_sem)
            }
            "topk" => {
                let (scores, _) = self.lower_expr(&args[0]);
                let (k, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorTopk {
                    dst,
                    scores,
                    k,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::List(Box::new(Type::I64)))
            }
            "join" | "assert" | "assert_eq" | "assert_near" => {
                self.parent.unsupported(span, &format!("{}()", fn_name));
                (self.alloc_reg(), Type::Void)
            }
            _ => {
                let sig = self.parent.checked.functions.get(fn_name).cloned();
                let Some(sig) = sig else {
                    self.parent.unsupported(span, fn_name);
                    return (self.alloc_reg(), Type::Void);
                };
                self.lower_fn_sig_call(fn_name, &sig, None, None, args, span, None)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_fn_sig_call(
        &mut self,
        fn_key: &str,
        sig: &crate::checker::FnSig,
        receiver_sem_ty: Option<Type>,
        receiver_reg: Option<Reg>,
        args: &[Expr],
        span: Span,
        mut_receiver: Option<(VarId, Vec<IrLValueStep>, IrType)>,
    ) -> (Reg, Type) {
        let mut sym_map: HashMap<String, Dim> = HashMap::new();
        let has_receiver = receiver_sem_ty.is_some();
        let mut lowered_args = Vec::with_capacity(args.len() + usize::from(receiver_reg.is_some()));
        let mut arg_types = Vec::with_capacity(args.len() + usize::from(has_receiver));
        let mut param_iter = sig.params.iter();
        if let Some(recv_ty) = receiver_sem_ty {
            if let Some((_, pty)) = param_iter.next() {
                if let Some(r_reg) = receiver_reg {
                    let ir_ty = self.parent.type_to_ir(&recv_ty, span);
                    lowered_args.push((r_reg, ir_ty));
                }
                arg_types.push((pty.clone(), recv_ty));
            }
        }
        for ((_, pty), a) in param_iter.zip(args.iter()) {
            let (mut ar, aty) = self.lower_expr_expected(a, Some(pty));
            if matches!(pty, Type::List(_)) {
                ar = self.coerce_shape_to_list(ar);
            }
            let ir_ty = self.parent.type_to_ir(&aty, a.span);
            lowered_args.push((ar, ir_ty));
            arg_types.push((pty.clone(), aty));
        }
        for (pty, aty) in &arg_types {
            if let (Type::Tensor(pd), Type::Tensor(ad)) = (pty, aty) {
                for (p_dim, a_dim) in pd.iter().zip(ad.iter()) {
                    if let Dim::Sym(s) = p_dim {
                        sym_map.entry(s.clone()).or_insert_with(|| a_dim.clone());
                    }
                }
            }
        }
        for (pty, aty) in &arg_types {
            if let (Type::Tensor(pd), Type::Tensor(ad)) = (pty, aty) {
                for (p_dim, a_dim) in pd.iter().zip(ad.iter()) {
                    if matches!(p_dim, Dim::BinOp { .. }) {
                        if let Dim::Lit(target) = a_dim {
                            let sub = p_dim.substitute(&sym_map);
                            if let Some((sym, val)) = sub.solve_linear_eq(*target) {
                                sym_map.entry(sym).or_insert(Dim::Lit(val));
                            }
                        }
                    }
                }
            }
        }
        let ret_sem = substitute_dims(&sig.return_type, &sym_map);
        let ret_ir = self.parent.type_to_ir(&ret_sem, span);
        let dst = self.alloc_reg();
        if let Some((target_var, target_path, target_ty)) = mut_receiver {
            self.instrs.push(IrInstr::CallMutSelf {
                dst,
                func: fn_key.to_string(),
                target_var,
                target_path,
                target_ty,
                args: lowered_args,
                ret_ty: ret_ir,
                region: ArenaRegion::Frame,
            });
        } else if sig.is_extern {
            self.instrs.push(IrInstr::ExternCall {
                dst,
                func: fn_key.to_string(),
                args: lowered_args,
                ret_ty: ret_ir,
            });
        } else {
            self.instrs.push(IrInstr::Call {
                dst,
                func: fn_key.to_string(),
                args: lowered_args,
                ret_ty: ret_ir,
                region: ArenaRegion::Frame,
            });
        }
        (dst, ret_sem)
    }

    fn alloc_temp_var(&mut self, name: &str, ir_ty: IrType) -> VarId {
        let id = VarId(self.next_var);
        self.next_var += 1;
        self.locals.push(IrVar {
            id,
            name: name.to_string(),
            ty: ir_ty,
        });
        id
    }

    fn lower_option_some(
        &mut self,
        arg: &Expr,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let expected_inner = match expected {
            Some(Type::Option(inner)) => Some(inner.as_ref()),
            _ => None,
        };
        let (mut val_r, val_ty) = self.lower_expr_expected(arg, expected_inner);
        val_r = self.coerce_shape_to_list(val_r);
        let inner_sem = expected_inner.cloned().unwrap_or(val_ty);
        let inner_ir = self.parent.type_to_ir(&inner_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::OptionSome {
            dst,
            val: val_r,
            inner_ty: inner_ir,
        });
        (dst, Type::Option(Box::new(inner_sem)))
    }

    fn lower_option_none(&mut self, span: Span, expected: Option<&Type>) -> (Reg, Type) {
        let Some(Type::Option(inner_sem)) = expected else {
            self.parent
                .unsupported(span, "None tanpa konteks tipe Option[T]");
            return (self.alloc_reg(), Type::Void);
        };
        let inner_ir = self.parent.type_to_ir(inner_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::OptionNone {
            dst,
            inner_ty: inner_ir,
        });
        (dst, Type::Option(inner_sem.clone()))
    }

    fn lower_result_ok(
        &mut self,
        arg: &Expr,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let Some(Type::Result(ok_sem, err_sem)) = expected else {
            self.parent
                .unsupported(span, "Ok tanpa konteks tipe Result[T, E]");
            return (self.alloc_reg(), Type::Void);
        };
        let (mut val_r, _) = self.lower_expr_expected(arg, Some(ok_sem));
        val_r = self.coerce_shape_to_list(val_r);
        let ok_ir = self.parent.type_to_ir(ok_sem, span);
        let err_ir = self.parent.type_to_ir(err_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::ResultOk {
            dst,
            val: val_r,
            ok_ty: ok_ir,
            err_ty: err_ir,
        });
        (dst, Type::Result(ok_sem.clone(), err_sem.clone()))
    }

    fn lower_result_err(
        &mut self,
        arg: &Expr,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let Some(Type::Result(ok_sem, err_sem)) = expected else {
            self.parent
                .unsupported(span, "Err tanpa konteks tipe Result[T, E]");
            return (self.alloc_reg(), Type::Void);
        };
        let (mut val_r, _) = self.lower_expr_expected(arg, Some(err_sem));
        val_r = self.coerce_shape_to_list(val_r);
        let ok_ir = self.parent.type_to_ir(ok_sem, span);
        let err_ir = self.parent.type_to_ir(err_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::ResultErr {
            dst,
            val: val_r,
            ok_ty: ok_ir,
            err_ty: err_ir,
        });
        (dst, Type::Result(ok_sem.clone(), err_sem.clone()))
    }

    fn lower_enum_ctor(
        &mut self,
        enum_name: &str,
        variant: &str,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let target_name = self.resolve_target_name(enum_name).to_string();
        let method_key = impl_method_key(&target_name, variant);
        if let Some(sig) = self.parent.checked.functions.get(&method_key).cloned() {
            return self.lower_fn_sig_call(&method_key, &sig, None, None, args, span, None);
        }
        if target_name == "Option" {
            return match variant {
                "Some" => self.lower_option_some(&args[0], span, expected),
                "None" => self.lower_option_none(span, expected),
                _ => {
                    self.parent
                        .unsupported(span, &format!("Option::{}", variant));
                    (self.alloc_reg(), Type::Void)
                }
            };
        }
        if target_name == "Result" {
            return match variant {
                "Ok" => self.lower_result_ok(&args[0], span, expected),
                "Err" => self.lower_result_err(&args[0], span, expected),
                _ => {
                    self.parent
                        .unsupported(span, &format!("Result::{}", variant));
                    (self.alloc_reg(), Type::Void)
                }
            };
        }
        let enum_sem = Type::Enum(target_name.clone());
        let _ = self.parent.type_to_ir(&enum_sem, span);
        let Some(enum_def) = self.parent.checked.enums.get(&target_name).cloned() else {
            self.parent.unsupported(span, &target_name);
            return (self.alloc_reg(), Type::Void);
        };
        let Some((tag, (_, field_tys))) = enum_def
            .variants
            .iter()
            .enumerate()
            .find(|(_, (vn, _))| vn == variant)
        else {
            self.parent
                .unsupported(span, &format!("{}::{}", target_name, variant));
            return (self.alloc_reg(), Type::Void);
        };
        let mut lowered_fields = Vec::with_capacity(args.len());
        for (arg, expected_ft) in args.iter().zip(field_tys.iter()) {
            let (mut r, _) = self.lower_expr_expected(arg, Some(expected_ft));
            r = self.coerce_shape_to_list(r);
            let f_ir_ty = self.parent.type_to_ir(expected_ft, arg.span);
            lowered_fields.push((r, f_ir_ty));
        }
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::EnumInit {
            dst,
            enum_name: target_name,
            tag,
            fields: lowered_fields,
        });
        (dst, enum_sem)
    }

    fn lower_try_op(
        &mut self,
        inner: &Expr,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let ret_sem_ty = self.ret_sem_ty.clone();
        let inner_expected = match (expected, &ret_sem_ty) {
            (Some(t), Type::Option(_)) => Some(Type::Option(Box::new(t.clone()))),
            (Some(t), Type::Result(_, e)) => Some(Type::Result(Box::new(t.clone()), e.clone())),
            _ => None,
        };
        let (src_r, src_ty) = self.lower_expr_expected(inner, inner_expected.as_ref());
        match (&src_ty, &ret_sem_ty) {
            (Type::Option(ok_sem), Type::Option(ret_inner_sem)) => {
                let sum_ir = self.parent.type_to_ir(&src_ty, span);
                let ok_ir = self.parent.type_to_ir(ok_sem, span);
                let ret_inner_ir = self.parent.type_to_ir(ret_inner_sem, span);
                let ret_opt_ir = IrType::Option(Box::new(ret_inner_ir.clone()));
                let tag_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumTag {
                    dst: tag_r,
                    src: src_r,
                    sum_ty: sum_ir.clone(),
                });
                let zero_r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt {
                    dst: zero_r,
                    val: 0,
                });
                let is_none_r = self.alloc_reg();
                self.instrs.push(IrInstr::Binary {
                    dst: is_none_r,
                    op: BinaryOp::Eq,
                    lhs: tag_r,
                    rhs: zero_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                let ok_lbl = self.alloc_label();
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: is_none_r,
                    target: ok_lbl,
                });
                let none_r = self.alloc_reg();
                self.instrs.push(IrInstr::OptionNone {
                    dst: none_r,
                    inner_ty: ret_inner_ir,
                });
                self.instrs
                    .push(IrInstr::Return(Some((none_r, ret_opt_ir))));
                self.instrs.push(IrInstr::Label(ok_lbl));
                let val_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumField {
                    dst: val_r,
                    src: src_r,
                    sum_ty: sum_ir,
                    tag: 1,
                    field_idx: 0,
                    field_ty: ok_ir,
                });
                (val_r, ok_sem.as_ref().clone())
            }
            (Type::Result(ok_sem, err_sem), Type::Result(ret_ok_sem, ret_err_sem)) => {
                let sum_ir = self.parent.type_to_ir(&src_ty, span);
                let ok_ir = self.parent.type_to_ir(ok_sem, span);
                let err_ir = self.parent.type_to_ir(err_sem, span);
                let ret_ok_ir = self.parent.type_to_ir(ret_ok_sem, span);
                let ret_err_ir = self.parent.type_to_ir(ret_err_sem, span);
                let ret_res_ir =
                    IrType::Result(Box::new(ret_ok_ir.clone()), Box::new(ret_err_ir.clone()));
                let tag_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumTag {
                    dst: tag_r,
                    src: src_r,
                    sum_ty: sum_ir.clone(),
                });
                let one_r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt { dst: one_r, val: 1 });
                let is_err_r = self.alloc_reg();
                self.instrs.push(IrInstr::Binary {
                    dst: is_err_r,
                    op: BinaryOp::Eq,
                    lhs: tag_r,
                    rhs: one_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                let ok_lbl = self.alloc_label();
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: is_err_r,
                    target: ok_lbl,
                });
                let err_val_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumField {
                    dst: err_val_r,
                    src: src_r,
                    sum_ty: sum_ir.clone(),
                    tag: 1,
                    field_idx: 0,
                    field_ty: err_ir,
                });
                let ret_err_r = self.alloc_reg();
                self.instrs.push(IrInstr::ResultErr {
                    dst: ret_err_r,
                    val: err_val_r,
                    ok_ty: ret_ok_ir,
                    err_ty: ret_err_ir,
                });
                self.instrs
                    .push(IrInstr::Return(Some((ret_err_r, ret_res_ir))));
                self.instrs.push(IrInstr::Label(ok_lbl));
                let val_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumField {
                    dst: val_r,
                    src: src_r,
                    sum_ty: sum_ir,
                    tag: 0,
                    field_idx: 0,
                    field_ty: ok_ir,
                });
                (val_r, ok_sem.as_ref().clone())
            }
            _ => {
                self.parent.unsupported(span, "operator '?'");
                (self.alloc_reg(), Type::Void)
            }
        }
    }

    fn lower_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let (scrut_r, scrut_ty) = self.lower_expr(scrutinee);
        let scrut_ir = self.parent.type_to_ir(&scrut_ty, scrutinee.span);
        let scrut_tag_r = if matches!(
            scrut_ty,
            Type::Option(_) | Type::Result(_, _) | Type::Enum(_)
        ) {
            let tr = self.alloc_reg();
            self.instrs.push(IrInstr::SumTag {
                dst: tr,
                src: scrut_r,
                sum_ty: scrut_ir.clone(),
            });
            Some(tr)
        } else {
            None
        };

        let end_lbl = self.alloc_label();
        let mut res_slot: Option<(VarId, IrType, Type)> =
            expected.filter(|t| **t != Type::Void).map(|t| {
                let ir_ty = self.parent.type_to_ir(t, span);
                let vid = self.alloc_temp_var("__match_res", ir_ty.clone());
                (vid, ir_ty, t.clone())
            });

        for arm in arms {
            let next_lbl = if matches!(arm.pattern, MatchPattern::Wildcard(_)) {
                None
            } else {
                Some(self.alloc_label())
            };
            let mut variant_bindings: Option<(usize, Vec<VariantFieldBinding>)> = None;

            match &arm.pattern {
                MatchPattern::Wildcard(_) => {}
                MatchPattern::IntLit(v, _) => {
                    if let Some(nl) = next_lbl {
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt { dst: lit_r, val: *v });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: scrut_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                    }
                }
                MatchPattern::BoolLit(b, _) => {
                    if let Some(nl) = next_lbl {
                        let lit_r = self.alloc_reg();
                        self.instrs
                            .push(IrInstr::ConstBool { dst: lit_r, val: *b });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: scrut_r,
                            rhs: lit_r,
                            lhs_ty: IrType::Bool,
                            rhs_ty: IrType::Bool,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                    }
                }
                MatchPattern::StrLit(s, _) => {
                    if let Some(nl) = next_lbl {
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstStr {
                            dst: lit_r,
                            val: s.clone(),
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: scrut_r,
                            rhs: lit_r,
                            lhs_ty: IrType::Str,
                            rhs_ty: IrType::Str,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                    }
                }
                MatchPattern::Variant {
                    variant, bindings, ..
                } => {
                    let resolved: Option<(usize, Vec<Type>)> = match &scrut_ty {
                        Type::Option(inner) => match variant.as_str() {
                            "None" => Some((0, Vec::new())),
                            "Some" => Some((1, vec![inner.as_ref().clone()])),
                            _ => None,
                        },
                        Type::Result(ok, err) => match variant.as_str() {
                            "Ok" => Some((0, vec![ok.as_ref().clone()])),
                            "Err" => Some((1, vec![err.as_ref().clone()])),
                            _ => None,
                        },
                        Type::Enum(ename) => self.parent.checked.enums.get(ename).and_then(|ed| {
                            ed.variants
                                .iter()
                                .enumerate()
                                .find(|(_, (vn, _))| vn == variant)
                                .map(|(idx, (_, fts))| (idx, fts.clone()))
                        }),
                        _ => None,
                    };
                    if let (Some((tag, field_tys)), Some(tag_r), Some(nl)) =
                        (resolved, scrut_tag_r, next_lbl)
                    {
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: tag as i64,
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                        let mut binds = Vec::new();
                        for (f_idx, ((bname, _), fty)) in
                            bindings.iter().zip(field_tys).enumerate()
                        {
                            if bname != "_" {
                                binds.push(VariantFieldBinding {
                                    name: bname.clone(),
                                    field_idx: f_idx,
                                    ty: fty,
                                });
                            }
                        }
                        variant_bindings = Some((tag, binds));
                    }
                }
            }

            self.scopes.push(HashMap::new());
            if let Some((tag, binds)) = variant_bindings {
                for bind in binds {
                    let f_ir_ty = self.parent.type_to_ir(&bind.ty, arm.span);
                    let fr = self.alloc_reg();
                    self.instrs.push(IrInstr::SumField {
                        dst: fr,
                        src: scrut_r,
                        sum_ty: scrut_ir.clone(),
                        tag,
                        field_idx: bind.field_idx,
                        field_ty: f_ir_ty.clone(),
                    });
                    let vid = self.alloc_var(&bind.name, f_ir_ty.clone(), bind.ty);
                    self.instrs.push(IrInstr::StoreVar {
                        var: vid,
                        src: fr,
                        ty: f_ir_ty,
                    });
                }
            }

            match &arm.body {
                MatchArmBody::Block(block) => {
                    self.lower_block(block, false);
                }
                MatchArmBody::Expr(expr) => {
                    let hint_ty = res_slot.as_ref().map(|(_, _, st)| st.clone());
                    let (mut arm_r, arm_ty) =
                        self.lower_expr_expected(expr, hint_ty.as_ref().or(expected));
                    arm_r = self.coerce_shape_to_list(arm_r);
                    if arm_ty != Type::Void {
                        let (vid, ir_ty) = match &res_slot {
                            Some((vid, ir_ty, _)) => (*vid, ir_ty.clone()),
                            None => {
                                let ir_ty = self.parent.type_to_ir(&arm_ty, expr.span);
                                let vid = self.alloc_temp_var("__match_res", ir_ty.clone());
                                res_slot = Some((vid, ir_ty.clone(), arm_ty));
                                (vid, ir_ty)
                            }
                        };
                        self.instrs.push(IrInstr::StoreVar {
                            var: vid,
                            src: arm_r,
                            ty: ir_ty,
                        });
                    }
                }
            }

            self.scopes.pop();
            self.instrs.push(IrInstr::Jump(end_lbl));
            if let Some(nl) = next_lbl {
                self.instrs.push(IrInstr::Label(nl));
            }
        }

        self.instrs.push(IrInstr::Label(end_lbl));
        if let Some((vid, ir_ty, sem_ty)) = res_slot {
            let dst = self.alloc_reg();
            self.instrs.push(IrInstr::LoadVar {
                dst,
                var: vid,
                ty: ir_ty,
            });
            (dst, sem_ty)
        } else {
            (self.alloc_reg(), Type::Void)
        }
    }
}

struct VariantFieldBinding {
    name: String,
    field_idx: usize,
    ty: Type,
}

fn is_untyped_variant_ctor(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Ident(s) if s == "None" => true,
        ExprKind::EnumCtor {
            enum_name, variant, ..
        } if (enum_name == "Option" && variant == "None")
            || (enum_name == "Result" && (variant == "Ok" || variant == "Err")) =>
        {
            true
        }
        ExprKind::Call { callee, .. } => matches!(
            &callee.kind,
            ExprKind::Ident(name) if name == "Ok" || name == "Err"
        ),
        _ => false,
    }
}

fn dim_ann_to_dim(ann: &DimAnn) -> Dim {
    match ann {
        DimAnn::Lit(n, _) => Dim::Lit(*n),
        DimAnn::Sym(s, _) => Dim::Sym(s.clone()),
        DimAnn::Runtime(s, _) => Dim::Runtime(s.clone()),
        DimAnn::BinOp { op, lhs, rhs, .. } => {
            Dim::bin_op(*op, dim_ann_to_dim(lhs), dim_ann_to_dim(rhs))
        }
    }
}

fn substitute_dims(ty: &Type, map: &HashMap<String, Dim>) -> Type {
    match ty {
        Type::Tensor(dims) => Type::Tensor(dims.iter().map(|d| d.substitute(map)).collect()),
        Type::List(inner) => Type::List(Box::new(substitute_dims(inner, map))),
        Type::Map(k, v) => Type::Map(
            Box::new(substitute_dims(k, map)),
            Box::new(substitute_dims(v, map)),
        ),
        Type::Option(inner) => Type::Option(Box::new(substitute_dims(inner, map))),
        Type::Result(ok, err) => Type::Result(
            Box::new(substitute_dims(ok, map)),
            Box::new(substitute_dims(err, map)),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_source;

    #[test]
    fn lower_tensor_mlp_and_shape_list_coercion() {
        let code = r#"
fn step(x: f32[2, 4], w: f32[4, 3]) -> list[i64] {
    let h = relu(x @ w)
    let shp = h.shape
    let first: i64 = shp[0]
    print(first)
    return shp
}
fn main() {
    let out = step(zeros(2, 4), ones(4, 3))
    print(out.len())
}
"#;
        let src = SourceFile::new("ir_tensor.mr", code);
        let checked = check_source("ir_tensor.mr", code).unwrap();
        let ir = lower_program(&src, &checked).unwrap();
        let rendered = format!("{}", ir);
        assert!(rendered.contains("TENSOR_ZEROS"));
        assert!(rendered.contains("BIN MatMul"));
        assert!(rendered.contains("TENSOR_RELU"));
        assert!(rendered.contains("TENSOR_SHAPE"));
        assert!(rendered.contains("SHAPE_INDEX"));
        assert!(rendered.contains("SHAPE_TO_LIST"));
        assert!(rendered.contains("LIST_LEN"));
    }

    #[test]
    fn lower_sys_map_fs_os_proc_io_and_for_in() {
        let code = r#"
schema Node {
    name: str
    tags: list[str]
}
fn main() {
    var xs: list[Node] = [Node { name: "a", tags: [] }]
    xs.push(Node { name: "b", tags: ["t"] })
    for n in xs {
        print(n)
    }
    var m: map[str, i64] = { "x": 1 }
    m["y"] = 2
    let v: i64 = m["x"]
    let vd: i64 = m.get("z", 0)
    let has_y: bool = m.has("y")
    let rm: bool = m.remove("x")
    let ks: list[str] = m.keys()
    let vs: list[i64] = m.values()
    let joined: str = str.join(ks, ",")
    let args: list[str] = os.args()
    if !fs.exists("tmp_ir_check") {
        fs.mkdir("tmp_ir_check")
    }
    let line: str = io.read_line()
    let res: ProcResult = proc.run("echo", args, { "K": joined })
    io.eprint(res.status + v + vd + vs.len() + str(has_y).len() + str(rm).len() + line.len())
    if false {
        os.exit(1)
    }
}
"#;
        let src = SourceFile::new("ir_sys.mr", code);
        let checked = check_source("ir_sys.mr", code).unwrap();
        let ir = lower_program(&src, &checked).unwrap();
        let rendered = format!("{}", ir);
        for needle in [
            "schema Node",
            "LIST_NEW<",
            "LIST_PUSH<",
            "MAP_NEW<str, i64>",
            "MAP_SET<str, i64>",
            "MAP_GET<str, i64>",
            "MAP_GET_OR<str, i64>",
            "MAP_HAS<str>",
            "MAP_REMOVE<str, i64>",
            "MAP_KEYS<str>",
            "MAP_VALUES<i64>",
            "STR_JOIN(",
            "OS_ARGS()",
            "FS_EXISTS(",
            "FS_MKDIR(",
            "IO_READ_LINE()",
            "PROC_RUN(",
            "FIELD_GET",
            "EPRINT ",
            "OS_EXIT ",
            "LOOP_START",
        ] {
            assert!(rendered.contains(needle), "missing {} in:\n{}", needle, rendered);
        }
    }

    #[test]
    fn lower_rejects_interpreter_only_features_with_e0501() {
        let cases = [
            ("try_catch", "fn main() {\n    try {\n        print(1)\n    } catch e {\n        print(e.message)\n    }\n}\n"),
            ("spawn", "fn w() -> i64 { return 1 }\nfn main() {\n    let h = spawn w()\n    print(join(h))\n}\n"),
            ("toml_parse", "schema Cfg { a: i64 }\nfn main() {\n    print(toml.parse(\"a = 1\", Cfg))\n}\n"),
            ("http_get", "fn main() {\n    print(http.get(\"http://localhost\"))\n}\n"),
            ("py_eval", "fn main() {\n    let _v = py.eval(\"1 + 1\", i64)\n}\n"),
            ("llm_ask", "fn main() {\n    print(llm.ask(\"hi\"))\n}\n"),
        ];
        for (name, code) in cases {
            let src = SourceFile::new(format!("{}.mr", name), code);
            let checked = check_source(&format!("{}.mr", name), code).unwrap();
            let err = lower_program(&src, &checked).unwrap_err();
            assert!(
                err.iter().any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
                "{} expected E0501, got {:?}",
                name,
                err
            );
        }
    }

    #[test]
    fn lower_hybrid_subset_isolates_pure_tensor_kernels_from_agent_code() {
        let code = r#"
fn act_fn(x: f32[B, D]) -> f32[B, D] {
    return relu(x)
}

fn mlp_block(x: f32[B, D], w1: f32[D, D * 2], w2: f32[D * 2, D]) -> f32[B, D] {
    let h = act_fn(x @ w1)
    return h @ w2
}

fn log_tensor(x: f32[B, D]) -> f32 {
    print(x.shape)
    return sum(x)
}

fn pure_scalar(a: i64, b: i64) -> i64 {
    return a + b
}

fn main() {
    let h = db.exec(":memory:", "SELECT 1")
    try {
        let y = mlp_block(ones(2, 4), ones(4, 8), ones(8, 4))
        print(log_tensor(y))
        print(pure_scalar(1, 2))
    } catch e {
        print(e.message)
    }
    print(h)
}
"#;
        let src = SourceFile::new("hybrid_subset.mr", code);
        let checked = check_source("hybrid_subset.mr", code).unwrap();
        let (ir_prog, exports) = lower_hybrid_subset(&src, &checked).expect("expected subset");
        let export_names: Vec<&str> = exports.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(export_names, vec!["act_fn", "mlp_block"]);
        let fn_names: Vec<&str> = ir_prog.functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(fn_names, vec!["act_fn", "mlp_block"]);
    }

    #[test]
    fn lower_enums_option_result_match_and_try_op() {
        let code = r#"
enum Expr {
    Num(i64)
    Add(list[Expr])
}

fn safe_div(a: i64, b: i64) -> Result[i64, str] {
    if b == 0 {
        return Err("zero")
    }
    return Ok(a / b)
}

fn pipeline(a: i64, b: i64) -> Result[i64, str] {
    let q = safe_div(a, b)?
    return Ok(q + 1)
}

fn opt_chain(x: Option[i64]) -> Option[i64] {
    let v = x?
    return Some(v * 2)
}

fn eval(e: Expr) -> i64 {
    return match e {
        Expr::Num(n) => n
        Expr::Add(kids) => {
            var acc = 0
            for k in kids {
                acc = acc + eval(k)
            }
            return acc
        }
    }
}

fn main() {
    let e = Expr::Add([Expr::Num(3), Expr::Num(4)])
    print(eval(e))
    let o: Option[i64] = None
    print(opt_chain(o).is_none())
    print(pipeline(10, 2).unwrap_or(-1))
}
"#;
        let src = SourceFile::new("ir_sum.mr", code);
        let checked = check_source("ir_sum.mr", code).unwrap();
        let ir = lower_program(&src, &checked).unwrap();
        let rendered = format!("{}", ir);
        for needle in [
            "enum Expr",
            "ENUM_INIT Expr#",
            "OPTION_SOME<i64>",
            "OPTION_NONE<i64>",
            "RESULT_OK<i64, str>",
            "RESULT_ERR<i64, str>",
            "SUM_TAG<",
            "SUM_FIELD<",
        ] {
            assert!(
                rendered.contains(needle),
                "missing {} in:\n{}",
                needle,
                rendered
            );
        }

        // Direct by-value recursive enum must fail lowering with E0501
        let bad = r#"
enum BadCycle {
    Leaf
    Wrap(BadCycle)
}
fn main() {
    let x = BadCycle::Leaf
    print(x)
}
"#;
        let bad_src = SourceFile::new("bad_cycle.mr", bad);
        let bad_checked = check_source("bad_cycle.mr", bad).unwrap();
        let err = lower_program(&bad_src, &bad_checked).unwrap_err();
        assert!(
            err.iter().any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for direct by-value cycle, got {:?}",
            err
        );
    }

    #[test]
    fn proc_spawn_and_child_proc_rejected_with_e0501() {
        let code = r#"
fn main() {
    let p: ChildProc = proc.spawn("echo", ["hi"])
    print(p.pid())
}
"#;
        let src = SourceFile::new("ir_child.mr", code);
        let checked = check_source("ir_child.mr", code).unwrap();
        let err = lower_program(&src, &checked).unwrap_err();
        assert!(
            err.iter().any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for proc.spawn / ChildProc, got {:?}",
            err
        );
    }

    #[test]
    fn chan_and_select_rejected_with_e0501() {
        let code = r#"
fn main() {
    let c: chan[i64] = chan.new(i64)
    select {
        c.recv() => _ {}
        default => {}
    }
}
"#;
        let src = SourceFile::new("ir_chan.mr", code);
        let checked = check_source("ir_chan.mr", code).unwrap();
        let err = lower_program(&src, &checked).unwrap_err();
        assert!(
            err.iter().any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for chan / select, got {:?}",
            err
        );
    }

    #[test]
    fn os_chmod_pid_lower_and_unix_rejected_with_e0501() {
        let ok_code = r#"
fn main() {
    let p: i64 = os.pid()
    os.chmod("/tmp/mora_ir_dummy", 0o600)
    print(p)
}
"#;
        let ok_src = SourceFile::new("ir_os_ok.mr", ok_code);
        let ok_checked = check_source("ir_os_ok.mr", ok_code).unwrap();
        let ir = lower_program(&ok_src, &ok_checked).expect("os.pid / os.chmod lower cleanly");
        assert!(
            ir.functions
                .iter()
                .flat_map(|f| &f.instrs)
                .any(|i| matches!(i, IrInstr::OsPid { .. })),
            "expected OsPid IR instr"
        );
        assert!(
            ir.functions
                .iter()
                .flat_map(|f| &f.instrs)
                .any(|i| matches!(i, IrInstr::OsChmod { .. })),
            "expected OsChmod IR instr"
        );

        let unix_code = r#"
fn main() {
    let s = unix.listen("/tmp/no.sock", 0o600)
    s.close()
}
"#;
        let unix_src = SourceFile::new("ir_unix.mr", unix_code);
        let unix_checked = check_source("ir_unix.mr", unix_code).unwrap();
        let err = lower_program(&unix_src, &unix_checked).unwrap_err();
        assert!(
            err.iter().any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for unix.listen, got {:?}",
            err
        );

        let sig_code = r#"
fn main() {
    let sigs = os.signal_chan(["SIGTERM"])
    sigs.close()
}
"#;
        let sig_src = SourceFile::new("ir_sig.mr", sig_code);
        let sig_checked = check_source("ir_sig.mr", sig_code).unwrap();
        let sig_err = lower_program(&sig_src, &sig_checked).unwrap_err();
        assert!(
            sig_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for os.signal_chan, got {:?}",
            sig_err
        );
    }

    #[test]
    fn http_request_and_sse_rejected_with_e0501() {
        let req_code = r#"
fn main() {
    let r = http.request("GET", "http://127.0.0.1:8080/x")
    print(r.status)
}
"#;
        let req_src = SourceFile::new("ir_http_req.mr", req_code);
        let req_checked = check_source("ir_http_req.mr", req_code).unwrap();
        let req_err = lower_program(&req_src, &req_checked).unwrap_err();
        assert!(
            req_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for http.request, got {:?}",
            req_err
        );

        let sse_code = r#"
fn main() {
    let c = http.sse("http://127.0.0.1:8080/events")
    c.close()
}
"#;
        let sse_src = SourceFile::new("ir_http_sse.mr", sse_code);
        let sse_checked = check_source("ir_http_sse.mr", sse_code).unwrap();
        let sse_err = lower_program(&sse_src, &sse_checked).unwrap_err();
        assert!(
            sse_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for http.sse, got {:?}",
            sse_err
        );
    }

    #[test]
    fn llm_chat_and_toml_parse_rejected_with_e0501() {
        let chat_code = r#"
fn main() {
    let r = llm.chat([{"role": "user", "content": "hi"}])
    print(r["content"])
}
"#;
        let chat_src = SourceFile::new("ir_llm_chat.mr", chat_code);
        let chat_checked = check_source("ir_llm_chat.mr", chat_code).unwrap();
        let chat_err = lower_program(&chat_src, &chat_checked).unwrap_err();
        assert!(
            chat_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for llm.chat, got {:?}",
            chat_err
        );

        let toml_code = r#"
schema Small {
    k: str,
}

fn main() {
    let s = toml.parse("k = \"v\"\n", Small)
    print(s.k)
}
"#;
        let toml_src = SourceFile::new("ir_toml_parse.mr", toml_code);
        let toml_checked = check_source("ir_toml_parse.mr", toml_code).unwrap();
        let toml_err = lower_program(&toml_src, &toml_checked).unwrap_err();
        assert!(
            toml_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for toml.parse, got {:?}",
            toml_err
        );
    }
}
