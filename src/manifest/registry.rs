// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use super::{load_manifest, sha256_hex, LockedDep, GIT_TMP_SEQ};

pub const DEFAULT_REGISTRY_URL: &str = "https://registry.mora-lang.org";
pub(super) const PACKAGE_BUNDLE_FORMAT: &str = "mora-pkg-v1";
const MAX_PACKAGE_FILE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PACKAGE_TOTAL_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MoraPackageFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MoraPackageBundle {
    pub format: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub entry: String,
    pub sha256: String,
    pub files: Vec<MoraPackageFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishReport {
    pub dry_run: bool,
    pub name: String,
    pub version: String,
    pub registry: String,
    pub files: usize,
    pub bytes: usize,
    pub sha256: String,
}

pub(super) fn validate_pkg_name(name: &str, ctx: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!("{}: nama paket tidak valid: '{}'", ctx, name));
    }
    Ok(trimmed.to_string())
}

pub(super) fn validate_pkg_version(ver: &str, ctx: &str, dep_name: &str) -> Result<String, String> {
    let trimmed = ver.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
    {
        return Err(format!(
            "{}: versi '{}' pada '{}' tidak valid",
            ctx, ver, dep_name
        ));
    }
    Ok(trimmed.to_string())
}

pub(super) fn validate_registry_url(raw: &str, ctx: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| {
            format!(
                "{}: URL registry '{}' harus menggunakan skema http:// atau https://",
                ctx, raw
            )
        })?;
    if rest.is_empty()
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return Err(format!("{}: URL registry tidak valid: '{}'", ctx, raw));
    }
    Ok(trimmed.to_string())
}

pub fn resolve_registry_url(explicit: Option<&str>) -> Result<String, String> {
    if let Some(raw) = explicit.filter(|s| !s.trim().is_empty()) {
        return validate_registry_url(raw, "registry");
    }
    if let Ok(env_url) = std::env::var("MORA_REGISTRY_URL") {
        if !env_url.trim().is_empty() {
            return validate_registry_url(&env_url, "MORA_REGISTRY_URL");
        }
    }
    Ok(DEFAULT_REGISTRY_URL.to_string())
}

fn validate_bundle_rel_path(rel: &str) -> Result<String, String> {
    if rel.is_empty()
        || rel.contains('\0')
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || rel.contains(':')
    {
        return Err(format!("path file bundel tidak aman/valid: '{}'", rel));
    }
    let normalized = rel.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(format!("path file bundel mengandung segmen terlarang: '{}'", rel));
    }
    Ok(normalized)
}

pub(super) fn compute_bundle_sha256(files: &[MoraPackageFile]) -> String {
    let mut sorted: Vec<(&str, &str)> = files
        .iter()
        .map(|f| (f.path.as_str(), f.content.as_str()))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut buf = Vec::new();
    for (p, c) in sorted {
        buf.extend_from_slice(p.as_bytes());
        buf.push(0);
        buf.extend_from_slice(c.as_bytes());
        buf.push(0);
    }
    sha256_hex(&buf)
}

fn registry_cache_root(cache_override: Option<&Path>) -> PathBuf {
    if let Some(dir) = cache_override {
        return dir.join("registry");
    }
    if let Ok(p) = std::env::var("MORA_PKG_CACHE") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("registry");
        }
    }
    if let Ok(home) = std::env::var("MORA_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("pkg").join("registry");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".mora").join("pkg").join("registry");
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".mora").join("pkg").join("registry");
        }
    }
    std::env::temp_dir().join("mora-pkg-cache").join("registry")
}

fn run_registry_http(
    method: &str,
    url: &str,
    headers: Vec<(String, String)>,
    body: Option<String>,
    timeout_ms: u64,
) -> Result<crate::value::HttpResponse, String> {
    let m = method.to_string();
    let u = url.to_string();
    let exec_fn = move || -> Result<crate::value::HttpResponse, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("gagal membuat runtime Tokio untuk registry: {}", e))?;
        let local = tokio::task::LocalSet::new();
        local.block_on(&rt, async move {
            let client = crate::runtime::RuntimeClient::new(&crate::runtime::RuntimeConfig::default())
                .map_err(|e| e.message)?;
            client
                .http_request(&m, &u, &headers, body.as_deref(), Some(timeout_ms))
                .await
                .map_err(|e| e.message)
        })
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(exec_fn)
            .join()
            .map_err(|_| "thread HTTP registry panic".to_string())?
    } else {
        exec_fn()
    }
}

fn collect_package_files_rec(
    dir: &Path,
    rel_prefix: &str,
    out: &mut Vec<MoraPackageFile>,
    total_bytes: &mut usize,
) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("gagal membaca direktori '{}': {}", dir.display(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("gagal membaca entri direktori: {}", e))?;
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with('.') || matches!(file_name.as_str(), "target" | "node_modules") {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("gagal membaca metadata '{}': {}", path.display(), e))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let rel = if rel_prefix.is_empty() {
            file_name.clone()
        } else {
            format!("{}/{}", rel_prefix, file_name)
        };
        if meta.is_dir() {
            collect_package_files_rec(&path, &rel, out, total_bytes)?;
        } else if meta.is_file() {
            let include = rel == "mora.toml"
                || rel.ends_with(".mr")
                || (rel_prefix.is_empty()
                    && matches!(
                        file_name.as_str(),
                        "README.md" | "README_ID.md" | "LICENSE" | "NOTICE"
                    ));
            if !include {
                continue;
            }
            if meta.len() > MAX_PACKAGE_FILE_BYTES as u64 {
                return Err(format!(
                    "file '{}' melebihi batas ukuran bundel 4 MiB ({} byte)",
                    rel,
                    meta.len()
                ));
            }
            let content = fs::read_to_string(&path)
                .map_err(|e| format!("gagal membaca file UTF-8 '{}': {}", rel, e))?;
            *total_bytes = total_bytes
                .checked_add(content.len())
                .ok_or_else(|| "total ukuran bundel overflow".to_string())?;
            if *total_bytes > MAX_PACKAGE_TOTAL_BYTES {
                return Err("total ukuran bundel paket melebihi batas 16 MiB".to_string());
            }
            out.push(MoraPackageFile { path: rel, content });
        }
    }
    Ok(())
}

pub fn pack_package_bundle(manifest_path: &Path) -> Result<MoraPackageBundle, String> {
    let manifest = load_manifest(manifest_path)?;
    let name = validate_pkg_name(&manifest.package.name, "mora publish")?;
    let version = validate_pkg_version(&manifest.package.version, "mora publish", &name)?;
    let entry_norm = validate_bundle_rel_path(&manifest.package.entry)?;
    let root_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let entry_abs = root_dir.join(&entry_norm);
    if !entry_abs.is_file() {
        return Err(format!(
            "file entry paket '{}' tidak ditemukan di '{}'",
            entry_norm,
            root_dir.display()
        ));
    }

    let mut files = Vec::new();
    let mut total_bytes = 0usize;
    collect_package_files_rec(root_dir, "", &mut files, &mut total_bytes)?;
    if !files.iter().any(|f| f.path == entry_norm) {
        let entry_content = fs::read_to_string(&entry_abs)
            .map_err(|e| format!("gagal membaca entry '{}': {}", entry_norm, e))?;
        files.push(MoraPackageFile {
            path: entry_norm.clone(),
            content: entry_content,
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let sha256 = compute_bundle_sha256(&files);
    Ok(MoraPackageBundle {
        format: PACKAGE_BUNDLE_FORMAT.to_string(),
        name,
        version,
        description: manifest.package.description,
        entry: entry_norm,
        sha256,
        files,
    })
}

pub(super) fn unpack_package_bundle(
    bundle: &MoraPackageBundle,
    dest_dir: &Path,
    expected_name: &str,
    expected_version: &str,
    pinned_sha256: Option<&str>,
) -> Result<String, String> {
    if bundle.format != PACKAGE_BUNDLE_FORMAT {
        return Err(format!(
            "format bundel paket '{}' tidak didukung (diharapkan '{}')",
            bundle.format, PACKAGE_BUNDLE_FORMAT
        ));
    }
    if bundle.name != expected_name || bundle.version != expected_version {
        return Err(format!(
            "metadata bundel tidak cocok: mengharapkan '{}@{}', ditemukan '{}@{}'",
            expected_name, expected_version, bundle.name, bundle.version
        ));
    }
    if bundle.files.is_empty() {
        return Err(format!("bundel paket '{}@{}' kosong", expected_name, expected_version));
    }
    let _ = validate_bundle_rel_path(&bundle.entry)?;

    let mut seen = HashSet::new();
    let mut normalized_files = Vec::with_capacity(bundle.files.len());
    let mut total = 0usize;
    for f in &bundle.files {
        let rel = validate_bundle_rel_path(&f.path)?;
        if !seen.insert(rel.clone()) {
            return Err(format!("file duplikat dalam bundel paket: '{}'", rel));
        }
        if f.content.len() > MAX_PACKAGE_FILE_BYTES {
            return Err(format!("file '{}' dalam bundel melebihi 4 MiB", rel));
        }
        total = total
            .checked_add(f.content.len())
            .ok_or_else(|| "total ukuran bundel overflow".to_string())?;
        if total > MAX_PACKAGE_TOTAL_BYTES {
            return Err("total ukuran bundel paket melebihi batas 16 MiB".to_string());
        }
        normalized_files.push(MoraPackageFile {
            path: rel,
            content: f.content.clone(),
        });
    }

    let computed = compute_bundle_sha256(&normalized_files);
    if computed != bundle.sha256 {
        return Err(format!(
            "checksum bundel '{}@{}' tidak valid (sha256 manifest '{}' != hasil hitung '{}')",
            expected_name, expected_version, bundle.sha256, computed
        ));
    }
    if let Some(pin) = pinned_sha256 {
        if computed != pin {
            return Err(format!(
                "mismatch checksum bundel '{}@{}' terhadap mora.lock (diharapkan {}, ditemukan {})",
                expected_name, expected_version, pin, computed
            ));
        }
    }

    if let Some(parent) = dest_dir.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("gagal membuat direktori cache '{}': {}", parent.display(), e))?;
    }
    let seq = GIT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let staging = dest_dir.with_file_name(format!(
        "{}.tmp.{}.{}",
        dest_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("pkg"),
        std::process::id(),
        seq
    ));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging)
        .map_err(|e| format!("gagal membuat staging dir '{}': {}", staging.display(), e))?;

    for f in &normalized_files {
        let target = staging.join(&f.path);
        if let Some(p) = target.parent() {
            fs::create_dir_all(p)
                .map_err(|e| format!("gagal membuat subdirektori '{}': {}", p.display(), e))?;
        }
        fs::write(&target, f.content.as_bytes())
            .map_err(|e| format!("gagal menulis file paket '{}': {}", target.display(), e))?;
    }
    fs::write(staging.join(".mora-pkg-sha256"), format!("{}\n", computed))
        .map_err(|e| format!("gagal menulis marker sha256 paket: {}", e))?;

    if dest_dir.exists() {
        let _ = fs::remove_dir_all(dest_dir);
    }
    fs::rename(&staging, dest_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        format!(
            "gagal memindahkan cache paket ke '{}': {}",
            dest_dir.display(),
            e
        )
    })?;
    Ok(computed)
}

pub fn publish_package(
    manifest_path: &Path,
    registry: Option<&str>,
    token: Option<&str>,
    dry_run: bool,
) -> Result<PublishReport, String> {
    let bundle = pack_package_bundle(manifest_path)?;
    let reg_url = resolve_registry_url(registry)?;
    let auth_tok = token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("MORA_REGISTRY_TOKEN")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        });
    let total_bytes: usize = bundle.files.iter().map(|f| f.content.len()).sum();
    let report = PublishReport {
        dry_run,
        name: bundle.name.clone(),
        version: bundle.version.clone(),
        registry: reg_url.clone(),
        files: bundle.files.len(),
        bytes: total_bytes,
        sha256: bundle.sha256.clone(),
    };
    if dry_run {
        return Ok(report);
    }

    let endpoint = format!("{}/v1/packages/{}/{}", reg_url, bundle.name, bundle.version);
    let body = serde_json::to_string(&bundle)
        .map_err(|e| format!("gagal serialisasi bundel paket: {}", e))?;
    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "application/json".to_string()),
    ];
    if let Some(tok) = auth_tok {
        headers.push(("Authorization".to_string(), format!("Bearer {}", tok)));
    }
    let resp = run_registry_http("PUT", &endpoint, headers, Some(body), 30_000)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!(
            "gagal publish '{}@{}' ke {} (HTTP {}): {}",
            bundle.name,
            bundle.version,
            reg_url,
            resp.status,
            resp.body.trim()
        ));
    }
    Ok(report)
}

pub(super) fn resolve_registry_root(
    dep_name: &str,
    version: &str,
    registry: Option<&str>,
    locked_pin: Option<&LockedDep>,
    refresh: bool,
    cache_override: Option<&Path>,
) -> Result<(PathBuf, String, String), String> {
    let reg_url = resolve_registry_url(registry)?;
    let sanitized: String = dep_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let url_hash = sha256_hex(reg_url.as_bytes());
    let short_hash = url_hash.get(..12).unwrap_or(&url_hash);
    let pkg_dir = registry_cache_root(cache_override).join(format!(
        "{}-{}-{}",
        sanitized, version, short_hash
    ));

    let pinned_sha = locked_pin
        .filter(|p| {
            p.source_kind == "registry"
                && p.version.as_deref() == Some(version)
                && p.registry.as_deref() == Some(reg_url.as_str())
        })
        .map(|p| p.sha256.as_str());

    let marker = pkg_dir.join(".mora-pkg-sha256");
    if !refresh {
        if let Ok(raw) = fs::read_to_string(&marker) {
            let cached_sha = raw.trim().to_string();
            let valid_hex = cached_sha.len() == 64 && cached_sha.bytes().all(|b| b.is_ascii_hexdigit());
            if valid_hex && pinned_sha.is_none_or(|p| p == cached_sha) {
                return Ok((pkg_dir, cached_sha, reg_url));
            }
        }
    }

    let endpoint = format!("{}/v1/packages/{}/{}", reg_url, dep_name, version);
    let mut headers = vec![("Accept".to_string(), "application/json".to_string())];
    if let Ok(tok) = std::env::var("MORA_REGISTRY_TOKEN") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            headers.push(("Authorization".to_string(), format!("Bearer {}", trimmed)));
        }
    }
    let resp = run_registry_http("GET", &endpoint, headers, None, 30_000)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!(
            "gagal mengunduh '{}@{}' dari registry {} (HTTP {}): {}",
            dep_name,
            version,
            reg_url,
            resp.status,
            resp.body.trim()
        ));
    }
    let bundle: MoraPackageBundle = serde_json::from_str(&resp.body).map_err(|e| {
        format!(
            "respons bundel '{}@{}' dari {} bukan JSON valid: {}",
            dep_name, version, reg_url, e
        )
    })?;
    let sha = unpack_package_bundle(&bundle, &pkg_dir, dep_name, version, pinned_sha)?;
    Ok((pkg_dir, sha, reg_url))
}

