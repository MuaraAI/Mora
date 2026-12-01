// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ast::{Block, ElseBranch, Expr, ExprKind, Item, Program, Stmt};
use crate::diagnostic::{codes, Diagnostic, Severity};

const BUNDLE_MAGIC: &[u8; 16] = b"MORA_BUNDLE_V01!";
const TRAILER_LEN: usize = 8 + 16;
const MAX_BUNDLE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct BundlePayload {
    filename: String,
    source: String,
}

#[derive(Debug, Clone, Default)]
pub struct BundleOptions {
    pub runtime_bin: Option<PathBuf>,
    pub slim: bool,
}

/// Splits leading Mora bundle runtime flags (`--trace`, `--json`) from user program args.
pub fn split_bundled_runtime_args<I: IntoIterator<Item = String>>(args: I) -> (bool, bool, Vec<String>) {
    let mut iter = args.into_iter();
    let mut trace = false;
    let mut json = false;
    let mut program_args = Vec::new();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--trace" if !trace => trace = true,
            "--json" if !json => json = true,
            "--" => {
                program_args.extend(iter);
                break;
            }
            _ => {
                program_args.push(arg);
                program_args.extend(iter);
                break;
            }
        }
    }
    (trace, json, program_args)
}

#[derive(Debug)]
pub enum BuildError {
    Diagnostics(Vec<Diagnostic>),
    Io(String),
}

fn expr_uses_db(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Field { object, .. } => {
            matches!(&object.kind, ExprKind::Ident(ns) if ns == "db") || expr_uses_db(object)
        }
        ExprKind::Call { callee, args } => {
            expr_uses_db(callee) || args.iter().any(expr_uses_db)
        }
        ExprKind::Unary { expr, .. } | ExprKind::Spawn(expr) => expr_uses_db(expr),
        ExprKind::Binary { left, right, .. } => expr_uses_db(left) || expr_uses_db(right),
        ExprKind::Index { object, index } => expr_uses_db(object) || expr_uses_db(index),
        ExprKind::ListLit(items) => items.iter().any(expr_uses_db),
        ExprKind::MapLit(entries) => entries.iter().any(|(k, v)| expr_uses_db(k) || expr_uses_db(v)),
        ExprKind::StructLit { fields, .. } => fields.iter().any(|(_, _, v)| expr_uses_db(v)),
        _ => false,
    }
}

fn block_uses_db(block: &Block) -> bool {
    block.stmts.iter().any(stmt_uses_db)
}

fn stmt_uses_db(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Let { value, .. } => expr_uses_db(value),
        Stmt::Assign { target, value, .. } => {
            let t_used = match target {
                crate::ast::AssignTarget::Var { .. } => false,
                crate::ast::AssignTarget::Index { object, index, .. } => {
                    expr_uses_db(object) || expr_uses_db(index)
                }
                crate::ast::AssignTarget::Field { object, .. } => expr_uses_db(object),
            };
            t_used || expr_uses_db(value)
        }
        Stmt::If {
            cond,
            then_block,
            else_branch,
            ..
        } => {
            expr_uses_db(cond)
                || block_uses_db(then_block)
                || match else_branch {
                    Some(ElseBranch::Block(b)) => block_uses_db(b),
                    Some(ElseBranch::If(s)) => stmt_uses_db(s),
                    None => false,
                }
        }
        Stmt::ForIn { iter, body, .. } => expr_uses_db(iter) || block_uses_db(body),
        Stmt::ForRange {
            start, end, body, ..
        } => expr_uses_db(start) || expr_uses_db(end) || block_uses_db(body),
        Stmt::While { cond, body, .. } => expr_uses_db(cond) || block_uses_db(body),
        Stmt::Return(Some(e), _) | Stmt::ExprStmt(e, _) => expr_uses_db(e),
        Stmt::TryCatch {
            try_block,
            catch_block,
            ..
        } => block_uses_db(try_block) || block_uses_db(catch_block),
        _ => false,
    }
}

pub fn program_uses_db(program: &Program) -> bool {
    program.items.iter().any(|it| match it {
        Item::Fn(f) => block_uses_db(&f.body),
        Item::Test(t) => block_uses_db(&t.body),
        _ => false,
    })
}

fn expr_uses_https(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StrLit(s) => s.to_ascii_lowercase().contains("https://"),
        ExprKind::Unary { expr, .. } | ExprKind::Spawn(expr) => expr_uses_https(expr),
        ExprKind::Binary { left, right, .. } => expr_uses_https(left) || expr_uses_https(right),
        ExprKind::Call { callee, args } => expr_uses_https(callee) || args.iter().any(expr_uses_https),
        ExprKind::Field { object, .. } => expr_uses_https(object),
        ExprKind::Index { object, index } => expr_uses_https(object) || expr_uses_https(index),
        ExprKind::ListLit(items) => items.iter().any(expr_uses_https),
        ExprKind::MapLit(entries) => entries
            .iter()
            .any(|(k, v)| expr_uses_https(k) || expr_uses_https(v)),
        ExprKind::StructLit { fields, .. } => fields.iter().any(|(_, _, v)| expr_uses_https(v)),
        _ => false,
    }
}

fn block_uses_https(block: &Block) -> bool {
    block.stmts.iter().any(stmt_uses_https)
}

fn stmt_uses_https(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Let { value, .. } => expr_uses_https(value),
        Stmt::Assign { value, .. } => expr_uses_https(value),
        Stmt::If {
            cond,
            then_block,
            else_branch,
            ..
        } => {
            expr_uses_https(cond)
                || block_uses_https(then_block)
                || match else_branch {
                    Some(ElseBranch::Block(b)) => block_uses_https(b),
                    Some(ElseBranch::If(s)) => stmt_uses_https(s),
                    None => false,
                }
        }
        Stmt::ForIn { iter, body, .. } => expr_uses_https(iter) || block_uses_https(body),
        Stmt::ForRange {
            start, end, body, ..
        } => expr_uses_https(start) || expr_uses_https(end) || block_uses_https(body),
        Stmt::While { cond, body, .. } => expr_uses_https(cond) || block_uses_https(body),
        Stmt::Return(Some(e), _) | Stmt::ExprStmt(e, _) => expr_uses_https(e),
        Stmt::TryCatch {
            try_block,
            catch_block,
            ..
        } => block_uses_https(try_block) || block_uses_https(catch_block),
        _ => false,
    }
}

pub fn program_uses_https_literal(program: &Program) -> bool {
    program.items.iter().any(|it| match it {
        Item::Fn(f) => block_uses_https(&f.body),
        Item::Test(t) => block_uses_https(&t.body),
        _ => false,
    })
}

pub fn find_bundle_start(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < TRAILER_LEN {
        return None;
    }
    let magic_start = bytes.len() - 16;
    if &bytes[magic_start..] != BUNDLE_MAGIC {
        return None;
    }
    let len_bytes: [u8; 8] = bytes[bytes.len() - TRAILER_LEN..magic_start]
        .try_into()
        .ok()?;
    let payload_len = u64::from_le_bytes(len_bytes) as usize;
    if payload_len == 0 || payload_len > MAX_BUNDLE_BYTES {
        return None;
    }
    let total = TRAILER_LEN.checked_add(payload_len)?;
    if bytes.len() < total {
        return None;
    }
    Some(bytes.len() - total)
}

pub fn encode_bundle(base_exe: &[u8], filename: &str, source: &str) -> Result<Vec<u8>, String> {
    let base_len = find_bundle_start(base_exe).unwrap_or(base_exe.len());
    let payload = BundlePayload {
        filename: filename.to_string(),
        source: source.to_string(),
    };
    let payload_bytes = serde_json::to_vec(&payload)
        .map_err(|e| format!("gagal encode payload bundle: {}", e))?;
    if payload_bytes.len() > MAX_BUNDLE_BYTES {
        return Err("ukuran source melebihi batas bundle 64 MiB".to_string());
    }

    let mut out = Vec::with_capacity(base_len + payload_bytes.len() + TRAILER_LEN);
    out.extend_from_slice(&base_exe[..base_len]);
    out.extend_from_slice(&payload_bytes);
    out.extend_from_slice(&(payload_bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(BUNDLE_MAGIC);
    Ok(out)
}

pub fn decode_bundle_from_bytes(bytes: &[u8]) -> Result<Option<(String, String)>, String> {
    let Some(payload_start) = find_bundle_start(bytes) else {
        return Ok(None);
    };
    let payload_end = bytes.len() - TRAILER_LEN;
    let payload: BundlePayload = serde_json::from_slice(&bytes[payload_start..payload_end])
        .map_err(|e| format!("payload bundle rusak: {}", e))?;
    Ok(Some((payload.filename, payload.source)))
}

pub fn read_embedded_bundle() -> Result<Option<(String, String)>, String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("gagal menemukan path executable: {}", e))?;
    let mut file = File::open(&exe_path)
        .map_err(|e| format!("gagal membuka executable {}: {}", exe_path.display(), e))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("gagal membaca metadata executable: {}", e))?
        .len();
    if file_len < TRAILER_LEN as u64 {
        return Ok(None);
    }

    file.seek(SeekFrom::End(-(TRAILER_LEN as i64)))
        .map_err(|e| format!("gagal seek trailer bundle: {}", e))?;
    let mut trailer = [0u8; TRAILER_LEN];
    file.read_exact(&mut trailer)
        .map_err(|e| format!("gagal membaca trailer bundle: {}", e))?;

    if &trailer[8..] != BUNDLE_MAGIC {
        return Ok(None);
    }
    let len_bytes: [u8; 8] = trailer[..8]
        .try_into()
        .map_err(|_| "header panjang bundle tidak valid".to_string())?;
    let payload_len = u64::from_le_bytes(len_bytes);
    if payload_len == 0
        || payload_len > MAX_BUNDLE_BYTES as u64
        || file_len < payload_len + TRAILER_LEN as u64
    {
        return Err("header panjang bundle tidak valid".to_string());
    }

    let payload_start = file_len - TRAILER_LEN as u64 - payload_len;
    file.seek(SeekFrom::Start(payload_start))
        .map_err(|e| format!("gagal seek payload bundle: {}", e))?;
    let mut payload_buf = vec![0u8; payload_len as usize];
    file.read_exact(&mut payload_buf)
        .map_err(|e| format!("gagal membaca payload bundle: {}", e))?;

    let payload: BundlePayload = serde_json::from_slice(&payload_buf)
        .map_err(|e| format!("payload bundle JSON tidak valid: {}", e))?;
    Ok(Some((payload.filename, payload.source)))
}

fn sibling_exe(base_exe: &Path, stem: &str) -> PathBuf {
    let file_name = if cfg!(windows) {
        format!("{}.exe", stem)
    } else {
        stem.to_string()
    };
    base_exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(file_name)
}

fn resolve_runtime_stub(
    opts: &BundleOptions,
    uses_db: bool,
    uses_https: bool,
) -> Result<PathBuf, BuildError> {
    if let Some(ref custom) = opts.runtime_bin {
        if !custom.is_file() {
            return Err(BuildError::Io(format!(
                "binary runtime '--runtime' tidak ditemukan: '{}'",
                custom.display()
            )));
        }
        return Ok(custom.clone());
    }

    if let Ok(env_rt) = std::env::var("MORA_RT_BIN") {
        let trimmed = env_rt.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if !p.is_file() {
                return Err(BuildError::Io(format!(
                    "binary runtime MORA_RT_BIN tidak ditemukan: '{}'",
                    p.display()
                )));
            }
            return Ok(p);
        }
    }

    let exe_path = std::env::current_exe()
        .map_err(|e| BuildError::Io(format!("gagal mendapatkan current_exe: {}", e)))?;

    let slim_sibling = sibling_exe(&exe_path, "mora-rt-slim");
    let full_rt_sibling = sibling_exe(&exe_path, "mora-rt");

    if opts.slim {
        if slim_sibling.is_file() {
            return Ok(slim_sibling);
        }
        if full_rt_sibling.is_file() {
            return Ok(full_rt_sibling);
        }
        return Err(BuildError::Io(
            "runtime ultra-ramping `mora-rt-slim` tidak ditemukan di sebelah `mora`; bangun dengan `cargo build --release --no-default-features --bin mora-rt` lalu pakai `--runtime <path>` atau salin sebagai `mora-rt-slim`".to_string(),
        ));
    }

    if !uses_db && !uses_https && slim_sibling.is_file() {
        return Ok(slim_sibling);
    }
    if full_rt_sibling.is_file() {
        return Ok(full_rt_sibling);
    }
    Ok(exe_path)
}

pub fn build_bundle(source_path: &Path, output_path: &Path) -> Result<(), BuildError> {
    build_bundle_with_options(source_path, output_path, &BundleOptions::default())
}

pub fn build_bundle_with_options(
    source_path: &Path,
    output_path: &Path,
    opts: &BundleOptions,
) -> Result<(), BuildError> {
    let filename = source_path.to_string_lossy().into_owned();
    let (src_file, checked) = crate::check_file(source_path).map_err(BuildError::Diagnostics)?;

    if !checked.functions.contains_key("main") {
        return Err(BuildError::Diagnostics(vec![Diagnostic {
            code: codes::E0307_UNDEFINED_SYMBOL.to_string(),
            severity: Severity::Error,
            kind: "type".to_string(),
            message: "fungsi 'main()' wajib ada untuk `mora build`".to_string(),
            file: src_file.name,
            line: 1,
            col: 1,
            end_col: 1,
            snippet: String::new(),
            help: Some("tambahkan `fn main() { ... }` di file sumber".to_string()),
        }]));
    }

    let uses_db = program_uses_db(&checked.program);
    if opts.slim && uses_db {
        return Err(BuildError::Io(
            "program memakai modul `db.*` (SQLite) yang membutuhkan runtime penuh; hapus `--slim` atau gunakan runtime `mora-rt` penuh".to_string(),
        ));
    }
    let uses_https = program_uses_https_literal(&checked.program);
    let rt_path = resolve_runtime_stub(opts, uses_db, uses_https)?;
    let exe_bytes = fs::read(&rt_path).map_err(|e| {
        BuildError::Io(format!(
            "gagal membaca runtime mora '{}': {}",
            rt_path.display(),
            e
        ))
    })?;

    let bundled_bytes =
        encode_bundle(&exe_bytes, &filename, &src_file.content).map_err(BuildError::Io)?;

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                BuildError::Io(format!(
                    "gagal membuat direktori '{}': {}",
                    parent.display(),
                    e
                ))
            })?;
        }
    }

    let mut out_file = File::create(output_path).map_err(|e| {
        BuildError::Io(format!(
            "gagal membuat file output '{}': {}",
            output_path.display(),
            e
        ))
    })?;
    out_file.write_all(&bundled_bytes).map_err(|e| {
        BuildError::Io(format!(
            "gagal menulis binary output '{}': {}",
            output_path.display(),
            e
        ))
    })?;
    out_file
        .flush()
        .map_err(|e| BuildError::Io(format!("gagal flush output: {}", e)))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(output_path, fs::Permissions::from_mode(0o755)).map_err(|e| {
            BuildError::Io(format!("gagal mengatur permission executable: {}", e))
        })?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_roundtrip_and_re_bundle_strip() {
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled1 = encode_bundle(fake_exe, "app.mr", "fn main() { print(1) }").unwrap();
        let (name1, src1) = decode_bundle_from_bytes(&bundled1).unwrap().unwrap();
        assert_eq!(name1, "app.mr");
        assert_eq!(src1, "fn main() { print(1) }");

        // Re-bundling from an already-bundled executable strips old trailer cleanly
        let bundled2 = encode_bundle(&bundled1, "app2.mr", "fn main() { print(2) }").unwrap();
        assert_eq!(find_bundle_start(&bundled2), Some(fake_exe.len()));
        let (name2, src2) = decode_bundle_from_bytes(&bundled2).unwrap().unwrap();
        assert_eq!(name2, "app2.mr");
        assert_eq!(src2, "fn main() { print(2) }");
    }
}
