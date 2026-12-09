// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;

use crate::ast::{
    impl_method_key, AssignTarget, BinaryOp, Block, DimAnn, DimOp, ElseBranch, EnumDecl,
    EnumVariant, Expr, ExprKind, ExternFnDecl, FnDecl, ImplDecl, ImplMethod, ImportDecl, Item,
    LambdaBody, LambdaParam, MatchArm, MatchArmBody, MatchPattern, Param, Program, SchemaDecl,
    SchemaField, SelectArm, SelectSource, SelfKind, Stmt, TestDecl, TypeAnn, UnaryOp,
};
use crate::checker::{CheckedProgram, EnumDef, FnSig, SchemaDef};
use crate::hybrid::{HybridExportDesc, HybridNativeArtifact, HybridValKind};
use crate::span::{SourceFile, SourceSegment, Span};
use crate::types::{Dim, Type};

const V2_FORMAT_VERSION: u32 = 2;
const V2_HYBRID_FORMAT_VERSION: u32 = 3;
const V2_HEADER_LEN: usize = 12;
const V2_MASK_SEED: u64 = 0x4D4F_5241_5630_3221;
const MAX_AST_DEPTH: usize = 256;
const MAX_COLLECTION_LEN: usize = 1_000_000;
const MAX_HYBRID_WORKER_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(super) struct V2CheckedBundle {
    pub(super) filename: String,
    pub(super) segments: Vec<SourceSegment>,
    pub(super) checked: CheckedProgram,
    pub(super) hybrid: Option<HybridNativeArtifact>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn xor_mask_in_place(buf: &mut [u8], seed: u64) {
    let mut state = seed;
    for chunk in buf.chunks_mut(8) {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let key_bytes = z.to_le_bytes();
        for (dst, key_b) in chunk.iter_mut().zip(key_bytes.iter()) {
            *dst ^= *key_b;
        }
    }
}

struct Encoder {
    strings: Vec<String>,
    intern_map: HashMap<String, u32>,
    body: Vec<u8>,
}

impl Encoder {
    fn new() -> Self {
        Self {
            strings: Vec::new(),
            intern_map: HashMap::new(),
            body: Vec::with_capacity(4096),
        }
    }

    fn write_u8(&mut self, b: u8) {
        self.body.push(b);
    }

    fn write_bool(&mut self, b: bool) {
        self.body.push(if b { 1 } else { 0 });
    }

    fn write_varint(&mut self, val: u64) {
        write_varint_to(&mut self.body, val);
    }

    fn write_usize(&mut self, val: usize) {
        self.write_varint(val as u64);
    }

    fn write_i64(&mut self, val: i64) {
        let zigzag = ((val << 1) ^ (val >> 63)) as u64;
        self.write_varint(zigzag);
    }

    fn write_f64(&mut self, val: f64) {
        self.body.extend_from_slice(&val.to_le_bytes());
    }

    fn intern(&mut self, s: &str) -> Result<u32, String> {
        if let Some(&idx) = self.intern_map.get(s) {
            return Ok(idx);
        }
        let idx = u32::try_from(self.strings.len())
            .map_err(|_| "jumlah string unik dalam bundle melebihi batas u32".to_string())?;
        self.strings.push(s.to_string());
        self.intern_map.insert(s.to_string(), idx);
        Ok(idx)
    }

    fn write_str(&mut self, s: &str) -> Result<(), String> {
        let idx = self.intern(s)?;
        self.write_varint(idx as u64);
        Ok(())
    }

    fn write_span(&mut self, sp: Span) {
        self.write_usize(sp.start);
        self.write_usize(sp.end);
        self.write_usize(sp.line);
        self.write_usize(sp.col);
    }

    fn write_dim_op(&mut self, op: DimOp) {
        self.write_u8(match op {
            DimOp::Add => 0,
            DimOp::Sub => 1,
            DimOp::Mul => 2,
            DimOp::Div => 3,
        });
    }

    fn write_dim(&mut self, dim: &Dim) -> Result<(), String> {
        match dim {
            Dim::Lit(n) => {
                self.write_u8(0);
                self.write_usize(*n);
            }
            Dim::Sym(s) => {
                self.write_u8(1);
                self.write_str(s)?;
            }
            Dim::Runtime(s) => {
                self.write_u8(2);
                self.write_str(s)?;
            }
            Dim::BinOp { op, lhs, rhs } => {
                self.write_u8(3);
                self.write_dim_op(*op);
                self.write_dim(lhs)?;
                self.write_dim(rhs)?;
            }
        }
        Ok(())
    }

    fn write_type(&mut self, ty: &Type) -> Result<(), String> {
        match ty {
            Type::I64 => self.write_u8(0),
            Type::F32 => self.write_u8(1),
            Type::Bool => self.write_u8(2),
            Type::Str => self.write_u8(3),
            Type::Bytes => self.write_u8(24),
            Type::Void => self.write_u8(4),
            Type::Error => self.write_u8(5),
            Type::Request => self.write_u8(6),
            Type::Response => self.write_u8(7),
            Type::ProcResult => self.write_u8(8),
            Type::List(inner) => {
                self.write_u8(9);
                self.write_type(inner)?;
            }
            Type::Map(k, v) => {
                self.write_u8(10);
                self.write_type(k)?;
                self.write_type(v)?;
            }
            Type::Task(inner) => {
                self.write_u8(11);
                self.write_type(inner)?;
            }
            Type::Schema(name) => {
                self.write_u8(12);
                self.write_str(name)?;
            }
            Type::Tensor(dims) => {
                self.write_u8(13);
                self.write_usize(dims.len());
                for d in dims {
                    self.write_dim(d)?;
                }
            }
            Type::UncheckedTensor { rank, source } => {
                self.write_u8(14);
                match rank {
                    Some(r) => {
                        self.write_bool(true);
                        self.write_usize(*r);
                    }
                    None => self.write_bool(false),
                }
                self.write_str(source)?;
            }
            Type::Option(inner) => {
                self.write_u8(15);
                self.write_type(inner)?;
            }
            Type::Result(ok, err) => {
                self.write_u8(16);
                self.write_type(ok)?;
                self.write_type(err)?;
            }
            Type::Enum(name) => {
                self.write_u8(17);
                self.write_str(name)?;
            }
            Type::ChildProc => self.write_u8(18),
            Type::Chan(inner) => {
                self.write_u8(19);
                self.write_type(inner)?;
            }
            Type::UnixListener => self.write_u8(20),
            Type::UnixStream => self.write_u8(21),
            Type::Ptr => self.write_u8(22),
            Type::Mutex(inner) => {
                self.write_u8(23);
                self.write_type(inner)?;
            }
            Type::TcpListener => self.write_u8(25),
            Type::TcpStream => self.write_u8(26),
            Type::UdpSocket => self.write_u8(27),
            Type::WsListener => self.write_u8(28),
            Type::WsConn => self.write_u8(29),
            Type::F64 => self.write_u8(30),
            Type::Fn(params, ret) => {
                self.write_u8(31);
                self.write_usize(params.len());
                for p in params {
                    self.write_type(p)?;
                }
                self.write_type(ret)?;
            }
            Type::Calibrated(inner) => {
                self.write_u8(32);
                self.write_type(inner)?;
            }
            Type::RwLock(inner) => {
                self.write_u8(33);
                self.write_type(inner)?;
            }
            Type::AtomicI64 => self.write_u8(34),
            Type::AtomicBool => self.write_u8(35),
            Type::AtomicF64 => self.write_u8(36),
        }
        Ok(())
    }

    fn write_dim_ann(&mut self, ann: &DimAnn) -> Result<(), String> {
        match ann {
            DimAnn::Lit(n, sp) => {
                self.write_u8(0);
                self.write_usize(*n);
                self.write_span(*sp);
            }
            DimAnn::Sym(s, sp) => {
                self.write_u8(1);
                self.write_str(s)?;
                self.write_span(*sp);
            }
            DimAnn::Runtime(s, sp) => {
                self.write_u8(2);
                self.write_str(s)?;
                self.write_span(*sp);
            }
            DimAnn::BinOp { op, lhs, rhs, span } => {
                self.write_u8(3);
                self.write_dim_op(*op);
                self.write_dim_ann(lhs)?;
                self.write_dim_ann(rhs)?;
                self.write_span(*span);
            }
        }
        Ok(())
    }

    fn write_type_ann(&mut self, ann: &TypeAnn) -> Result<(), String> {
        match ann {
            TypeAnn::I64(sp) => {
                self.write_u8(0);
                self.write_span(*sp);
            }
            TypeAnn::F32(sp) => {
                self.write_u8(1);
                self.write_span(*sp);
            }
            TypeAnn::Bool(sp) => {
                self.write_u8(2);
                self.write_span(*sp);
            }
            TypeAnn::Str(sp) => {
                self.write_u8(3);
                self.write_span(*sp);
            }
            TypeAnn::Request(sp) => {
                self.write_u8(4);
                self.write_span(*sp);
            }
            TypeAnn::Response(sp) => {
                self.write_u8(5);
                self.write_span(*sp);
            }
            TypeAnn::ProcResult(sp) => {
                self.write_u8(6);
                self.write_span(*sp);
            }
            TypeAnn::List(inner, sp) => {
                self.write_u8(7);
                self.write_type_ann(inner)?;
                self.write_span(*sp);
            }
            TypeAnn::Map(k, v, sp) => {
                self.write_u8(8);
                self.write_type_ann(k)?;
                self.write_type_ann(v)?;
                self.write_span(*sp);
            }
            TypeAnn::Task(inner, sp) => {
                self.write_u8(9);
                self.write_type_ann(inner)?;
                self.write_span(*sp);
            }
            TypeAnn::Tensor(dims, sp) => {
                self.write_u8(10);
                self.write_usize(dims.len());
                for d in dims {
                    self.write_dim_ann(d)?;
                }
                self.write_span(*sp);
            }
            TypeAnn::Named(name, sp) => {
                self.write_u8(11);
                self.write_str(name)?;
                self.write_span(*sp);
            }
            TypeAnn::Option(inner, sp) => {
                self.write_u8(12);
                self.write_type_ann(inner)?;
                self.write_span(*sp);
            }
            TypeAnn::Result(ok, err, sp) => {
                self.write_u8(13);
                self.write_type_ann(ok)?;
                self.write_type_ann(err)?;
                self.write_span(*sp);
            }
            TypeAnn::ChildProc(sp) => {
                self.write_u8(14);
                self.write_span(*sp);
            }
            TypeAnn::Chan(inner, sp) => {
                self.write_u8(15);
                self.write_type_ann(inner)?;
                self.write_span(*sp);
            }
            TypeAnn::UnixListener(sp) => {
                self.write_u8(16);
                self.write_span(*sp);
            }
            TypeAnn::UnixStream(sp) => {
                self.write_u8(17);
                self.write_span(*sp);
            }
            TypeAnn::TcpListener(sp) => {
                self.write_u8(21);
                self.write_span(*sp);
            }
            TypeAnn::TcpStream(sp) => {
                self.write_u8(22);
                self.write_span(*sp);
            }
            TypeAnn::UdpSocket(sp) => {
                self.write_u8(23);
                self.write_span(*sp);
            }
            TypeAnn::WsListener(sp) => {
                self.write_u8(24);
                self.write_span(*sp);
            }
            TypeAnn::WsConn(sp) => {
                self.write_u8(25);
                self.write_span(*sp);
            }
            TypeAnn::Ptr(sp) => {
                self.write_u8(18);
                self.write_span(*sp);
            }
            TypeAnn::Mutex(inner, sp) => {
                self.write_u8(19);
                self.write_type_ann(inner)?;
                self.write_span(*sp);
            }
            TypeAnn::Bytes(sp) => {
                self.write_u8(20);
                self.write_span(*sp);
            }
            TypeAnn::Generic(name, args, sp) => {
                self.write_u8(26);
                self.write_str(name)?;
                self.write_usize(args.len());
                for a in args {
                    self.write_type_ann(a)?;
                }
                self.write_span(*sp);
            }
            TypeAnn::F64(sp) => {
                self.write_u8(27);
                self.write_span(*sp);
            }
            TypeAnn::Fn { params, ret, span } => {
                self.write_u8(28);
                self.write_usize(params.len());
                for p in params {
                    self.write_type_ann(p)?;
                }
                match ret {
                    Some(r) => {
                        self.write_bool(true);
                        self.write_type_ann(r)?;
                    }
                    None => self.write_bool(false),
                }
                self.write_span(*span);
            }
            TypeAnn::Calibrated(inner, sp) => {
                self.write_u8(29);
                self.write_type_ann(inner)?;
                self.write_span(*sp);
            }
            TypeAnn::RwLock(inner, sp) => {
                self.write_u8(30);
                self.write_type_ann(inner)?;
                self.write_span(*sp);
            }
            TypeAnn::AtomicI64(sp) => {
                self.write_u8(31);
                self.write_span(*sp);
            }
            TypeAnn::AtomicBool(sp) => {
                self.write_u8(32);
                self.write_span(*sp);
            }
            TypeAnn::AtomicF64(sp) => {
                self.write_u8(33);
                self.write_span(*sp);
            }
        }
        Ok(())
    }

    fn write_param(&mut self, param: &Param) -> Result<(), String> {
        self.write_str(&param.name)?;
        self.write_span(param.name_span);
        self.write_type_ann(&param.ty)?;
        self.write_span(param.span);
        Ok(())
    }

    fn write_block(&mut self, block: &Block) -> Result<(), String> {
        self.write_usize(block.stmts.len());
        for stmt in &block.stmts {
            self.write_stmt(stmt)?;
        }
        self.write_span(block.span);
        Ok(())
    }

    fn write_assign_target(&mut self, target: &AssignTarget) -> Result<(), String> {
        match target {
            AssignTarget::Var { name, span } => {
                self.write_u8(0);
                self.write_str(name)?;
                self.write_span(*span);
            }
            AssignTarget::Index {
                object,
                index,
                span,
            } => {
                self.write_u8(1);
                self.write_expr(object)?;
                self.write_expr(index)?;
                self.write_span(*span);
            }
            AssignTarget::Field {
                object,
                field,
                field_span,
                span,
            } => {
                self.write_u8(2);
                self.write_expr(object)?;
                self.write_str(field)?;
                self.write_span(*field_span);
                self.write_span(*span);
            }
        }
        Ok(())
    }

    fn write_stmt(&mut self, stmt: &Stmt) -> Result<(), String> {
        match stmt {
            Stmt::Let {
                name,
                name_span,
                mutable,
                ty,
                value,
                span,
            } => {
                self.write_u8(0);
                self.write_str(name)?;
                self.write_span(*name_span);
                self.write_bool(*mutable);
                match ty {
                    Some(t) => {
                        self.write_bool(true);
                        self.write_type_ann(t)?;
                    }
                    None => self.write_bool(false),
                }
                self.write_expr(value)?;
                self.write_span(*span);
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                self.write_u8(1);
                self.write_assign_target(target)?;
                self.write_expr(value)?;
                self.write_span(*span);
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                span,
            } => {
                self.write_u8(2);
                self.write_expr(cond)?;
                self.write_block(then_block)?;
                match else_branch {
                    None => self.write_u8(0),
                    Some(ElseBranch::Block(b)) => {
                        self.write_u8(1);
                        self.write_block(b)?;
                    }
                    Some(ElseBranch::If(s)) => {
                        self.write_u8(2);
                        self.write_stmt(s)?;
                    }
                }
                self.write_span(*span);
            }
            Stmt::ForIn {
                var,
                var_span,
                iter,
                body,
                span,
            } => {
                self.write_u8(3);
                self.write_str(var)?;
                self.write_span(*var_span);
                self.write_expr(iter)?;
                self.write_block(body)?;
                self.write_span(*span);
            }
            Stmt::ForRange {
                var,
                var_span,
                start,
                end,
                body,
                span,
            } => {
                self.write_u8(4);
                self.write_str(var)?;
                self.write_span(*var_span);
                self.write_expr(start)?;
                self.write_expr(end)?;
                self.write_block(body)?;
                self.write_span(*span);
            }
            Stmt::While { cond, body, span } => {
                self.write_u8(5);
                self.write_expr(cond)?;
                self.write_block(body)?;
                self.write_span(*span);
            }
            Stmt::Return(expr, span) => {
                self.write_u8(6);
                match expr {
                    Some(e) => {
                        self.write_bool(true);
                        self.write_expr(e)?;
                    }
                    None => self.write_bool(false),
                }
                self.write_span(*span);
            }
            Stmt::Break(span) => {
                self.write_u8(7);
                self.write_span(*span);
            }
            Stmt::Continue(span) => {
                self.write_u8(8);
                self.write_span(*span);
            }
            Stmt::TryCatch {
                try_block,
                catch_var,
                catch_var_span,
                catch_block,
                span,
            } => {
                self.write_u8(9);
                self.write_block(try_block)?;
                self.write_str(catch_var)?;
                self.write_span(*catch_var_span);
                self.write_block(catch_block)?;
                self.write_span(*span);
            }
            Stmt::Defer {
                body,
                is_block,
                span,
            } => {
                self.write_u8(11);
                self.write_block(body)?;
                self.write_bool(*is_block);
                self.write_span(*span);
            }
            Stmt::ExprStmt(expr, span) => {
                self.write_u8(10);
                self.write_expr(expr)?;
                self.write_span(*span);
            }
        }
        Ok(())
    }

    fn write_expr(&mut self, expr: &Expr) -> Result<(), String> {
        self.write_span(expr.span);
        match &expr.kind {
            ExprKind::IntLit(v) => {
                self.write_u8(0);
                self.write_i64(*v);
            }
            ExprKind::FloatLit(v) => {
                self.write_u8(1);
                self.write_f64(*v);
            }
            ExprKind::BoolLit(v) => {
                self.write_u8(2);
                self.write_bool(*v);
            }
            ExprKind::StrLit(s) => {
                self.write_u8(3);
                self.write_str(s)?;
            }
            ExprKind::Ident(name) => {
                self.write_u8(4);
                self.write_str(name)?;
            }
            ExprKind::ListLit(items) => {
                self.write_u8(5);
                self.write_usize(items.len());
                for item in items {
                    self.write_expr(item)?;
                }
            }
            ExprKind::MapLit(entries) => {
                self.write_u8(6);
                self.write_usize(entries.len());
                for (k, v) in entries {
                    self.write_expr(k)?;
                    self.write_expr(v)?;
                }
            }
            ExprKind::StructLit {
                name,
                name_span,
                fields,
                ..
            } => {
                self.write_u8(7);
                self.write_str(name)?;
                self.write_span(*name_span);
                self.write_usize(fields.len());
                for (fname, fspan, fval) in fields {
                    self.write_str(fname)?;
                    self.write_span(*fspan);
                    self.write_expr(fval)?;
                }
            }
            ExprKind::TypeArg(ty) => {
                self.write_u8(8);
                self.write_type_ann(ty)?;
            }
            ExprKind::Unary { op, expr: inner } => {
                self.write_u8(9);
                self.write_u8(match op {
                    UnaryOp::Neg => 0,
                    UnaryOp::Not => 1,
                    UnaryOp::BitNot => 2,
                });
                self.write_expr(inner)?;
            }
            ExprKind::Binary { op, left, right } => {
                self.write_u8(10);
                self.write_u8(match op {
                    BinaryOp::Add => 0,
                    BinaryOp::Sub => 1,
                    BinaryOp::Mul => 2,
                    BinaryOp::Div => 3,
                    BinaryOp::Mod => 4,
                    BinaryOp::MatMul => 5,
                    BinaryOp::Eq => 6,
                    BinaryOp::NotEq => 7,
                    BinaryOp::Lt => 8,
                    BinaryOp::LtEq => 9,
                    BinaryOp::Gt => 10,
                    BinaryOp::GtEq => 11,
                    BinaryOp::And => 12,
                    BinaryOp::Or => 13,
                    BinaryOp::BitAnd => 14,
                    BinaryOp::BitOr => 15,
                    BinaryOp::BitXor => 16,
                    BinaryOp::Shl => 17,
                    BinaryOp::Shr => 18,
                });
                self.write_expr(left)?;
                self.write_expr(right)?;
            }
            ExprKind::Call { callee, args, .. } => {
                self.write_u8(11);
                self.write_expr(callee)?;
                self.write_usize(args.len());
                for arg in args {
                    self.write_expr(arg)?;
                }
            }
            ExprKind::Field {
                object,
                field,
                field_span,
            } => {
                self.write_u8(12);
                self.write_expr(object)?;
                self.write_str(field)?;
                self.write_span(*field_span);
            }
            ExprKind::Index { object, index } => {
                self.write_u8(13);
                self.write_expr(object)?;
                self.write_expr(index)?;
            }
            ExprKind::Spawn(inner) => {
                self.write_u8(14);
                self.write_expr(inner)?;
            }
            ExprKind::EnumCtor {
                enum_name,
                enum_span,
                variant,
                variant_span,
                args,
                has_parens,
                ..
            } => {
                self.write_u8(15);
                self.write_str(enum_name)?;
                self.write_span(*enum_span);
                self.write_str(variant)?;
                self.write_span(*variant_span);
                self.write_bool(*has_parens);
                self.write_usize(args.len());
                for arg in args {
                    self.write_expr(arg)?;
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.write_u8(16);
                self.write_expr(scrutinee)?;
                self.write_usize(arms.len());
                for arm in arms {
                    self.write_match_pattern(&arm.pattern)?;
                    self.write_arm_body(&arm.body)?;
                    self.write_span(arm.span);
                }
            }
            ExprKind::TryOp(inner) => {
                self.write_u8(17);
                self.write_expr(inner)?;
            }
            ExprKind::Select { arms } => {
                self.write_u8(18);
                self.write_usize(arms.len());
                for arm in arms {
                    self.write_select_source(&arm.source)?;
                    match &arm.binding {
                        Some((name, sp)) => {
                            self.write_bool(true);
                            self.write_str(name)?;
                            self.write_span(*sp);
                        }
                        None => self.write_bool(false),
                    }
                    self.write_arm_body(&arm.body)?;
                    self.write_span(arm.span);
                }
            }
            ExprKind::Lambda {
                params,
                ret_ty,
                body,
            } => {
                self.write_u8(19);
                self.write_usize(params.len());
                for p in params {
                    self.write_str(&p.name)?;
                    self.write_span(p.name_span);
                    match &p.ty {
                        Some(t) => {
                            self.write_bool(true);
                            self.write_type_ann(t)?;
                        }
                        None => self.write_bool(false),
                    }
                }
                match ret_ty {
                    Some(r) => {
                        self.write_bool(true);
                        self.write_type_ann(r)?;
                    }
                    None => self.write_bool(false),
                }
                match body {
                    LambdaBody::Expr(e) => {
                        self.write_u8(0);
                        self.write_expr(e)?;
                    }
                    LambdaBody::Block(b) => {
                        self.write_u8(1);
                        self.write_block(b)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn write_arm_body(&mut self, body: &MatchArmBody) -> Result<(), String> {
        match body {
            MatchArmBody::Expr(e) => {
                self.write_u8(0);
                self.write_expr(e)?;
            }
            MatchArmBody::Block(b) => {
                self.write_u8(1);
                self.write_block(b)?;
            }
        }
        Ok(())
    }

    fn write_select_source(&mut self, src: &SelectSource) -> Result<(), String> {
        match src {
            SelectSource::ChanRecv(e) => {
                self.write_u8(0);
                self.write_expr(e)?;
            }
            SelectSource::ReadLine(e) => {
                self.write_u8(1);
                self.write_expr(e)?;
            }
            SelectSource::ChildStderr(e) => {
                self.write_u8(2);
                self.write_expr(e)?;
            }
            SelectSource::Timeout(e) => {
                self.write_u8(3);
                self.write_expr(e)?;
            }
            SelectSource::Default(sp) => {
                self.write_u8(4);
                self.write_span(*sp);
            }
            SelectSource::UnixAccept(e) => {
                self.write_u8(5);
                self.write_expr(e)?;
            }
        }
        Ok(())
    }

    fn write_match_pattern(&mut self, pat: &MatchPattern) -> Result<(), String> {
        match pat {
            MatchPattern::Wildcard(sp) => {
                self.write_u8(0);
                self.write_span(*sp);
            }
            MatchPattern::IntLit(v, sp) => {
                self.write_u8(1);
                self.write_i64(*v);
                self.write_span(*sp);
            }
            MatchPattern::BoolLit(b, sp) => {
                self.write_u8(2);
                self.write_bool(*b);
                self.write_span(*sp);
            }
            MatchPattern::StrLit(s, sp) => {
                self.write_u8(3);
                self.write_str(s)?;
                self.write_span(*sp);
            }
            MatchPattern::Variant {
                enum_name,
                variant,
                variant_span,
                bindings,
                span,
            } => {
                self.write_u8(4);
                match enum_name {
                    Some((en, sp)) => {
                        self.write_bool(true);
                        self.write_str(en)?;
                        self.write_span(*sp);
                    }
                    None => self.write_bool(false),
                }
                self.write_str(variant)?;
                self.write_span(*variant_span);
                self.write_usize(bindings.len());
                for (bname, bsp) in bindings {
                    self.write_str(bname)?;
                    self.write_span(*bsp);
                }
                self.write_span(*span);
            }
        }
        Ok(())
    }

    fn write_item(&mut self, item: &Item) -> Result<(), String> {
        match item {
            Item::Import(imp) => {
                self.write_u8(0);
                self.write_str(&imp.path)?;
                self.write_span(imp.span);
            }
            Item::Schema(sc) => {
                self.write_u8(1);
                self.write_str(&sc.name)?;
                self.write_span(sc.name_span);
                self.write_usize(sc.fields.len());
                for fld in &sc.fields {
                    self.write_str(&fld.name)?;
                    self.write_span(fld.name_span);
                    self.write_type_ann(&fld.ty)?;
                    self.write_span(fld.span);
                }
                self.write_span(sc.span);
            }
            Item::Fn(func) => {
                self.write_u8(2);
                self.write_str(&func.name)?;
                self.write_span(func.name_span);
                self.write_usize(func.params.len());
                for param in &func.params {
                    self.write_param(param)?;
                }
                match &func.return_type {
                    Some(ret) => {
                        self.write_bool(true);
                        self.write_type_ann(ret)?;
                    }
                    None => self.write_bool(false),
                }
                self.write_block(&func.body)?;
                self.write_span(func.span);
            }
            Item::ExternFn(ef) => {
                self.write_u8(3);
                self.write_str(&ef.name)?;
                self.write_span(ef.name_span);
                self.write_usize(ef.params.len());
                for param in &ef.params {
                    self.write_param(param)?;
                }
                match &ef.return_type {
                    Some(ret) => {
                        self.write_bool(true);
                        self.write_type_ann(ret)?;
                    }
                    None => self.write_bool(false),
                }
                self.write_span(ef.span);
            }
            Item::Test(t) => {
                self.write_u8(4);
                self.write_str(&t.name)?;
                self.write_span(t.name_span);
                self.write_block(&t.body)?;
                self.write_span(t.span);
            }
            Item::Enum(en) => {
                self.write_u8(5);
                self.write_str(&en.name)?;
                self.write_span(en.name_span);
                self.write_usize(en.variants.len());
                for v in &en.variants {
                    self.write_str(&v.name)?;
                    self.write_span(v.name_span);
                    self.write_usize(v.fields.len());
                    for ft in &v.fields {
                        self.write_type_ann(ft)?;
                    }
                    self.write_span(v.span);
                }
                self.write_span(en.span);
            }
            Item::Trait(tr) => {
                self.write_u8(7);
                self.write_str(&tr.name)?;
                self.write_span(tr.name_span);
                self.write_span(tr.span);
            }
            Item::Impl(imp) => {
                self.write_u8(6);
                self.write_str(&imp.target)?;
                self.write_span(imp.target_span);
                self.write_usize(imp.methods.len());
                for m in &imp.methods {
                    let sk_tag = match m.self_kind {
                        SelfKind::None => 0u8,
                        SelfKind::Value => 1u8,
                        SelfKind::MutValue => 2u8,
                    };
                    self.write_u8(sk_tag);
                    self.write_str(&m.func.name)?;
                    self.write_span(m.func.name_span);
                    self.write_usize(m.func.params.len());
                    for param in &m.func.params {
                        self.write_param(param)?;
                    }
                    match &m.func.return_type {
                        Some(ret) => {
                            self.write_bool(true);
                            self.write_type_ann(ret)?;
                        }
                        None => self.write_bool(false),
                    }
                    self.write_block(&m.func.body)?;
                    self.write_span(m.func.span);
                }
                self.write_span(imp.span);
            }
        }
        Ok(())
    }
}

fn write_varint_to(buf: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7f) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if val == 0 {
            break;
        }
    }
}

struct Decoder<'a> {
    data: &'a [u8],
    pos: usize,
    strings: Vec<String>,
}

impl<'a> Decoder<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            strings: Vec::new(),
        }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| "payload bundle V2 terpotong".to_string())?;
        self.pos += 1;
        Ok(b)
    }

    fn read_bool(&mut self) -> Result<bool, String> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("nilai boolean bundle V2 tidak valid: {}", other)),
        }
    }

    fn read_varint(&mut self) -> Result<u64, String> {
        let mut out: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            let b = self.read_u8()?;
            if shift >= 64 || (shift == 63 && (b & 0x7e) != 0) {
                return Err("varint dalam bundle V2 overflow".to_string());
            }
            out |= ((b & 0x7f) as u64) << shift;
            if (b & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
        }
    }

    fn read_usize(&mut self) -> Result<usize, String> {
        let v = self.read_varint()?;
        usize::try_from(v).map_err(|_| "ukuran integer melebihi kapasitas platform".to_string())
    }

    fn read_count(&mut self) -> Result<usize, String> {
        let count = self.read_usize()?;
        if count > MAX_COLLECTION_LEN || count > self.remaining() {
            return Err(format!("jumlah elemen bundle V2 tidak valid: {}", count));
        }
        Ok(count)
    }

    fn read_i64(&mut self) -> Result<i64, String> {
        let zigzag = self.read_varint()?;
        Ok(((zigzag >> 1) as i64) ^ -((zigzag & 1) as i64))
    }

    fn read_f64(&mut self) -> Result<f64, String> {
        let end = self
            .pos
            .checked_add(8)
            .ok_or_else(|| "offset f64 overflow".to_string())?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "payload f64 bundle V2 terpotong".to_string())?;
        self.pos = end;
        let arr: [u8; 8] = slice
            .try_into()
            .map_err(|_| "gagal membaca f64 bundle V2".to_string())?;
        Ok(f64::from_le_bytes(arr))
    }

    fn read_string_table(&mut self) -> Result<(), String> {
        let count = self.read_count()?;
        let mut table = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let byte_len = self.read_usize()?;
            if byte_len > self.remaining() {
                return Err("panjang string dalam tabel bundle V2 terpotong".to_string());
            }
            let end = self
                .pos
                .checked_add(byte_len)
                .ok_or_else(|| "offset string overflow".to_string())?;
            let slice = self
                .data
                .get(self.pos..end)
                .ok_or_else(|| "isi string bundle V2 terpotong".to_string())?;
            self.pos = end;
            let s = std::str::from_utf8(slice)
                .map_err(|_| "string bundle V2 bukan UTF-8 valid".to_string())?;
            table.push(s.to_string());
        }
        self.strings = table;
        Ok(())
    }

    fn read_str(&mut self) -> Result<String, String> {
        let idx = self.read_usize()?;
        self.strings
            .get(idx)
            .cloned()
            .ok_or_else(|| format!("indeks string bundle V2 di luar batas: {}", idx))
    }

    fn read_span(&mut self) -> Result<Span, String> {
        Ok(Span {
            start: self.read_usize()?,
            end: self.read_usize()?,
            line: self.read_usize()?,
            col: self.read_usize()?,
        })
    }

    fn read_dim_op(&mut self) -> Result<DimOp, String> {
        match self.read_u8()? {
            0 => Ok(DimOp::Add),
            1 => Ok(DimOp::Sub),
            2 => Ok(DimOp::Mul),
            3 => Ok(DimOp::Div),
            tag => Err(format!("tag DimOp bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_dim(&mut self, depth: usize) -> Result<Dim, String> {
        if depth > MAX_AST_DEPTH {
            return Err("kedalaman Dim bundle V2 melebihi batas".to_string());
        }
        match self.read_u8()? {
            0 => Ok(Dim::Lit(self.read_usize()?)),
            1 => Ok(Dim::Sym(self.read_str()?)),
            2 => Ok(Dim::Runtime(self.read_str()?)),
            3 => Ok(Dim::BinOp {
                op: self.read_dim_op()?,
                lhs: Box::new(self.read_dim(depth + 1)?),
                rhs: Box::new(self.read_dim(depth + 1)?),
            }),
            tag => Err(format!("tag Dim bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_type(&mut self, depth: usize) -> Result<Type, String> {
        if depth > MAX_AST_DEPTH {
            return Err("kedalaman Type bundle V2 melebihi batas".to_string());
        }
        match self.read_u8()? {
            0 => Ok(Type::I64),
            1 => Ok(Type::F32),
            2 => Ok(Type::Bool),
            3 => Ok(Type::Str),
            4 => Ok(Type::Void),
            5 => Ok(Type::Error),
            6 => Ok(Type::Request),
            7 => Ok(Type::Response),
            8 => Ok(Type::ProcResult),
            9 => Ok(Type::List(Box::new(self.read_type(depth + 1)?))),
            10 => Ok(Type::Map(
                Box::new(self.read_type(depth + 1)?),
                Box::new(self.read_type(depth + 1)?),
            )),
            11 => Ok(Type::Task(Box::new(self.read_type(depth + 1)?))),
            12 => Ok(Type::Schema(self.read_str()?)),
            13 => {
                let count = self.read_count()?;
                let mut dims = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    dims.push(self.read_dim(depth + 1)?);
                }
                Ok(Type::Tensor(dims))
            }
            14 => {
                let rank = if self.read_bool()? {
                    Some(self.read_usize()?)
                } else {
                    None
                };
                let source = self.read_str()?;
                Ok(Type::UncheckedTensor { rank, source })
            }
            15 => Ok(Type::Option(Box::new(self.read_type(depth + 1)?))),
            16 => Ok(Type::Result(
                Box::new(self.read_type(depth + 1)?),
                Box::new(self.read_type(depth + 1)?),
            )),
            17 => Ok(Type::Enum(self.read_str()?)),
            18 => Ok(Type::ChildProc),
            19 => Ok(Type::Chan(Box::new(self.read_type(depth + 1)?))),
            20 => Ok(Type::UnixListener),
            21 => Ok(Type::UnixStream),
            22 => Ok(Type::Ptr),
            23 => Ok(Type::Mutex(Box::new(self.read_type(depth + 1)?))),
            24 => Ok(Type::Bytes),
            25 => Ok(Type::TcpListener),
            26 => Ok(Type::TcpStream),
            27 => Ok(Type::UdpSocket),
            28 => Ok(Type::WsListener),
            29 => Ok(Type::WsConn),
            30 => Ok(Type::F64),
            31 => {
                let count = self.read_count()?;
                let mut params = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    params.push(self.read_type(depth + 1)?);
                }
                let ret = Box::new(self.read_type(depth + 1)?);
                Ok(Type::Fn(params, ret))
            }
            32 => Ok(Type::Calibrated(Box::new(self.read_type(depth + 1)?))),
            33 => Ok(Type::RwLock(Box::new(self.read_type(depth + 1)?))),
            34 => Ok(Type::AtomicI64),
            35 => Ok(Type::AtomicBool),
            36 => Ok(Type::AtomicF64),
            tag => Err(format!("tag Type bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_dim_ann(&mut self, depth: usize) -> Result<DimAnn, String> {
        if depth > MAX_AST_DEPTH {
            return Err("kedalaman DimAnn bundle V2 melebihi batas".to_string());
        }
        match self.read_u8()? {
            0 => Ok(DimAnn::Lit(self.read_usize()?, self.read_span()?)),
            1 => Ok(DimAnn::Sym(self.read_str()?, self.read_span()?)),
            2 => Ok(DimAnn::Runtime(self.read_str()?, self.read_span()?)),
            3 => Ok(DimAnn::BinOp {
                op: self.read_dim_op()?,
                lhs: Box::new(self.read_dim_ann(depth + 1)?),
                rhs: Box::new(self.read_dim_ann(depth + 1)?),
                span: self.read_span()?,
            }),
            tag => Err(format!("tag DimAnn bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_type_ann(&mut self, depth: usize) -> Result<TypeAnn, String> {
        if depth > MAX_AST_DEPTH {
            return Err("kedalaman TypeAnn bundle V2 melebihi batas".to_string());
        }
        match self.read_u8()? {
            0 => Ok(TypeAnn::I64(self.read_span()?)),
            1 => Ok(TypeAnn::F32(self.read_span()?)),
            2 => Ok(TypeAnn::Bool(self.read_span()?)),
            3 => Ok(TypeAnn::Str(self.read_span()?)),
            4 => Ok(TypeAnn::Request(self.read_span()?)),
            5 => Ok(TypeAnn::Response(self.read_span()?)),
            6 => Ok(TypeAnn::ProcResult(self.read_span()?)),
            7 => Ok(TypeAnn::List(
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            8 => Ok(TypeAnn::Map(
                Box::new(self.read_type_ann(depth + 1)?),
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            9 => Ok(TypeAnn::Task(
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            10 => {
                let count = self.read_count()?;
                let mut dims = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    dims.push(self.read_dim_ann(depth + 1)?);
                }
                Ok(TypeAnn::Tensor(dims, self.read_span()?))
            }
            11 => Ok(TypeAnn::Named(self.read_str()?, self.read_span()?)),
            12 => Ok(TypeAnn::Option(
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            13 => Ok(TypeAnn::Result(
                Box::new(self.read_type_ann(depth + 1)?),
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            14 => Ok(TypeAnn::ChildProc(self.read_span()?)),
            15 => Ok(TypeAnn::Chan(
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            16 => Ok(TypeAnn::UnixListener(self.read_span()?)),
            17 => Ok(TypeAnn::UnixStream(self.read_span()?)),
            18 => Ok(TypeAnn::Ptr(self.read_span()?)),
            19 => Ok(TypeAnn::Mutex(
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            20 => Ok(TypeAnn::Bytes(self.read_span()?)),
            21 => Ok(TypeAnn::TcpListener(self.read_span()?)),
            22 => Ok(TypeAnn::TcpStream(self.read_span()?)),
            23 => Ok(TypeAnn::UdpSocket(self.read_span()?)),
            24 => Ok(TypeAnn::WsListener(self.read_span()?)),
            25 => Ok(TypeAnn::WsConn(self.read_span()?)),
            26 => {
                let name = self.read_str()?;
                let count = self.read_count()?;
                let mut args = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    args.push(self.read_type_ann(depth + 1)?);
                }
                Ok(TypeAnn::Generic(name, args, self.read_span()?))
            }
            27 => Ok(TypeAnn::F64(self.read_span()?)),
            28 => {
                let count = self.read_count()?;
                let mut params = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    params.push(self.read_type_ann(depth + 1)?);
                }
                let ret = if self.read_bool()? {
                    Some(Box::new(self.read_type_ann(depth + 1)?))
                } else {
                    None
                };
                let span = self.read_span()?;
                Ok(TypeAnn::Fn { params, ret, span })
            }
            29 => Ok(TypeAnn::Calibrated(
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            30 => Ok(TypeAnn::RwLock(
                Box::new(self.read_type_ann(depth + 1)?),
                self.read_span()?,
            )),
            31 => Ok(TypeAnn::AtomicI64(self.read_span()?)),
            32 => Ok(TypeAnn::AtomicBool(self.read_span()?)),
            33 => Ok(TypeAnn::AtomicF64(self.read_span()?)),
            tag => Err(format!("tag TypeAnn bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_param(&mut self, depth: usize) -> Result<Param, String> {
        Ok(Param {
            name: self.read_str()?,
            name_span: self.read_span()?,
            ty: self.read_type_ann(depth + 1)?,
            span: self.read_span()?,
        })
    }

    fn read_block(&mut self, depth: usize) -> Result<Block, String> {
        if depth > MAX_AST_DEPTH {
            return Err("kedalaman Block bundle V2 melebihi batas".to_string());
        }
        let count = self.read_count()?;
        let mut stmts = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            stmts.push(self.read_stmt(depth + 1)?);
        }
        let span = self.read_span()?;
        Ok(Block { stmts, span })
    }

    fn read_assign_target(&mut self, depth: usize) -> Result<AssignTarget, String> {
        match self.read_u8()? {
            0 => Ok(AssignTarget::Var {
                name: self.read_str()?,
                span: self.read_span()?,
            }),
            1 => Ok(AssignTarget::Index {
                object: self.read_expr(depth + 1)?,
                index: self.read_expr(depth + 1)?,
                span: self.read_span()?,
            }),
            2 => Ok(AssignTarget::Field {
                object: self.read_expr(depth + 1)?,
                field: self.read_str()?,
                field_span: self.read_span()?,
                span: self.read_span()?,
            }),
            tag => Err(format!("tag AssignTarget bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_stmt(&mut self, depth: usize) -> Result<Stmt, String> {
        if depth > MAX_AST_DEPTH {
            return Err("kedalaman Stmt bundle V2 melebihi batas".to_string());
        }
        match self.read_u8()? {
            0 => {
                let name = self.read_str()?;
                let name_span = self.read_span()?;
                let mutable = self.read_bool()?;
                let ty = if self.read_bool()? {
                    Some(self.read_type_ann(depth + 1)?)
                } else {
                    None
                };
                let value = self.read_expr(depth + 1)?;
                let span = self.read_span()?;
                Ok(Stmt::Let {
                    name,
                    name_span,
                    mutable,
                    ty,
                    value,
                    span,
                })
            }
            1 => Ok(Stmt::Assign {
                target: self.read_assign_target(depth + 1)?,
                value: self.read_expr(depth + 1)?,
                span: self.read_span()?,
            }),
            2 => {
                let cond = self.read_expr(depth + 1)?;
                let then_block = self.read_block(depth + 1)?;
                let else_branch = match self.read_u8()? {
                    0 => None,
                    1 => Some(ElseBranch::Block(self.read_block(depth + 1)?)),
                    2 => Some(ElseBranch::If(Box::new(self.read_stmt(depth + 1)?))),
                    tag => return Err(format!("tag ElseBranch bundle V2 tidak valid: {}", tag)),
                };
                let span = self.read_span()?;
                Ok(Stmt::If {
                    cond,
                    then_block,
                    else_branch,
                    span,
                })
            }
            3 => Ok(Stmt::ForIn {
                var: self.read_str()?,
                var_span: self.read_span()?,
                iter: self.read_expr(depth + 1)?,
                body: self.read_block(depth + 1)?,
                span: self.read_span()?,
            }),
            4 => Ok(Stmt::ForRange {
                var: self.read_str()?,
                var_span: self.read_span()?,
                start: self.read_expr(depth + 1)?,
                end: self.read_expr(depth + 1)?,
                body: self.read_block(depth + 1)?,
                span: self.read_span()?,
            }),
            5 => Ok(Stmt::While {
                cond: self.read_expr(depth + 1)?,
                body: self.read_block(depth + 1)?,
                span: self.read_span()?,
            }),
            6 => {
                let expr = if self.read_bool()? {
                    Some(self.read_expr(depth + 1)?)
                } else {
                    None
                };
                let span = self.read_span()?;
                Ok(Stmt::Return(expr, span))
            }
            7 => Ok(Stmt::Break(self.read_span()?)),
            8 => Ok(Stmt::Continue(self.read_span()?)),
            9 => Ok(Stmt::TryCatch {
                try_block: self.read_block(depth + 1)?,
                catch_var: self.read_str()?,
                catch_var_span: self.read_span()?,
                catch_block: self.read_block(depth + 1)?,
                span: self.read_span()?,
            }),
            10 => Ok(Stmt::ExprStmt(
                self.read_expr(depth + 1)?,
                self.read_span()?,
            )),
            11 => Ok(Stmt::Defer {
                body: self.read_block(depth + 1)?,
                is_block: self.read_bool()?,
                span: self.read_span()?,
            }),
            tag => Err(format!("tag Stmt bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_expr(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > MAX_AST_DEPTH {
            return Err("kedalaman Expr bundle V2 melebihi batas".to_string());
        }
        let span = self.read_span()?;
        let kind = match self.read_u8()? {
            0 => ExprKind::IntLit(self.read_i64()?),
            1 => ExprKind::FloatLit(self.read_f64()?),
            2 => ExprKind::BoolLit(self.read_bool()?),
            3 => ExprKind::StrLit(self.read_str()?),
            4 => ExprKind::Ident(self.read_str()?),
            5 => {
                let count = self.read_count()?;
                let mut items = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    items.push(self.read_expr(depth + 1)?);
                }
                ExprKind::ListLit(items)
            }
            6 => {
                let count = self.read_count()?;
                let mut entries = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    entries.push((self.read_expr(depth + 1)?, self.read_expr(depth + 1)?));
                }
                ExprKind::MapLit(entries)
            }
            7 => {
                let name = self.read_str()?;
                let name_span = self.read_span()?;
                let count = self.read_count()?;
                let mut fields = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    fields.push((
                        self.read_str()?,
                        self.read_span()?,
                        self.read_expr(depth + 1)?,
                    ));
                }
                ExprKind::StructLit {
                    name,
                    name_span,
                    type_args: Vec::new(),
                    fields,
                }
            }
            8 => ExprKind::TypeArg(self.read_type_ann(depth + 1)?),
            9 => {
                let op = match self.read_u8()? {
                    0 => UnaryOp::Neg,
                    1 => UnaryOp::Not,
                    2 => UnaryOp::BitNot,
                    tag => return Err(format!("tag UnaryOp bundle V2 tidak valid: {}", tag)),
                };
                ExprKind::Unary {
                    op,
                    expr: Box::new(self.read_expr(depth + 1)?),
                }
            }
            10 => {
                let op = match self.read_u8()? {
                    0 => BinaryOp::Add,
                    1 => BinaryOp::Sub,
                    2 => BinaryOp::Mul,
                    3 => BinaryOp::Div,
                    4 => BinaryOp::Mod,
                    5 => BinaryOp::MatMul,
                    6 => BinaryOp::Eq,
                    7 => BinaryOp::NotEq,
                    8 => BinaryOp::Lt,
                    9 => BinaryOp::LtEq,
                    10 => BinaryOp::Gt,
                    11 => BinaryOp::GtEq,
                    12 => BinaryOp::And,
                    13 => BinaryOp::Or,
                    14 => BinaryOp::BitAnd,
                    15 => BinaryOp::BitOr,
                    16 => BinaryOp::BitXor,
                    17 => BinaryOp::Shl,
                    18 => BinaryOp::Shr,
                    tag => return Err(format!("tag BinaryOp bundle V2 tidak valid: {}", tag)),
                };
                ExprKind::Binary {
                    op,
                    left: Box::new(self.read_expr(depth + 1)?),
                    right: Box::new(self.read_expr(depth + 1)?),
                }
            }
            11 => {
                let callee = Box::new(self.read_expr(depth + 1)?);
                let count = self.read_count()?;
                let mut args = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    args.push(self.read_expr(depth + 1)?);
                }
                ExprKind::Call { callee, type_args: Vec::new(), args }
            }
            12 => ExprKind::Field {
                object: Box::new(self.read_expr(depth + 1)?),
                field: self.read_str()?,
                field_span: self.read_span()?,
            },
            13 => ExprKind::Index {
                object: Box::new(self.read_expr(depth + 1)?),
                index: Box::new(self.read_expr(depth + 1)?),
            },
            14 => ExprKind::Spawn(Box::new(self.read_expr(depth + 1)?)),
            15 => {
                let enum_name = self.read_str()?;
                let enum_span = self.read_span()?;
                let variant = self.read_str()?;
                let variant_span = self.read_span()?;
                let has_parens = self.read_bool()?;
                let count = self.read_count()?;
                let mut args = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    args.push(self.read_expr(depth + 1)?);
                }
                ExprKind::EnumCtor {
                    enum_name,
                    enum_span,
                    type_args: Vec::new(),
                    variant,
                    variant_span,
                    args,
                    has_parens,
                }
            }
            16 => {
                let scrutinee = Box::new(self.read_expr(depth + 1)?);
                let count = self.read_count()?;
                let mut arms = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    let pattern = self.read_match_pattern()?;
                    let body = self.read_arm_body(depth)?;
                    let arm_span = self.read_span()?;
                    arms.push(MatchArm {
                        pattern,
                        body,
                        span: arm_span,
                    });
                }
                ExprKind::Match { scrutinee, arms }
            }
            17 => ExprKind::TryOp(Box::new(self.read_expr(depth + 1)?)),
            18 => {
                let count = self.read_count()?;
                let mut arms = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    let source = self.read_select_source(depth)?;
                    let binding = if self.read_bool()? {
                        Some((self.read_str()?, self.read_span()?))
                    } else {
                        None
                    };
                    let body = self.read_arm_body(depth)?;
                    let arm_span = self.read_span()?;
                    arms.push(SelectArm {
                        source,
                        binding,
                        body,
                        span: arm_span,
                    });
                }
                ExprKind::Select { arms }
            }
            19 => {
                let count = self.read_count()?;
                let mut params = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    let name = self.read_str()?;
                    let name_span = self.read_span()?;
                    let ty = if self.read_bool()? {
                        Some(self.read_type_ann(depth + 1)?)
                    } else {
                        None
                    };
                    params.push(LambdaParam {
                        name,
                        name_span,
                        ty,
                    });
                }
                let ret_ty = if self.read_bool()? {
                    Some(self.read_type_ann(depth + 1)?)
                } else {
                    None
                };
                let body = match self.read_u8()? {
                    0 => LambdaBody::Expr(Box::new(self.read_expr(depth + 1)?)),
                    1 => LambdaBody::Block(self.read_block(depth + 1)?),
                    tag => return Err(format!("tag LambdaBody bundle V2 tidak valid: {}", tag)),
                };
                ExprKind::Lambda {
                    params,
                    ret_ty,
                    body,
                }
            }
            tag => return Err(format!("tag ExprKind bundle V2 tidak valid: {}", tag)),
        };
        Ok(Expr { kind, span })
    }

    fn read_arm_body(&mut self, depth: usize) -> Result<MatchArmBody, String> {
        match self.read_u8()? {
            0 => Ok(MatchArmBody::Expr(Box::new(self.read_expr(depth + 1)?))),
            1 => Ok(MatchArmBody::Block(self.read_block(depth + 1)?)),
            tag => Err(format!("tag MatchArmBody bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_select_source(&mut self, depth: usize) -> Result<SelectSource, String> {
        match self.read_u8()? {
            0 => Ok(SelectSource::ChanRecv(Box::new(self.read_expr(depth + 1)?))),
            1 => Ok(SelectSource::ReadLine(Box::new(self.read_expr(depth + 1)?))),
            2 => Ok(SelectSource::ChildStderr(Box::new(self.read_expr(depth + 1)?))),
            3 => Ok(SelectSource::Timeout(Box::new(self.read_expr(depth + 1)?))),
            4 => Ok(SelectSource::Default(self.read_span()?)),
            5 => Ok(SelectSource::UnixAccept(Box::new(self.read_expr(depth + 1)?))),
            tag => Err(format!("tag SelectSource bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_match_pattern(&mut self) -> Result<MatchPattern, String> {
        match self.read_u8()? {
            0 => Ok(MatchPattern::Wildcard(self.read_span()?)),
            1 => Ok(MatchPattern::IntLit(self.read_i64()?, self.read_span()?)),
            2 => Ok(MatchPattern::BoolLit(self.read_bool()?, self.read_span()?)),
            3 => Ok(MatchPattern::StrLit(self.read_str()?, self.read_span()?)),
            4 => {
                let enum_name = if self.read_bool()? {
                    Some((self.read_str()?, self.read_span()?))
                } else {
                    None
                };
                let variant = self.read_str()?;
                let variant_span = self.read_span()?;
                let count = self.read_count()?;
                let mut bindings = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    bindings.push((self.read_str()?, self.read_span()?));
                }
                let span = self.read_span()?;
                Ok(MatchPattern::Variant {
                    enum_name,
                    variant,
                    variant_span,
                    bindings,
                    span,
                })
            }
            tag => Err(format!("tag MatchPattern bundle V2 tidak valid: {}", tag)),
        }
    }

    fn read_item(&mut self) -> Result<Item, String> {
        match self.read_u8()? {
            0 => Ok(Item::Import(ImportDecl {
                path: self.read_str()?,
                span: self.read_span()?,
            })),
            1 => {
                let name = self.read_str()?;
                let name_span = self.read_span()?;
                let count = self.read_count()?;
                let mut fields = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    fields.push(SchemaField {
                        name: self.read_str()?,
                        name_span: self.read_span()?,
                        ty: self.read_type_ann(1)?,
                        span: self.read_span()?,
                    });
                }
                let span = self.read_span()?;
                Ok(Item::Schema(SchemaDecl {
                    name,
                    name_span,
                    type_params: Vec::new(),
                    fields,
                    span,
                }))
            }
            2 => {
                let name = self.read_str()?;
                let name_span = self.read_span()?;
                let pcount = self.read_count()?;
                let mut params = Vec::with_capacity(pcount.min(1024));
                for _ in 0..pcount {
                    params.push(self.read_param(0)?);
                }
                let return_type = if self.read_bool()? {
                    Some(self.read_type_ann(1)?)
                } else {
                    None
                };
                let body = self.read_block(1)?;
                let span = self.read_span()?;
                Ok(Item::Fn(FnDecl {
                    name,
                    name_span,
                    type_params: Vec::new(),
                    params,
                    return_type,
                    body,
                    span,
                }))
            }
            3 => {
                let name = self.read_str()?;
                let name_span = self.read_span()?;
                let pcount = self.read_count()?;
                let mut params = Vec::with_capacity(pcount.min(1024));
                for _ in 0..pcount {
                    params.push(self.read_param(0)?);
                }
                let return_type = if self.read_bool()? {
                    Some(self.read_type_ann(1)?)
                } else {
                    None
                };
                let span = self.read_span()?;
                Ok(Item::ExternFn(ExternFnDecl {
                    name,
                    name_span,
                    params,
                    return_type,
                    span,
                }))
            }
            4 => Ok(Item::Test(TestDecl {
                name: self.read_str()?,
                name_span: self.read_span()?,
                body: self.read_block(1)?,
                span: self.read_span()?,
            })),
            5 => {
                let name = self.read_str()?;
                let name_span = self.read_span()?;
                let vcount = self.read_count()?;
                let mut variants = Vec::with_capacity(vcount.min(1024));
                for _ in 0..vcount {
                    let vname = self.read_str()?;
                    let vspan = self.read_span()?;
                    let fcount = self.read_count()?;
                    let mut fields = Vec::with_capacity(fcount.min(1024));
                    for _ in 0..fcount {
                        fields.push(self.read_type_ann(1)?);
                    }
                    let span = self.read_span()?;
                    variants.push(EnumVariant {
                        name: vname,
                        name_span: vspan,
                        fields,
                        span,
                    });
                }
                let span = self.read_span()?;
                Ok(Item::Enum(EnumDecl {
                    name,
                    name_span,
                    variants,
                    span,
                }))
            }
            6 => {
                let target = self.read_str()?;
                let target_span = self.read_span()?;
                let mcount = self.read_count()?;
                let mut methods = Vec::with_capacity(mcount.min(1024));
                for _ in 0..mcount {
                    let self_kind = match self.read_u8()? {
                        0 => SelfKind::None,
                        1 => SelfKind::Value,
                        2 => SelfKind::MutValue,
                        other => return Err(format!("tag SelfKind bundle V2 tidak valid: {}", other)),
                    };
                    let name = self.read_str()?;
                    let name_span = self.read_span()?;
                    let pcount = self.read_count()?;
                    let mut params = Vec::with_capacity(pcount.min(1024));
                    for _ in 0..pcount {
                        params.push(self.read_param(0)?);
                    }
                    let return_type = if self.read_bool()? {
                        Some(self.read_type_ann(1)?)
                    } else {
                        None
                    };
                    let body = self.read_block(1)?;
                    let mspan = self.read_span()?;
                    methods.push(ImplMethod {
                        self_kind,
                        func: FnDecl {
                            name,
                            name_span,
                            type_params: Vec::new(),
                            params,
                            return_type,
                            body,
                            span: mspan,
                        },
                    });
                }
                let span = self.read_span()?;
                Ok(Item::Impl(ImplDecl {
                    trait_name: None,
                    trait_span: None,
                    type_params: Vec::new(),
                    target,
                    target_span,
                    target_type_args: Vec::new(),
                    methods,
                    span,
                }))
            }
            7 => Ok(Item::Trait(crate::ast::TraitDecl {
                name: self.read_str()?,
                name_span: self.read_span()?,
                methods: Vec::new(),
                span: self.read_span()?,
            })),
            tag => Err(format!("tag Item bundle V2 tidak valid: {}", tag)),
        }
    }
}

pub(super) fn encode_v2_payload_with_hybrid(
    source_file: &SourceFile,
    checked: &CheckedProgram,
    hybrid: Option<&HybridNativeArtifact>,
) -> Result<Vec<u8>, String> {
    let mut enc = Encoder::new();
    enc.write_str(&source_file.name)?;
    enc.write_usize(source_file.segments.len());
    for seg in &source_file.segments {
        enc.write_str(&seg.file)?;
        enc.write_usize(seg.merged_start_line);
        enc.write_usize(seg.line_count);
    }

    let mut schema_names: Vec<&String> = checked.schemas.keys().collect();
    schema_names.sort();
    enc.write_usize(schema_names.len());
    for sname in schema_names {
        let def = &checked.schemas[sname];
        enc.write_str(&def.name)?;
        enc.write_usize(def.fields.len());
        for (fname, fty) in &def.fields {
            enc.write_str(fname)?;
            enc.write_type(fty)?;
        }
    }

    let mut enum_names: Vec<&String> = checked.enums.keys().collect();
    enum_names.sort();
    enc.write_usize(enum_names.len());
    for ename in enum_names {
        let def = &checked.enums[ename];
        enc.write_str(&def.name)?;
        enc.write_usize(def.variants.len());
        for (vname, ftys) in &def.variants {
            enc.write_str(vname)?;
            enc.write_usize(ftys.len());
            for ft in ftys {
                enc.write_type(ft)?;
            }
        }
    }

    let mut fn_names: Vec<&String> = checked.functions.keys().collect();
    fn_names.sort();
    enc.write_usize(fn_names.len());
    for fname in fn_names {
        let sig = &checked.functions[fname];
        enc.write_str(&sig.name)?;
        enc.write_usize(sig.params.len());
        for (pname, pty) in &sig.params {
            enc.write_str(pname)?;
            enc.write_type(pty)?;
        }
        enc.write_type(&sig.return_type)?;
        enc.write_bool(sig.is_extern);
    }

    let mut type_arg_keys: Vec<(usize, usize)> =
        checked.resolved_type_args.keys().copied().collect();
    type_arg_keys.sort();
    enc.write_usize(type_arg_keys.len());
    for key in type_arg_keys {
        enc.write_usize(key.0);
        enc.write_usize(key.1);
        enc.write_type(&checked.resolved_type_args[&key])?;
    }

    enc.write_usize(checked.program.items.len());
    for item in &checked.program.items {
        enc.write_item(item)?;
    }

    if let Some(hyb) = hybrid {
        if hyb.worker_bytes.len() > MAX_HYBRID_WORKER_BYTES {
            return Err("ukuran binary worker hybrid melebihi batas 32 MiB".to_string());
        }
        enc.write_usize(hyb.exports.len());
        for exp in &hyb.exports {
            enc.write_varint(exp.id as u64);
            enc.write_str(&exp.name)?;
            enc.write_usize(exp.params.len());
            for p in &exp.params {
                enc.write_u8(p.to_tag());
            }
            enc.write_u8(exp.ret.to_tag());
        }
        enc.write_usize(hyb.worker_bytes.len());
        enc.body.extend_from_slice(&hyb.worker_bytes);
    }

    let mut unmasked = Vec::with_capacity(enc.strings.len() * 16 + enc.body.len() + 16);
    write_varint_to(&mut unmasked, enc.strings.len() as u64);
    for s in &enc.strings {
        write_varint_to(&mut unmasked, s.len() as u64);
        unmasked.extend_from_slice(s.as_bytes());
    }
    unmasked.extend_from_slice(&enc.body);

    let checksum = fnv1a_64(&unmasked);
    xor_mask_in_place(&mut unmasked, checksum ^ V2_MASK_SEED);

    let format_ver = if hybrid.is_some() {
        V2_HYBRID_FORMAT_VERSION
    } else {
        V2_FORMAT_VERSION
    };
    let mut out = Vec::with_capacity(V2_HEADER_LEN + unmasked.len());
    out.extend_from_slice(&format_ver.to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&unmasked);
    Ok(out)
}

pub(super) fn decode_v2_payload(bytes: &[u8]) -> Result<V2CheckedBundle, String> {
    if bytes.len() < V2_HEADER_LEN {
        return Err("header payload bundle V2 terpotong".to_string());
    }
    let ver_arr: [u8; 4] = bytes[0..4]
        .try_into()
        .map_err(|_| "header versi bundle V2 tidak valid".to_string())?;
    let version = u32::from_le_bytes(ver_arr);
    if version != V2_FORMAT_VERSION && version != V2_HYBRID_FORMAT_VERSION {
        return Err(format!("versi format bundle V2 tidak didukung: {}", version));
    }

    let sum_arr: [u8; 8] = bytes[4..12]
        .try_into()
        .map_err(|_| "header checksum bundle V2 tidak valid".to_string())?;
    let checksum = u64::from_le_bytes(sum_arr);

    let mut unmasked = bytes[V2_HEADER_LEN..].to_vec();
    xor_mask_in_place(&mut unmasked, checksum ^ V2_MASK_SEED);
    if fnv1a_64(&unmasked) != checksum {
        return Err("checksum bundle V2 tidak cocok (payload rusak)".to_string());
    }

    let mut dec = Decoder::new(&unmasked);
    dec.read_string_table()?;

    let filename = dec.read_str()?;
    let seg_count = dec.read_count()?;
    let mut segments = Vec::with_capacity(seg_count.min(1024));
    for _ in 0..seg_count {
        segments.push(SourceSegment {
            file: dec.read_str()?,
            merged_start_line: dec.read_usize()?,
            line_count: dec.read_usize()?,
        });
    }

    let schema_count = dec.read_count()?;
    let mut schemas = HashMap::with_capacity(schema_count.min(1024));
    for _ in 0..schema_count {
        let name = dec.read_str()?;
        let field_count = dec.read_count()?;
        let mut fields = Vec::with_capacity(field_count.min(1024));
        let mut field_map = HashMap::with_capacity(field_count.min(1024));
        for _ in 0..field_count {
            let fname = dec.read_str()?;
            let fty = dec.read_type(0)?;
            field_map.insert(fname.clone(), fty.clone());
            fields.push((fname, fty));
        }
        schemas.insert(
            name.clone(),
            SchemaDef {
                name,
                fields,
                field_map,
            },
        );
    }

    let enum_count = dec.read_count()?;
    let mut enums = HashMap::with_capacity(enum_count.min(1024));
    for _ in 0..enum_count {
        let name = dec.read_str()?;
        let var_count = dec.read_count()?;
        let mut variants = Vec::with_capacity(var_count.min(1024));
        let mut variant_map = HashMap::with_capacity(var_count.min(1024));
        for _ in 0..var_count {
            let vname = dec.read_str()?;
            let fcount = dec.read_count()?;
            let mut ftys = Vec::with_capacity(fcount.min(64));
            for _ in 0..fcount {
                ftys.push(dec.read_type(0)?);
            }
            variant_map.insert(vname.clone(), ftys.clone());
            variants.push((vname, ftys));
        }
        enums.insert(
            name.clone(),
            EnumDef {
                name,
                variants,
                variant_map,
            },
        );
    }

    let fn_count = dec.read_count()?;
    let mut functions = HashMap::with_capacity(fn_count.min(1024));
    for _ in 0..fn_count {
        let name = dec.read_str()?;
        let pcount = dec.read_count()?;
        let mut params = Vec::with_capacity(pcount.min(1024));
        for _ in 0..pcount {
            params.push((dec.read_str()?, dec.read_type(0)?));
        }
        let return_type = dec.read_type(0)?;
        let is_extern = dec.read_bool()?;
        functions.insert(
            name.clone(),
            FnSig {
                name,
                params,
                return_type,
                is_extern,
            },
        );
    }

    let ta_count = dec.read_count()?;
    let mut resolved_type_args = HashMap::with_capacity(ta_count.min(1024));
    for _ in 0..ta_count {
        let start = dec.read_usize()?;
        let end = dec.read_usize()?;
        let ty = dec.read_type(0)?;
        resolved_type_args.insert((start, end), ty);
    }

    let item_count = dec.read_count()?;
    let mut items = Vec::with_capacity(item_count.min(1024));
    for _ in 0..item_count {
        items.push(dec.read_item()?);
    }

    let hybrid = if version == V2_HYBRID_FORMAT_VERSION {
        let exp_count = dec.read_count()?;
        let mut exports = Vec::with_capacity(exp_count.min(256));
        for _ in 0..exp_count {
            let id_u64 = dec.read_varint()?;
            let id = u32::try_from(id_u64)
                .map_err(|_| "id fungsi hybrid melebihi batas u32".to_string())?;
            let name = dec.read_str()?;
            let pcount = dec.read_count()?;
            let mut params = Vec::with_capacity(pcount.min(64));
            for _ in 0..pcount {
                params.push(HybridValKind::from_tag(dec.read_u8()?)?);
            }
            let ret = HybridValKind::from_tag(dec.read_u8()?)?;
            exports.push(HybridExportDesc {
                id,
                name,
                params,
                ret,
            });
        }
        let wlen = dec.read_usize()?;
        if wlen > MAX_HYBRID_WORKER_BYTES || wlen > dec.remaining() {
            return Err(format!("ukuran worker hybrid V3 tidak valid: {}", wlen));
        }
        let end = dec
            .pos
            .checked_add(wlen)
            .ok_or_else(|| "offset worker hybrid overflow".to_string())?;
        let worker_bytes = dec
            .data
            .get(dec.pos..end)
            .ok_or_else(|| "data worker hybrid terpotong".to_string())?
            .to_vec();
        dec.pos = end;
        Some(HybridNativeArtifact {
            worker_bytes,
            exports,
        })
    } else {
        None
    };

    if dec.pos != unmasked.len() {
        return Err("data berlebih di akhir payload bundle V2".to_string());
    }

    let mut method_receivers = HashMap::new();
    for item in &items {
        if let Item::Impl(imp) = item {
            for m in &imp.methods {
                method_receivers.insert(impl_method_key(&imp.target, &m.func.name), m.self_kind);
            }
        }
    }

    Ok(V2CheckedBundle {
        filename,
        segments,
        checked: CheckedProgram {
            program: Program { items },
            schemas,
            enums,
            functions,
            method_receivers,
            resolved_type_args,
            ident_types: HashMap::new(),
            ident_defs: HashMap::new(),
        },
        hybrid,
    })
}
