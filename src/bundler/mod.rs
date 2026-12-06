// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod codec;

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ast::{Block, ElseBranch, Expr, ExprKind, Item, Program, Stmt};
use crate::checker::CheckedProgram;
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::hybrid::HybridNativeArtifact;
use crate::span::{SourceFile, SourceSegment};

pub const BUNDLE_MAGIC_V1: &[u8; 16] = b"MORA_BUNDLE_V01!";
pub const BUNDLE_MAGIC_V2: &[u8; 16] = b"MORA_BUNDLE_V02!";
const TRAILER_LEN: usize = 8 + 16;
const MAX_BUNDLE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum EmbeddedBundle {
    V1Source {
        filename: String,
        source: String,
    },
    V2Checked {
        filename: String,
        segments: Vec<SourceSegment>,
        checked: Box<CheckedProgram>,
        hybrid: Option<HybridNativeArtifact>,
    },
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct LegacyBundlePayload {
    filename: String,
    source: String,
}

#[derive(Debug, Clone, Default)]
pub struct BundleOptions {
    pub runtime_bin: Option<PathBuf>,
    pub slim: bool,
    pub hybrid: bool,
    pub portable: bool,
    #[cfg(feature = "cli")]
    pub gpu: crate::gpu::GpuTarget,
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
        ExprKind::Call { callee, args, .. } => {
            expr_uses_db(callee) || args.iter().any(expr_uses_db)
        }
        ExprKind::Unary { expr, .. } | ExprKind::Spawn(expr) | ExprKind::TryOp(expr) => {
            expr_uses_db(expr)
        }
        ExprKind::Binary { left, right, .. } => expr_uses_db(left) || expr_uses_db(right),
        ExprKind::Index { object, index } => expr_uses_db(object) || expr_uses_db(index),
        ExprKind::ListLit(items) => items.iter().any(expr_uses_db),
        ExprKind::MapLit(entries) => entries.iter().any(|(k, v)| expr_uses_db(k) || expr_uses_db(v)),
        ExprKind::StructLit { fields, .. } => fields.iter().any(|(_, _, v)| expr_uses_db(v)),
        ExprKind::EnumCtor { args, .. } => args.iter().any(expr_uses_db),
        ExprKind::Match { scrutinee, arms } => {
            expr_uses_db(scrutinee)
                || arms.iter().any(|arm| match &arm.body {
                    crate::ast::MatchArmBody::Expr(e) => expr_uses_db(e),
                    crate::ast::MatchArmBody::Block(b) => block_uses_db(b),
                })
        }
        ExprKind::Select { arms } => arms.iter().any(|arm| {
            let src_used = match &arm.source {
                crate::ast::SelectSource::ChanRecv(e)
                | crate::ast::SelectSource::ReadLine(e)
                | crate::ast::SelectSource::ChildStderr(e)
                | crate::ast::SelectSource::UnixAccept(e)
                | crate::ast::SelectSource::Timeout(e) => expr_uses_db(e),
                crate::ast::SelectSource::Default(_) => false,
            };
            let body_used = match &arm.body {
                crate::ast::MatchArmBody::Expr(e) => expr_uses_db(e),
                crate::ast::MatchArmBody::Block(b) => block_uses_db(b),
            };
            src_used || body_used
        }),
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
        Stmt::Defer { body, .. } => block_uses_db(body),
        _ => false,
    }
}

pub fn program_uses_db(program: &Program) -> bool {
    program.items.iter().any(|it| match it {
        Item::Fn(f) => block_uses_db(&f.body),
        Item::Impl(imp) => imp.methods.iter().any(|m| block_uses_db(&m.func.body)),
        Item::Test(t) => block_uses_db(&t.body),
        _ => false,
    })
}

fn expr_uses_https(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StrLit(s) => s.to_ascii_lowercase().contains("https://"),
        ExprKind::Unary { expr, .. } | ExprKind::Spawn(expr) | ExprKind::TryOp(expr) => {
            expr_uses_https(expr)
        }
        ExprKind::Binary { left, right, .. } => expr_uses_https(left) || expr_uses_https(right),
        ExprKind::Call { callee, args, .. } => expr_uses_https(callee) || args.iter().any(expr_uses_https),
        ExprKind::Field { object, .. } => expr_uses_https(object),
        ExprKind::Index { object, index } => expr_uses_https(object) || expr_uses_https(index),
        ExprKind::ListLit(items) => items.iter().any(expr_uses_https),
        ExprKind::MapLit(entries) => entries
            .iter()
            .any(|(k, v)| expr_uses_https(k) || expr_uses_https(v)),
        ExprKind::StructLit { fields, .. } => fields.iter().any(|(_, _, v)| expr_uses_https(v)),
        ExprKind::EnumCtor { args, .. } => args.iter().any(expr_uses_https),
        ExprKind::Match { scrutinee, arms } => {
            expr_uses_https(scrutinee)
                || arms.iter().any(|arm| match &arm.body {
                    crate::ast::MatchArmBody::Expr(e) => expr_uses_https(e),
                    crate::ast::MatchArmBody::Block(b) => block_uses_https(b),
                })
        }
        ExprKind::Select { arms } => arms.iter().any(|arm| {
            let src_used = match &arm.source {
                crate::ast::SelectSource::ChanRecv(e)
                | crate::ast::SelectSource::ReadLine(e)
                | crate::ast::SelectSource::ChildStderr(e)
                | crate::ast::SelectSource::UnixAccept(e)
                | crate::ast::SelectSource::Timeout(e) => expr_uses_https(e),
                crate::ast::SelectSource::Default(_) => false,
            };
            let body_used = match &arm.body {
                crate::ast::MatchArmBody::Expr(e) => expr_uses_https(e),
                crate::ast::MatchArmBody::Block(b) => block_uses_https(b),
            };
            src_used || body_used
        }),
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
        Stmt::Defer { body, .. } => block_uses_https(body),
        _ => false,
    }
}

pub fn program_uses_https_literal(program: &Program) -> bool {
    program.items.iter().any(|it| match it {
        Item::Fn(f) => block_uses_https(&f.body),
        Item::Impl(imp) => imp.methods.iter().any(|m| block_uses_https(&m.func.body)),
        Item::Test(t) => block_uses_https(&t.body),
        _ => false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BundleFormat {
    V1,
    V2,
}

fn detect_bundle_trailer(bytes: &[u8]) -> Option<(BundleFormat, usize, usize)> {
    if bytes.len() < TRAILER_LEN {
        return None;
    }
    let magic_start = bytes.len() - 16;
    let format = if &bytes[magic_start..] == BUNDLE_MAGIC_V2 {
        BundleFormat::V2
    } else if &bytes[magic_start..] == BUNDLE_MAGIC_V1 {
        BundleFormat::V1
    } else {
        return None;
    };
    let len_bytes: [u8; 8] = bytes[bytes.len() - TRAILER_LEN..magic_start]
        .try_into()
        .ok()?;
    let payload_len = usize::try_from(u64::from_le_bytes(len_bytes)).ok()?;
    if payload_len == 0 || payload_len > MAX_BUNDLE_BYTES {
        return None;
    }
    let total = TRAILER_LEN.checked_add(payload_len)?;
    if bytes.len() < total {
        return None;
    }
    Some((format, bytes.len() - total, bytes.len() - TRAILER_LEN))
}

pub fn find_bundle_start(bytes: &[u8]) -> Option<usize> {
    detect_bundle_trailer(bytes).map(|(_, start, _)| start)
}

fn append_trailer(base_exe: &[u8], payload_bytes: &[u8], magic: &[u8; 16]) -> Result<Vec<u8>, String> {
    if payload_bytes.len() > MAX_BUNDLE_BYTES {
        return Err("ukuran payload melebihi batas bundle 64 MiB".to_string());
    }
    let base_len = find_bundle_start(base_exe).unwrap_or(base_exe.len());
    let mut out = Vec::with_capacity(base_len + payload_bytes.len() + TRAILER_LEN);
    out.extend_from_slice(&base_exe[..base_len]);
    out.extend_from_slice(payload_bytes);
    out.extend_from_slice(&(payload_bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(magic);
    Ok(out)
}

/// Encodes a pre-checked V2 binary AST bundle (`MORA_BUNDLE_V02!`).
pub fn encode_checked_bundle(
    base_exe: &[u8],
    source_file: &SourceFile,
    checked: &CheckedProgram,
) -> Result<Vec<u8>, String> {
    encode_checked_bundle_with_hybrid(base_exe, source_file, checked, None)
}

/// Encodes a pre-checked V2/V3 binary AST bundle (`MORA_BUNDLE_V02!`) optionally embedding a hybrid native worker.
pub fn encode_checked_bundle_with_hybrid(
    base_exe: &[u8],
    source_file: &SourceFile,
    checked: &CheckedProgram,
    hybrid: Option<&HybridNativeArtifact>,
) -> Result<Vec<u8>, String> {
    let payload_bytes = codec::encode_v2_payload_with_hybrid(source_file, checked, hybrid)?;
    append_trailer(base_exe, &payload_bytes, BUNDLE_MAGIC_V2)
}

/// Encodes a legacy V1 JSON source bundle (`MORA_BUNDLE_V01!`) for backward-compatibility tests.
pub fn encode_bundle(base_exe: &[u8], filename: &str, source: &str) -> Result<Vec<u8>, String> {
    let payload = LegacyBundlePayload {
        filename: filename.to_string(),
        source: source.to_string(),
    };
    let payload_bytes = serde_json::to_vec(&payload)
        .map_err(|e| format!("gagal encode payload bundle: {}", e))?;
    append_trailer(base_exe, &payload_bytes, BUNDLE_MAGIC_V1)
}

pub fn decode_bundle_from_bytes(bytes: &[u8]) -> Result<Option<EmbeddedBundle>, String> {
    let Some((format, payload_start, payload_end)) = detect_bundle_trailer(bytes) else {
        return Ok(None);
    };
    let slice = &bytes[payload_start..payload_end];
    match format {
        BundleFormat::V2 => {
            let v2 = codec::decode_v2_payload(slice)?;
            Ok(Some(EmbeddedBundle::V2Checked {
                filename: v2.filename,
                segments: v2.segments,
                checked: Box::new(v2.checked),
                hybrid: v2.hybrid,
            }))
        }
        BundleFormat::V1 => {
            let payload: LegacyBundlePayload = serde_json::from_slice(slice)
                .map_err(|e| format!("payload bundle JSON tidak valid: {}", e))?;
            Ok(Some(EmbeddedBundle::V1Source {
                filename: payload.filename,
                source: payload.source,
            }))
        }
    }
}

pub fn read_embedded_bundle() -> Result<Option<EmbeddedBundle>, String> {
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

    let format = if &trailer[8..] == BUNDLE_MAGIC_V2 {
        BundleFormat::V2
    } else if &trailer[8..] == BUNDLE_MAGIC_V1 {
        BundleFormat::V1
    } else {
        return Ok(None);
    };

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

    match format {
        BundleFormat::V2 => {
            let v2 = codec::decode_v2_payload(&payload_buf)?;
            Ok(Some(EmbeddedBundle::V2Checked {
                filename: v2.filename,
                segments: v2.segments,
                checked: Box::new(v2.checked),
                hybrid: v2.hybrid,
            }))
        }
        BundleFormat::V1 => {
            let payload: LegacyBundlePayload = serde_json::from_slice(&payload_buf)
                .map_err(|e| format!("payload bundle JSON tidak valid: {}", e))?;
            Ok(Some(EmbeddedBundle::V1Source {
                filename: payload.filename,
                source: payload.source,
            }))
        }
    }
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
    build_bundle_with_options_report(source_path, output_path, opts).map(|_| ())
}

pub fn build_bundle_with_options_report(
    source_path: &Path,
    output_path: &Path,
    opts: &BundleOptions,
) -> Result<usize, BuildError> {
    let filename = source_path.to_string_lossy().into_owned();
    let (mut src_file, checked) =
        crate::check_file(source_path).map_err(BuildError::Diagnostics)?;
    if src_file.name.is_empty() {
        src_file.name = filename;
    }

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

    let hybrid_artifact: Option<HybridNativeArtifact> = if opts.hybrid {
        #[cfg(feature = "cli")]
        {
            crate::codegen_native::compile_hybrid_worker(
                &src_file,
                &checked,
                opts.portable,
                opts.gpu,
            )?
        }
        #[cfg(not(feature = "cli"))]
        {
            None
        }
    } else {
        None
    };
    let kernel_count = hybrid_artifact
        .as_ref()
        .map_or(0, |a| a.exports.len());

    let bundled_bytes = encode_checked_bundle_with_hybrid(
        &exe_bytes,
        &src_file,
        &checked,
        hybrid_artifact.as_ref(),
    )
    .map_err(BuildError::Io)?;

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

    Ok(kernel_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_source;
    use crate::interpreter::run_program_capturing;
    use crate::runtime::RuntimeConfig;

    #[test]
    fn v2_checked_bundle_roundtrip_and_no_plaintext_leak() {
        let secret_sentinel = "MORA_SECRET_PROMPT_SENTINEL_99182";
        let code = format!(
            r#"
schema Entry {{
    label: str
    score: f32
}}

fn secret_helper(x: f32[Batch, D], w: f32[D, D * 2]) -> f32[Batch, D * 2] {{
    return relu(x @ w)
}}

fn compute_tag(v: i64) -> i64 {{
    return v + 1
}}

fn main() {{
    var counts: map[str, i64] = {{ "init": 1 }}
    counts["ok"] = 2
    var items: list[Entry] = [Entry {{ label: "a", score: 1.5 }}]
    items.push(Entry {{ label: "b", score: 2.5 }})
    var acc = 0
    for item in items {{
        acc = acc + 1
    }}
    var i = 0
    while i < 2 {{
        acc = acc + i
        i = i + 1
    }}
    try {{
        let t = secret_helper(ones(1, 4), ones(4, 8))
        print(t.shape)
    }} catch err {{
        print(err)
    }}
    let task = spawn compute_tag(counts["ok"])
    print("{}")
    print(acc)
    print(join(task))
}}
"#,
            secret_sentinel
        );

        let src = SourceFile::with_segments(
            "app.mr",
            code.clone(),
            vec![SourceSegment {
                file: "app.mr".to_string(),
                merged_start_line: 1,
                line_count: 35,
            }],
        );
        let checked = check_source("app.mr", &code).unwrap();
        let direct_out = run_program_capturing(&checked, RuntimeConfig::default()).unwrap();

        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();
        assert!(bundled.ends_with(BUNDLE_MAGIC_V2));

        let payload_slice = &bundled[fake_exe.len()..bundled.len() - TRAILER_LEN];
        assert!(
            !payload_slice
                .windows(b"fn secret_helper".len())
                .any(|w| w == b"fn secret_helper"),
            "V2 payload must not leak plaintext source"
        );
        assert!(
            !payload_slice
                .windows(secret_sentinel.len())
                .any(|w| w == secret_sentinel.as_bytes()),
            "V2 payload must not leak plaintext prompt sentinel"
        );

        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked {
            filename,
            segments,
            checked: decoded_checked,
            hybrid: decoded_hybrid,
        } = decoded
        else {
            panic!("expected V2Checked bundle");
        };
        assert_eq!(filename, "app.mr");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].file, "app.mr");
        assert!(decoded_hybrid.is_none());

        let decoded_out =
            run_program_capturing(&decoded_checked, RuntimeConfig::default()).unwrap();
        assert_eq!(decoded_out, direct_out);
    }

    #[test]
    fn v3_hybrid_bundle_roundtrip_and_no_plaintext_leak() {
        let code = "fn kernel(x: f32[2, 2]) -> f32[2, 2] { return relu(x) }\nfn main() { print(sum(kernel(ones(2, 2)))) }\n";
        let src = SourceFile::new("hyb.mr", code);
        let checked = check_source("hyb.mr", code).unwrap();
        let artifact = HybridNativeArtifact {
            worker_bytes: vec![0x7f, b'E', b'L', b'F', 1, 2, 3, 4],
            exports: vec![crate::hybrid::HybridExportDesc {
                id: 0,
                name: "kernel".to_string(),
                params: vec![crate::hybrid::HybridValKind::Tensor],
                ret: crate::hybrid::HybridValKind::Tensor,
            }],
        };
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled =
            encode_checked_bundle_with_hybrid(fake_exe, &src, &checked, Some(&artifact)).unwrap();
        assert!(bundled.ends_with(BUNDLE_MAGIC_V2));
        let payload_slice = &bundled[fake_exe.len()..bundled.len() - TRAILER_LEN];
        assert!(!payload_slice.windows(9).any(|w| w == b"fn kernel"));

        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked { hybrid, .. } = decoded else {
            panic!("expected V2Checked");
        };
        assert_eq!(hybrid, Some(artifact));
    }

    #[test]
    fn v2_bundle_rejects_corrupted_checksum_and_truncated_payload() {
        let code = "fn main() { print(42) }\n";
        let src = SourceFile::new("app.mr", code);
        let checked = check_source("app.mr", code).unwrap();
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let mut bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();

        let corrupt_idx = fake_exe.len() + 14;
        bundled[corrupt_idx] ^= 0x5a;
        let err = decode_bundle_from_bytes(&bundled).unwrap_err();
        assert!(
            err.contains("checksum"),
            "expected checksum failure, got: {}",
            err
        );

        let truncated = &bundled[..bundled.len() - 3];
        assert!(decode_bundle_from_bytes(truncated).unwrap().is_none());
    }

    #[test]
    fn v2_and_v1_re_bundle_strip_and_legacy_compat() {
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let v1_bundle = encode_bundle(fake_exe, "legacy.mr", "fn main() { print(1) }").unwrap();
        assert!(v1_bundle.ends_with(BUNDLE_MAGIC_V1));
        let Some(EmbeddedBundle::V1Source { filename, source }) =
            decode_bundle_from_bytes(&v1_bundle).unwrap()
        else {
            panic!("expected V1Source");
        };
        assert_eq!(filename, "legacy.mr");
        assert_eq!(source, "fn main() { print(1) }");

        let v2_code = "fn main() { print(2) }";
        let v2_src = SourceFile::new("app2.mr", v2_code);
        let v2_checked = check_source("app2.mr", v2_code).unwrap();
        let re_bundled = encode_checked_bundle(&v1_bundle, &v2_src, &v2_checked).unwrap();
        assert_eq!(find_bundle_start(&re_bundled), Some(fake_exe.len()));
        assert!(re_bundled.ends_with(BUNDLE_MAGIC_V2));

        let re_bundled_again =
            encode_checked_bundle(&re_bundled, &v2_src, &v2_checked).unwrap();
        assert_eq!(find_bundle_start(&re_bundled_again), Some(fake_exe.len()));
    }

    #[test]
    fn v2_bundle_enum_option_result_match_roundtrip() {
        let code = r#"
enum Reply {
    Text(str)
    Code(i64, bool)
    Empty
}

fn eval(r: Result[Option[Reply], str]) -> str {
    return match r {
        Ok(o) => match o {
            Some(rep) => match rep {
                Reply::Text(s) => s
                Reply::Code(n, ok) => str(n) + ":" + str(ok)
                Reply::Empty => "empty"
            }
            None => "none"
        }
        Err(e) => "err:" + e
    }
}

fn main() {
    let a: Result[Option[Reply], str] = Ok(Some(Reply::Code(7, true)))
    print(eval(a))
}
"#;
        let src = SourceFile::new("enum_v2.mr", code);
        let checked = check_source("enum_v2.mr", code).unwrap();
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();
        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked {
            checked: dec_checked,
            ..
        } = decoded
        else {
            panic!("expected V2Checked");
        };
        assert!(dec_checked.enums.contains_key("Reply"));
        assert_eq!(dec_checked.enums["Reply"].variants.len(), 3);
    }

    #[test]
    fn v2_bundle_child_proc_roundtrip() {
        let code = r#"
fn helper(p: ChildProc) -> i64 {
    return p.pid()
}
fn main() {
    print("ok")
}
"#;
        let src = SourceFile::new("child_v2.mr", code);
        let checked = check_source("child_v2.mr", code).unwrap();
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();
        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked {
            checked: dec_checked,
            ..
        } = decoded
        else {
            panic!("expected V2Checked");
        };
        assert!(dec_checked.functions.contains_key("helper"));
        assert_eq!(
            dec_checked.functions["helper"].params,
            vec![("p".to_string(), crate::types::Type::ChildProc)]
        );
    }

    #[test]
    fn v2_bundle_chan_and_select_roundtrip() {
        let code = r#"
fn pick(c: chan[i64], p: ChildProc) -> str {
    return select {
        let v = c.recv() => str(v.unwrap_or(0))
        let l = p.read_line() => l.unwrap_or("eof")
        let _e = p.read_stderr_line() => "err"
        timeout(10) => "to"
        default => "def"
    }
}
fn main() {
    let ch: chan[i64] = chan(2)
    select {
        ch.recv() => m { print(m.is_some()) }
        default => { print(ch.is_closed()) }
    }
}
"#;
        let src = SourceFile::new("chan_v2.mr", code);
        let checked = check_source("chan_v2.mr", code).unwrap();
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();
        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked {
            checked: dec_checked,
            ..
        } = decoded
        else {
            panic!("expected V2Checked");
        };
        assert_eq!(
            dec_checked.functions["pick"].params[0],
            (
                "c".to_string(),
                crate::types::Type::Chan(Box::new(crate::types::Type::I64))
            )
        );
    }

    #[test]
    fn v2_bundle_unix_socket_and_signals_roundtrip() {
        let code = r#"
fn serve_once(srv: UnixListener, cli: UnixStream, sigs: chan[str]) -> str {
    return select {
        let acc = srv.accept() => str(acc.is_some())
        let ln = cli.read_line() => ln.unwrap_or("eof")
        let s = sigs.recv() => s.unwrap_or("closed")
        timeout(10) => "to"
    }
}

fn main() {
    os.chmod("/tmp/none", 0o600)
    print(os.pid())
}
"#;
        let src = SourceFile::new("unix_v2.mr", code);
        let checked = check_source("unix_v2.mr", code).unwrap();
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();
        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked {
            checked: dec_checked,
            ..
        } = decoded
        else {
            panic!("expected V2Checked");
        };
        assert_eq!(
            dec_checked.functions["serve_once"].params[0],
            ("srv".to_string(), crate::types::Type::UnixListener)
        );
        assert_eq!(
            dec_checked.functions["serve_once"].params[1],
            ("cli".to_string(), crate::types::Type::UnixStream)
        );
    }

    #[test]
    fn v2_bundle_http_request_and_sse_roundtrip() {
        let code = r#"
fn inspect_resp(resp: Response, evs: chan[map[str, str]]) -> str {
    let _hdrs: map[str, str] = resp.headers
    let _ct: str = resp.header("content-type")
    let _ev = evs.try_recv()
    return _ct
}

fn main() {
    let built = http.response(200, "text/plain", "ok", {"X-V": "1"})
    if false {
        let evs = http.sse("http://127.0.0.1:1/ev")
        print(inspect_resp(built, evs))
    }
}
"#;
        let src = SourceFile::new("http_sse_v2.mr", code);
        let checked = check_source("http_sse_v2.mr", code).unwrap();
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();
        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked {
            checked: dec_checked,
            ..
        } = decoded
        else {
            panic!("expected V2Checked");
        };
        assert_eq!(
            dec_checked.functions["inspect_resp"].params[0],
            ("resp".to_string(), crate::types::Type::Response)
        );
        assert_eq!(
            dec_checked.functions["inspect_resp"].params[1],
            (
                "evs".to_string(),
                crate::types::Type::Chan(Box::new(crate::types::Type::Map(
                    Box::new(crate::types::Type::Str),
                    Box::new(crate::types::Type::Str),
                )))
            )
        );
    }

    #[test]
    fn v2_bundle_llm_chat_and_toml_parse_roundtrip() {
        let code = r#"
schema Cfg {
    title: str,
    count: Option[i64],
}

fn run_chat(msgs: list[map[str, str]]) -> map[str, str] {
    return llm.chat(msgs, [{"name": "noop", "description": "no-op"}], {"model": "m"})
}

fn main() {
    let cfg = toml.parse("title = \"ok\"\n", Cfg)
    print(cfg.title)
    if false {
        let _r = run_chat([{"role": "user", "content": "hi"}])
    }
}
"#;
        let src = SourceFile::new("llm_chat_toml_v2.mr", code);
        let checked = check_source("llm_chat_toml_v2.mr", code).unwrap();
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled = encode_checked_bundle(fake_exe, &src, &checked).unwrap();
        let decoded = decode_bundle_from_bytes(&bundled).unwrap().unwrap();
        let EmbeddedBundle::V2Checked {
            checked: dec_checked,
            ..
        } = decoded
        else {
            panic!("expected V2Checked");
        };
        assert_eq!(
            dec_checked.functions["run_chat"].return_type,
            crate::types::Type::Map(
                Box::new(crate::types::Type::Str),
                Box::new(crate::types::Type::Str),
            )
        );
    }
}
