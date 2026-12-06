// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::ast::Item;
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::lexer::lex;
use crate::parser::parse;
use crate::span::{SourceFile, SourceSegment};

struct LoadedUnit {
    display_name: String,
    canon_path: PathBuf,
    content: String,
    import_lines: HashSet<usize>,
}

struct ScannedImport {
    path: String,
    span: crate::span::Span,
}

/// Fast single-pass scanner for top-level `import "..."` directives.
/// Returns `None` if an `import` directive looks malformed so the caller
/// falls back to the full lexer+parser for exact syntax diagnostics.
fn scan_top_level_imports(content: &str) -> Option<Vec<ScannedImport>> {
    if !content.contains("import") {
        return Some(Vec::new());
    }
    let bytes = content.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut brace_depth = 0usize;
    let mut out = Vec::new();

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' => {
                i += 1;
                col += 1;
            }
            b'\n' => {
                i += 1;
                line += 1;
                col = 1;
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                i += 2;
                col += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                i += 2;
                col += 2;
                let mut depth = 1usize;
                while i < len && depth > 0 {
                    if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        i += 2;
                        col += 2;
                        depth += 1;
                    } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        i += 2;
                        col += 2;
                        depth -= 1;
                    } else if bytes[i] == b'\n' {
                        i += 1;
                        line += 1;
                        col = 1;
                    } else {
                        i += 1;
                        col += 1;
                    }
                }
                if depth > 0 {
                    return None;
                }
            }
            b'"' => {
                i += 1;
                col += 1;
                while i < len {
                    match bytes[i] {
                        b'"' => {
                            i += 1;
                            col += 1;
                            break;
                        }
                        b'\\' if i + 1 < len => {
                            i += 2;
                            col += 2;
                        }
                        b'\n' => return None,
                        _ => {
                            i += 1;
                            col += 1;
                        }
                    }
                }
            }
            b'{' => {
                brace_depth += 1;
                i += 1;
                col += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
                col += 1;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                let start_line = line;
                let start_col = col;
                i += 1;
                col += 1;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                    col += 1;
                }
                if brace_depth == 0 && &bytes[start..i] == b"import" {
                    // Skip horizontal whitespace before string literal
                    while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r') {
                        i += 1;
                        col += 1;
                    }
                    if i >= len || bytes[i] != b'"' {
                        return None;
                    }
                    i += 1;
                    col += 1;
                    let str_start = i;
                    let mut path_buf: Option<String> = None;
                    let mut closed = false;
                    while i < len {
                        match bytes[i] {
                            b'"' => {
                                let p = match path_buf.take() {
                                    Some(buf) => buf,
                                    None => content[str_start..i].to_owned(),
                                };
                                i += 1;
                                col += 1;
                                out.push(ScannedImport {
                                    path: p,
                                    span: crate::span::Span::new(start, i, start_line, start_col),
                                });
                                closed = true;
                                break;
                            }
                            b'\\' => {
                                let buf = path_buf
                                    .get_or_insert_with(|| content[str_start..i].to_owned());
                                i += 1;
                                col += 1;
                                if i >= len {
                                    return None;
                                }
                                match bytes[i] {
                                    b'"' => buf.push('"'),
                                    b'\\' => buf.push('\\'),
                                    b'n' => buf.push('\n'),
                                    b't' => buf.push('\t'),
                                    b'r' => buf.push('\r'),
                                    b'0' => buf.push('\0'),
                                    _ => return None,
                                }
                                i += 1;
                                col += 1;
                            }
                            b'\n' => return None,
                            _ => {
                                if let Some(buf) = path_buf.as_mut() {
                                    let ch = content[i..].chars().next()?;
                                    buf.push(ch);
                                    i += ch.len_utf8();
                                    col += 1;
                                } else if bytes[i] < 0x80 {
                                    i += 1;
                                    col += 1;
                                } else {
                                    let ch = content[i..].chars().next()?;
                                    i += ch.len_utf8();
                                    col += 1;
                                }
                            }
                        }
                    }
                    if !closed {
                        return None;
                    }
                }
            }
            _ => {
                i += 1;
                col += 1;
            }
        }
    }
    Some(out)
}

fn clean_display_path(path: &Path) -> String {
    let mut prefix: Option<String> = None;
    let mut has_root = false;
    let mut parts: Vec<String> = Vec::new();
    let is_abs = path.is_absolute();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => {
                let s = p.as_os_str().to_string_lossy();
                let cleaned = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
                    format!(r"\\{}", unc)
                } else if let Some(rest) = s.strip_prefix(r"\\?\") {
                    rest.to_string()
                } else {
                    s.into_owned()
                };
                prefix = Some(cleaned);
            }
            Component::RootDir => {
                has_root = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if let Some(last) = parts.last() {
                    if last != ".." {
                        parts.pop();
                        continue;
                    }
                }
                if !is_abs && !has_root {
                    parts.push("..".to_string());
                }
            }
            Component::Normal(os) => parts.push(os.to_string_lossy().into_owned()),
        }
    }
    if let Some(pref) = prefix {
        let pref = pref.replace('\\', "/");
        if parts.is_empty() {
            if has_root {
                format!("{}/", pref)
            } else {
                pref
            }
        } else if has_root {
            format!("{}/{}", pref, parts.join("/"))
        } else {
            format!("{}{}", pref, parts.join("/"))
        }
    } else if is_abs || has_root {
        format!("/{}", parts.join("/"))
    } else if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

fn lookup_override<'a>(
    path: &Path,
    canon: Option<&Path>,
    overrides: &'a HashMap<PathBuf, String>,
) -> Option<&'a str> {
    if let Some(c) = canon {
        if let Some(v) = overrides.get(c) {
            return Some(v.as_str());
        }
    }
    if let Some(v) = overrides.get(path) {
        return Some(v.as_str());
    }
    let clean = PathBuf::from(clean_display_path(path));
    overrides.get(&clean).map(|s| s.as_str())
}

fn resolve_import_path(
    from_dir: &Path,
    raw_spec: &str,
    overrides: &HashMap<PathBuf, String>,
    import_origin: Option<(&SourceFile, crate::span::Span)>,
    pure_only: bool,
) -> Result<PathBuf, Vec<Diagnostic>> {
    #[cfg(not(feature = "pure_std"))]
    if !pure_only && !crate::manifest::is_path_import(raw_spec) {
        match crate::manifest::resolve_package_import(from_dir, raw_spec) {
            Ok(Some(resolved)) => return Ok(resolved),
            Ok(None) => {}
            Err(msg) => {
                let file = import_origin.map_or("<module>", |(s, _)| s.name.as_str());
                return Err(io_error_diag(file, msg, import_origin));
            }
        }
    }
    let _ = (pure_only, import_origin);
    let exact = from_dir.join(raw_spec);
    if exact.exists()
        || lookup_override(&exact, None, overrides).is_some()
        || raw_spec.ends_with(".mr")
    {
        Ok(exact)
    } else {
        Ok(from_dir.join(format!("{}.mr", raw_spec)))
    }
}

fn io_error_diag(file: &str, message: String, span_info: Option<(&SourceFile, crate::span::Span)>) -> Vec<Diagnostic> {
    if let Some((src, sp)) = span_info {
        vec![Diagnostic::from_source(
            codes::E0204_MODULE_ERROR,
            "module",
            message,
            src,
            sp,
            None,
        )]
    } else {
        vec![Diagnostic {
            code: codes::E0204_MODULE_ERROR.to_string(),
            severity: Severity::Error,
            kind: "module".to_string(),
            message,
            file: file.to_string(),
            line: 0,
            col: 0,
            end_col: 0,
            snippet: String::new(),
            help: None,
        }]
    }
}

fn visit_module(
    display_path: &Path,
    import_origin: Option<(&SourceFile, crate::span::Span)>,
    overrides: &HashMap<PathBuf, String>,
    pure_only: bool,
    visiting: &mut Vec<(PathBuf, String)>,
    visited: &mut HashSet<PathBuf>,
    ordered: &mut Vec<LoadedUnit>,
) -> Result<(), Vec<Diagnostic>> {
    let display_str = clean_display_path(display_path);
    let canon_opt = if pure_only && overrides.is_empty() {
        None
    } else {
        fs::canonicalize(display_path).ok()
    };
    let override_content = if overrides.is_empty() {
        None
    } else {
        lookup_override(display_path, canon_opt.as_deref(), overrides)
    };
    let (canon, prefetched_content) = match canon_opt {
        Some(c) => (c, None),
        None if override_content.is_some() => (PathBuf::from(&display_str), None),
        None if pure_only => {
            // Pure-include fast path: avoid slow Win32 `fs::canonicalize` syscall;
            // normalize lexically and read directly in a single syscall.
            let norm = PathBuf::from(&display_str);
            if let Some(pos) = visiting.iter().position(|(p, _)| p == &norm) {
                let mut chain: Vec<String> =
                    visiting[pos..].iter().map(|(_, d)| d.clone()).collect();
                chain.push(display_str);
                return Err(io_error_diag(
                    &chain[0],
                    format!("siklus import modul terdeteksi: {}", chain.join(" -> ")),
                    import_origin,
                ));
            }
            if visited.contains(&norm) {
                return Ok(());
            }
            match fs::read_to_string(display_path) {
                Ok(text) => (norm, Some(text)),
                Err(err) => {
                    let msg = if let Some((orig, _)) = import_origin {
                        format!(
                            "gagal memuat modul '{}' yang di-import dari '{}': {}",
                            display_str, orig.name, err
                        )
                    } else {
                        format!("gagal membaca file '{}': {}", display_str, err)
                    };
                    return Err(io_error_diag(&display_str, msg, import_origin));
                }
            }
        }
        None => {
            let err = fs::canonicalize(display_path).unwrap_err();
            let msg = if let Some((orig, _)) = import_origin {
                format!(
                    "gagal memuat modul '{}' yang di-import dari '{}': {}",
                    display_str, orig.name, err
                )
            } else {
                format!("gagal membaca file '{}': {}", display_str, err)
            };
            return Err(io_error_diag(&display_str, msg, import_origin));
        }
    };

    if let Some(pos) = visiting.iter().position(|(p, _)| p == &canon) {
        let mut chain: Vec<String> = visiting[pos..].iter().map(|(_, d)| d.clone()).collect();
        chain.push(display_str);
        return Err(io_error_diag(
            &chain[0],
            format!("siklus import modul terdeteksi: {}", chain.join(" -> ")),
            import_origin,
        ));
    }

    if visited.contains(&canon) {
        return Ok(());
    }

    let content = if let Some(text) = prefetched_content {
        text
    } else if let Some(over) = override_content {
        over.to_string()
    } else {
        fs::read_to_string(&canon).map_err(|e| {
            io_error_diag(
                &display_str,
                format!("gagal membaca modul '{}': {}", display_str, e),
                import_origin,
            )
        })?
    };

    let imports: Vec<ScannedImport> = match scan_top_level_imports(&content) {
        Some(list) => list,
        None => {
            // Fallback to full lex+parse only when import syntax looks invalid
            let mod_source = SourceFile::new(&display_str, &content);
            let tokens = lex(&mod_source)?;
            let program = parse(&mod_source, &tokens)?;
            program
                .items
                .into_iter()
                .filter_map(|item| match item {
                    Item::Import(imp) => Some(ScannedImport {
                        path: imp.path,
                        span: imp.span,
                    }),
                    _ => None,
                })
                .collect()
        }
    };

    let mut import_lines = HashSet::new();
    if !imports.is_empty() {
        let mod_source = SourceFile::new(&display_str, &content);
        let base_dir = display_path.parent().unwrap_or_else(|| Path::new("."));

        visiting.push((canon.clone(), display_str.clone()));
        for imp in &imports {
            import_lines.insert(imp.span.line);
            let target_path = resolve_import_path(
                base_dir,
                &imp.path,
                overrides,
                Some((&mod_source, imp.span)),
                pure_only,
            )?;
            let res = visit_module(
                &target_path,
                Some((&mod_source, imp.span)),
                overrides,
                pure_only,
                visiting,
                visited,
                ordered,
            );
            if let Err(e) = res {
                visiting.pop();
                return Err(e);
            }
        }
        visiting.pop();
    }
    visited.insert(canon.clone());

    ordered.push(LoadedUnit {
        display_name: display_str,
        canon_path: canon,
        content,
        import_lines,
    });
    Ok(())
}

pub fn load_source_from_path(entry_path: &Path) -> Result<SourceFile, Vec<Diagnostic>> {
    load_source_from_path_with_overrides(entry_path, &HashMap::new())
}

/// Pure-include loader: resolves ONLY local `.mr` imports (no `mora.toml` / registry lookups)
/// and returns both the flattened `SourceFile` and the ordered list of canonical `.mr` files.
pub fn load_source_pure_with_files(
    entry_path: &Path,
) -> Result<(SourceFile, Vec<PathBuf>), Vec<Diagnostic>> {
    load_source_internal(entry_path, &HashMap::new(), true)
}

/// Standard loader that also returns the canonical list of loaded `.mr` files for cache keying / watch mode.
pub fn load_source_with_files(
    entry_path: &Path,
    pure_only: bool,
) -> Result<(SourceFile, Vec<PathBuf>), Vec<Diagnostic>> {
    load_source_internal(entry_path, &HashMap::new(), pure_only)
}

pub fn load_source_from_path_with_overrides(
    entry_path: &Path,
    overrides: &HashMap<PathBuf, String>,
) -> Result<SourceFile, Vec<Diagnostic>> {
    let (src, _) = load_source_internal(entry_path, overrides, false)?;
    Ok(src)
}

fn load_source_internal(
    entry_path: &Path,
    overrides: &HashMap<PathBuf, String>,
    pure_only: bool,
) -> Result<(SourceFile, Vec<PathBuf>), Vec<Diagnostic>> {
    let entry_display = entry_path.to_string_lossy().into_owned();
    let mut visiting = Vec::new();
    let mut visited = HashSet::new();
    let mut ordered = Vec::new();

    visit_module(
        entry_path,
        None,
        overrides,
        pure_only,
        &mut visiting,
        &mut visited,
        &mut ordered,
    )?;

    let loaded_files: Vec<PathBuf> = ordered.iter().map(|u| u.canon_path.clone()).collect();

    if ordered.len() == 1 && ordered[0].import_lines.is_empty() {
        if let Some(unit) = ordered.pop() {
            return Ok((SourceFile::new(entry_display, unit.content), loaded_files));
        }
    }

    let est_bytes: usize = ordered.iter().map(|u| u.content.len() + 16).sum();
    let mut merged = String::with_capacity(est_bytes);
    let mut segments = Vec::with_capacity(ordered.len());
    let mut next_line = 1usize;

    let total = ordered.len();
    for (idx, unit) in ordered.into_iter().enumerate() {
        let name = if idx + 1 == total {
            entry_display.clone()
        } else {
            unit.display_name
        };
        let trimmed = unit
            .content
            .strip_suffix("\r\n")
            .or_else(|| unit.content.strip_suffix('\n'))
            .unwrap_or(&unit.content);
        let mut line_count = 0usize;
        for (offset, line) in trimmed.split('\n').enumerate() {
            let line_no = offset + 1;
            if unit.import_lines.contains(&line_no) {
                merged.push_str("// [mora-import]");
            } else {
                merged.push_str(line.strip_suffix('\r').unwrap_or(line));
            }
            merged.push('\n');
            line_count += 1;
        }
        let line_count = line_count.max(1);

        segments.push(SourceSegment {
            file: name,
            merged_start_line: next_line,
            line_count,
        });
        next_line += line_count;
    }

    Ok((
        SourceFile::with_segments(entry_display, merged, segments),
        loaded_files,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_loaded;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct ModTempDir(PathBuf);
    impl ModTempDir {
        fn new(tag: &str) -> Self {
            let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("mora_mod_{}_{}_{}", tag, std::process::id(), n));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for ModTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn module_loader_flattens_diamond_imports_and_maps_error_lines() {
        let dir = ModTempDir::new("diamond");
        fs::write(
            dir.0.join("base.mr"),
            "schema Pair {\n    v: i64\n}\nfn helper_val(p: Pair) -> i64 {\n    return p.v * 2\n}\n",
        )
        .unwrap();
        fs::write(
            dir.0.join("mid_a.mr"),
            "import \"./base.mr\"\nfn from_a() -> i64 {\n    return helper_val(Pair { v: 3 })\n}\n",
        )
        .unwrap();
        fs::write(
            dir.0.join("mid_b.mr"),
            "import \"./base.mr\"\nfn bad_matmul() -> f32[2, 2] {\n    let a = zeros(2, 3)\n    let b = zeros(5, 2)\n    return a @ b\n}\n",
        )
        .unwrap();
        fs::write(
            dir.0.join("main.mr"),
            "import \"./mid_a.mr\"\nimport \"./mid_b.mr\"\nfn main() {\n    print(from_a())\n    print(bad_matmul().shape)\n}\n",
        )
        .unwrap();

        let src = load_source_from_path(&dir.0.join("main.mr")).expect("loads diamond without duplicate");
        let errs = check_loaded(&src).unwrap_err();
        assert_eq!(errs[0].code, codes::E0301_MATMUL_SHAPE);
        assert!(errs[0].file.ends_with("mid_b.mr"), "expected mid_b.mr, got {}", errs[0].file);
        assert_eq!(errs[0].line, 5, "expected line 5 in mid_b.mr, got {:?}", errs[0]);
    }

    #[test]
    fn module_loader_detects_missing_and_cyclic_imports() {
        let dir = ModTempDir::new("cycle");
        fs::write(dir.0.join("a.mr"), "import \"./b.mr\"\nfn fa() -> i64 { return 1 }\n").unwrap();
        fs::write(dir.0.join("b.mr"), "import \"./a.mr\"\nfn fb() -> i64 { return 2 }\n").unwrap();

        let errs = load_source_from_path(&dir.0.join("a.mr")).unwrap_err();
        assert_eq!(errs[0].code, codes::E0204_MODULE_ERROR);
        assert!(errs[0].message.contains("siklus import"), "{}", errs[0].message);

        fs::write(dir.0.join("miss.mr"), "import \"./does_not_exist.mr\"\nfn main() {}\n").unwrap();
        let miss_errs = load_source_from_path(&dir.0.join("miss.mr")).unwrap_err();
        assert_eq!(miss_errs[0].code, codes::E0204_MODULE_ERROR);
        assert!(miss_errs[0].file.ends_with("miss.mr"));
    }

    #[test]
    fn module_loader_uses_in_memory_overrides_across_imports() {
        let dir = ModTempDir::new("override");
        let lib_path = dir.0.join("lib.mr");
        let main_path = dir.0.join("main.mr");
        fs::write(&lib_path, "fn get_val() -> i64 {\n    return 42\n}\n").unwrap();
        fs::write(
            &main_path,
            "import \"./lib.mr\"\nfn main() {\n    let x: i64 = get_val()\n    print(x)\n}\n",
        )
        .unwrap();

        let mut overrides = HashMap::new();
        overrides.insert(
            lib_path.clone(),
            "fn get_val() -> str {\n    return \"changed\"\n}\n".to_string(),
        );
        let src = load_source_from_path_with_overrides(&main_path, &overrides).expect("loads ok");
        let errs = check_loaded(&src).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);
        assert!(errs[0].file.ends_with("main.mr"));
        // Disk remains untouched
        assert!(fs::read_to_string(&lib_path).unwrap().contains("-> i64"));
    }
}
