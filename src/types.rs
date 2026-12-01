// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fmt;

use crate::diagnostic::codes;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Dim {
    Lit(usize),
    Sym(String),
    Runtime(String),
}

impl fmt::Display for Dim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Dim::Lit(n) => write!(f, "{}", n),
            Dim::Sym(s) => write!(f, "{}", s),
            Dim::Runtime(s) => write!(f, "?{}", s),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    I64,
    F32,
    Bool,
    Str,
    Void,
    Error,
    Request,
    Response,
    ProcResult,
    List(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Task(Box<Type>),
    Schema(String),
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
            Type::Bool => write!(f, "bool"),
            Type::Str => write!(f, "str"),
            Type::Void => write!(f, "void"),
            Type::Error => write!(f, "error"),
            Type::Request => write!(f, "Request"),
            Type::Response => write!(f, "Response"),
            Type::ProcResult => write!(f, "ProcResult"),
            Type::List(inner) => write!(f, "list[{}]", inner),
            Type::Map(k, v) => write!(f, "map[{}, {}]", k, v),
            Type::Task(inner) => write!(f, "Task[{}]", inner),
            Type::Schema(name) => write!(f, "{}", name),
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
    match (k1, k2) {
        (Dim::Lit(a), Dim::Lit(b)) => Err(ShapeError {
            code: codes::E0301_MATMUL_SHAPE,
            message: format!(
                "dimensi dalam perkalian matriks tidak cocok: {} @ {} ({} != {})",
                l_str, r_str, a, b
            ),
            help: Some(format!(
                "pastikan jumlah kolom kiri ({}) sama dengan jumlah baris kanan ({})",
                a, b
            )),
        }),
        (Dim::Sym(a), Dim::Sym(b)) => Err(ShapeError {
            code: codes::E0303_SYMBOLIC_DIM_CONFLICT,
            message: format!(
                "dimensi simbolik dalam perkalian matriks tidak terbukti sama: {} @ {} ('{}' vs '{}')",
                l_str, r_str, a, b
            ),
            help: Some(format!(
                "pakai nama dim yang sama di signature (misal sama-sama '{}')",
                a
            )),
        }),
        (Dim::Runtime(a), Dim::Runtime(b)) => Err(ShapeError {
            code: codes::E0303_SYMBOLIC_DIM_CONFLICT,
            message: format!(
                "dimensi runtime dalam perkalian matriks tidak terbukti sama: {} @ {} ('?{}' vs '?{}')",
                l_str, r_str, a, b
            ),
            help: Some(format!(
                "pakai nama dim runtime '?{}' yang sama jika ukurannya memang harus identik",
                a
            )),
        }),
        _ => Err(ShapeError {
            code: codes::E0301_MATMUL_SHAPE,
            message: format!(
                "dimensi dalam perkalian matriks tidak cocok: {} @ {} ('{}' != '{}')",
                l_str, r_str, k1, k2
            ),
            help: Some(format!(
                "samakan dimensi dalam perkalian matriks ('{}' dan '{}')",
                k1, k2
            )),
        }),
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
        } else if let (Dim::Sym(sa), Dim::Sym(sb)) = (a, b) {
            return Err(ShapeError {
                code: codes::E0303_SYMBOLIC_DIM_CONFLICT,
                message: format!(
                    "dimensi broadcasting tidak terbukti sama: {} dan {} ('{}' vs '{}')",
                    l_str, r_str, sa, sb
                ),
                help: Some(format!(
                    "pakai nama dim yang sama ('{}') atau pastikan salah satunya bernilai literal 1",
                    sa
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
        assert!(sym_err.help.unwrap().contains("pakai nama dim yang sama"));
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
}
