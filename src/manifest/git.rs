// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

use super::lockfile::load_lockfile;
use super::registry::resolve_registry_root;
use super::{
    find_manifest, is_path_import, load_manifest, normalize_path, sha256_hex, DependencySource,
    DependencySpec, LockedDep, GIT_TMP_SEQ,
};

pub(super) fn validate_git_url(url: &str, ctx: &str, dep_name: &str) -> Result<String, String> {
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

pub(super) fn validate_git_ref(raw: &str, kind: &str, ctx: &str, dep_name: &str) -> Result<String, String> {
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

pub(super) fn validate_rel_subdir(raw: &str, ctx: &str, dep_name: &str) -> Result<String, String> {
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

pub(super) fn resolve_dep_root_with_cache(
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
        DependencySource::Registry { version, registry } => {
            let pin = lock_map.and_then(|m| m.get(dep_name));
            let (root, sha, _url) = resolve_registry_root(
                dep_name,
                version,
                registry.as_deref(),
                pin,
                refresh,
                cache_override,
            )?;
            Ok((root, Some(sha)))
        }
    }
}

pub(super) fn resolve_entry_inside_root(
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

