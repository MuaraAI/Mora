// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::ast::DimOp;
use crate::diagnostic::codes;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Dim {
    Lit(usize),
    Sym(String),
    Runtime(String),
    BinOp {
        op: DimOp,
        lhs: Box<Dim>,
        rhs: Box<Dim>,
    },
}

impl Dim {
    pub fn bin_op(op: DimOp, lhs: Dim, rhs: Dim) -> Self {
        Dim::BinOp {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        }
        .simplify()
    }

    pub fn has_sym(&self) -> bool {
        match self {
            Dim::Sym(_) => true,
            Dim::Lit(_) | Dim::Runtime(_) => false,
            Dim::BinOp { lhs, rhs, .. } => lhs.has_sym() || rhs.has_sym(),
        }
    }

    pub fn has_runtime(&self) -> bool {
        match self {
            Dim::Runtime(_) => true,
            Dim::Lit(_) | Dim::Sym(_) => false,
            Dim::BinOp { lhs, rhs, .. } => lhs.has_runtime() || rhs.has_runtime(),
        }
    }

    pub fn is_symbolic(&self) -> bool {
        self.has_sym() || self.has_runtime()
    }

    pub fn collect_syms(&self, out: &mut HashSet<String>) {
        match self {
            Dim::Sym(s) => {
                out.insert(s.clone());
            }
            Dim::Lit(_) | Dim::Runtime(_) => {}
            Dim::BinOp { lhs, rhs, .. } => {
                lhs.collect_syms(out);
                rhs.collect_syms(out);
            }
        }
    }

    pub fn substitute(&self, sym_bindings: &HashMap<String, Dim>) -> Dim {
        match self {
            Dim::Lit(n) => Dim::Lit(*n),
            Dim::Sym(s) => sym_bindings.get(s).cloned().unwrap_or_else(|| Dim::Sym(s.clone())),
            Dim::Runtime(s) => Dim::Runtime(s.clone()),
            Dim::BinOp { op, lhs, rhs } => {
                let l = lhs.substitute(sym_bindings);
                let r = rhs.substitute(sym_bindings);
                Dim::bin_op(*op, l, r)
            }
        }
    }

    pub fn solve_linear_eq(&self, target: usize) -> Option<(String, usize)> {
        match self {
            Dim::Sym(s) => Some((s.clone(), target)),
            Dim::BinOp { op, lhs, rhs } => match op {
                DimOp::Mul => {
                    if let Dim::Lit(k) = rhs.as_ref() {
                        (*k > 0 && target.is_multiple_of(*k))
                            .then(|| lhs.solve_linear_eq(target / *k))
                            .flatten()
                    } else if let Dim::Lit(k) = lhs.as_ref() {
                        (*k > 0 && target.is_multiple_of(*k))
                            .then(|| rhs.solve_linear_eq(target / *k))
                            .flatten()
                    } else {
                        None
                    }
                }
                DimOp::Add => {
                    if let Dim::Lit(k) = rhs.as_ref() {
                        target
                            .checked_sub(*k)
                            .and_then(|t| lhs.solve_linear_eq(t))
                    } else if let Dim::Lit(k) = lhs.as_ref() {
                        target
                            .checked_sub(*k)
                            .and_then(|t| rhs.solve_linear_eq(t))
                    } else {
                        None
                    }
                }
                DimOp::Sub => {
                    if let Dim::Lit(k) = rhs.as_ref() {
                        target
                            .checked_add(*k)
                            .and_then(|t| lhs.solve_linear_eq(t))
                    } else if let Dim::Lit(k) = lhs.as_ref() {
                        k.checked_sub(target)
                            .and_then(|t| rhs.solve_linear_eq(t))
                    } else {
                        None
                    }
                }
                DimOp::Div => {
                    if let Dim::Lit(k) = rhs.as_ref() {
                        (*k > 0)
                            .then(|| {
                                target
                                    .checked_mul(*k)
                                    .and_then(|t| lhs.solve_linear_eq(t))
                            })
                            .flatten()
                    } else {
                        None
                    }
                }
            },
            Dim::Lit(_) | Dim::Runtime(_) => None,
        }
    }

    pub fn eval(
        &self,
        sig_dims: &HashMap<String, usize>,
        runtime_dims: &HashMap<String, usize>,
    ) -> Result<Option<usize>, String> {
        match self {
            Dim::Lit(n) => Ok(Some(*n)),
            Dim::Sym(s) => Ok(sig_dims.get(s).copied()),
            Dim::Runtime(s) => Ok(runtime_dims.get(s).copied()),
            Dim::BinOp { op, lhs, rhs } => {
                let Some(lv) = lhs.eval(sig_dims, runtime_dims)? else {
                    return Ok(None);
                };
                let Some(rv) = rhs.eval(sig_dims, runtime_dims)? else {
                    return Ok(None);
                };
                match op {
                    DimOp::Add => lv
                        .checked_add(rv)
                        .map(Some)
                        .ok_or_else(|| format!("overflow pada dimensi '{} + {}'", lv, rv)),
                    DimOp::Sub => lv
                        .checked_sub(rv)
                        .map(Some)
                        .ok_or_else(|| format!("dimensi negatif pada '{} - {}'", lv, rv)),
                    DimOp::Mul => lv
                        .checked_mul(rv)
                        .map(Some)
                        .ok_or_else(|| format!("overflow pada dimensi '{} * {}'", lv, rv)),
                    DimOp::Div => {
                        if rv == 0 {
                            Err("pembagian dimensi dengan 0 tidak diizinkan".to_string())
                        } else if !lv.is_multiple_of(rv) {
                            Err(format!("pembagian dimensi tidak bulat: {} / {}", lv, rv))
                        } else {
                            Ok(Some(lv / rv))
                        }
                    }
                }
            }
        }
    }

    pub fn simplify(self) -> Dim {
        match self {
            Dim::Lit(_) | Dim::Sym(_) | Dim::Runtime(_) => self,
            Dim::BinOp { op, lhs, rhs } => {
                let l = lhs.simplify();
                let r = rhs.simplify();
                match op {
                    DimOp::Add => simplify_add(l, r),
                    DimOp::Sub => simplify_sub(l, r),
                    DimOp::Mul => simplify_mul(l, r),
                    DimOp::Div => simplify_div(l, r),
                }
            }
        }
    }

    fn precedence(&self) -> u8 {
        match self {
            Dim::Lit(_) | Dim::Sym(_) | Dim::Runtime(_) => 3,
            Dim::BinOp { op, .. } => match op {
                DimOp::Add | DimOp::Sub => 1,
                DimOp::Mul | DimOp::Div => 2,
            },
        }
    }

    fn canonical_key(&self) -> String {
        self.to_string()
    }
}

fn flatten_add(dim: Dim, terms: &mut Vec<Dim>, lit_sum: &mut usize) {
    match dim {
        Dim::Lit(n) => {
            if let Some(sum) = lit_sum.checked_add(n) {
                *lit_sum = sum;
            } else {
                terms.push(Dim::Lit(n));
            }
        }
        Dim::BinOp {
            op: DimOp::Add,
            lhs,
            rhs,
        } => {
            flatten_add(*lhs, terms, lit_sum);
            flatten_add(*rhs, terms, lit_sum);
        }
        other => terms.push(other),
    }
}

fn flatten_mul(dim: Dim, factors: &mut Vec<Dim>, lit_prod: &mut usize) {
    match dim {
        Dim::Lit(n) => {
            if let Some(prod) = lit_prod.checked_mul(n) {
                *lit_prod = prod;
            } else {
                factors.push(Dim::Lit(n));
            }
        }
        Dim::BinOp {
            op: DimOp::Mul,
            lhs,
            rhs,
        } => {
            flatten_mul(*lhs, factors, lit_prod);
            flatten_mul(*rhs, factors, lit_prod);
        }
        other => factors.push(other),
    }
}

fn rebuild_mul(mut factors: Vec<Dim>, lit_prod: usize) -> Dim {
    if lit_prod == 0 {
        return Dim::Lit(0);
    }
    factors.sort_by_key(Dim::canonical_key);
    if lit_prod != 1 {
        factors.push(Dim::Lit(lit_prod));
    }
    let mut iter = factors.into_iter();
    let Some(first) = iter.next() else {
        return Dim::Lit(1);
    };
    iter.fold(first, |acc, f| Dim::BinOp {
        op: DimOp::Mul,
        lhs: Box::new(acc),
        rhs: Box::new(f),
    })
}

fn split_mul_coeff(dim: Dim) -> (Dim, usize) {
    let mut factors = Vec::new();
    let mut lit_prod = 1usize;
    flatten_mul(dim, &mut factors, &mut lit_prod);
    if factors.is_empty() {
        return (Dim::Lit(1), lit_prod);
    }
    let base = rebuild_mul(factors, 1);
    (base, lit_prod)
}

fn simplify_add(lhs: Dim, rhs: Dim) -> Dim {
    if let Dim::BinOp {
        op: DimOp::Sub,
        lhs: x,
        rhs: y,
    } = &lhs
    {
        if **y == rhs {
            return *x.clone();
        }
    }
    if let Dim::BinOp {
        op: DimOp::Sub,
        lhs: x,
        rhs: y,
    } = &rhs
    {
        if **y == lhs {
            return *x.clone();
        }
    }

    let mut raw_terms = Vec::new();
    let mut lit_sum = 0usize;
    flatten_add(lhs, &mut raw_terms, &mut lit_sum);
    flatten_add(rhs, &mut raw_terms, &mut lit_sum);

    let mut grouped: Vec<(Dim, usize)> = Vec::new();
    for term in raw_terms {
        let (base, coeff) = split_mul_coeff(term);
        if coeff == 0 {
            continue;
        }
        if let Some((_, existing_coeff)) = grouped.iter_mut().find(|(b, _)| *b == base) {
            if let Some(combined) = existing_coeff.checked_add(coeff) {
                *existing_coeff = combined;
                continue;
            }
        }
        grouped.push((base, coeff));
    }

    grouped.sort_by_key(|(a, _)| a.canonical_key());

    let mut final_terms: Vec<Dim> = Vec::with_capacity(grouped.len() + 1);
    for (base, coeff) in grouped {
        if coeff == 1 {
            final_terms.push(base);
        } else {
            final_terms.push(simplify_mul(base, Dim::Lit(coeff)));
        }
    }
    if lit_sum > 0 {
        final_terms.push(Dim::Lit(lit_sum));
    }

    let mut iter = final_terms.into_iter();
    let Some(first) = iter.next() else {
        return Dim::Lit(0);
    };
    iter.fold(first, |acc, t| Dim::BinOp {
        op: DimOp::Add,
        lhs: Box::new(acc),
        rhs: Box::new(t),
    })
}

fn simplify_sub(lhs: Dim, rhs: Dim) -> Dim {
    if rhs == Dim::Lit(0) {
        return lhs;
    }
    if lhs == rhs {
        return Dim::Lit(0);
    }
    if let (Dim::Lit(a), Dim::Lit(b)) = (&lhs, &rhs) {
        if a >= b {
            return Dim::Lit(a - b);
        }
    }

    let mut terms = Vec::new();
    let mut lit_sum = 0usize;
    flatten_add(lhs.clone(), &mut terms, &mut lit_sum);

    if let Dim::Lit(b) = rhs {
        if lit_sum >= b {
            lit_sum -= b;
            let mut out_terms = terms;
            if lit_sum > 0 {
                out_terms.push(Dim::Lit(lit_sum));
            }
            let mut iter = out_terms.into_iter();
            return match iter.next() {
                None => Dim::Lit(0),
                Some(first) => iter.fold(first, |acc, t| Dim::BinOp {
                    op: DimOp::Add,
                    lhs: Box::new(acc),
                    rhs: Box::new(t),
                }),
            };
        }
    } else if let Some(pos) = terms.iter().position(|t| *t == rhs) {
        terms.remove(pos);
        if lit_sum > 0 {
            terms.push(Dim::Lit(lit_sum));
        }
        let mut iter = terms.into_iter();
        return match iter.next() {
            None => Dim::Lit(0),
            Some(first) => iter.fold(first, |acc, t| Dim::BinOp {
                op: DimOp::Add,
                lhs: Box::new(acc),
                rhs: Box::new(t),
            }),
        };
    }

    Dim::BinOp {
        op: DimOp::Sub,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn simplify_mul(lhs: Dim, rhs: Dim) -> Dim {
    let mut factors = Vec::new();
    let mut lit_prod = 1usize;
    flatten_mul(lhs, &mut factors, &mut lit_prod);
    flatten_mul(rhs, &mut factors, &mut lit_prod);
    rebuild_mul(factors, lit_prod)
}

fn simplify_div(lhs: Dim, rhs: Dim) -> Dim {
    if rhs == Dim::Lit(1) {
        return lhs;
    }
    if rhs != Dim::Lit(0) && lhs == rhs {
        return Dim::Lit(1);
    }
    if let (Dim::Lit(a), Dim::Lit(b)) = (&lhs, &rhs) {
        if *b > 0 && a.is_multiple_of(*b) {
            return Dim::Lit(a / b);
        }
    }

    let mut factors = Vec::new();
    let mut lit_prod = 1usize;
    flatten_mul(lhs.clone(), &mut factors, &mut lit_prod);
    if !factors.is_empty() || lit_prod != 1 {
        if let Dim::Lit(k) = rhs {
            if k > 0 && lit_prod.is_multiple_of(k) {
                return rebuild_mul(factors, lit_prod / k);
            }
        } else if let Some(pos) = factors.iter().position(|f| *f == rhs) {
            factors.remove(pos);
            return rebuild_mul(factors, lit_prod);
        }
    }

    Dim::BinOp {
        op: DimOp::Div,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

impl fmt::Display for Dim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Dim::Lit(n) => write!(f, "{}", n),
            Dim::Sym(s) => write!(f, "{}", s),
            Dim::Runtime(s) => write!(f, "?{}", s),
            Dim::BinOp { op, lhs, rhs } => {
                let my_prec = self.precedence();
                let l_parens = lhs.precedence() < my_prec;
                let r_parens = rhs.precedence() < my_prec
                    || (matches!(op, DimOp::Sub | DimOp::Div) && rhs.precedence() == my_prec);
                let op_str = match op {
                    DimOp::Add => "+",
                    DimOp::Sub => "-",
                    DimOp::Mul => "*",
                    DimOp::Div => "/",
                };
                if l_parens {
                    write!(f, "({})", lhs)?;
                } else {
                    write!(f, "{}", lhs)?;
                }
                write!(f, " {} ", op_str)?;
                if r_parens {
                    write!(f, "({})", rhs)
                } else {
                    write!(f, "{}", rhs)
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    I64,
    F32,
    F64,
    Bool,
    Str,
    Bytes,
    Void,
    Error,
    Request,
    Response,
    ProcResult,
    ChildProc,
    UnixListener,
    UnixStream,
    TcpListener,
    TcpStream,
    UdpSocket,
    WsListener,
    WsConn,
    Ptr,
    List(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    Task(Box<Type>),
    Chan(Box<Type>),
    Mutex(Box<Type>),
    RwLock(Box<Type>),
    AtomicI64,
    AtomicBool,
    AtomicF64,
    Calibrated(Box<Type>),
    Schema(String),
    Enum(String),
    Fn(Vec<Type>, Box<Type>),
    Tensor(Vec<Dim>),
    UncheckedTensor { rank: Option<usize>, source: String },
}

impl Type {
    pub fn is_tensor(&self) -> bool {
        matches!(self, Type::Tensor(_))
    }

    pub fn is_unchecked_tensor(&self) -> bool {
        matches!(self, Type::UncheckedTensor { .. })
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::I64 => write!(f, "i64"),
            Type::F32 => write!(f, "f32"),
            Type::F64 => write!(f, "f64"),
            Type::Bool => write!(f, "bool"),
            Type::Str => write!(f, "str"),
            Type::Bytes => write!(f, "Bytes"),
            Type::Void => write!(f, "void"),
            Type::Error => write!(f, "error"),
            Type::Request => write!(f, "Request"),
            Type::Response => write!(f, "Response"),
            Type::ProcResult => write!(f, "ProcResult"),
            Type::ChildProc => write!(f, "ChildProc"),
            Type::UnixListener => write!(f, "UnixListener"),
            Type::UnixStream => write!(f, "UnixStream"),
            Type::TcpListener => write!(f, "TcpListener"),
            Type::TcpStream => write!(f, "TcpStream"),
            Type::UdpSocket => write!(f, "UdpSocket"),
            Type::WsListener => write!(f, "WsListener"),
            Type::WsConn => write!(f, "WsConn"),
            Type::Ptr => write!(f, "Ptr"),
            Type::List(inner) => write!(f, "list[{}]", inner),
            Type::Map(k, v) => write!(f, "map[{}, {}]", k, v),
            Type::Option(inner) => write!(f, "Option[{}]", inner),
            Type::Result(ok, err) => write!(f, "Result[{}, {}]", ok, err),
            Type::Task(inner) => write!(f, "Task[{}]", inner),
            Type::Chan(inner) => write!(f, "chan[{}]", inner),
            Type::Mutex(inner) => write!(f, "Mutex[{}]", inner),
            Type::RwLock(inner) => write!(f, "RwLock[{}]", inner),
            Type::AtomicI64 => write!(f, "AtomicI64"),
            Type::AtomicBool => write!(f, "AtomicBool"),
            Type::AtomicF64 => write!(f, "AtomicF64"),
            Type::Calibrated(inner) => write!(f, "Calibrated[{}]", inner),
            Type::Schema(name) | Type::Enum(name) => write!(f, "{}", name),
            Type::Fn(params, ret) => {
                let parts: Vec<String> = params.iter().map(|p| p.to_string()).collect();
                write!(f, "fn({}) -> {}", parts.join(", "), ret)
            }
            Type::Tensor(dims) => {
                let parts: Vec<String> = dims.iter().map(|d| d.to_string()).collect();
                write!(f, "f32[{}]", parts.join(", "))
            }
            Type::UncheckedTensor { rank, source } => match rank {
                Some(r) => write!(f, "<unchecked tensor rank {} from {}>", r, source),
                None => write!(f, "<unchecked tensor from {}>", source),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatmulResult {
    Tensor(Vec<Dim>),
    Scalar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeError {
    pub code: &'static str,
    pub message: String,
    pub help: Option<String>,
}

pub fn format_shape(dims: &[Dim]) -> String {
    let parts: Vec<String> = dims.iter().map(|d| d.to_string()).collect();
    format!("f32[{}]", parts.join(", "))
}

fn match_inner_dim(k1: &Dim, k2: &Dim, lhs: &[Dim], rhs: &[Dim]) -> Result<(), ShapeError> {
    if k1 == k2 {
        return Ok(());
    }
    let l_str = format_shape(lhs);
    let r_str = format_shape(rhs);
    if !k1.is_symbolic() && !k2.is_symbolic() {
        Err(ShapeError {
            code: codes::E0301_MATMUL_SHAPE,
            message: format!(
                "dimensi dalam perkalian matriks tidak cocok: {} @ {} ({} != {})",
                l_str, r_str, k1, k2
            ),
            help: Some(format!(
                "pastikan jumlah kolom kiri ({}) sama dengan jumlah baris kanan ({})",
                k1, k2
            )),
        })
    } else if k1.has_runtime() && k2.has_runtime() && !k1.has_sym() && !k2.has_sym() {
        Err(ShapeError {
            code: codes::E0303_SYMBOLIC_DIM_CONFLICT,
            message: format!(
                "dimensi runtime dalam perkalian matriks tidak terbukti sama: {} @ {} ('{}' vs '{}')",
                l_str, r_str, k1, k2
            ),
            help: Some(format!(
                "pakai ekspresi dimensi runtime yang sama jika ukurannya memang harus identik ('{}' vs '{}')",
                k1, k2
            )),
        })
    } else if matches!((k1, k2), (Dim::Sym(_), Dim::Sym(_))) {
        Err(ShapeError {
            code: codes::E0303_SYMBOLIC_DIM_CONFLICT,
            message: format!(
                "dimensi simbolik dalam perkalian matriks tidak terbukti sama: {} @ {} ('{}' vs '{}')",
                l_str, r_str, k1, k2
            ),
            help: Some(format!(
                "samakan dimensi simbolik: pakai nama dim yang sama di signature (misal sama-sama '{}')",
                k1
            )),
        })
    } else if k1.has_sym() || k2.has_sym() {
        Err(ShapeError {
            code: codes::E0303_SYMBOLIC_DIM_CONFLICT,
            message: format!(
                "dimensi simbolik dalam perkalian matriks tidak terbukti sama: {} @ {} ('{}' vs '{}')",
                l_str, r_str, k1, k2
            ),
            help: Some(format!(
                "samakan ekspresi dimensi simbolik di signature agar terbukti identik ('{}' vs '{}')",
                k1, k2
            )),
        })
    } else {
        Err(ShapeError {
            code: codes::E0301_MATMUL_SHAPE,
            message: format!(
                "dimensi dalam perkalian matriks tidak cocok: {} @ {} ('{}' != '{}')",
                l_str, r_str, k1, k2
            ),
            help: Some(format!(
                "samakan dimensi dalam perkalian matriks ('{}' dan '{}')",
                k1, k2
            )),
        })
    }
}

pub fn matmul_shape(lhs: &[Dim], rhs: &[Dim]) -> Result<MatmulResult, ShapeError> {
    match (lhs, rhs) {
        ([m, k1], [k2, n]) => {
            match_inner_dim(k1, k2, lhs, rhs)?;
            Ok(MatmulResult::Tensor(vec![m.clone(), n.clone()]))
        }
        ([m, k1], [k2]) => {
            match_inner_dim(k1, k2, lhs, rhs)?;
            Ok(MatmulResult::Tensor(vec![m.clone()]))
        }
        ([k1], [k2]) => {
            match_inner_dim(k1, k2, lhs, rhs)?;
            Ok(MatmulResult::Scalar)
        }
        ([k1], [k2, n]) => {
            match_inner_dim(k1, k2, lhs, rhs)?;
            Ok(MatmulResult::Tensor(vec![n.clone()]))
        }
        _ => Err(ShapeError {
            code: codes::E0301_MATMUL_SHAPE,
            message: format!(
                "perkalian matriks '@' pada MVP hanya mendukung tensor rank 1 dan 2, ditemukan {} @ {}",
                format_shape(lhs),
                format_shape(rhs)
            ),
            help: Some("gunakan tensor 1D atau 2D untuk operator '@' (misal [M, K] @ [K, N] atau [M, K] @ [K])".to_string()),
        }),
    }
}

pub fn broadcast_shape(lhs: &[Dim], rhs: &[Dim]) -> Result<Vec<Dim>, ShapeError> {
    let max_rank = lhs.len().max(rhs.len());
    let mut out = Vec::with_capacity(max_rank);
    let l_str = format_shape(lhs);
    let r_str = format_shape(rhs);

    for i in 0..max_rank {
        let l_idx = i.checked_sub(max_rank - lhs.len());
        let r_idx = i.checked_sub(max_rank - rhs.len());
        let a = l_idx.map(|idx| &lhs[idx]).unwrap_or(&Dim::Lit(1));
        let b = r_idx.map(|idx| &rhs[idx]).unwrap_or(&Dim::Lit(1));

        if a == b {
            out.push(a.clone());
        } else if matches!(a, Dim::Lit(1)) {
            out.push(b.clone());
        } else if matches!(b, Dim::Lit(1)) {
            out.push(a.clone());
        } else if a.has_sym() && b.has_sym() {
            return Err(ShapeError {
                code: codes::E0303_SYMBOLIC_DIM_CONFLICT,
                message: format!(
                    "dimensi broadcasting tidak terbukti sama: {} dan {} ('{}' vs '{}')",
                    l_str, r_str, a, b
                ),
                help: Some(format!(
                    "pakai ekspresi dim yang sama ('{}') atau pastikan salah satunya bernilai literal 1",
                    a
                )),
            });
        } else {
            return Err(ShapeError {
                code: codes::E0302_BROADCAST_SHAPE,
                message: format!(
                    "shape tensor tidak kompatibel untuk operasi elementwise/broadcasting: {} dan {} (axis ke-{}: '{}' vs '{}')",
                    l_str, r_str, i, a, b
                ),
                help: Some(
                    "dalam broadcasting dari kanan, tiap dimensi harus sama atau salah satunya bernilai 1"
                        .to_string(),
                ),
            });
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matmul_valid_cases() {
        assert_eq!(
            matmul_shape(
                &[Dim::Sym("Batch".into()), Dim::Lit(512)],
                &[Dim::Lit(512), Dim::Lit(256)]
            ),
            Ok(MatmulResult::Tensor(vec![
                Dim::Sym("Batch".into()),
                Dim::Lit(256)
            ]))
        );
        assert_eq!(
            matmul_shape(
                &[Dim::Sym("N".into()), Dim::Sym("D".into())],
                &[Dim::Sym("D".into())]
            ),
            Ok(MatmulResult::Tensor(vec![Dim::Sym("N".into())]))
        );
        assert_eq!(
            matmul_shape(&[Dim::Lit(128)], &[Dim::Lit(128)]),
            Ok(MatmulResult::Scalar)
        );
    }

    #[test]
    fn matmul_invalid_cases() {
        let err = matmul_shape(
            &[Dim::Lit(4), Dim::Lit(512)],
            &[Dim::Lit(256), Dim::Lit(128)],
        )
        .unwrap_err();
        assert_eq!(err.code, codes::E0301_MATMUL_SHAPE);

        let sym_err = matmul_shape(
            &[Dim::Sym("N".into()), Dim::Sym("A".into())],
            &[Dim::Sym("B".into()), Dim::Lit(64)],
        )
        .unwrap_err();
        assert_eq!(sym_err.code, codes::E0303_SYMBOLIC_DIM_CONFLICT);
        assert!(sym_err.help.unwrap().contains("samakan dimensi simbolik"));
    }

    #[test]
    fn broadcast_valid_and_invalid() {
        assert_eq!(
            broadcast_shape(&[Dim::Sym("Batch".into()), Dim::Lit(256)], &[Dim::Lit(256)]),
            Ok(vec![Dim::Sym("Batch".into()), Dim::Lit(256)])
        );
        assert_eq!(
            broadcast_shape(&[Dim::Lit(1), Dim::Lit(256)], &[Dim::Lit(4), Dim::Lit(1)]),
            Ok(vec![Dim::Lit(4), Dim::Lit(256)])
        );
        let err = broadcast_shape(&[Dim::Lit(4), Dim::Lit(256)], &[Dim::Lit(128)]).unwrap_err();
        assert_eq!(err.code, codes::E0302_BROADCAST_SHAPE);
    }

    #[test]
    fn dim_arithmetic_canonical_simplification_and_matmul() {
        let a = Dim::Sym("A".into());
        let b = Dim::Sym("B".into());
        let d = Dim::Sym("D".into());
        let h = Dim::Sym("H".into());
        let dh = Dim::Sym("Dh".into());

        // Commutative & associative normalization
        assert_eq!(
            Dim::bin_op(DimOp::Add, a.clone(), b.clone()),
            Dim::bin_op(DimOp::Add, b.clone(), a.clone())
        );
        assert_eq!(
            Dim::bin_op(DimOp::Mul, Dim::Lit(2), d.clone()),
            Dim::bin_op(DimOp::Mul, d.clone(), Dim::Lit(2))
        );
        assert_eq!(
            Dim::bin_op(DimOp::Add, d.clone(), d.clone()),
            Dim::bin_op(DimOp::Mul, d.clone(), Dim::Lit(2))
        );
        assert_eq!(
            Dim::bin_op(
                DimOp::Mul,
                Dim::bin_op(DimOp::Mul, d.clone(), Dim::Lit(2)),
                Dim::Lit(3),
            ),
            Dim::bin_op(DimOp::Mul, d.clone(), Dim::Lit(6))
        );

        // Cancellation
        assert_eq!(
            Dim::bin_op(
                DimOp::Div,
                Dim::bin_op(DimOp::Mul, h.clone(), dh.clone()),
                h.clone(),
            ),
            dh
        );
        assert_eq!(
            Dim::bin_op(
                DimOp::Sub,
                Dim::bin_op(DimOp::Add, a.clone(), b.clone()),
                b.clone(),
            ),
            a
        );
        assert_eq!(
            Dim::bin_op(
                DimOp::Add,
                Dim::bin_op(DimOp::Sub, a.clone(), b.clone()),
                b.clone(),
            ),
            a
        );

        // Matmul with arithmetic dims
        let d_mul_4 = Dim::bin_op(DimOp::Mul, d.clone(), Dim::Lit(4));
        let mul_4_d = Dim::bin_op(DimOp::Mul, Dim::Lit(4), d.clone());
        assert_eq!(
            matmul_shape(
                &[Dim::Sym("Batch".into()), d_mul_4],
                &[mul_4_d, d.clone()],
            ),
            Ok(MatmulResult::Tensor(vec![Dim::Sym("Batch".into()), d]))
        );
    }
}
