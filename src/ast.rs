// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use crate::span::Span;

#[derive(Debug, Clone)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone)]
pub enum Item {
    Import(ImportDecl),
    Schema(SchemaDecl),
    Enum(EnumDecl),
    Trait(TraitDecl),
    Impl(ImplDecl),
    Fn(FnDecl),
    ExternFn(ExternFnDecl),
    Test(TestDecl),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeParam {
    pub name: String,
    pub name_span: Span,
    pub bounds: Vec<(String, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TraitMethod {
    pub self_kind: SelfKind,
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub return_type: Option<TypeAnn>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TraitDecl {
    pub name: String,
    pub name_span: Span,
    pub methods: Vec<TraitMethod>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TestDecl {
    pub name: String,
    pub name_span: Span,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImportDecl {
    pub path: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ExternFnDecl {
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub return_type: Option<TypeAnn>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct SchemaDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<TypeParam>,
    pub fields: Vec<SchemaField>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct SchemaField {
    pub name: String,
    pub name_span: Span,
    pub ty: TypeAnn,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: String,
    pub name_span: Span,
    pub variants: Vec<EnumVariant>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub name: String,
    pub name_span: Span,
    pub fields: Vec<TypeAnn>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfKind {
    None,
    Value,
    MutValue,
}

#[derive(Debug, Clone)]
pub struct ImplMethod {
    pub self_kind: SelfKind,
    pub func: FnDecl,
}

#[derive(Debug, Clone)]
pub struct ImplDecl {
    pub trait_name: Option<String>,
    pub trait_span: Option<Span>,
    pub type_params: Vec<TypeParam>,
    pub target: String,
    pub target_span: Span,
    pub target_type_args: Vec<TypeAnn>,
    pub methods: Vec<ImplMethod>,
    pub span: Span,
}

pub fn impl_method_key(target: &str, method: &str) -> String {
    format!("{}::{}", target, method)
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub return_type: Option<TypeAnn>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub name_span: Span,
    pub ty: TypeAnn,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeAnn {
    I64(Span),
    F32(Span),
    F64(Span),
    Bool(Span),
    Str(Span),
    Bytes(Span),
    Request(Span),
    Response(Span),
    ProcResult(Span),
    ChildProc(Span),
    UnixListener(Span),
    UnixStream(Span),
    TcpListener(Span),
    TcpStream(Span),
    UdpSocket(Span),
    WsListener(Span),
    WsConn(Span),
    Ptr(Span),
    List(Box<TypeAnn>, Span),
    Map(Box<TypeAnn>, Box<TypeAnn>, Span),
    Option(Box<TypeAnn>, Span),
    Result(Box<TypeAnn>, Box<TypeAnn>, Span),
    Task(Box<TypeAnn>, Span),
    Chan(Box<TypeAnn>, Span),
    Mutex(Box<TypeAnn>, Span),
    RwLock(Box<TypeAnn>, Span),
    AtomicI64(Span),
    AtomicBool(Span),
    AtomicF64(Span),
    Calibrated(Box<TypeAnn>, Span),
    Tensor(Vec<DimAnn>, Span),
    Generic(String, Vec<TypeAnn>, Span),
    Fn {
        params: Vec<TypeAnn>,
        ret: Option<Box<TypeAnn>>,
        span: Span,
    },
    Named(String, Span),
}

impl TypeAnn {
    pub fn span(&self) -> Span {
        match self {
            TypeAnn::I64(s)
            | TypeAnn::F32(s)
            | TypeAnn::F64(s)
            | TypeAnn::Bool(s)
            | TypeAnn::Str(s)
            | TypeAnn::Bytes(s)
            | TypeAnn::Request(s)
            | TypeAnn::Response(s)
            | TypeAnn::ProcResult(s)
            | TypeAnn::ChildProc(s)
            | TypeAnn::UnixListener(s)
            | TypeAnn::UnixStream(s)
            | TypeAnn::TcpListener(s)
            | TypeAnn::TcpStream(s)
            | TypeAnn::UdpSocket(s)
            | TypeAnn::WsListener(s)
            | TypeAnn::WsConn(s)
            | TypeAnn::Ptr(s)
            | TypeAnn::List(_, s)
            | TypeAnn::Map(_, _, s)
            | TypeAnn::Option(_, s)
            | TypeAnn::Result(_, _, s)
            | TypeAnn::Task(_, s)
            | TypeAnn::Chan(_, s)
            | TypeAnn::Mutex(_, s)
            | TypeAnn::RwLock(_, s)
            | TypeAnn::AtomicI64(s)
            | TypeAnn::AtomicBool(s)
            | TypeAnn::AtomicF64(s)
            | TypeAnn::Calibrated(_, s)
            | TypeAnn::Tensor(_, s)
            | TypeAnn::Generic(_, _, s)
            | TypeAnn::Fn { span: s, .. }
            | TypeAnn::Named(_, s) => *s,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DimOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DimAnn {
    Lit(usize, Span),
    Sym(String, Span),
    Runtime(String, Span),
    BinOp {
        op: DimOp,
        lhs: Box<DimAnn>,
        rhs: Box<DimAnn>,
        span: Span,
    },
}

impl DimAnn {
    pub fn span(&self) -> Span {
        match self {
            DimAnn::Lit(_, s)
            | DimAnn::Sym(_, s)
            | DimAnn::Runtime(_, s)
            | DimAnn::BinOp { span: s, .. } => *s,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let {
        name: String,
        name_span: Span,
        mutable: bool,
        ty: Option<TypeAnn>,
        value: Expr,
        span: Span,
    },
    Assign {
        target: AssignTarget,
        value: Expr,
        span: Span,
    },
    If {
        cond: Expr,
        then_block: Block,
        else_branch: Option<ElseBranch>,
        span: Span,
    },
    ForIn {
        var: String,
        var_span: Span,
        iter: Expr,
        body: Block,
        span: Span,
    },
    ForRange {
        var: String,
        var_span: Span,
        start: Expr,
        end: Expr,
        body: Block,
        span: Span,
    },
    While {
        cond: Expr,
        body: Block,
        span: Span,
    },
    Return(Option<Expr>, Span),
    Break(Span),
    Continue(Span),
    TryCatch {
        try_block: Block,
        catch_var: String,
        catch_var_span: Span,
        catch_block: Block,
        span: Span,
    },
    Defer {
        body: Block,
        is_block: bool,
        span: Span,
    },
    ExprStmt(Expr, Span),
}

#[derive(Debug, Clone)]
pub enum ElseBranch {
    Block(Block),
    If(Box<Stmt>),
}

#[derive(Debug, Clone)]
pub enum AssignTarget {
    Var {
        name: String,
        span: Span,
    },
    Index {
        object: Expr,
        index: Expr,
        span: Span,
    },
    Field {
        object: Expr,
        field: String,
        field_span: Span,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    IntLit(i64),
    FloatLit(f64),
    BoolLit(bool),
    StrLit(String),
    Ident(String),
    ListLit(Vec<Expr>),
    MapLit(Vec<(Expr, Expr)>),
    StructLit {
        name: String,
        name_span: Span,
        type_args: Vec<TypeAnn>,
        fields: Vec<(String, Span, Expr)>,
    },
    TypeArg(TypeAnn),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        type_args: Vec<TypeAnn>,
        args: Vec<Expr>,
    },
    Field {
        object: Box<Expr>,
        field: String,
        field_span: Span,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    EnumCtor {
        enum_name: String,
        enum_span: Span,
        type_args: Vec<TypeAnn>,
        variant: String,
        variant_span: Span,
        args: Vec<Expr>,
        has_parens: bool,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    TryOp(Box<Expr>),
    Spawn(Box<Expr>),
    Select {
        arms: Vec<SelectArm>,
    },
    Lambda {
        params: Vec<LambdaParam>,
        ret_ty: Option<TypeAnn>,
        body: LambdaBody,
    },
}

#[derive(Debug, Clone)]
pub struct LambdaParam {
    pub name: String,
    pub name_span: Span,
    pub ty: Option<TypeAnn>,
}

#[derive(Debug, Clone)]
pub enum LambdaBody {
    Expr(Box<Expr>),
    Block(Block),
}

#[derive(Debug, Clone)]
pub struct SelectArm {
    pub source: SelectSource,
    pub binding: Option<(String, Span)>,
    pub body: MatchArmBody,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum SelectSource {
    ChanRecv(Box<Expr>),
    ReadLine(Box<Expr>),
    ChildStderr(Box<Expr>),
    UnixAccept(Box<Expr>),
    Timeout(Box<Expr>),
    Default(Span),
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: MatchPattern,
    pub body: MatchArmBody,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum MatchArmBody {
    Expr(Box<Expr>),
    Block(Block),
}

#[derive(Debug, Clone)]
pub enum MatchPattern {
    Wildcard(Span),
    IntLit(i64, Span),
    BoolLit(bool, Span),
    StrLit(String, Span),
    Variant {
        enum_name: Option<(String, Span)>,
        variant: String,
        variant_span: Span,
        bindings: Vec<(String, Span)>,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    MatMul,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
}
