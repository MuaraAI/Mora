// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageMeta {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencySpec {
    pub name: String,
    pub path: String,
    pub entry: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoraManifest {
    pub package: PackageMeta,
    pub dependencies: BTreeMap<String, DependencySpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedDep {
    pub name: String,
    pub path: String,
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
    let mut dir = if abs.is_file() {
        abs.parent()?.to_path_buf()
    } else if abs.extension().is_some() && !abs.is_dir() {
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
                    let mut dep_entry: Option<String> = None;
                    for (pk, pv) in pairs {
                        let pstr = parse_toml_str(&pv, line_no)?;
                        match pk.as_str() {
                            "path" => dep_path = Some(pstr),
                            "entry" => dep_entry = Some(pstr),
                            other => {
                                return Err(format!(
                                    "mora.toml baris {}: field dependency '{}' pada '{}' tidak dikenal",
                                    line_no, other, key
                                ));
                            }
                        }
                    }
                    let path = dep_path.ok_or_else(|| {
                        format!(
                            "mora.toml baris {}: dependency '{}' wajib memiliki `path = \"...\"`",
                            line_no, key
                        )
                    })?;
                    dependencies.insert(
                        key.to_string(),
                        DependencySpec {
                            name: key.to_string(),
                            path,
                            entry: dep_entry,
                        },
                    );
                } else {
                    let path = parse_toml_str(val, line_no)?;
                    dependencies.insert(
                        key.to_string(),
                        DependencySpec {
                            name: key.to_string(),
                            path,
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
        if let Some(ref e) = dep.entry {
            out.push_str(&format!(
                "{} = {{ path = \"{}\", entry = \"{}\" }}\n",
                name,
                escape_toml_str(&dep.path),
                escape_toml_str(e)
            ));
        } else {
            out.push_str(&format!(
                "{} = {{ path = \"{}\" }}\n",
                name,
                escape_toml_str(&dep.path)
            ));
        }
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

fn resolve_dep_entry_file(
    dep_name: &str,
    dep: &DependencySpec,
    manifest_dir: &Path,
    subpath: Option<&str>,
) -> Result<PathBuf, String> {
    let dep_root = normalize_path(&manifest_dir.join(&dep.path));
    if !dep_root.exists() {
        return Err(format!(
            "lokasi paket dependensi '{}' ('{}') tidak ditemukan",
            dep_name,
            dep_root.display()
        ));
    }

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
        return Ok(dep_root);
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
            "paket '{}' belum terdaftar di [dependencies] dalam '{}' (tambahkan lewat `mora pkg add {} --path <dir>`)",
            pkg_name,
            manifest_path.display(),
            pkg_name
        )
    })?;
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let resolved = resolve_dep_entry_file(pkg_name, dep, manifest_dir, subpath)?;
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
    let dep_name = name.trim();
    if dep_name.is_empty() || dep_name.contains('/') || dep_name.contains('\\') {
        return Err(format!("nama paket dependensi tidak valid: '{}'", name));
    }
    let mut manifest = load_manifest(manifest_path)?;
    let spec = DependencySpec {
        name: dep_name.to_string(),
        path: dep_path.trim().to_string(),
        entry: entry.map(|s| s.trim().to_string()),
    };
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let _ = resolve_dep_entry_file(dep_name, &spec, manifest_dir, None)?;
    manifest.dependencies.insert(dep_name.to_string(), spec);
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

    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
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

pub fn write_lockfile(manifest_path: &Path) -> Result<(PathBuf, Vec<LockedDep>), String> {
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
    ) -> Result<(), String> {
        for (name, dep) in &manifest.dependencies {
            let entry_path = resolve_dep_entry_file(name, dep, manifest_dir, None)?;
            let canon = fs::canonicalize(&entry_path).unwrap_or_else(|_| entry_path.clone());
            if !visited.insert(canon.clone()) {
                continue;
            }
            let bytes = fs::read(&entry_path).map_err(|e| {
                format!("gagal membaca file dependensi '{}': {}", entry_path.display(), e)
            })?;
            let hash = sha256_hex(&bytes);
            let rel_entry = entry_path
                .strip_prefix(root_dir)
                .unwrap_or(&entry_path)
                .to_string_lossy()
                .replace('\\', "/");
            locked.insert(
                name.clone(),
                LockedDep {
                    name: name.clone(),
                    path: dep.path.clone(),
                    entry_rel: rel_entry,
                    sha256: hash,
                },
            );

            let dep_root = normalize_path(&manifest_dir.join(&dep.path));
            let sub_manifest_path = dep_root.join("mora.toml");
            if sub_manifest_path.is_file() {
                let sub_m = load_manifest(&sub_manifest_path)?;
                collect_deps(&sub_m, &dep_root, root_dir, visited, locked)?;
            }
        }
        Ok(())
    }

    collect_deps(&root_manifest, root_dir, root_dir, &mut visited, &mut locked)?;

    let deps: Vec<LockedDep> = locked.into_values().collect();
    let mut lock_text = String::from("# Generated by `mora pkg lock`\nversion = 1\n");
    for d in &deps {
        lock_text.push_str(&format!(
            "\n[[package]]\nname = \"{}\"\npath = \"{}\"\nentry = \"{}\"\nsha256 = \"{}\"\n",
            escape_toml_str(&d.name),
            escape_toml_str(&d.path),
            escape_toml_str(&d.entry_rel),
            d.sha256
        ));
    }

    let lock_path = root_dir.join("mora.lock");
    fs::write(&lock_path, lock_text)
        .map_err(|e| format!("gagal menulis '{}': {}", lock_path.display(), e))?;
    Ok((lock_path, deps))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    struct PkgTmpDir(PathBuf);
    impl PkgTmpDir {
        fn new(tag: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("mora_pkg_{}_{}_{}", tag, std::process::id(), n));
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
"#;
        let parsed = parse_manifest(raw).unwrap();
        assert_eq!(parsed.package.name, "agent_app");
        assert_eq!(parsed.package.version, "0.2.0");
        assert_eq!(parsed.package.entry, "src/app.mr");
        assert_eq!(parsed.dependencies["utils"].entry.as_deref(), Some("lib.mr"));
        assert_eq!(parsed.dependencies["prompts"].path, "./libs/prompts");

        let rendered = render_manifest(&parsed);
        let reparsed = parse_manifest(&rendered).unwrap();
        assert_eq!(parsed, reparsed);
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
        fs::write(lib_dir.join("src/lib.mr"), "fn double(x: i64) -> i64 {\n    return x * 2\n}\n").unwrap();
        fs::write(lib_dir.join("src/extra.mr"), "fn triple(x: i64) -> i64 {\n    return x * 3\n}\n").unwrap();

        add_dependency(&manifest_path, "vec_math", "./deps/vec_math", None).unwrap();

        let src_dir = app_dir.join("src");
        let resolved_main = resolve_package_import(&src_dir, "vec_math").unwrap().unwrap();
        assert_eq!(resolved_main, normalize_path(&lib_dir.join("src/lib.mr")));

        let resolved_sub = resolve_package_import(&src_dir, "vec_math/extra").unwrap().unwrap();
        assert_eq!(resolved_sub, normalize_path(&lib_dir.join("src/extra.mr")));

        assert!(resolve_package_import(&src_dir, "./local.mr").unwrap().is_none());
        assert!(resolve_package_import(&src_dir, "missing_pkg").is_err());

        let (lock_path, deps) = write_lockfile(&manifest_path).unwrap();
        assert!(lock_path.is_file());
        assert_eq!(deps.len(), 1);
        assert_eq!(deps[0].sha256.len(), 64);
    }
}
