// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::git::{resolve_dep_root_with_cache, resolve_entry_inside_root};
use super::registry::resolve_registry_url;
use super::{
    build_dependency_spec, escape_toml_str, load_manifest, parse_toml_str, render_manifest,
    sha256_hex, strip_toml_comment, DependencySource, DependencySpec, LockedDep, MoraManifest,
};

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
            None,
            None,
            spec.entry.clone(),
            "mora pkg add",
        )?,
        DependencySource::Registry { version, registry } => build_dependency_spec(
            &dep_name,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(version.clone()),
            registry.clone(),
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


pub fn parse_lockfile(src: &str) -> Result<BTreeMap<String, LockedDep>, String> {
    let mut out = BTreeMap::new();
    let mut cur_name: Option<String> = None;
    let mut cur_source: Option<String> = None;
    let mut cur_path: Option<String> = None;
    let mut cur_git: Option<String> = None;
    let mut cur_ref: Option<String> = None;
    let mut cur_rev: Option<String> = None;
    let mut cur_subdir: Option<String> = None;
    let mut cur_version: Option<String> = None;
    let mut cur_registry: Option<String> = None;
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
                     version: &mut Option<String>,
                     registry: &mut Option<String>,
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
        let ver = version.take();
        let reg = registry.take();
        let kind = source.take().unwrap_or_else(|| {
            if g.is_some() {
                "git".to_string()
            } else if ver.is_some() {
                "registry".to_string()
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
                version: ver,
                registry: reg,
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
                &mut cur_version,
                &mut cur_registry,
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
            "version" => cur_version = Some(sval),
            "registry" => cur_registry = Some(sval),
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
        &mut cur_version,
        &mut cur_registry,
        &mut cur_entry,
        &mut cur_sha256,
    )?;

    Ok(out)
}

pub(super) fn load_lockfile(manifest_dir: &Path) -> Option<BTreeMap<String, LockedDep>> {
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
                        version: None,
                        registry: None,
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
                        version: None,
                        registry: None,
                        entry_rel: rel_entry,
                        sha256: hash,
                    }
                }
                DependencySource::Registry { version, registry } => {
                    let rel_entry = entry_path
                        .strip_prefix(&dep_root)
                        .unwrap_or(&entry_path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    let resolved_url = resolve_registry_url(registry.as_deref())?;
                    let bundle_hash = resolved_sha.ok_or_else(|| {
                        format!("sha256 bundel registry '{}' tidak tersedia", name)
                    })?;
                    LockedDep {
                        name: name.clone(),
                        source_kind: "registry".to_string(),
                        path: None,
                        git: None,
                        git_ref: None,
                        rev: None,
                        subdir: None,
                        version: Some(version.clone()),
                        registry: Some(resolved_url),
                        entry_rel: rel_entry,
                        sha256: bundle_hash,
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
        if let Some(ref ver) = d.version {
            lock_text.push_str(&format!("version = \"{}\"\n", escape_toml_str(ver)));
        }
        if let Some(ref reg) = d.registry {
            lock_text.push_str(&format!("registry = \"{}\"\n", escape_toml_str(reg)));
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

