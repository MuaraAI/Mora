// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static GIT_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageMeta {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DependencySource {
    Path(String),
    Git {
        url: String,
        rev: Option<String>,
        branch: Option<String>,
        tag: Option<String>,
        subdir: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencySpec {
    pub name: String,
    pub source: DependencySource,
    pub entry: Option<String>,
}

impl DependencySpec {
    pub fn display_source(&self) -> String {
        match &self.source {
            DependencySource::Path(p) => p.clone(),
            DependencySource::Git {
                url,
                rev,
                branch,
                tag,
                subdir,
            } => {
                let mut parts = vec![format!("git: {}", url)];
                if let Some(r) = rev {
                    parts.push(format!("rev={}", r));
                } else if let Some(b) = branch {
                    parts.push(format!("branch={}", b));
                } else if let Some(t) = tag {
                    parts.push(format!("tag={}", t));
                }
                if let Some(s) = subdir {
                    parts.push(format!("subdir={}", s));
                }
                parts.join(" ")
            }
        }
    }

    pub fn path_str(&self) -> Option<&str> {
        match &self.source {
            DependencySource::Path(p) => Some(p.as_str()),
            DependencySource::Git { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoraManifest {
    pub package: PackageMeta,
    pub dependencies: BTreeMap<String, DependencySpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedDep {
    pub name: String,
    pub source_kind: String,
    pub path: Option<String>,
    pub git: Option<String>,
    pub git_ref: Option<String>,
    pub rev: Option<String>,
    pub subdir: Option<String>,
    pub entry_rel: String,
    pub sha256: String,
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(parts.last(), Some(Component::Normal(_))) {
                    parts.pop();
                } else if !matches!(parts.last(), Some(Component::RootDir | Component::Prefix(_))) {
                    parts.push(comp);
                }
            }
            _ => parts.push(comp),
        }
    }
    let mut out = PathBuf::new();
    for c in parts {
        out.push(c.as_os_str());
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn abs_norm(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    normalize_path(&joined)
}

pub fn find_manifest(start: &Path) -> Option<PathBuf> {
    let abs = abs_norm(start);
    let mut dir = if abs.is_file() || (abs.extension().is_some() && !abs.is_dir()) {
        abs.parent()?.to_path_buf()
    } else {
        abs
    };
    loop {
        let candidate = dir.join("mora.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_dq = false;
    let mut in_sq = false;
    let mut esc = false;
    for (i, &b) in bytes.iter().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else {
            match b {
                b'"' => in_dq = true,
                b'\'' => in_sq = true,
                b'#' => return line[..i].trim(),
                _ => {}
            }
        }
    }
    line.trim()
}

fn parse_toml_str(raw: &str, line_no: usize) -> Result<String, String> {
    let s = raw.trim();
    if let Some(inner) = s.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        Ok(out)
    } else if let Some(inner) = s.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        Ok(inner.to_string())
    } else {
        Err(format!(
            "mora.toml baris {}: mengharapkan string bertanda kutip, ditemukan '{}'",
            line_no, s
        ))
    }
}

fn split_inline_table_pairs(body: &str) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    let mut start = 0usize;
    let mut in_dq = false;
    let mut in_sq = false;
    let mut esc = false;
    let bytes = body.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else {
            match b {
                b'"' => in_dq = true,
                b'\'' => in_sq = true,
                b',' => {
                    let item = body[start..i].trim();
                    if !item.is_empty() {
                        let (k, v) = item.split_once('=').ok_or_else(|| {
                            format!("pasangan inline table tidak valid: '{}'", item)
                        })?;
                        pairs.push((k.trim().to_string(), v.trim().to_string()));
                    }
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        let (k, v) = tail
            .split_once('=')
            .ok_or_else(|| format!("pasangan inline table tidak valid: '{}'", tail))?;
        pairs.push((k.trim().to_string(), v.trim().to_string()));
    }
    Ok(pairs)
}

pub fn parse_manifest(src: &str) -> Result<MoraManifest, String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Package,
        Dependencies,
    }

    let mut sec = Section::None;
    let mut name: Option<String> = None;
    let mut version = "0.1.0".to_string();
    let mut entry = "src/main.mr".to_string();
    let mut description = String::new();
    let mut dependencies = BTreeMap::new();

    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_toml_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let hdr = line[1..line.len() - 1].trim();
            sec = match hdr {
                "package" => Section::Package,
                "dependencies" => Section::Dependencies,
                other => {
                    return Err(format!(
                        "mora.toml baris {}: section '[{}]' tidak dikenal (gunakan [package] atau [dependencies])",
                        line_no, other
                    ));
                }
            };
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            return Err(format!(
                "mora.toml baris {}: sintaks tidak valid '{}'",
                line_no, line
            ));
        };
        let key = raw_key.trim().trim_matches('"').trim_matches('\'');
        let val = raw_val.trim();
        if key.is_empty() {
            return Err(format!("mora.toml baris {}: nama kunci kosong", line_no));
        }

        match sec {
            Section::None => {
                return Err(format!(
                    "mora.toml baris {}: properti '{}' harus berada di dalam [package] atau [dependencies]",
                    line_no, key
                ));
            }
            Section::Package => {
                let s = parse_toml_str(val, line_no)?;
                match key {
                    "name" => name = Some(s),
                    "version" => version = s,
                    "entry" => entry = s,
                    "description" => description = s,
                    other => {
                        return Err(format!(
                            "mora.toml baris {}: field [package] '{}' tidak dikenal",
                            line_no, other
                        ));
                    }
                }
            }
            Section::Dependencies => {
                if val.starts_with('{') && val.ends_with('}') {
                    let inner = &val[1..val.len() - 1];
                    let pairs = split_inline_table_pairs(inner)
                        .map_err(|e| format!("mora.toml baris {}: {}", line_no, e))?;
                    let mut dep_path: Option<String> = None;
                    let mut dep_git: Option<String> = None;
                    let mut dep_rev: Option<String> = None;
                    let mut dep_branch: Option<String> = None;
                    let mut dep_tag: Option<String> = None;
                    let mut dep_subdir: Option<String> = None;
                    let mut dep_entry: Option<String> = None;
                    for (pk, pv) in pairs {
                        let pstr = parse_toml_str(&pv, line_no)?;
                        match pk.as_str() {
                            "path" => dep_path = Some(pstr),
                            "git" => dep_git = Some(pstr),
                            "rev" => dep_rev = Some(pstr),
                            "branch" => dep_branch = Some(pstr),
                            "tag" => dep_tag = Some(pstr),
                            "subdir" => dep_subdir = Some(pstr),
                            "entry" => dep_entry = Some(pstr),
                            other => {
                                return Err(format!(
                                    "mora.toml baris {}: field dependency '{}' pada '{}' tidak dikenal",
                                    line_no, other, key
                                ));
                            }
                        }
                    }
                    let spec = build_dependency_spec(
                        key,
                        dep_path,
                        dep_git,
                        dep_rev,
                        dep_branch,
                        dep_tag,
                        dep_subdir,
                        dep_entry,
                        &format!("mora.toml baris {}", line_no),
                    )?;
                    dependencies.insert(key.to_string(), spec);
                } else {
                    let path = parse_toml_str(val, line_no)?;
                    dependencies.insert(
                        key.to_string(),
                        DependencySpec {
                            name: key.to_string(),
                            source: DependencySource::Path(path),
                            entry: None,
                        },
                    );
                }
            }
        }
    }

    let pkg_name = name
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "mora.toml wajib memiliki `[package] name = \"...\"`".to_string())?;

    Ok(MoraManifest {
        package: PackageMeta {
            name: pkg_name,
            version,
            entry,
            description,
        },
        dependencies,
    })
}

fn validate_git_url(url: &str, ctx: &str, dep_name: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "{}: URL git untuk dependency '{}' tidak boleh kosong",
            ctx, dep_name
        ));
    }
    if trimmed.starts_with('-')
        || trimmed.chars().any(|c| c == '\0' || c == '\n' || c == '\r')
    {
        return Err(format!(
            "{}: URL git '{}' untuk dependency '{}' tidak valid",
            ctx, trimmed, dep_name
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_git_ref(raw: &str, kind: &str, ctx: &str, dep_name: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "{}: {} git untuk dependency '{}' tidak boleh kosong",
            ctx, kind, dep_name
        ));
    }
    if trimmed.starts_with('-')
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(format!(
            "{}: {} git '{}' untuk dependency '{}' tidak valid",
            ctx, kind, trimmed, dep_name
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_rel_subdir(raw: &str, ctx: &str, dep_name: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.chars().any(|c| c.is_control())
        || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
    {
        return Err(format!(
            "{}: subdir '{}' pada dependency '{}' harus path relatif yang valid",
            ctx, trimmed, dep_name
        ));
    }
    let p = Path::new(trimmed);
    for comp in p.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(format!(
                "{}: subdir '{}' pada dependency '{}' tidak boleh keluar dari repo ('..')",
                ctx, trimmed, dep_name
            ));
        }
    }
    Ok(trimmed.replace('\\', "/"))
}

#[allow(clippy::too_many_arguments)]
fn build_dependency_spec(
    name: &str,
    path: Option<String>,
    git: Option<String>,
    rev: Option<String>,
    branch: Option<String>,
    tag: Option<String>,
    subdir: Option<String>,
    entry: Option<String>,
    ctx: &str,
) -> Result<DependencySpec, String> {
    match (path, git) {
        (Some(_), Some(_)) => Err(format!(
            "{}: dependency '{}' tidak boleh memiliki `path` dan `git` sekaligus",
            ctx, name
        )),
        (None, None) => Err(format!(
            "{}: dependency '{}' wajib memiliki `path = \"...\"` atau `git = \"...\"`",
            ctx, name
        )),
        (Some(p), None) => {
            if rev.is_some() || branch.is_some() || tag.is_some() || subdir.is_some() {
                return Err(format!(
                    "{}: field `rev`/`branch`/`tag`/`subdir` pada '{}' hanya berlaku untuk dependency `git`",
                    ctx, name
                ));
            }
            if p.trim().is_empty() {
                return Err(format!(
                    "{}: path dependency '{}' tidak boleh kosong",
                    ctx, name
                ));
            }
            Ok(DependencySpec {
                name: name.to_string(),
                source: DependencySource::Path(p.trim().to_string()),
                entry: entry.map(|s| s.trim().to_string()),
            })
        }
        (None, Some(g)) => {
            let url = validate_git_url(&g, ctx, name)?;
            let ref_count = [rev.is_some(), branch.is_some(), tag.is_some()]
                .into_iter()
                .filter(|b| *b)
                .count();
            if ref_count > 1 {
                return Err(format!(
                    "{}: dependency git '{}' hanya boleh menentukan salah satu dari `rev`, `branch`, atau `tag`",
                    ctx, name
                ));
            }
            let rev = rev
                .map(|r| validate_git_ref(&r, "rev", ctx, name))
                .transpose()?;
            let branch = branch
                .map(|b| validate_git_ref(&b, "branch", ctx, name))
                .transpose()?;
            let tag = tag
                .map(|t| validate_git_ref(&t, "tag", ctx, name))
                .transpose()?;
            let subdir = subdir
                .map(|s| validate_rel_subdir(&s, ctx, name))
                .transpose()?;
            Ok(DependencySpec {
                name: name.to_string(),
                source: DependencySource::Git {
                    url,
                    rev,
                    branch,
                    tag,
                    subdir,
                },
                entry: entry.map(|s| s.trim().to_string()),
            })
        }
    }
}

fn escape_toml_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn render_manifest(m: &MoraManifest) -> String {
    let mut out = String::new();
    out.push_str("[package]\n");
    out.push_str(&format!("name = \"{}\"\n", escape_toml_str(&m.package.name)));
    out.push_str(&format!(
        "version = \"{}\"\n",
        escape_toml_str(&m.package.version)
    ));
    out.push_str(&format!(
        "entry = \"{}\"\n",
        escape_toml_str(&m.package.entry)
    ));
    if !m.package.description.is_empty() {
        out.push_str(&format!(
            "description = \"{}\"\n",
            escape_toml_str(&m.package.description)
        ));
    }
    out.push_str("\n[dependencies]\n");
    for (name, dep) in &m.dependencies {
        let mut fields = Vec::new();
        match &dep.source {
            DependencySource::Path(p) => {
                fields.push(format!("path = \"{}\"", escape_toml_str(p)));
            }
            DependencySource::Git {
                url,
                rev,
                branch,
                tag,
                subdir,
            } => {
                fields.push(format!("git = \"{}\"", escape_toml_str(url)));
                if let Some(r) = rev {
                    fields.push(format!("rev = \"{}\"", escape_toml_str(r)));
                }
                if let Some(b) = branch {
                    fields.push(format!("branch = \"{}\"", escape_toml_str(b)));
                }
                if let Some(t) = tag {
                    fields.push(format!("tag = \"{}\"", escape_toml_str(t)));
                }
                if let Some(s) = subdir {
                    fields.push(format!("subdir = \"{}\"", escape_toml_str(s)));
                }
            }
        }
        if let Some(ref e) = dep.entry {
            fields.push(format!("entry = \"{}\"", escape_toml_str(e)));
        }
        out.push_str(&format!("{} = {{ {} }}\n", name, fields.join(", ")));
    }
    out
}

pub fn load_manifest(path: &Path) -> Result<MoraManifest, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("gagal membaca manifest '{}': {}", path.display(), e))?;
    parse_manifest(&raw)
}

pub fn is_path_import(raw_spec: &str) -> bool {
    raw_spec.starts_with("./")
        || raw_spec.starts_with("../")
        || raw_spec.starts_with('/')
        || (cfg!(windows)
            && raw_spec.len() >= 2
            && raw_spec.as_bytes()[1] == b':')
}

fn git_cache_root(cache_override: Option<&Path>) -> PathBuf {
    if let Some(dir) = cache_override {
        return dir.to_path_buf();
    }
    if let Ok(p) = std::env::var("MORA_PKG_CACHE") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(home) = std::env::var("MORA_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("git");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".mora").join("git");
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".mora").join("git");
        }
    }
    std::env::temp_dir().join("mora-git-cache")
}

fn git_repo_slug(dep_name: &str, url: &str) -> String {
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
    let digest = sha256_hex(url.as_bytes());
    let short_hash = digest.get(..16).unwrap_or(&digest);
    format!("{}-{}", sanitized, short_hash)
}

fn run_git_cmd(args: &[&str], index_override: Option<&Path>, ctx: &str) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).env("GIT_TERMINAL_PROMPT", "0");
    if let Some(idx_path) = index_override {
        cmd.env("GIT_INDEX_FILE", idx_path);
    }
    let output = cmd.output().map_err(|e| {
        format!(
            "gagal menjalankan `git` untuk {} ({}): pastikan `git` terpasang dan berada di PATH",
            ctx, e
        )
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!(
            "perintah `git` gagal saat {}: {}",
            ctx,
            if stderr.is_empty() {
                format!("exit code {:?}", output.status.code())
            } else {
                stderr
            }
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn apply_git_subdir(root: &Path, subdir: Option<&str>, dep_name: &str) -> Result<PathBuf, String> {
    match subdir {
        Some(sub) => {
            let joined = normalize_path(&root.join(sub));
            if !joined.is_dir() {
                return Err(format!(
                    "subdir '{}' pada dependency git '{}' tidak ditemukan di '{}'",
                    sub,
                    dep_name,
                    joined.display()
                ));
            }
            Ok(joined)
        }
        None => Ok(root.to_path_buf()),
    }
}

fn fetch_bare_repo(repo_dir: &Path, dep_name: &str) -> Result<(), String> {
    let repo_str = repo_dir.to_string_lossy();
    run_git_cmd(
        &[
            "--git-dir",
            repo_str.as_ref(),
            "fetch",
            "--prune",
            "--tags",
            "origin",
            "+refs/heads/*:refs/heads/*",
            "+refs/tags/*:refs/tags/*",
        ],
        None,
        &format!("fetch dependency git '{}'", dep_name),
    )?;
    Ok(())
}

fn resolve_git_commit(
    repo_dir: &Path,
    rev: Option<&str>,
    branch: Option<&str>,
    tag: Option<&str>,
) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(r) = rev {
        candidates.push(format!("{}^{{commit}}", r));
    } else if let Some(t) = tag {
        candidates.push(format!("refs/tags/{}^{{commit}}", t));
        candidates.push(format!("{}^{{commit}}", t));
    } else if let Some(b) = branch {
        candidates.push(format!("refs/heads/{}^{{commit}}", b));
        candidates.push(format!("refs/remotes/origin/{}^{{commit}}", b));
    } else {
        candidates.push("HEAD^{commit}".to_string());
    }

    let repo_str = repo_dir.to_string_lossy();
    for cand in candidates {
        if let Ok(sha) = run_git_cmd(
            &[
                "--git-dir",
                repo_str.as_ref(),
                "rev-parse",
                "--verify",
                "--quiet",
                &cand,
            ],
            None,
            "resolve commit",
        ) {
            let trimmed = sha.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn resolve_git_root(
    dep_name: &str,
    url: &str,
    rev: Option<&str>,
    branch: Option<&str>,
    tag: Option<&str>,
    subdir: Option<&str>,
    locked_pin: Option<&LockedDep>,
    refresh: bool,
    cache_override: Option<&Path>,
) -> Result<(PathBuf, String), String> {
    let requested_ref = if let Some(r) = rev {
        Some(format!("rev:{}", r))
    } else if let Some(b) = branch {
        Some(format!("branch:{}", b))
    } else {
        tag.map(|t| format!("tag:{}", t))
    };

    let cache_root = git_cache_root(cache_override);
    let slug = git_repo_slug(dep_name, url);
    let repos_dir = cache_root.join("repos");
    let checkouts_dir = cache_root.join("checkouts");
    let repo_dir = repos_dir.join(&slug);

    let mut effective_rev = rev.map(str::to_string);
    if !refresh && effective_rev.is_none() {
        if let Some(pin) = locked_pin {
            if pin.source_kind == "git"
                && pin.git.as_deref() == Some(url)
                && pin.git_ref == requested_ref
            {
                if let Some(ref pinned_sha) = pin.rev {
                    let short_sha = pinned_sha.get(..12).unwrap_or(pinned_sha);
                    let checkout_dir = checkouts_dir.join(format!("{}-{}", slug, short_sha));
                    let marker = checkout_dir.join(".mora-checked-out");
                    if let Ok(existing) = fs::read_to_string(&marker) {
                        if existing.trim() == pinned_sha.as_str() {
                            let root = apply_git_subdir(&checkout_dir, subdir, dep_name)?;
                            return Ok((root, pinned_sha.clone()));
                        }
                    }
                    effective_rev = Some(pinned_sha.clone());
                }
            }
        }
    }

    let mut did_fetch = false;
    if !repo_dir.exists() {
        fs::create_dir_all(&repos_dir).map_err(|e| {
            format!(
                "gagal membuat direktori cache git '{}': {}",
                repos_dir.display(),
                e
            )
        })?;
        let seq = GIT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let staging_repo = repos_dir.join(format!("{}.tmp.{}.{}", slug, std::process::id(), seq));
        let _ = fs::remove_dir_all(&staging_repo);
        let staging_str = staging_repo.to_string_lossy().into_owned();
        if let Err(err) = run_git_cmd(
            &["clone", "--bare", "--", url, &staging_str],
            None,
            &format!("clone dependency git '{}' ({})", dep_name, url),
        ) {
            let _ = fs::remove_dir_all(&staging_repo);
            return Err(err);
        }
        if fs::rename(&staging_repo, &repo_dir).is_err() {
            let _ = fs::remove_dir_all(&staging_repo);
            if !repo_dir.exists() {
                return Err(format!(
                    "gagal memindahkan cache bare repo '{}' ke '{}'",
                    staging_repo.display(),
                    repo_dir.display()
                ));
            }
        }
        did_fetch = true;
    } else if refresh {
        fetch_bare_repo(&repo_dir, dep_name)?;
        did_fetch = true;
    }

    let sha = match resolve_git_commit(&repo_dir, effective_rev.as_deref(), branch, tag) {
        Some(s) => s,
        None => {
            if !did_fetch {
                fetch_bare_repo(&repo_dir, dep_name)?;
                resolve_git_commit(&repo_dir, effective_rev.as_deref(), branch, tag)
            } else {
                None
            }
            .ok_or_else(|| {
                format!(
                    "gagal menemukan commit/ref git untuk dependency '{}' ({}, rev/branch/tag={:?})",
                    dep_name, url, requested_ref
                )
            })?
        }
    };

    let short_sha = sha.get(..12).unwrap_or(&sha);
    let checkout_dir = checkouts_dir.join(format!("{}-{}", slug, short_sha));
    let marker = checkout_dir.join(".mora-checked-out");
    let already_ready = fs::read_to_string(&marker)
        .map(|s| s.trim() == sha.as_str())
        .unwrap_or(false);

    if !already_ready {
        fs::create_dir_all(&checkouts_dir).map_err(|e| {
            format!(
                "gagal membuat direktori checkout '{}': {}",
                checkouts_dir.display(),
                e
            )
        })?;
        let seq = GIT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let staging_dir = checkouts_dir.join(format!(
            "{}-{}.tmp.{}.{}",
            slug,
            short_sha,
            std::process::id(),
            seq
        ));
        let temp_idx = checkouts_dir.join(format!(
            "{}-{}.idx.{}.{}",
            slug,
            short_sha,
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&staging_dir);
        let _ = fs::remove_file(&temp_idx);
        fs::create_dir_all(&staging_dir).map_err(|e| {
            format!(
                "gagal membuat staging checkout '{}': {}",
                staging_dir.display(),
                e
            )
        })?;

        let repo_str = repo_dir.to_string_lossy().into_owned();
        let stage_str = staging_dir.to_string_lossy().into_owned();
        let res = run_git_cmd(
            &[
                "-c",
                "core.autocrlf=false",
                "--git-dir",
                &repo_str,
                "--work-tree",
                &stage_str,
                "checkout",
                "--force",
                &sha,
                "--",
                ".",
            ],
            Some(&temp_idx),
            &format!("checkout commit '{}' untuk '{}'", short_sha, dep_name),
        );
        let _ = fs::remove_file(&temp_idx);
        if let Err(err) = res {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err);
        }
        if let Err(e) = fs::write(staging_dir.join(".mora-checked-out"), format!("{}\n", sha)) {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(format!(
                "gagal menulis penanda checkout '{}': {}",
                staging_dir.display(),
                e
            ));
        }
        if fs::rename(&staging_dir, &checkout_dir).is_err() {
            let _ = fs::remove_dir_all(&staging_dir);
            let raced_ok = fs::read_to_string(&marker)
                .map(|s| s.trim() == sha.as_str())
                .unwrap_or(false);
            if !raced_ok {
                return Err(format!(
                    "gagal memindahkan checkout '{}' ke '{}'",
                    staging_dir.display(),
                    checkout_dir.display()
                ));
            }
        }
    }

    let root = apply_git_subdir(&checkout_dir, subdir, dep_name)?;
    Ok((root, sha))
}

fn resolve_dep_root_with_cache(
    dep_name: &str,
    dep: &DependencySpec,
    manifest_dir: &Path,
    lock_map: Option<&BTreeMap<String, LockedDep>>,
    refresh: bool,
    cache_override: Option<&Path>,
) -> Result<(PathBuf, Option<String>), String> {
    match &dep.source {
        DependencySource::Path(raw_path) => {
            let dep_root = normalize_path(&manifest_dir.join(raw_path));
            if !dep_root.exists() {
                return Err(format!(
                    "lokasi paket dependensi '{}' ('{}') tidak ditemukan",
                    dep_name,
                    dep_root.display()
                ));
            }
            Ok((dep_root, None))
        }
        DependencySource::Git {
            url,
            rev,
            branch,
            tag,
            subdir,
        } => {
            let pin = lock_map.and_then(|m| m.get(dep_name));
            let (root, sha) = resolve_git_root(
                dep_name,
                url,
                rev.as_deref(),
                branch.as_deref(),
                tag.as_deref(),
                subdir.as_deref(),
                pin,
                refresh,
                cache_override,
            )?;
            Ok((root, Some(sha)))
        }
    }
}

fn resolve_entry_inside_root(
    dep_name: &str,
    dep: &DependencySpec,
    dep_root: &Path,
    subpath: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(sub) = subpath {
        if dep_root.is_file() {
            return Err(format!(
                "tidak bisa mengimpor submodul '{}/{}' karena dependensi '{}' mengarah ke satu file",
                dep_name, sub, dep_name
            ));
        }
        let mut candidates = vec![dep_root.join(sub)];
        if !sub.ends_with(".mr") {
            candidates.push(dep_root.join(format!("{}.mr", sub)));
        }
        candidates.push(dep_root.join("src").join(sub));
        if !sub.ends_with(".mr") {
            candidates.push(dep_root.join("src").join(format!("{}.mr", sub)));
        }
        for cand in candidates {
            if cand.is_file() {
                return Ok(normalize_path(&cand));
            }
        }
        return Err(format!(
            "submodul '{}/{}' tidak ditemukan di dalam '{}'",
            dep_name,
            sub,
            dep_root.display()
        ));
    }

    if dep_root.is_file() {
        return Ok(dep_root.to_path_buf());
    }

    if let Some(ref custom_entry) = dep.entry {
        let p = normalize_path(&dep_root.join(custom_entry));
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!(
            "entry '{}' untuk paket '{}' tidak ditemukan di '{}'",
            custom_entry,
            dep_name,
            p.display()
        ));
    }

    let sub_toml = dep_root.join("mora.toml");
    if sub_toml.is_file() {
        let sub_m = load_manifest(&sub_toml)?;
        let p = normalize_path(&dep_root.join(&sub_m.package.entry));
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!(
            "entry '{}' yang tercatat di '{}' tidak ditemukan",
            sub_m.package.entry,
            sub_toml.display()
        ));
    }

    for rel in ["src/lib.mr", "lib.mr", "src/main.mr", "main.mr"] {
        let cand = dep_root.join(rel);
        if cand.is_file() {
            return Ok(normalize_path(&cand));
        }
    }

    Err(format!(
        "entry file paket '{}' tidak ditemukan di '{}' (tambahkan `mora.toml` atau `src/lib.mr`)",
        dep_name,
        dep_root.display()
    ))
}

pub fn resolve_package_import(from_dir: &Path, raw_spec: &str) -> Result<Option<PathBuf>, String> {
    resolve_package_import_with_cache(from_dir, raw_spec, None)
}

pub fn resolve_package_import_with_cache(
    from_dir: &Path,
    raw_spec: &str,
    cache_override: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    if is_path_import(raw_spec) {
        return Ok(None);
    }
    let (pkg_name, subpath) = match raw_spec.split_once('/') {
        Some((p, sub)) => (p.trim(), Some(sub.trim())),
        None => (raw_spec.trim(), None),
    };
    if pkg_name.is_empty() {
        return Err(format!("spesifikasi import paket tidak valid: '{}'", raw_spec));
    }

    let manifest_path = find_manifest(from_dir).ok_or_else(|| {
        format!(
            "import paket '{}' membutuhkan file `mora.toml` di proyek atau direktori induk (buat lewat `mora init`, atau gunakan import relatif `import \"./path.mr\"`)",
            raw_spec
        )
    })?;
    let manifest = load_manifest(&manifest_path)?;
    let dep = manifest.dependencies.get(pkg_name).ok_or_else(|| {
        format!(
            "paket '{}' belum terdaftar di [dependencies] dalam '{}' (tambahkan lewat `mora pkg add {} --path <dir>` atau `--git <url>`)",
            pkg_name,
            manifest_path.display(),
            pkg_name
        )
    })?;
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let lock_map = load_lockfile(manifest_dir);
    let (dep_root, _) = resolve_dep_root_with_cache(
        pkg_name,
        dep,
        manifest_dir,
        lock_map.as_ref(),
        false,
        cache_override,
    )?;
    let resolved = resolve_entry_inside_root(pkg_name, dep, &dep_root, subpath)?;
    Ok(Some(resolved))
}

pub fn init_project(dir: &Path, pkg_name: Option<&str>) -> Result<PathBuf, String> {
    let abs_dir = abs_norm(dir);
    let manifest_path = abs_dir.join("mora.toml");
    if manifest_path.exists() {
        return Err(format!(
            "file '{}' sudah ada; batalkan inisialisasi agar tidak menimpa manifest",
            manifest_path.display()
        ));
    }

    let derived_name = abs_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mora_app")
        .to_string();
    let name = pkg_name.unwrap_or(&derived_name).trim().to_string();
    if name.is_empty() {
        return Err("nama paket pada `mora init` tidak boleh kosong".to_string());
    }

    fs::create_dir_all(abs_dir.join("src")).map_err(|e| {
        format!(
            "gagal membuat direktori '{}': {}",
            abs_dir.join("src").display(),
            e
        )
    })?;

    let manifest = MoraManifest {
        package: PackageMeta {
            name: name.clone(),
            version: "0.1.0".to_string(),
            entry: "src/main.mr".to_string(),
            description: String::new(),
        },
        dependencies: BTreeMap::new(),
    };
    fs::write(&manifest_path, render_manifest(&manifest))
        .map_err(|e| format!("gagal menulis '{}': {}", manifest_path.display(), e))?;

    let main_mr = abs_dir.join("src/main.mr");
    if !main_mr.exists() {
        let starter = format!(
            "fn main() {{\n    print(\"Hello from {}!\")\n}}\n",
            escape_toml_str(&name)
        );
        fs::write(&main_mr, starter)
            .map_err(|e| format!("gagal menulis '{}': {}", main_mr.display(), e))?;
    }

    Ok(manifest_path)
}

pub fn add_dependency(
    manifest_path: &Path,
    name: &str,
    dep_path: &str,
    entry: Option<&str>,
) -> Result<(), String> {
    let spec = build_dependency_spec(
        name.trim(),
        Some(dep_path.to_string()),
        None,
        None,
        None,
        None,
        None,
        entry.map(str::to_string),
        "mora pkg add",
    )?;
    add_dependency_spec_with_cache(manifest_path, spec, None)
}

pub fn add_dependency_spec(manifest_path: &Path, spec: DependencySpec) -> Result<(), String> {
    add_dependency_spec_with_cache(manifest_path, spec, None)
}

pub fn add_dependency_spec_with_cache(
    manifest_path: &Path,
    mut spec: DependencySpec,
    cache_override: Option<&Path>,
) -> Result<(), String> {
    let dep_name = spec.name.trim().to_string();
    if dep_name.is_empty() || dep_name.contains('/') || dep_name.contains('\\') {
        return Err(format!("nama paket dependensi tidak valid: '{}'", spec.name));
    }
    spec.name = dep_name.clone();
    let validated = match &spec.source {
        DependencySource::Path(p) => build_dependency_spec(
            &dep_name,
            Some(p.clone()),
            None,
            None,
            None,
            None,
            None,
            spec.entry.clone(),
            "mora pkg add",
        )?,
        DependencySource::Git {
            url,
            rev,
            branch,
            tag,
            subdir,
        } => build_dependency_spec(
            &dep_name,
            None,
            Some(url.clone()),
            rev.clone(),
            branch.clone(),
            tag.clone(),
            subdir.clone(),
            spec.entry.clone(),
            "mora pkg add",
        )?,
    };

    let mut manifest = load_manifest(manifest_path)?;
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let (dep_root, _) = resolve_dep_root_with_cache(
        &dep_name,
        &validated,
        manifest_dir,
        None,
        true,
        cache_override,
    )?;
    let _ = resolve_entry_inside_root(&dep_name, &validated, &dep_root, None)?;
    manifest.dependencies.insert(dep_name, validated);
    fs::write(manifest_path, render_manifest(&manifest))
        .map_err(|e| format!("gagal memperbarui '{}': {}", manifest_path.display(), e))
}

pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (slot, &b) in w.iter_mut().take(16).zip(block.as_chunks::<4>().0.iter()) {
            *slot = u32::from_be_bytes(b);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{:08x}", word));
    }
    hex
}

pub fn parse_lockfile(src: &str) -> Result<BTreeMap<String, LockedDep>, String> {
    let mut out = BTreeMap::new();
    let mut cur_name: Option<String> = None;
    let mut cur_source: Option<String> = None;
    let mut cur_path: Option<String> = None;
    let mut cur_git: Option<String> = None;
    let mut cur_ref: Option<String> = None;
    let mut cur_rev: Option<String> = None;
    let mut cur_subdir: Option<String> = None;
    let mut cur_entry: Option<String> = None;
    let mut cur_sha256: Option<String> = None;
    let mut in_pkg = false;

    let flush_pkg = |out: &mut BTreeMap<String, LockedDep>,
                     in_pkg: bool,
                     name: &mut Option<String>,
                     source: &mut Option<String>,
                     path: &mut Option<String>,
                     git: &mut Option<String>,
                     git_ref: &mut Option<String>,
                     rev: &mut Option<String>,
                     subdir: &mut Option<String>,
                     entry: &mut Option<String>,
                     sha256: &mut Option<String>|
     -> Result<(), String> {
        if !in_pkg {
            return Ok(());
        }
        let n = name
            .take()
            .ok_or_else(|| "mora.lock: entri [[package]] tanpa `name`".to_string())?;
        let e = entry
            .take()
            .ok_or_else(|| format!("mora.lock: paket '{}' tanpa `entry`", n))?;
        let s = sha256
            .take()
            .ok_or_else(|| format!("mora.lock: paket '{}' tanpa `sha256`", n))?;
        let p = path.take();
        let g = git.take();
        let kind = source.take().unwrap_or_else(|| {
            if g.is_some() {
                "git".to_string()
            } else {
                "path".to_string()
            }
        });
        out.insert(
            n.clone(),
            LockedDep {
                name: n,
                source_kind: kind,
                path: p,
                git: g,
                git_ref: git_ref.take(),
                rev: rev.take(),
                subdir: subdir.take(),
                entry_rel: e,
                sha256: s,
            },
        );
        Ok(())
    };

    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_toml_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        if line == "[[package]]" {
            flush_pkg(
                &mut out,
                in_pkg,
                &mut cur_name,
                &mut cur_source,
                &mut cur_path,
                &mut cur_git,
                &mut cur_ref,
                &mut cur_rev,
                &mut cur_subdir,
                &mut cur_entry,
                &mut cur_sha256,
            )?;
            in_pkg = true;
            continue;
        }
        let Some((rk, rv)) = line.split_once('=') else {
            return Err(format!("mora.lock baris {}: sintaks tidak valid", line_no));
        };
        let key = rk.trim();
        let val = rv.trim();
        if !in_pkg {
            continue;
        }
        let sval = parse_toml_str(val, line_no)?;
        match key {
            "name" => cur_name = Some(sval),
            "source" => cur_source = Some(sval),
            "path" => cur_path = Some(sval),
            "git" => cur_git = Some(sval),
            "ref" => cur_ref = Some(sval),
            "rev" => cur_rev = Some(sval),
            "subdir" => cur_subdir = Some(sval),
            "entry" => cur_entry = Some(sval),
            "sha256" => cur_sha256 = Some(sval),
            _ => {}
        }
    }

    flush_pkg(
        &mut out,
        in_pkg,
        &mut cur_name,
        &mut cur_source,
        &mut cur_path,
        &mut cur_git,
        &mut cur_ref,
        &mut cur_rev,
        &mut cur_subdir,
        &mut cur_entry,
        &mut cur_sha256,
    )?;

    Ok(out)
}

fn load_lockfile(manifest_dir: &Path) -> Option<BTreeMap<String, LockedDep>> {
    let lock_path = manifest_dir.join("mora.lock");
    let raw = fs::read_to_string(lock_path).ok()?;
    parse_lockfile(&raw).ok()
}

pub fn write_lockfile(manifest_path: &Path) -> Result<(PathBuf, Vec<LockedDep>), String> {
    write_lockfile_with_cache(manifest_path, None)
}

pub fn write_lockfile_with_cache(
    manifest_path: &Path,
    cache_override: Option<&Path>,
) -> Result<(PathBuf, Vec<LockedDep>), String> {
    let root_manifest = load_manifest(manifest_path)?;
    let root_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let mut locked = BTreeMap::new();
    let mut visited = HashSet::new();

    fn collect_deps(
        manifest: &MoraManifest,
        manifest_dir: &Path,
        root_dir: &Path,
        visited: &mut HashSet<PathBuf>,
        locked: &mut BTreeMap<String, LockedDep>,
        cache_override: Option<&Path>,
    ) -> Result<(), String> {
        for (name, dep) in &manifest.dependencies {
            let (dep_root, resolved_sha) =
                resolve_dep_root_with_cache(name, dep, manifest_dir, None, true, cache_override)?;
            let entry_path = resolve_entry_inside_root(name, dep, &dep_root, None)?;
            let canon = fs::canonicalize(&entry_path).unwrap_or_else(|_| entry_path.clone());
            if !visited.insert(canon.clone()) {
                continue;
            }
            let bytes = fs::read(&entry_path).map_err(|e| {
                format!("gagal membaca file dependensi '{}': {}", entry_path.display(), e)
            })?;
            let hash = sha256_hex(&bytes);

            let dep_record = match &dep.source {
                DependencySource::Path(p) => {
                    let rel_entry = entry_path
                        .strip_prefix(root_dir)
                        .unwrap_or(&entry_path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    LockedDep {
                        name: name.clone(),
                        source_kind: "path".to_string(),
                        path: Some(p.clone()),
                        git: None,
                        git_ref: None,
                        rev: None,
                        subdir: None,
                        entry_rel: rel_entry,
                        sha256: hash,
                    }
                }
                DependencySource::Git {
                    url,
                    rev,
                    branch,
                    tag,
                    subdir,
                } => {
                    let rel_entry = entry_path
                        .strip_prefix(&dep_root)
                        .unwrap_or(&entry_path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    let git_ref = if let Some(r) = rev {
                        Some(format!("rev:{}", r))
                    } else if let Some(b) = branch {
                        Some(format!("branch:{}", b))
                    } else {
                        tag.as_ref().map(|t| format!("tag:{}", t))
                    };
                    LockedDep {
                        name: name.clone(),
                        source_kind: "git".to_string(),
                        path: None,
                        git: Some(url.clone()),
                        git_ref,
                        rev: resolved_sha,
                        subdir: subdir.clone(),
                        entry_rel: rel_entry,
                        sha256: hash,
                    }
                }
            };
            locked.insert(name.clone(), dep_record);

            let sub_manifest_path = dep_root.join("mora.toml");
            if sub_manifest_path.is_file() {
                let sub_m = load_manifest(&sub_manifest_path)?;
                collect_deps(
                    &sub_m,
                    &dep_root,
                    root_dir,
                    visited,
                    locked,
                    cache_override,
                )?;
            }
        }
        Ok(())
    }

    collect_deps(
        &root_manifest,
        root_dir,
        root_dir,
        &mut visited,
        &mut locked,
        cache_override,
    )?;

    let deps: Vec<LockedDep> = locked.into_values().collect();
    let mut lock_text = String::from("# Generated by `mora pkg lock`\nversion = 1\n");
    for d in &deps {
        lock_text.push_str(&format!(
            "\n[[package]]\nname = \"{}\"\nsource = \"{}\"\n",
            escape_toml_str(&d.name),
            escape_toml_str(&d.source_kind),
        ));
        if let Some(ref p) = d.path {
            lock_text.push_str(&format!("path = \"{}\"\n", escape_toml_str(p)));
        }
        if let Some(ref g) = d.git {
            lock_text.push_str(&format!("git = \"{}\"\n", escape_toml_str(g)));
        }
        if let Some(ref r) = d.git_ref {
            lock_text.push_str(&format!("ref = \"{}\"\n", escape_toml_str(r)));
        }
        if let Some(ref sha) = d.rev {
            lock_text.push_str(&format!("rev = \"{}\"\n", escape_toml_str(sha)));
        }
        if let Some(ref sub) = d.subdir {
            lock_text.push_str(&format!("subdir = \"{}\"\n", escape_toml_str(sub)));
        }
        lock_text.push_str(&format!(
            "entry = \"{}\"\nsha256 = \"{}\"\n",
            escape_toml_str(&d.entry_rel),
            d.sha256
        ));
    }

    let lock_path = root_dir.join("mora.lock");
    fs::write(&lock_path, lock_text)
        .map_err(|e| format!("gagal menulis '{}': {}", lock_path.display(), e))?;
    Ok((lock_path, deps))
}

#[derive(Debug)]
enum TomlNode {
    Table {
        fields: BTreeMap<String, TomlNode>,
        defined_via_header: bool,
        defined_via_dotted: bool,
    },
    ArrayOfTables(Vec<BTreeMap<String, TomlNode>>),
    Scalar(serde_json::Value),
}

impl TomlNode {
    fn new_table(defined_via_header: bool, defined_via_dotted: bool) -> Self {
        Self::Table {
            fields: BTreeMap::new(),
            defined_via_header,
            defined_via_dotted,
        }
    }

    fn into_json(self) -> serde_json::Value {
        match self {
            Self::Table { fields, .. } => {
                let mut map = serde_json::Map::new();
                for (k, v) in fields {
                    map.insert(k, v.into_json());
                }
                serde_json::Value::Object(map)
            }
            Self::ArrayOfTables(items) => {
                let arr = items
                    .into_iter()
                    .map(|fields| {
                        let mut map = serde_json::Map::new();
                        for (k, v) in fields {
                            map.insert(k, v.into_json());
                        }
                        serde_json::Value::Object(map)
                    })
                    .collect();
                serde_json::Value::Array(arr)
            }
            Self::Scalar(v) => v,
        }
    }
}

fn table_insert_dotted(
    mut table: &mut BTreeMap<String, TomlNode>,
    path: &[String],
    val: TomlNode,
    line: usize,
) -> Result<(), String> {
    let Some((leaf, parents)) = path.split_last() else {
        return Err(format!("baris {}: key TOML kosong", line));
    };
    for seg in parents {
        if !table.contains_key(seg) {
            table.insert(seg.clone(), TomlNode::new_table(false, true));
        }
        match table.get_mut(seg) {
            Some(TomlNode::Table {
                fields,
                defined_via_header,
                defined_via_dotted,
            }) => {
                if *defined_via_header {
                    return Err(format!(
                        "baris {}: tidak dapat memperluas tabel '{}' setelah header [..]",
                        line, seg
                    ));
                }
                *defined_via_dotted = true;
                table = fields;
            }
            Some(TomlNode::ArrayOfTables(_)) | Some(TomlNode::Scalar(_)) | None => {
                return Err(format!(
                    "baris {}: konflik tipe pada key '{}'",
                    line, seg
                ));
            }
        }
    }
    if table.contains_key(leaf) {
        return Err(format!("baris {}: key duplikat '{}'", line, leaf));
    }
    table.insert(leaf.clone(), val);
    Ok(())
}

fn resolve_table_header(
    mut table: &mut BTreeMap<String, TomlNode>,
    path: &[String],
    line: usize,
) -> Result<(), String> {
    let Some((leaf, parents)) = path.split_last() else {
        return Err(format!("baris {}: nama tabel TOML kosong", line));
    };
    for seg in parents {
        if !table.contains_key(seg) {
            table.insert(seg.clone(), TomlNode::new_table(false, false));
        }
        table = match table.get_mut(seg) {
            Some(TomlNode::Table { fields, .. }) => fields,
            Some(TomlNode::ArrayOfTables(items)) => items.last_mut().ok_or_else(|| {
                format!("baris {}: array of tables '{}' kosong", line, seg)
            })?,
            _ => {
                return Err(format!(
                    "baris {}: '{}' bukan tabel sehingga tidak dapat dibuka sub-tabel",
                    line, seg
                ));
            }
        };
    }
    if !table.contains_key(leaf) {
        table.insert(leaf.clone(), TomlNode::new_table(true, false));
        return Ok(());
    }
    match table.get_mut(leaf) {
        Some(TomlNode::Table {
            defined_via_header,
            defined_via_dotted,
            ..
        }) => {
            if *defined_via_header || *defined_via_dotted {
                return Err(format!(
                    "baris {}: tabel '{}' sudah didefinisikan sebelumnya",
                    line,
                    path.join(".")
                ));
            }
            *defined_via_header = true;
            Ok(())
        }
        _ => Err(format!(
            "baris {}: tidak dapat mendefinisikan ulang '{}' sebagai tabel",
            line,
            path.join(".")
        )),
    }
}

fn resolve_array_table_header(
    mut table: &mut BTreeMap<String, TomlNode>,
    path: &[String],
    line: usize,
) -> Result<(), String> {
    let Some((leaf, parents)) = path.split_last() else {
        return Err(format!("baris {}: nama [[array_of_tables]] kosong", line));
    };
    for seg in parents {
        if !table.contains_key(seg) {
            table.insert(seg.clone(), TomlNode::new_table(false, false));
        }
        table = match table.get_mut(seg) {
            Some(TomlNode::Table { fields, .. }) => fields,
            Some(TomlNode::ArrayOfTables(items)) => items.last_mut().ok_or_else(|| {
                format!("baris {}: array of tables '{}' kosong", line, seg)
            })?,
            _ => {
                return Err(format!(
                    "baris {}: '{}' bukan tabel sehingga tidak dapat menampung [[{}]]",
                    line, seg, leaf
                ));
            }
        };
    }
    if !table.contains_key(leaf) {
        table.insert(leaf.clone(), TomlNode::ArrayOfTables(Vec::new()));
    }
    match table.get_mut(leaf) {
        Some(TomlNode::ArrayOfTables(items)) => {
            items.push(BTreeMap::new());
            Ok(())
        }
        _ => Err(format!(
            "baris {}: '{}' sudah didefinisikan bukan sebagai [[array_of_tables]]",
            line,
            path.join(".")
        )),
    }
}

fn navigate_table_mut<'a>(
    mut table: &'a mut BTreeMap<String, TomlNode>,
    path: &[String],
) -> Result<&'a mut BTreeMap<String, TomlNode>, String> {
    for seg in path {
        table = match table.get_mut(seg) {
            Some(TomlNode::Table { fields, .. }) => fields,
            Some(TomlNode::ArrayOfTables(items)) => items
                .last_mut()
                .ok_or_else(|| format!("array of tables '{}' kosong", seg))?,
            _ => return Err(format!("path tabel '{}' tidak valid", seg)),
        };
    }
    Ok(table)
}

struct TomlParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
}

impl<'a> TomlParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.src[self.pos..].starts_with(pat)
    }

    fn err(&self, msg: impl Into<String>) -> String {
        format!("baris {}: {}", self.line, msg.into())
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b == b' ' || b == b'\t' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn consume_newline(&mut self) -> bool {
        if self.starts_with("\r\n") {
            self.pos += 2;
            self.line += 1;
            true
        } else if self.peek() == Some(b'\n') {
            self.pos += 1;
            self.line += 1;
            true
        } else {
            false
        }
    }

    fn skip_comment_tail(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'#') {
            while let Some(b) = self.peek() {
                if b == b'\n' || b == b'\r' {
                    break;
                }
                if (b < 0x20 && b != b'\t') || b == 0x7f {
                    return Err(self.err("karakter kontrol ilegal di dalam komentar TOML"));
                }
                self.pos += 1;
            }
        }
        Ok(())
    }

    fn skip_multiline_ws(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws();
            self.skip_comment_tail()?;
            if !self.consume_newline() {
                if self.peek() == Some(b'\r') {
                    return Err(self.err("CR berdiri sendiri tanpa LF dalam TOML"));
                }
                break;
            }
        }
        Ok(())
    }

    fn expect_line_end(&mut self, ctx: &str) -> Result<(), String> {
        self.skip_ws();
        self.skip_comment_tail()?;
        if self.pos == self.bytes.len() || self.consume_newline() {
            Ok(())
        } else {
            Err(self.err(format!("karakter tak terduga setelah {}", ctx)))
        }
    }

    fn parse_escape(&mut self) -> Result<char, String> {
        let Some(ch) = self.src[self.pos..].chars().next() else {
            return Err(self.err("escape string tidak selesai di EOF"));
        };
        self.pos += ch.len_utf8();
        match ch {
            'b' => Ok('\u{0008}'),
            't' => Ok('\t'),
            'n' => Ok('\n'),
            'f' => Ok('\u{000C}'),
            'r' => Ok('\r'),
            '"' => Ok('"'),
            '\\' => Ok('\\'),
            'u' => self.parse_unicode_escape(4),
            'U' => self.parse_unicode_escape(8),
            other => Err(self.err(format!("urutan escape TOML tidak dikenal '\\{}'", other))),
        }
    }

    fn parse_unicode_escape(&mut self, digits: usize) -> Result<char, String> {
        if self.pos + digits > self.bytes.len() {
            return Err(self.err("escape unicode TOML terpotong"));
        }
        let hex = &self.src[self.pos..self.pos + digits];
        let code = u32::from_str_radix(hex, 16)
            .map_err(|_| self.err(format!("escape unicode tidak valid '{}'", hex)))?;
        let ch = char::from_u32(code)
            .ok_or_else(|| self.err(format!("kode skalar unicode tidak valid U+{:X}", code)))?;
        self.pos += digits;
        Ok(ch)
    }

    fn parse_basic_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                '\\' => {
                    self.pos += 1;
                    out.push(self.parse_escape()?);
                }
                '\n' | '\r' => {
                    return Err(format!("baris {}: string TOML tidak boleh multiline tanpa \"\"\"", start_line));
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di dalam string TOML"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!("baris {}: string TOML tidak ditutup", start_line))
    }

    fn parse_literal_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 1; // '\''
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '\'' => {
                    self.pos += 1;
                    return Ok(out);
                }
                '\n' | '\r' => {
                    return Err(format!("baris {}: literal string TOML tidak ditutup", start_line));
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di dalam literal string TOML"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!("baris {}: literal string TOML tidak ditutup", start_line))
    }

    fn parse_multiline_basic_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 3; // """
        let _ = self.consume_newline();
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            if self.starts_with("\"\"\"") {
                let mut qcount = 0usize;
                while self.pos < self.bytes.len() && self.bytes[self.pos] == b'"' {
                    self.pos += 1;
                    qcount += 1;
                }
                if qcount >= 6 {
                    return Err(self.err("terlalu banyak tanda kutip di penutup string multiline"));
                }
                for _ in 0..(qcount - 3) {
                    out.push('"');
                }
                return Ok(out);
            }
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '\\' => {
                    self.pos += 1;
                    // Line-ending backslash trims backslash + ws + newlines + leading ws on next line(s)
                    let saved_pos = self.pos;
                    self.skip_ws();
                    if self.consume_newline() {
                        loop {
                            self.skip_ws();
                            if !self.consume_newline() {
                                break;
                            }
                        }
                        continue;
                    }
                    self.pos = saved_pos;
                    out.push(self.parse_escape()?);
                }
                '\r' if self.starts_with("\r\n") => {
                    self.pos += 2;
                    self.line += 1;
                    out.push('\n');
                }
                '\r' => {
                    return Err(self.err("CR berdiri sendiri tanpa LF di string multiline"));
                }
                '\n' => {
                    self.pos += 1;
                    self.line += 1;
                    out.push('\n');
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di string multiline"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!(
            "baris {}: string multiline \"\"\" tidak ditutup",
            start_line
        ))
    }

    fn parse_multiline_literal_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 3; // '''
        let _ = self.consume_newline();
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            if self.starts_with("'''") {
                let mut qcount = 0usize;
                while self.pos < self.bytes.len() && self.bytes[self.pos] == b'\'' {
                    self.pos += 1;
                    qcount += 1;
                }
                if qcount >= 6 {
                    return Err(self.err("terlalu banyak tanda kutip tunggal di penutup string multiline"));
                }
                for _ in 0..(qcount - 3) {
                    out.push('\'');
                }
                return Ok(out);
            }
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '\r' if self.starts_with("\r\n") => {
                    self.pos += 2;
                    self.line += 1;
                    out.push('\n');
                }
                '\r' => {
                    return Err(self.err("CR berdiri sendiri tanpa LF di literal multiline"));
                }
                '\n' => {
                    self.pos += 1;
                    self.line += 1;
                    out.push('\n');
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di literal multiline"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!(
            "baris {}: literal multiline ''' tidak ditutup",
            start_line
        ))
    }

    fn parse_key_segment(&mut self) -> Result<String, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_basic_str(),
            Some(b'\'') => self.parse_literal_str(),
            Some(_) => {
                let start = self.pos;
                while let Some(b) = self.peek() {
                    if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                if self.pos == start {
                    return Err(self.err("key TOML diharapkan"));
                }
                Ok(self.src[start..self.pos].to_string())
            }
            None => Err(self.err("key TOML diharapkan sebelum EOF")),
        }
    }

    fn parse_key_path(&mut self) -> Result<Vec<String>, String> {
        let mut path = vec![self.parse_key_segment()?];
        loop {
            self.skip_ws();
            if self.peek() == Some(b'.') {
                self.pos += 1;
                path.push(self.parse_key_segment()?);
            } else {
                break;
            }
        }
        Ok(path)
    }

    fn strip_underscores_strict(&self, s: &str, radix: u32) -> Result<String, String> {
        if s.is_empty() || s.starts_with('_') || s.ends_with('_') || s.contains("__") {
            return Err(self.err(format!("format angka TOML tidak valid: '{}'", s)));
        }
        let mut out = String::with_capacity(s.len());
        let chars: Vec<char> = s.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if c == '_' {
                let prev_ok = i > 0 && chars[i - 1].is_digit(radix);
                let next_ok = i + 1 < chars.len() && chars[i + 1].is_digit(radix);
                if !prev_ok || !next_ok {
                    return Err(self.err(format!("underscore angka TOML tidak valid: '{}'", s)));
                }
                continue;
            }
            if !c.is_digit(radix) {
                return Err(self.err(format!("digit angka TOML tidak valid: '{}'", s)));
            }
            out.push(c);
        }
        Ok(out)
    }

    fn parse_number_token(&self, tok: &str) -> Result<serde_json::Value, String> {
        if matches!(tok, "inf" | "+inf" | "-inf" | "nan" | "+nan" | "-nan") {
            return Err(self.err(format!("angka float non-finite '{}' tidak didukung di nilai JSON/Mora", tok)));
        }
        if let Some(rest) = tok.strip_prefix("0x") {
            let cleaned = self.strip_underscores_strict(rest, 16)?;
            let n = i64::from_str_radix(&cleaned, 16)
                .map_err(|_| self.err(format!("integer heksadesimal overflow: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(serde_json::Number::from(n)));
        }
        if let Some(rest) = tok.strip_prefix("0o") {
            let cleaned = self.strip_underscores_strict(rest, 8)?;
            let n = i64::from_str_radix(&cleaned, 8)
                .map_err(|_| self.err(format!("integer oktal overflow: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(serde_json::Number::from(n)));
        }
        if let Some(rest) = tok.strip_prefix("0b") {
            let cleaned = self.strip_underscores_strict(rest, 2)?;
            let n = i64::from_str_radix(&cleaned, 2)
                .map_err(|_| self.err(format!("integer biner overflow: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(serde_json::Number::from(n)));
        }

        let (sign, unsigned) = if let Some(r) = tok.strip_prefix('+') {
            ("+", r)
        } else if let Some(r) = tok.strip_prefix('-') {
            ("-", r)
        } else {
            ("", tok)
        };

        let is_float = unsigned.contains('.') || unsigned.contains('e') || unsigned.contains('E');
        if is_float {
            if unsigned.starts_with('_') || unsigned.ends_with('_') || unsigned.contains("__") {
                return Err(self.err(format!("format float TOML tidak valid: '{}'", tok)));
            }
            let (mantissa, exp_opt) = if let Some((m, e)) = unsigned.split_once(['e', 'E']) {
                (m, Some(e))
            } else {
                (unsigned, None)
            };
            let mant_clean = if let Some((int_part, frac_part)) = mantissa.split_once('.') {
                let ic = self.strip_underscores_strict(int_part, 10)?;
                if ic.len() > 1 && ic.starts_with('0') {
                    return Err(self.err(format!("leading zero tidak valid pada float TOML: '{}'", tok)));
                }
                let fc = self.strip_underscores_strict(frac_part, 10)?;
                format!("{}.{}", ic, fc)
            } else {
                let ic = self.strip_underscores_strict(mantissa, 10)?;
                if ic.len() > 1 && ic.starts_with('0') {
                    return Err(self.err(format!("leading zero tidak valid pada float TOML: '{}'", tok)));
                }
                ic
            };
            let full = if let Some(exp_raw) = exp_opt {
                let (esign, edigits) = if let Some(r) = exp_raw.strip_prefix('+') {
                    ("+", r)
                } else if let Some(r) = exp_raw.strip_prefix('-') {
                    ("-", r)
                } else {
                    ("", exp_raw)
                };
                let ec = self.strip_underscores_strict(edigits, 10)?;
                format!("{}{}e{}{}", sign, mant_clean, esign, ec)
            } else {
                format!("{}{}", sign, mant_clean)
            };
            let f: f64 = full
                .parse()
                .map_err(|_| self.err(format!("float TOML tidak valid: '{}'", tok)))?;
            let num = serde_json::Number::from_f64(f)
                .ok_or_else(|| self.err(format!("float non-finite tidak didukung: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(num));
        }

        let cleaned = self.strip_underscores_strict(unsigned, 10)?;
        if cleaned.len() > 1 && cleaned.starts_with('0') {
            return Err(self.err(format!(
                "leading zero tidak diperbolehkan pada integer TOML: '{}'",
                tok
            )));
        }
        let full = format!("{}{}", sign, cleaned);
        let n: i64 = full
            .parse()
            .map_err(|_| self.err(format!("integer TOML tidak valid/overflow: '{}'", tok)))?;
        Ok(serde_json::Value::Number(serde_json::Number::from(n)))
    }

    fn parse_value(&mut self) -> Result<serde_json::Value, String> {
        self.skip_ws();
        if self.starts_with("\"\"\"") {
            return Ok(serde_json::Value::String(self.parse_multiline_basic_str()?));
        }
        if self.peek() == Some(b'"') {
            return Ok(serde_json::Value::String(self.parse_basic_str()?));
        }
        if self.starts_with("'''") {
            return Ok(serde_json::Value::String(self.parse_multiline_literal_str()?));
        }
        if self.peek() == Some(b'\'') {
            return Ok(serde_json::Value::String(self.parse_literal_str()?));
        }
        if self.peek() == Some(b'[') {
            return self.parse_array();
        }
        if self.peek() == Some(b'{') {
            return self.parse_inline_table();
        }

        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(
                b,
                b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}' | b'#'
            ) {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err("nilai TOML diharapkan"));
        }
        let tok = &self.src[start..self.pos];
        match tok {
            "true" => Ok(serde_json::Value::Bool(true)),
            "false" => Ok(serde_json::Value::Bool(false)),
            _ => self.parse_number_token(tok),
        }
    }

    fn parse_array(&mut self) -> Result<serde_json::Value, String> {
        let start_line = self.line;
        self.pos += 1; // '['
        let mut items = Vec::new();
        loop {
            self.skip_multiline_ws()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(serde_json::Value::Array(items));
            }
            if self.pos >= self.bytes.len() {
                return Err(format!("baris {}: array TOML '[' tidak ditutup", start_line));
            }
            items.push(self.parse_value()?);
            self.skip_multiline_ws()?;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(serde_json::Value::Array(items));
                }
                _ => {
                    return Err(self.err("koma ',' atau ']' diharapkan dalam array TOML"));
                }
            }
        }
    }

    fn parse_inline_table(&mut self) -> Result<serde_json::Value, String> {
        let start_line = self.line;
        self.pos += 1; // '{'
        let mut fields = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(TomlNode::Table {
                fields,
                defined_via_header: false,
                defined_via_dotted: false,
            }
            .into_json());
        }
        loop {
            self.skip_ws();
            if self.peek() == Some(b'\n') || self.peek() == Some(b'\r') || self.pos >= self.bytes.len() {
                return Err(format!("baris {}: inline table '{{...}}' harus berada pada satu baris dan ditutup", start_line));
            }
            let key_path = self.parse_key_path()?;
            self.skip_ws();
            if self.peek() != Some(b'=') {
                return Err(self.err("'=' diharapkan setelah key dalam inline table TOML"));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            table_insert_dotted(&mut fields, &key_path, TomlNode::Scalar(val), self.line)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(self.err("koma trailing tidak diizinkan dalam inline table TOML 1.0"));
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(TomlNode::Table {
                        fields,
                        defined_via_header: false,
                        defined_via_dotted: false,
                    }
                    .into_json());
                }
                _ => {
                    return Err(self.err("koma ',' atau '}' diharapkan dalam inline table TOML"));
                }
            }
        }
    }

    fn parse_document(&mut self) -> Result<serde_json::Value, String> {
        let mut root = BTreeMap::new();
        let mut current_path: Vec<String> = Vec::new();
        loop {
            self.skip_multiline_ws()?;
            if self.pos >= self.bytes.len() {
                break;
            }
            if self.starts_with("[[") {
                let hline = self.line;
                self.pos += 2;
                let path = self.parse_key_path()?;
                self.skip_ws();
                if !self.starts_with("]]") {
                    return Err(self.err("penutup ']]' diharapkan pada header array of tables"));
                }
                self.pos += 2;
                self.expect_line_end("header '[[...]]'")?;
                resolve_array_table_header(&mut root, &path, hline)?;
                current_path = path;
            } else if self.peek() == Some(b'[') {
                let hline = self.line;
                self.pos += 1;
                let path = self.parse_key_path()?;
                self.skip_ws();
                if self.peek() != Some(b']') {
                    return Err(self.err("penutup ']' diharapkan pada header tabel"));
                }
                self.pos += 1;
                self.expect_line_end("header '[...]'")?;
                resolve_table_header(&mut root, &path, hline)?;
                current_path = path;
            } else {
                let kline = self.line;
                let key_path = self.parse_key_path()?;
                self.skip_ws();
                if self.peek() != Some(b'=') {
                    return Err(self.err("'=' diharapkan setelah key TOML"));
                }
                self.pos += 1;
                let val = self.parse_value()?;
                self.expect_line_end("nilai TOML")?;
                let active_table = navigate_table_mut(&mut root, &current_path)?;
                table_insert_dotted(active_table, &key_path, TomlNode::Scalar(val), kline)?;
            }
        }
        Ok(TomlNode::Table {
            fields: root,
            defined_via_header: false,
            defined_via_dotted: false,
        }
        .into_json())
    }
}

pub fn parse_toml_to_json(src: &str) -> Result<serde_json::Value, String> {
    TomlParser::new(src).parse_document()
}

#[cfg(test)]
mod tests {
    use super::*;

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    struct PkgTmpDir(PathBuf);
    impl PkgTmpDir {
        fn new(tag: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("mora_pkg_{}_{}_{}", tag, std::process::id(), n));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for PkgTmpDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn path_to_file_url(dir: &Path) -> String {
        let s = dir.to_string_lossy().replace('\\', "/");
        if s.starts_with('/') {
            format!("file://{}", s)
        } else {
            format!("file:///{}", s)
        }
    }

    fn git_in(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=MoraTest", "-c", "user.email=test@mora.invalid", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn manifest_parse_render_and_sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let raw = r#"
# Project manifest
[package]
name = "agent_app"
version = "0.2.0"
entry = "src/app.mr"

[dependencies]
utils = { path = "./libs/utils", entry = "lib.mr" }
prompts = "./libs/prompts"
net = { git = "https://github.com/MuaraAI/net.git", tag = "v0.1.0", subdir = "pkg" }
"#;
        let parsed = parse_manifest(raw).unwrap();
        assert_eq!(parsed.package.name, "agent_app");
        assert_eq!(parsed.package.version, "0.2.0");
        assert_eq!(parsed.package.entry, "src/app.mr");
        assert_eq!(parsed.dependencies["utils"].entry.as_deref(), Some("lib.mr"));
        assert_eq!(
            parsed.dependencies["prompts"].path_str(),
            Some("./libs/prompts")
        );
        assert_eq!(
            parsed.dependencies["net"].source,
            DependencySource::Git {
                url: "https://github.com/MuaraAI/net.git".to_string(),
                rev: None,
                branch: None,
                tag: Some("v0.1.0".to_string()),
                subdir: Some("pkg".to_string()),
            }
        );

        let rendered = render_manifest(&parsed);
        let reparsed = parse_manifest(&rendered).unwrap();
        assert_eq!(parsed, reparsed);

        // Validation errors on invalid dependency combinations
        let invalid_cases = [
            "[package]\nname = \"a\"\n[dependencies]\nbad = { entry = \"lib.mr\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { path = \"./x\", git = \"https://example.com/a.git\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { path = \"./x\", tag = \"v1\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"https://example.com/a.git\", tag = \"v1\", branch = \"main\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"--upload-pack=evil\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"https://example.com/a.git\", tag = \"-evil\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"https://example.com/a.git\", subdir = \"../escape\" }\n",
        ];
        for bad in invalid_cases {
            assert!(parse_manifest(bad).is_err(), "expected error for:\n{}", bad);
        }
    }

    #[test]
    fn manifest_init_add_resolve_and_lock_roundtrip() {
        let tmp = PkgTmpDir::new("roundtrip");
        let app_dir = tmp.0.join("app");
        let manifest_path = init_project(&app_dir, Some("my_app")).unwrap();
        assert!(app_dir.join("src/main.mr").is_file());

        let lib_dir = app_dir.join("deps/vec_math");
        fs::create_dir_all(lib_dir.join("src")).unwrap();
        fs::write(
            lib_dir.join("mora.toml"),
            "[package]\nname = \"vec_math\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
        )
        .unwrap();
        fs::write(
            lib_dir.join("src/lib.mr"),
            "fn double(x: i64) -> i64 {\n    return x * 2\n}\n",
        )
        .unwrap();
        fs::write(
            lib_dir.join("src/extra.mr"),
            "fn triple(x: i64) -> i64 {\n    return x * 3\n}\n",
        )
        .unwrap();

        add_dependency(&manifest_path, "vec_math", "./deps/vec_math", None).unwrap();

        let src_dir = app_dir.join("src");
        let resolved_main = resolve_package_import(&src_dir, "vec_math")
            .unwrap()
            .unwrap();
        assert_eq!(resolved_main, normalize_path(&lib_dir.join("src/lib.mr")));

        let resolved_sub = resolve_package_import(&src_dir, "vec_math/extra")
            .unwrap()
            .unwrap();
        assert_eq!(resolved_sub, normalize_path(&lib_dir.join("src/extra.mr")));

        assert!(resolve_package_import(&src_dir, "./local.mr")
            .unwrap()
            .is_none());
        assert!(resolve_package_import(&src_dir, "missing_pkg").is_err());

        let (lock_path, deps) = write_lockfile(&manifest_path).unwrap();
        assert!(lock_path.is_file());
        assert_eq!(deps.len(), 1);
        assert_eq!(deps[0].sha256.len(), 64);
        assert_eq!(deps[0].source_kind, "path");
    }

    #[test]
    fn manifest_git_dependency_parse_resolve_lock_and_pinning() {
        let tmp = PkgTmpDir::new("git_deps");
        let cache_dir = tmp.0.join("git_cache");
        let upstream = tmp.0.join("upstream_repo");
        fs::create_dir_all(upstream.join("src")).unwrap();
        fs::create_dir_all(upstream.join("subpkg/src")).unwrap();

        git_in(&upstream, &["init", "-b", "main"]);
        fs::write(
            upstream.join("mora.toml"),
            "[package]\nname = \"gmath\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
        )
        .unwrap();
        fs::write(
            upstream.join("src/lib.mr"),
            "fn pkg_ver() -> i64 {\n    return 1\n}\n",
        )
        .unwrap();
        fs::write(
            upstream.join("subpkg/mora.toml"),
            "[package]\nname = \"subpkg\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
        )
        .unwrap();
        fs::write(
            upstream.join("subpkg/src/lib.mr"),
            "fn sub_val() -> i64 {\n    return 100\n}\n",
        )
        .unwrap();
        git_in(&upstream, &["add", "."]);
        git_in(&upstream, &["commit", "-m", "v1"]);
        git_in(&upstream, &["tag", "v0.1.0"]);
        let sha1 = git_in(&upstream, &["rev-parse", "HEAD"]);

        fs::write(
            upstream.join("src/lib.mr"),
            "fn pkg_ver() -> i64 {\n    return 2\n}\n",
        )
        .unwrap();
        git_in(&upstream, &["add", "src/lib.mr"]);
        git_in(&upstream, &["commit", "-m", "v2"]);
        let sha2 = git_in(&upstream, &["rev-parse", "HEAD"]);
        assert_ne!(sha1, sha2);

        let url = path_to_file_url(&upstream);
        let app_dir = tmp.0.join("app");
        let manifest_path = init_project(&app_dir, Some("git_consumer")).unwrap();
        let src_dir = app_dir.join("src");

        // 1. Tag resolution -> sha1
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gmath_tag".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: None,
                    branch: None,
                    tag: Some("v0.1.0".to_string()),
                    subdir: None,
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        let p_tag = resolve_package_import_with_cache(&src_dir, "gmath_tag", Some(&cache_dir))
            .unwrap()
            .unwrap();
        assert!(fs::read_to_string(&p_tag).unwrap().contains("return 1"));

        // 2. Explicit rev -> sha1
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gmath_rev".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: Some(sha1.clone()),
                    branch: None,
                    tag: None,
                    subdir: None,
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        let p_rev = resolve_package_import_with_cache(&src_dir, "gmath_rev", Some(&cache_dir))
            .unwrap()
            .unwrap();
        assert!(fs::read_to_string(&p_rev).unwrap().contains("return 1"));

        // 3. Branch + subdir -> sha2
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gmath_branch".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: None,
                    branch: Some("main".to_string()),
                    tag: None,
                    subdir: None,
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gsub".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: None,
                    branch: Some("main".to_string()),
                    tag: None,
                    subdir: Some("subpkg".to_string()),
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        let p_sub = resolve_package_import_with_cache(&src_dir, "gsub", Some(&cache_dir))
            .unwrap()
            .unwrap();
        assert!(fs::read_to_string(&p_sub).unwrap().contains("return 100"));

        // 4. Write lockfile & verify sha256 + exact rev pinning without machine cache path leaks
        let (lock_path, locked_deps) =
            write_lockfile_with_cache(&manifest_path, Some(&cache_dir)).unwrap();
        assert_eq!(locked_deps.len(), 4);
        let lock_txt = fs::read_to_string(&lock_path).unwrap();
        assert!(
            !lock_txt.contains(cache_dir.to_string_lossy().as_ref()),
            "mora.lock must not leak local cache path: {}",
            lock_txt
        );
        let reparsed_lock = parse_lockfile(&lock_txt).unwrap();
        assert_eq!(reparsed_lock["gmath_branch"].rev.as_deref(), Some(sha2.as_str()));
        assert_eq!(reparsed_lock["gmath_branch"].entry_rel, "src/lib.mr");

        // 5. Upstream pushes commit 3 on main -> resolve still uses pinned sha2 until lock refresh
        fs::write(
            upstream.join("src/lib.mr"),
            "fn pkg_ver() -> i64 {\n    return 3\n}\n",
        )
        .unwrap();
        git_in(&upstream, &["add", "src/lib.mr"]);
        git_in(&upstream, &["commit", "-m", "v3"]);
        let sha3 = git_in(&upstream, &["rev-parse", "HEAD"]);

        let pinned_path =
            resolve_package_import_with_cache(&src_dir, "gmath_branch", Some(&cache_dir))
                .unwrap()
                .unwrap();
        assert!(fs::read_to_string(&pinned_path).unwrap().contains("return 2"));

        let (_, refreshed_deps) =
            write_lockfile_with_cache(&manifest_path, Some(&cache_dir)).unwrap();
        let b_dep = refreshed_deps
            .iter()
            .find(|d| d.name == "gmath_branch")
            .unwrap();
        assert_eq!(b_dep.rev.as_deref(), Some(sha3.as_str()));
        let updated_path =
            resolve_package_import_with_cache(&src_dir, "gmath_branch", Some(&cache_dir))
                .unwrap()
                .unwrap();
        assert!(fs::read_to_string(&updated_path).unwrap().contains("return 3"));
    }

    #[test]
    fn toml_parse_to_json_covers_tables_arrays_inline_escapes_and_errors() {
        let doc = r#"
# Top-level scalars and quoted/dotted keys
title = "Mora \"Agent\" \u0041"
raw_path = 'C:\Users\mora\bin'
enabled = true
retries = 1_000
hex_mode = 0x1a
oct_mode = 0o7_55
bin_mask = 0b1010_0101
lr = 1e-4
banner = """
line1 \
  joined
line2 ""quoted"""""
lit_multi = '''
raw\nkept
tail'''
meta.env = "prod"
meta.retries = 2

[server]
host = "127.0.0.1"
port = 8080
tags = [
    "api", # inline comment
    "v1",
]
limits = { max_conn = 32, tls.enabled = false }

[[workers]]
name = "alpha"
threads = 4

[workers.env]
ROLE = "primary"

[[workers]]
name = "beta"
threads = 8
"#;
        let v = parse_toml_to_json(doc).expect("valid toml parses cleanly");
        assert_eq!(v["title"], "Mora \"Agent\" A");
        assert_eq!(v["raw_path"], "C:\\Users\\mora\\bin");
        assert_eq!(v["enabled"], true);
        assert_eq!(v["retries"], 1000);
        assert_eq!(v["hex_mode"], 0x1a);
        assert_eq!(v["oct_mode"], 0o755);
        assert_eq!(v["bin_mask"], 0b1010_0101);
        assert!((v["lr"].as_f64().unwrap() - 1e-4).abs() < 1e-12);
        assert_eq!(v["banner"], "line1 joined\nline2 \"\"quoted\"\"");
        assert_eq!(v["lit_multi"], "raw\\nkept\ntail");
        assert_eq!(v["meta"]["env"], "prod");
        assert_eq!(v["meta"]["retries"], 2);
        assert_eq!(v["server"]["host"], "127.0.0.1");
        assert_eq!(v["server"]["port"], 8080);
        assert_eq!(v["server"]["tags"], serde_json::json!(["api", "v1"]));
        assert_eq!(v["server"]["limits"]["max_conn"], 32);
        assert_eq!(v["server"]["limits"]["tls"]["enabled"], false);
        assert_eq!(v["workers"].as_array().unwrap().len(), 2);
        assert_eq!(v["workers"][0]["name"], "alpha");
        assert_eq!(v["workers"][0]["env"]["ROLE"], "primary");
        assert_eq!(v["workers"][1]["name"], "beta");
        assert_eq!(v["workers"][1]["threads"], 8);

        // Error cases
        assert!(parse_toml_to_json("a = 1\na = 2").is_err());
        assert!(parse_toml_to_json("[a]\nx = 1\n[a]\ny = 2").is_err());
        assert!(parse_toml_to_json("a = { b = 1 }\n[a]\nc = 2").is_err());
        assert!(parse_toml_to_json("s = \"unclosed").is_err());
        assert!(parse_toml_to_json("n = 01").is_err());
    }
}
