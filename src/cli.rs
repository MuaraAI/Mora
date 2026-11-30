// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::arena_planner::plan_arenas;
use crate::ast::Item;
use crate::bundler::{build_bundle, read_embedded_bundle, BuildError};
use crate::codegen_native::{compile_native, NativeBuildOptions};
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::fmt::format_source;
use crate::gpu::{plan_gpu_offload, GpuTarget};
use crate::interpreter::{run_program, run_tests_for_file};
use crate::ir::lower_program;
use crate::lexer::lex;
use crate::parser::parse;
use crate::runtime::RuntimeConfig;
use crate::span::SourceFile;
use crate::vm::{compile_bytecode, run_vm_stdout};

#[derive(Parser, Debug)]
#[command(
    name = "mora",
    version,
    about = "Mora (.mr) - AI-first language compiler & interpreter by MuaraAI"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Parse and type/shape-check a .mr file without executing it
    Check {
        /// Path to the .mr source file
        file: PathBuf,
        /// Emit diagnostics as one JSON object per line on stderr
        #[arg(long)]
        json: bool,
    },
    /// Check and execute a .mr file in the interpreter (or Mora Bytecode VM with --vm)
    Run {
        /// Path to the .mr source file
        file: PathBuf,
        /// Print raw HTTP/LLM request and response traces (API keys redacted)
        #[arg(long)]
        trace: bool,
        /// Execute via Mora Bytecode VM (Mora IR + Arena Planner) instead of the AST interpreter
        #[arg(long)]
        vm: bool,
        /// Emit diagnostics as one JSON object per line on stderr
        #[arg(long)]
        json: bool,
    },
    /// Bundle a .mr file with the Mora runtime, or compile to native C99 AOT / C shared library
    Build {
        /// Path to the .mr source file
        file: PathBuf,
        /// Output binary (or C99 source with --emit-c / .so with --shared) path
        #[arg(short = 'o', long = "output")]
        output: PathBuf,
        /// Lower to Mora IR, plan arenas, emit C99, and compile to a native machine binary via cc
        #[arg(long)]
        native: bool,
        /// Emit standalone generated C99 source instead of compiling
        #[arg(long = "emit-c")]
        emit_c: bool,
        /// Compile as a position-independent C ABI shared library (-shared -fPIC)
        #[arg(long)]
        shared: bool,
        /// Omit -march=native for portable binaries across CPUs
        #[arg(long)]
        portable: bool,
        /// Emit C header (.h) declarations for exported Mora functions
        #[arg(long = "emit-header")]
        emit_header: Option<PathBuf>,
        /// Extra C files, objects, static/shared libs, or library names (-l<name>) to link
        #[arg(long = "link")]
        link: Vec<String>,
        /// Enable GPU compute offloading via Mora IR (auto, vulkan, cuda, metal, none)
        #[arg(long, num_args = 0..=1, default_missing_value = "auto")]
        gpu: Option<GpuTarget>,
        /// Emit generated GPU compute kernel source (.comp, .cu, or .metal)
        #[arg(long = "emit-gpu")]
        emit_gpu: Option<PathBuf>,
        /// Emit diagnostics as one JSON object per line on stderr
        #[arg(long)]
        json: bool,
    },
    /// Lower a .mr file to Mora IR and run the automatic Arena Memory Planner
    Ir {
        /// Path to the .mr source file
        file: PathBuf,
        /// Run the GPU compute offloading & fusion pass (auto, vulkan, cuda, metal, none)
        #[arg(long, num_args = 0..=1, default_missing_value = "auto")]
        gpu: Option<GpuTarget>,
        /// Emit diagnostics as one JSON object per line on stderr
        #[arg(long)]
        json: bool,
    },
    /// Format one or more .mr files canonically (preserving comments)
    Fmt {
        /// One or more .mr files to format
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Check if files are formatted without modifying them (exit 1 if changes needed)
        #[arg(long)]
        check: bool,
        /// Print formatted output to stdout (single file only)
        #[arg(long)]
        stdout: bool,
        /// Emit diagnostics as JSON on stderr
        #[arg(long)]
        json: bool,
    },
    /// Run `test "..." { ... }` blocks in one or more .mr files or directories
    Test {
        /// Files or directories to discover .mr tests from (defaults to current directory)
        paths: Vec<PathBuf>,
        /// Only run tests whose name contains this substring
        #[arg(long)]
        filter: Option<String>,
        /// Emit machine-readable JSON test summary to stdout (and diagnostics to stderr)
        #[arg(long)]
        json: bool,
    },
    /// Start the Mora Language Server (LSP 3.17 over stdio)
    Lsp,
}

#[derive(Parser, Debug)]
#[command(about = "Bundled Mora executable")]
struct BundledCli {
    #[arg(long)]
    trace: bool,
    #[arg(long)]
    json: bool,
}

fn emit_diagnostics(diags: &[Diagnostic], json: bool) {
    for d in diags {
        if json {
            eprintln!("{}", d.render_json());
        } else {
            eprint!("{}", d.render_human());
        }
    }
}

fn emit_simple_error(code: &str, kind: &str, file: &str, msg: String, json: bool) {
    let diag = Diagnostic {
        code: code.to_string(),
        severity: Severity::Error,
        kind: kind.to_string(),
        message: msg,
        file: file.to_string(),
        line: 0,
        col: 0,
        end_col: 0,
        snippet: String::new(),
        help: None,
    };
    emit_diagnostics(&[diag], json);
}

fn run_checked_source(src_file: &SourceFile, trace: bool, json: bool) -> ExitCode {
    let checked = match crate::check_loaded(src_file) {
        Ok(c) => c,
        Err(diags) => {
            emit_diagnostics(&diags, json);
            return ExitCode::from(1);
        }
    };

    if let Err(err) = run_program(&checked, RuntimeConfig { trace }) {
        let diag = err.to_diagnostic(Some(src_file));
        emit_diagnostics(&[diag], json);
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}

fn run_source_text(filename: &str, source_text: &str, trace: bool, json: bool) -> ExitCode {
    let src_file = SourceFile::new(filename, source_text);
    run_checked_source(&src_file, trace, json)
}

fn try_parse_fast_bundled_args<I: IntoIterator<Item = String>>(args: I) -> Option<(bool, bool)> {
    let mut trace = false;
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--trace" if !trace => trace = true,
            "--json" if !json => json = true,
            _ => return None,
        }
    }
    Some((trace, json))
}

fn try_parse_fast_run_args<I: IntoIterator<Item = String>>(
    args: I,
) -> Option<(PathBuf, bool, bool, bool)> {
    let mut iter = args.into_iter();
    if iter.next().as_deref() != Some("run") {
        return None;
    }
    let mut file: Option<PathBuf> = None;
    let mut trace = false;
    let mut vm = false;
    let mut json = false;
    for arg in iter {
        match arg.as_str() {
            "--trace" if !trace => trace = true,
            "--vm" if !vm => vm = true,
            "--json" if !json => json = true,
            s if s.starts_with('-') => return None,
            _ => {
                if file.is_some() {
                    return None;
                }
                file = Some(PathBuf::from(arg));
            }
        }
    }
    Some((file?, trace, vm, json))
}

#[cold]
#[inline(never)]
fn parse_bundled_cli_cold() -> BundledCli {
    BundledCli::parse()
}

#[cold]
#[inline(never)]
fn execute_run_vm_cold(
    src_file: &SourceFile,
    checked: &crate::checker::CheckedProgram,
    json: bool,
) -> ExitCode {
    let mut ir = match lower_program(src_file, checked) {
        Ok(p) => p,
        Err(diags) => {
            emit_diagnostics(&diags, json);
            return ExitCode::from(1);
        }
    };
    let _ = plan_arenas(&mut ir);
    let bc = match compile_bytecode(&ir) {
        Ok(b) => b,
        Err(err) => {
            emit_diagnostics(&[err.to_diagnostic(Some(src_file))], json);
            return ExitCode::from(1);
        }
    };
    if let Err(err) = run_vm_stdout(&bc) {
        emit_diagnostics(&[err.to_diagnostic(Some(src_file))], json);
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn execute_run(file: PathBuf, trace: bool, vm: bool, json: bool) -> ExitCode {
    load_dotenv_for_target(Some(&file));
    let (src_file, checked) = match crate::check_file(&file) {
        Ok(v) => v,
        Err(diags) => {
            emit_diagnostics(&diags, json);
            return ExitCode::from(1);
        }
    };
    if vm {
        execute_run_vm_cold(&src_file, &checked, json)
    } else if let Err(err) = run_program(&checked, RuntimeConfig { trace }) {
        let diag = err.to_diagnostic(Some(&src_file));
        emit_diagnostics(&[diag], json);
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

pub fn execute_cli() -> ExitCode {
    // If this binary has an embedded Mora bundle appended, execute it directly.
    match read_embedded_bundle() {
        Ok(Some((filename, source))) => {
            let (trace, json) =
                try_parse_fast_bundled_args(std::env::args().skip(1)).unwrap_or_else(|| {
                    let args = parse_bundled_cli_cold();
                    (args.trace, args.json)
                });
            load_dotenv_for_target(None);
            return run_source_text(&filename, &source, trace, json);
        }
        Ok(None) => {}
        Err(msg) => {
            emit_simple_error(codes::E0401_RUNTIME, "runtime", "<bundle>", msg, false);
            return ExitCode::from(1);
        }
    }

    if let Some((file, trace, vm, json)) = try_parse_fast_run_args(std::env::args().skip(1)) {
        return execute_run(file, trace, vm, json);
    }

    execute_clap_cli()
}

#[cold]
#[inline(never)]
fn execute_clap_cli() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check { file, json } => {
            let filename = file.to_string_lossy().into_owned();
            match crate::check_file(&file) {
                Ok(_) => {
                    if !json {
                        println!("OK: {}", filename);
                    }
                    ExitCode::SUCCESS
                }
                Err(diags) => {
                    emit_diagnostics(&diags, json);
                    ExitCode::from(1)
                }
            }
        }
        Command::Run {
            file,
            trace,
            vm,
            json,
        } => execute_run(file, trace, vm, json),
        Command::Build {
            file,
            output,
            native,
            emit_c,
            shared,
            portable,
            emit_header,
            link,
            gpu,
            emit_gpu,
            json,
        } => {
            let filename = file.to_string_lossy().into_owned();
            let resolved_gpu = match (gpu, &emit_gpu) {
                (Some(g), _) => g,
                (None, Some(path)) => GpuTarget::from_output_path(path),
                (None, None) => GpuTarget::None,
            };
            let use_native = native
                || emit_c
                || shared
                || emit_header.is_some()
                || !link.is_empty()
                || gpu.is_some()
                || emit_gpu.is_some();
            let res = if use_native {
                let opts = NativeBuildOptions {
                    emit_c_only: emit_c,
                    shared,
                    portable,
                    emit_header,
                    links: link,
                    gpu: resolved_gpu,
                    emit_gpu,
                };
                compile_native(&file, &output, &opts)
            } else {
                build_bundle(&file, &output)
            };
            match res {
                Ok(()) => {
                    if !json {
                        let gpu_tag = if resolved_gpu.is_enabled() {
                            format!(" (gpu={})", resolved_gpu)
                        } else {
                            String::new()
                        };
                        if emit_c {
                            println!("Emitted C99{}: {}", gpu_tag, output.display());
                        } else if shared {
                            println!("Built shared library{}: {}", gpu_tag, output.display());
                        } else if use_native {
                            println!("Built native{}: {}", gpu_tag, output.display());
                        } else {
                            println!("Built: {}", output.display());
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(BuildError::Diagnostics(diags)) => {
                    emit_diagnostics(&diags, json);
                    ExitCode::from(1)
                }
                Err(BuildError::Io(msg)) => {
                    emit_simple_error(codes::E0401_RUNTIME, "io", &filename, msg, json);
                    ExitCode::from(1)
                }
            }
        }
        Command::Ir { file, gpu, json } => {
            let (src_file, checked) = match crate::check_file(&file) {
                Ok(v) => v,
                Err(diags) => {
                    emit_diagnostics(&diags, json);
                    return ExitCode::from(1);
                }
            };
            match lower_program(&src_file, &checked) {
                Ok(mut ir) => {
                    let gpu_stats = gpu.filter(|g| g.is_enabled()).map(|g| plan_gpu_offload(&mut ir, g));
                    let stats = plan_arenas(&mut ir);
                    print!("{}", ir);
                    if let Some(gs) = gpu_stats {
                        eprintln!(
                            "// GpuPlanStats: target={}, fused_matmuls={}, standalone_matmuls={}, elemwise_ops={}, total_gpu_ops={}",
                            gs.target,
                            gs.fused_matmuls,
                            gs.standalone_matmuls,
                            gs.elemwise_ops,
                            gs.total_gpu_ops
                        );
                    }
                    eprintln!(
                        "// ArenaPlanStats: frame_allocs={}, caller_allocs={}, promoted_returns={}, loop_arena_resets={}",
                        stats.frame_allocs,
                        stats.caller_allocs,
                        stats.promoted_returns,
                        stats.loop_arena_resets
                    );
                    ExitCode::SUCCESS
                }
                Err(diags) => {
                    emit_diagnostics(&diags, json);
                    ExitCode::from(1)
                }
            }
        }
        Command::Fmt {
            files,
            check,
            stdout,
            json,
        } => {
            if stdout && files.len() != 1 {
                emit_simple_error(
                    codes::E0401_RUNTIME,
                    "cli",
                    "<cli>",
                    "'mora fmt --stdout' hanya mendukung 1 file".to_string(),
                    json,
                );
                return ExitCode::from(1);
            }

            let mut needs_format = false;
            let mut had_error = false;
            for file in &files {
                let filename = file.to_string_lossy().into_owned();
                let source_text = match fs::read_to_string(file) {
                    Ok(s) => s,
                    Err(e) => {
                        emit_simple_error(
                            codes::E0401_RUNTIME,
                            "io",
                            &filename,
                            format!("gagal membaca file '{}': {}", filename, e),
                            json,
                        );
                        had_error = true;
                        continue;
                    }
                };
                let formatted = match format_source(&filename, &source_text) {
                    Ok(s) => s,
                    Err(diags) => {
                        emit_diagnostics(&diags, json);
                        had_error = true;
                        continue;
                    }
                };

                if stdout {
                    print!("{}", formatted);
                } else if check {
                    if formatted != source_text {
                        needs_format = true;
                        if !json {
                            eprintln!("Needs formatting: {}", filename);
                        }
                    }
                } else if formatted != source_text {
                    if let Err(e) = fs::write(file, &formatted) {
                        emit_simple_error(
                            codes::E0401_RUNTIME,
                            "io",
                            &filename,
                            format!("gagal menulis file '{}': {}", filename, e),
                            json,
                        );
                        had_error = true;
                    } else if !json {
                        println!("Formatted: {}", filename);
                    }
                }
            }

            if had_error || (check && needs_format) {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            }
        }
        Command::Test {
            paths,
            filter,
            json,
        } => {
            load_dotenv_for_target(paths.first().map(|p| p.as_path()));
            let (files, discovery_errors) = discover_test_files(&paths);
            let mut had_error = !discovery_errors.is_empty();
            let mut compile_errors: usize = discovery_errors.len();
            for (path_str, msg) in discovery_errors {
                emit_simple_error(codes::E0401_RUNTIME, "io", &path_str, msg, json);
            }

            let mut total_passed: usize = 0;
            let mut total_failed: usize = 0;
            let mut json_tests: Vec<serde_json::Value> = Vec::new();

            for (file, explicit) in files {
                let filename = file.to_string_lossy().into_owned();
                if !explicit {
                    if let Ok(raw) = fs::read_to_string(&file) {
                        let sf = SourceFile::new(&filename, &raw);
                        if let Ok(tokens) = lex(&sf) {
                            if let Ok(prog) = parse(&sf, &tokens) {
                                if !prog.items.iter().any(|it| matches!(it, Item::Test(_))) {
                                    continue;
                                }
                            }
                        }
                    }
                }

                let (src_file, checked) = match crate::check_file(&file) {
                    Ok(v) => v,
                    Err(diags) => {
                        emit_diagnostics(&diags, json);
                        compile_errors += 1;
                        had_error = true;
                        continue;
                    }
                };

                match run_tests_for_file(
                    &src_file,
                    &checked,
                    &src_file.name,
                    filter.as_deref(),
                    RuntimeConfig { trace: false },
                ) {
                    Ok(results) => {
                        for r in results {
                            let diag = r.error.as_ref().map(|e| e.to_diagnostic(Some(&src_file)));
                            if r.passed {
                                total_passed += 1;
                                if !json {
                                    println!("  PASS  {} :: {} ({} ms)", filename, r.name, r.duration_ms);
                                }
                            } else {
                                total_failed += 1;
                                if !json {
                                    println!("  FAIL  {} :: {} ({} ms)", filename, r.name, r.duration_ms);
                                    if let Some(ref d) = diag {
                                        eprint!("{}", d.render_human());
                                    }
                                }
                            }
                            json_tests.push(serde_json::json!({
                                "file": filename,
                                "name": r.name,
                                "passed": r.passed,
                                "duration_ms": r.duration_ms,
                                "error": diag,
                            }));
                        }
                    }
                    Err(err) => {
                        let diag = err.to_diagnostic(Some(&src_file));
                        emit_diagnostics(&[diag], json);
                        compile_errors += 1;
                        had_error = true;
                    }
                }
            }

            let ok = total_failed == 0 && !had_error;
            if json {
                let summary = serde_json::json!({
                    "ok": ok,
                    "passed": total_passed,
                    "failed": total_failed,
                    "compile_errors": compile_errors,
                    "tests": json_tests,
                });
                println!("{}", summary);
            } else {
                let status = if ok { "ok" } else { "FAILED" };
                println!(
                    "test result: {}. {} passed; {} failed",
                    status, total_passed, total_failed
                );
            }

            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Command::Lsp => ExitCode::from(crate::lsp::run_lsp_stdio() as u8),
    }
}

fn discover_test_files(paths: &[PathBuf]) -> (Vec<(PathBuf, bool)>, Vec<(String, String)>) {
    fn walk_mr_dir(
        dir: &Path,
        out: &mut BTreeMap<PathBuf, bool>,
        errs: &mut Vec<(String, String)>,
    ) {
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                errs.push((
                    dir.to_string_lossy().into_owned(),
                    format!("gagal membaca direktori: {}", e),
                ));
                return;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name.starts_with('.')
                    || matches!(name.as_str(), "target" | "node_modules" | "example")
                {
                    continue;
                }
                walk_mr_dir(&path, out, errs);
            } else if path.extension().and_then(|s| s.to_str()) == Some("mr") {
                out.entry(path).or_insert(false);
            }
        }
    }

    let roots = if paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        paths.to_vec()
    };
    let mut found: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut errs = Vec::new();
    for p in &roots {
        if p.is_file() {
            found
                .entry(p.clone())
                .and_modify(|e| *e = true)
                .or_insert(true);
        } else if p.is_dir() {
            walk_mr_dir(p, &mut found, &mut errs);
        } else {
            errs.push((
                p.to_string_lossy().into_owned(),
                format!("path '{}' tidak ditemukan", p.display()),
            ));
        }
    }
    (found.into_iter().collect(), errs)
}

fn parse_dotenv_lines(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim_start();
        }
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.is_empty()
            || key.as_bytes()[0].is_ascii_digit()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        let v = raw_val.trim();
        let val = if let Some(inner) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            let mut decoded = String::with_capacity(inner.len());
            let mut chars = inner.chars();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    match chars.next() {
                        Some('n') => decoded.push('\n'),
                        Some('r') => decoded.push('\r'),
                        Some('t') => decoded.push('\t'),
                        Some('"') => decoded.push('"'),
                        Some('\\') => decoded.push('\\'),
                        Some(other) => {
                            decoded.push('\\');
                            decoded.push(other);
                        }
                        None => decoded.push('\\'),
                    }
                } else {
                    decoded.push(ch);
                }
            }
            decoded
        } else if let Some(inner) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            inner.to_string()
        } else {
            let mut cutoff = v.len();
            let bytes = v.as_bytes();
            for i in 0..bytes.len() {
                if bytes[i] == b'#' && i > 0 && bytes[i - 1].is_ascii_whitespace() {
                    cutoff = i;
                    break;
                }
            }
            v[..cutoff].trim().to_string()
        };
        out.push((key.to_string(), val));
    }
    out
}

fn load_dotenv_file(path: &Path) {
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    for (key, val) in parse_dotenv_lines(&content) {
        if val.is_empty() || std::env::var_os(&key).is_some() {
            continue;
        }
        std::env::set_var(&key, &val);
    }
}

fn load_dotenv_for_target(target_path: Option<&Path>) {
    if let Some(p) = target_path {
        let dir = if p.is_dir() {
            Some(p)
        } else {
            p.parent().filter(|parent| !parent.as_os_str().is_empty())
        };
        if let Some(d) = dir {
            load_dotenv_file(&d.join(".env"));
        }
    }
    load_dotenv_file(Path::new(".env"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotenv_parses_quotes_comments_and_respects_existing_env() {
        let parsed = parse_dotenv_lines(
            r#"
# Comment line
MORA_DOTENV_PLAIN=deepseek-chat # inline comment
export MORA_DOTENV_QUOTED="https://api.example.com/v1"
MORA_DOTENV_SINGLE='sk-single#kept'
MORA_DOTENV_EMPTY=
123_BAD_KEY=ignored
"#,
        );
        assert_eq!(
            parsed,
            vec![
                ("MORA_DOTENV_PLAIN".to_string(), "deepseek-chat".to_string()),
                (
                    "MORA_DOTENV_QUOTED".to_string(),
                    "https://api.example.com/v1".to_string()
                ),
                ("MORA_DOTENV_SINGLE".to_string(), "sk-single#kept".to_string()),
                ("MORA_DOTENV_EMPTY".to_string(), String::new()),
            ]
        );

        let dir = std::env::temp_dir().join(format!("mora_dotenv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target_mr = dir.join("demo.mr");
        fs::write(&target_mr, "fn main() {}\n").unwrap();
        fs::write(
            dir.join(".env"),
            "MORA_DOTENV_TEST_NEW_KEY=from_dotenv\nMORA_DOTENV_TEST_EXISTING_KEY=overwritten\nMORA_DOTENV_TEST_EMPTY_KEY=\n",
        )
        .unwrap();

        std::env::set_var("MORA_DOTENV_TEST_EXISTING_KEY", "shell_value");
        std::env::remove_var("MORA_DOTENV_TEST_NEW_KEY");
        std::env::remove_var("MORA_DOTENV_TEST_EMPTY_KEY");

        load_dotenv_for_target(Some(&target_mr));

        assert_eq!(
            std::env::var("MORA_DOTENV_TEST_NEW_KEY").as_deref(),
            Ok("from_dotenv")
        );
        assert_eq!(
            std::env::var("MORA_DOTENV_TEST_EXISTING_KEY").as_deref(),
            Ok("shell_value")
        );
        assert!(std::env::var_os("MORA_DOTENV_TEST_EMPTY_KEY").is_none());

        std::env::remove_var("MORA_DOTENV_TEST_NEW_KEY");
        std::env::remove_var("MORA_DOTENV_TEST_EXISTING_KEY");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fast_cli_parsers_handle_run_bundle_and_fallback_flags() {
        let s = |xs: &[&str]| xs.iter().map(|x| (*x).to_string()).collect::<Vec<String>>();

        assert_eq!(try_parse_fast_bundled_args(s(&[])), Some((false, false)));
        assert_eq!(
            try_parse_fast_bundled_args(s(&["--json", "--trace"])),
            Some((true, true))
        );
        assert_eq!(try_parse_fast_bundled_args(s(&["--help"])), None);
        assert_eq!(try_parse_fast_bundled_args(s(&["-h"])), None);
        assert_eq!(try_parse_fast_bundled_args(s(&["--unknown"])), None);
        assert_eq!(
            try_parse_fast_bundled_args(s(&["--trace", "--trace"])),
            None
        );

        assert_eq!(
            try_parse_fast_run_args(s(&["run", "examples/compare/mora/agent.mr"])),
            Some((PathBuf::from("examples/compare/mora/agent.mr"), false, false, false))
        );
        assert_eq!(
            try_parse_fast_run_args(s(&["run", "--trace", "a.mr", "--json", "--vm"])),
            Some((PathBuf::from("a.mr"), true, true, true))
        );
        assert_eq!(try_parse_fast_run_args(s(&["run"])), None);
        assert_eq!(try_parse_fast_run_args(s(&["run", "--help"])), None);
        assert_eq!(try_parse_fast_run_args(s(&["run", "--", "a.mr"])), None);
        assert_eq!(try_parse_fast_run_args(s(&["run", "a.mr", "b.mr"])), None);
        assert_eq!(try_parse_fast_run_args(s(&["check", "a.mr"])), None);
        assert_eq!(try_parse_fast_run_args(s(&["--version"])), None);
    }
}
