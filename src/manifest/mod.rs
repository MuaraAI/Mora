// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod git;
mod lockfile;
mod registry;
mod scaffold;
mod toml_json;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicUsize;

pub use git::{resolve_package_import, resolve_package_import_with_cache};
pub use lockfile::{
    add_dependency, add_dependency_spec, add_dependency_spec_with_cache, parse_lockfile,
    write_lockfile, write_lockfile_with_cache,
};
pub use registry::{
    pack_package_bundle, publish_package, resolve_registry_url, MoraPackageBundle,
    MoraPackageFile, PublishReport, DEFAULT_REGISTRY_URL,
};
pub use scaffold::{init_project, init_project_with_template, InitTemplate};
pub use toml_json::parse_toml_to_json;

use git::{validate_git_ref, validate_git_url, validate_rel_subdir};
use registry::{validate_pkg_version, validate_registry_url};

pub(super) static GIT_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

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
    Registry {
        version: String,
        registry: Option<String>,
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
            DependencySource::Registry { version, registry } => match registry {
                Some(r) => format!("registry: {} ({})", version, r),
                None => format!("registry: {}", version),
            },
        }
    }

    pub fn path_str(&self) -> Option<&str> {
        match &self.source {
            DependencySource::Path(p) => Some(p.as_str()),
            DependencySource::Git { .. } | DependencySource::Registry { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeTargetConfig {
    pub sources: Vec<String>,
    pub include_dirs: Vec<String>,
    pub lib_dirs: Vec<String>,
    pub libs: Vec<String>,
    pub cflags: Vec<String>,
}

impl NativeTargetConfig {
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
            && self.include_dirs.is_empty()
            && self.lib_dirs.is_empty()
            && self.libs.is_empty()
            && self.cflags.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeManifestConfig {
    pub common: NativeTargetConfig,
    pub linux: NativeTargetConfig,
    pub macos: NativeTargetConfig,
    pub windows: NativeTargetConfig,
}

impl NativeManifestConfig {
    pub fn is_empty(&self) -> bool {
        self.common.is_empty()
            && self.linux.is_empty()
            && self.macos.is_empty()
            && self.windows.is_empty()
    }

    pub fn resolved_flags_for_target(&self, manifest_dir: &Path, target_os: &str) -> Vec<String> {
        let mut out = Vec::new();
        let target_cfg = match target_os {
            "linux" => Some(&self.linux),
            "macos" => Some(&self.macos),
            "windows" => Some(&self.windows),
            _ => None,
        };
        let layers: Vec<&NativeTargetConfig> = std::iter::once(&self.common)
            .chain(target_cfg)
            .collect();

        for layer in &layers {
            for s in &layer.sources {
                let p = if Path::new(s).is_absolute() {
                    PathBuf::from(s)
                } else {
                    normalize_path(&manifest_dir.join(s))
                };
                out.push(p.to_string_lossy().into_owned());
            }
            for inc in &layer.include_dirs {
                let p = if Path::new(inc).is_absolute() {
                    PathBuf::from(inc)
                } else {
                    normalize_path(&manifest_dir.join(inc))
                };
                out.push(format!("-I{}", p.display()));
            }
            for ld in &layer.lib_dirs {
                let p = if Path::new(ld).is_absolute() {
                    PathBuf::from(ld)
                } else {
                    normalize_path(&manifest_dir.join(ld))
                };
                out.push(format!("-L{}", p.display()));
            }
            for cf in &layer.cflags {
                out.push(cf.clone());
            }
            for lib in &layer.libs {
                if lib.starts_with('-')
                    || lib.starts_with('/')
                    || lib.ends_with(".lib")
                    || lib.ends_with(".a")
                    || lib.ends_with(".so")
                    || lib.ends_with(".dll")
                    || lib.ends_with(".o")
                    || lib.ends_with(".obj")
                    || lib.ends_with(".c")
                {
                    out.push(lib.clone());
                } else {
                    out.push(format!("-l{}", lib));
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoraManifest {
    pub package: PackageMeta,
    pub dependencies: BTreeMap<String, DependencySpec>,
    pub native: NativeManifestConfig,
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
    pub version: Option<String>,
    pub registry: Option<String>,
    pub entry_rel: String,
    pub sha256: String,
}

pub(super) fn normalize_path(path: &Path) -> PathBuf {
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

pub(super) fn abs_norm(path: &Path) -> PathBuf {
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

pub(super) fn strip_toml_comment(line: &str) -> &str {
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

pub(super) fn parse_toml_str(raw: &str, line_no: usize) -> Result<String, String> {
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

fn parse_toml_str_array(raw: &str, line_no: usize) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('[') && trimmed.ends_with(']')) {
        return Err(format!(
            "mora.toml baris {}: mengharapkan array string `[...]`, ditemukan '{}'",
            line_no, trimmed
        ));
    }
    let body = trimmed[1..trimmed.len() - 1].trim();
    if body.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    let mut start = 0usize;
    let mut in_dq = false;
    let mut in_sq = false;
    let mut esc = false;
    for (i, &b) in body.as_bytes().iter().enumerate() {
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
                        items.push(parse_toml_str(item, line_no)?);
                    }
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        items.push(parse_toml_str(tail, line_no)?);
    }
    Ok(items)
}

pub fn parse_manifest(src: &str) -> Result<MoraManifest, String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Package,
        Dependencies,
        NativeCommon,
        NativeLinux,
        NativeMacos,
        NativeWindows,
    }

    let mut sec = Section::None;
    let mut name: Option<String> = None;
    let mut version = "0.1.0".to_string();
    let mut entry = "src/main.mr".to_string();
    let mut description = String::new();
    let mut dependencies = BTreeMap::new();
    let mut native = NativeManifestConfig::default();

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
                "native" => Section::NativeCommon,
                "native.linux" => Section::NativeLinux,
                "native.macos" => Section::NativeMacos,
                "native.windows" => Section::NativeWindows,
                other => {
                    return Err(format!(
                        "mora.toml baris {}: section '[{}]' tidak dikenal (gunakan [package], [dependencies], atau [native*])",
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
                    let mut dep_version: Option<String> = None;
                    let mut dep_registry: Option<String> = None;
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
                            "version" => dep_version = Some(pstr),
                            "registry" => dep_registry = Some(pstr),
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
                        dep_version,
                        dep_registry,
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
            Section::NativeCommon
            | Section::NativeLinux
            | Section::NativeMacos
            | Section::NativeWindows => {
                let target = match sec {
                    Section::NativeCommon => &mut native.common,
                    Section::NativeLinux => &mut native.linux,
                    Section::NativeMacos => &mut native.macos,
                    Section::NativeWindows => &mut native.windows,
                    _ => unreachable!(),
                };
                let arr = parse_toml_str_array(val, line_no)?;
                match key {
                    "sources" => target.sources = arr,
                    "include_dirs" => target.include_dirs = arr,
                    "lib_dirs" => target.lib_dirs = arr,
                    "libs" => target.libs = arr,
                    "cflags" => target.cflags = arr,
                    other => {
                        return Err(format!(
                            "mora.toml baris {}: field [native] '{}' tidak dikenal",
                            line_no, other
                        ));
                    }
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
        native,
    })
}


#[allow(clippy::too_many_arguments)]
pub(super) fn build_dependency_spec(
    name: &str,
    path: Option<String>,
    git: Option<String>,
    rev: Option<String>,
    branch: Option<String>,
    tag: Option<String>,
    subdir: Option<String>,
    version: Option<String>,
    registry: Option<String>,
    entry: Option<String>,
    ctx: &str,
) -> Result<DependencySpec, String> {
    let has_git_fields =
        rev.is_some() || branch.is_some() || tag.is_some() || subdir.is_some();
    let kind_count = [path.is_some(), git.is_some(), version.is_some()]
        .into_iter()
        .filter(|b| *b)
        .count();
    if kind_count > 1 {
        return Err(format!(
            "{}: dependency '{}' hanya boleh memilih salah satu dari `path`, `git`, atau `version`",
            ctx, name
        ));
    }
    if kind_count == 0 {
        return Err(format!(
            "{}: dependency '{}' wajib memiliki `path`, `git`, atau `version`",
            ctx, name
        ));
    }
    if let Some(p) = path {
        if has_git_fields || registry.is_some() {
            return Err(format!(
                "{}: field git/registry pada '{}' tidak berlaku untuk dependency `path`",
                ctx, name
            ));
        }
        if p.trim().is_empty() {
            return Err(format!(
                "{}: path dependency '{}' tidak boleh kosong",
                ctx, name
            ));
        }
        return Ok(DependencySpec {
            name: name.to_string(),
            source: DependencySource::Path(p.trim().to_string()),
            entry: entry.map(|s| s.trim().to_string()),
        });
    }
    if let Some(g) = git {
        if registry.is_some() {
            return Err(format!(
                "{}: field `registry` pada '{}' hanya berlaku untuk dependency `version`",
                ctx, name
            ));
        }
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
        return Ok(DependencySpec {
            name: name.to_string(),
            source: DependencySource::Git {
                url,
                rev,
                branch,
                tag,
                subdir,
            },
            entry: entry.map(|s| s.trim().to_string()),
        });
    }
    if has_git_fields {
        return Err(format!(
            "{}: field `rev`/`branch`/`tag`/`subdir` pada '{}' hanya berlaku untuk dependency `git`",
            ctx, name
        ));
    }
    let ver = validate_pkg_version(version.as_deref().unwrap_or(""), ctx, name)?;
    let reg = registry
        .map(|r| validate_registry_url(&r, ctx))
        .transpose()?;
    Ok(DependencySpec {
        name: name.to_string(),
        source: DependencySource::Registry {
            version: ver,
            registry: reg,
        },
        entry: entry.map(|s| s.trim().to_string()),
    })
}

pub(super) fn escape_toml_str(s: &str) -> String {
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
            DependencySource::Registry { version, registry } => {
                fields.push(format!("version = \"{}\"", escape_toml_str(version)));
                if let Some(r) = registry {
                    fields.push(format!("registry = \"{}\"", escape_toml_str(r)));
                }
            }
        }
        if let Some(ref e) = dep.entry {
            fields.push(format!("entry = \"{}\"", escape_toml_str(e)));
        }
        out.push_str(&format!("{} = {{ {} }}\n", name, fields.join(", ")));
    }
    let write_native_sec = |out: &mut String, hdr: &str, cfg: &NativeTargetConfig| {
        if cfg.is_empty() {
            return;
        }
        out.push_str(&format!("\n[{}]\n", hdr));
        let emit_arr = |out: &mut String, key: &str, vals: &[String]| {
            if vals.is_empty() {
                return;
            }
            let quoted: Vec<String> = vals
                .iter()
                .map(|v| format!("\"{}\"", escape_toml_str(v)))
                .collect();
            out.push_str(&format!("{} = [{}]\n", key, quoted.join(", ")));
        };
        emit_arr(out, "sources", &cfg.sources);
        emit_arr(out, "include_dirs", &cfg.include_dirs);
        emit_arr(out, "lib_dirs", &cfg.lib_dirs);
        emit_arr(out, "libs", &cfg.libs);
        emit_arr(out, "cflags", &cfg.cflags);
    };
    write_native_sec(&mut out, "native", &m.native.common);
    write_native_sec(&mut out, "native.linux", &m.native.linux);
    write_native_sec(&mut out, "native.macos", &m.native.macos);
    write_native_sec(&mut out, "native.windows", &m.native.windows);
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

