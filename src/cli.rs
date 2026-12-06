// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::arena_planner::plan_arenas;
use crate::ast::Item;
use crate::bundler::{
    build_bundle_with_options_report, read_embedded_bundle, split_bundled_runtime_args,
    BuildError, BundleOptions, EmbeddedBundle,
};
use crate::checker::CheckedProgram;
use crate::codegen_native::{
    compile_hybrid_worker, compile_native_with_report, NativeBuildOptions,
};
use crate::store::{self, StoreHit};
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::fmt::format_source;
use crate::gpu::{plan_gpu_offload, GpuTarget};
use crate::hybrid::HybridNativeArtifact;
use crate::interpreter::{run_program, run_tests_for_file};
use crate::ir::lower_program;
use crate::lexer::lex;
use crate::manifest::{
    add_dependency_spec, find_manifest, init_project_with_template, load_manifest, publish_package,
    write_lockfile, DependencySource, DependencySpec, InitTemplate,
};
use crate::parser::parse;
use crate::runtime::{load_dotenv_for_target, RuntimeConfig};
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
    /// Parse and type/shape-check a .mr file (or project entry in mora.toml) without executing it
    Check {
        /// Path to the .mr source file (defaults to mora.toml [package] entry)
        file: Option<PathBuf>,
        /// Pure-include mode: resolve local .mr imports only, skip mora.toml/registry
        #[arg(long)]
        pure: bool,
        /// Emit diagnostics as one JSON object per line on stderr
        #[arg(long)]
        json: bool,
    },
    /// Check and execute a .mr file (or project entry in mora.toml) in the interpreter or --vm
    Run {
        /// Path to the .mr source file (defaults to mora.toml [package] entry)
        file: Option<PathBuf>,
        /// Print raw HTTP/LLM request and response traces (API keys redacted)
        #[arg(long)]
        trace: bool,
        /// Execute via Mora Bytecode VM (Mora IR + Arena Planner) instead of the AST interpreter
        #[arg(long)]
        vm: bool,
        /// Offload pure tensor functions to compiled native C99 kernels via IPC
        #[arg(long, conflicts_with = "vm")]
        hybrid: bool,
        /// Emit diagnostics as one JSON object per line on stderr
        #[arg(long)]
        json: bool,
        /// Program arguments forwarded to `os.args()` after `--`
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Bundle a .mr file with mora/mora-rt runtime, or compile to native C99 AOT / GPU / shared library
    Build {
        /// Path to the .mr source file (defaults to mora.toml [package] entry)
        file: Option<PathBuf>,
        /// Output binary (or C99 source with --emit-c / .so with --shared) path
        #[arg(short = 'o', long = "output")]
        output: PathBuf,
        /// Bundle using ultra-slim mora-rt-slim stub (no TLS/SQLite, smallest footprint)
        #[arg(long)]
        slim: bool,
        /// Explicit runtime stub executable path for bundle mode (overrides MORA_RT_BIN / sibling lookup)
        #[arg(long = "runtime")]
        runtime_bin: Option<PathBuf>,
        /// Embed compiled native C99 tensor kernels inside the bundle and offload automatically
        #[arg(long, conflicts_with_all = ["native", "shared", "emit_c"])]
        hybrid: bool,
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
        /// Compile native user C99 with -O1 against cached -O3 runtime for Go-like build speed
        #[arg(long)]
        fast: bool,
        /// Pure-include mode: resolve local .mr imports only, ignore mora.toml/registry
        #[arg(long)]
        pure: bool,
        /// Bypass content-addressed ~/.mora/store build cache and force a fresh compile
        #[arg(long = "no-cache")]
        no_cache: bool,
        /// Emit native Windows x86-64 PE64 executable directly (Zero GCC / Zero LLVM)
        #[arg(long = "x64")]
        direct_x64: bool,
        /// Build a Windows GUI subsystem executable (-mwindows / /SUBSYSTEM:WINDOWS, no console window)
        #[arg(long)]
        gui: bool,
        /// Print per-phase compiler & store timing breakdown to stderr
        #[arg(long)]
        timings: bool,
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
        /// Path to the .mr source file (defaults to mora.toml [package] entry)
        file: Option<PathBuf>,
        /// Run the GPU compute offloading & fusion pass (auto, vulkan, cuda, metal, none)
        #[arg(long, num_args = 0..=1, default_missing_value = "auto")]
        gpu: Option<GpuTarget>,
        /// Emit diagnostics as one JSON object per line on stderr
        #[arg(long)]
        json: bool,
    },
    /// Initialize a new Mora package with mora.toml and src/main.mr
    Init {
        /// Target directory (defaults to current directory)
        dir: Option<PathBuf>,
        /// Package name (defaults to directory name)
        #[arg(long)]
        name: Option<String>,
        /// Starter template (default, agent, mcp, daemon, tensor)
        #[arg(long, default_value = "default")]
        template: String,
        /// Emit JSON output on stdout / diagnostics on stderr
        #[arg(long)]
        json: bool,
    },
    /// Manage mora.toml dependencies and deterministic mora.lock
    Pkg {
        #[command(subcommand)]
        action: PkgCommand,
    },
    /// Pack and publish a Mora package to a remote package registry
    Publish {
        /// Path to mora.toml (defaults to searching current/parent directories)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Registry base URL (defaults to MORA_REGISTRY_URL or https://registry.mora-lang.org)
        #[arg(long)]
        registry: Option<String>,
        /// Registry auth token (defaults to MORA_REGISTRY_TOKEN env var)
        #[arg(long)]
        token: Option<String>,
        /// Pack and verify without uploading to the registry
        #[arg(long)]
        dry_run: bool,
        /// Skip type/shape verification of package entry before packing
        #[arg(long)]
        no_verify: bool,
        /// Emit JSON output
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
    /// Manage the Forge-inspired content-addressed build store (~/.mora/store)
    Store {
        #[command(subcommand)]
        action: StoreCommand,
    },
    /// Watch .mr files in-process for sub-millisecond incremental checks and cached builds
    Watch {
        /// Entry .mr file to watch (defaults to mora.toml [package] entry)
        file: Option<PathBuf>,
        /// Optional native output binary to rebuild on change
        #[arg(short = 'o', long = "output")]
        output: Option<PathBuf>,
        /// Omit -march=native for portable binaries across CPUs
        #[arg(long)]
        portable: bool,
        /// Compile native user C99 with -O1
        #[arg(long)]
        fast: bool,
        /// Pure-include mode: resolve local .mr imports only, ignore mora.toml/registry
        #[arg(long)]
        pure: bool,
        /// Extra C files, objects, or libraries to link
        #[arg(long = "link")]
        link: Vec<String>,
        /// Polling interval in milliseconds
        #[arg(long = "interval-ms", default_value_t = 50)]
        interval_ms: u64,
        /// Emit diagnostics as JSON on stderr
        #[arg(long)]
        json: bool,
    },
    /// Check local toolchain, C compiler, ~/.mora/store health, and runtime availability
    Doctor {
        /// Emit machine-readable JSON health report
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum StoreCommand {
    /// Show cached artifacts, objects, and disk usage in ~/.mora/store
    Status,
    /// Verify SHA-256 integrity of every cached binary and index entry
    Verify,
    /// Remove corrupt/dangling entries (or everything with --all)
    Gc {
        /// Remove all cached artifacts, objects, and indexes
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum PkgCommand {
    /// List package metadata and declared dependencies from mora.toml
    List {
        /// Path to mora.toml (defaults to searching current/parent directories)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Emit JSON output
        #[arg(long)]
        json: bool,
    },
    /// Validate mora.toml, verify dependencies, and type/shape-check package entry
    Check {
        /// Path to mora.toml (defaults to searching current/parent directories)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Emit diagnostics as JSON
        #[arg(long)]
        json: bool,
    },
    /// Register a local path or git dependency in mora.toml
    Add {
        /// Dependency package name (for `import "<name>"`)
        name: String,
        /// Local directory or .mr file path relative to mora.toml
        #[arg(long = "path", conflicts_with = "git")]
        dep_path: Option<String>,
        /// Git repository URL (https://, ssh://, file://, etc.)
        #[arg(long = "git", conflicts_with = "dep_path")]
        git: Option<String>,
        /// Pin git dependency to an exact commit SHA
        #[arg(long = "rev", requires = "git", conflicts_with_all = ["branch", "tag"])]
        rev: Option<String>,
        /// Track a git branch
        #[arg(long = "branch", requires = "git", conflicts_with_all = ["rev", "tag"])]
        branch: Option<String>,
        /// Pin git dependency to a git tag
        #[arg(long = "tag", requires = "git", conflicts_with_all = ["rev", "branch"])]
        tag: Option<String>,
        /// Subdirectory inside git repository containing the Mora package
        #[arg(long = "subdir", requires = "git")]
        subdir: Option<String>,
        /// Package version from a Mora package registry (e.g. `0.1.0`)
        #[arg(long = "version", conflicts_with_all = ["dep_path", "git"])]
        version: Option<String>,
        /// Registry base URL (defaults to MORA_REGISTRY_URL or https://registry.mora-lang.org)
        #[arg(long = "registry", requires = "version")]
        registry: Option<String>,
        /// Optional custom entry file inside dependency directory
        #[arg(long)]
        entry: Option<String>,
        /// Path to mora.toml (defaults to searching current/parent directories)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Emit JSON output
        #[arg(long)]
        json: bool,
    },
    /// Generate deterministic mora.lock with SHA-256 digests of resolved dependencies
    Lock {
        /// Path to mora.toml (defaults to searching current/parent directories)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Emit JSON output
        #[arg(long)]
        json: bool,
    },
    /// Pack and publish the current package to a remote Mora registry
    Publish {
        /// Path to mora.toml (defaults to searching current/parent directories)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Registry base URL (defaults to MORA_REGISTRY_URL or https://registry.mora-lang.org)
        #[arg(long)]
        registry: Option<String>,
        /// Registry auth token (defaults to MORA_REGISTRY_TOKEN env var)
        #[arg(long)]
        token: Option<String>,
        /// Pack and verify without uploading to the registry
        #[arg(long)]
        dry_run: bool,
        /// Skip type/shape verification of package entry before packing
        #[arg(long)]
        no_verify: bool,
        /// Emit JSON output
        #[arg(long)]
        json: bool,
    },
}

fn resolve_manifest_arg(manifest: Option<PathBuf>, json: bool) -> Result<PathBuf, ExitCode> {
    if let Some(p) = manifest {
        if p.is_file() {
            return Ok(p);
        }
        emit_simple_error(
            codes::E0204_MODULE_ERROR,
            "manifest",
            &p.to_string_lossy(),
            format!("file manifest '{}' tidak ditemukan", p.display()),
            json,
        );
        return Err(ExitCode::from(1));
    }
    if let Some(found) = find_manifest(Path::new(".")) {
        return Ok(found);
    }
    emit_simple_error(
        codes::E0204_MODULE_ERROR,
        "manifest",
        "mora.toml",
        "file `mora.toml` tidak ditemukan di direktori saat ini atau induknya (jalankan `mora init`)".to_string(),
        json,
    );
    Err(ExitCode::from(1))
}

fn resolve_entry_file(file: Option<PathBuf>, json: bool) -> Result<PathBuf, ExitCode> {
    if let Some(p) = file {
        return Ok(p);
    }
    let manifest_path = find_manifest(Path::new(".")).ok_or_else(|| {
        emit_simple_error(
            codes::E0401_RUNTIME,
            "cli",
            "<cli>",
            "berikan path file `.mr` atau jalankan di dalam proyek yang memiliki `mora.toml`".to_string(),
            json,
        );
        ExitCode::from(1)
    })?;
    let m = load_manifest(&manifest_path).map_err(|msg| {
        emit_simple_error(
            codes::E0204_MODULE_ERROR,
            "manifest",
            &manifest_path.to_string_lossy(),
            msg,
            json,
        );
        ExitCode::from(1)
    })?;
    let base = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    Ok(base.join(m.package.entry))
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

fn run_prechecked_program(
    checked: &CheckedProgram,
    src_file: &SourceFile,
    trace: bool,
    json: bool,
    args: Vec<String>,
    hybrid: Option<HybridNativeArtifact>,
) -> ExitCode {
    if let Err(err) = run_program(
        checked,
        RuntimeConfig {
            trace,
            args,
            hybrid,
        },
    ) {
        if let Some(code) = err.exit_code {
            return ExitCode::from((code & 0xff) as u8);
        }
        let diag = err.to_diagnostic(Some(src_file));
        emit_diagnostics(&[diag], json);
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}

fn run_checked_source(
    src_file: &SourceFile,
    trace: bool,
    json: bool,
    args: Vec<String>,
) -> ExitCode {
    let checked = match crate::check_loaded(src_file) {
        Ok(c) => c,
        Err(diags) => {
            emit_diagnostics(&diags, json);
            return ExitCode::from(1);
        }
    };

    run_prechecked_program(&checked, src_file, trace, json, args, None)
}

fn run_source_text(
    filename: &str,
    source_text: &str,
    trace: bool,
    json: bool,
    args: Vec<String>,
) -> ExitCode {
    let src_file = SourceFile::new(filename, source_text);
    run_checked_source(&src_file, trace, json, args)
}

#[cfg(test)]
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

fn execute_run(
    file: PathBuf,
    trace: bool,
    vm: bool,
    hybrid: bool,
    json: bool,
    args: Vec<String>,
) -> ExitCode {
    load_dotenv_for_target(Some(&file));
    let filename = file.to_string_lossy().into_owned();
    let (src_file, checked) = match crate::check_file(&file) {
        Ok(v) => v,
        Err(diags) => {
            emit_diagnostics(&diags, json);
            return ExitCode::from(1);
        }
    };
    if vm {
        execute_run_vm_cold(&src_file, &checked, json)
    } else {
        let hybrid_art = if hybrid {
            match compile_hybrid_worker(&src_file, &checked, false, GpuTarget::None) {
                Ok(art) => art,
                Err(BuildError::Diagnostics(diags)) => {
                    emit_diagnostics(&diags, json);
                    return ExitCode::from(1);
                }
                Err(BuildError::Io(msg)) => {
                    emit_simple_error(codes::E0401_RUNTIME, "io", &filename, msg, json);
                    return ExitCode::from(1);
                }
            }
        } else {
            None
        };
        if let Err(err) = run_program(
            &checked,
            RuntimeConfig {
                trace,
                args,
                hybrid: hybrid_art,
            },
        ) {
            if let Some(code) = err.exit_code {
                return ExitCode::from((code & 0xff) as u8);
            }
            let diag = err.to_diagnostic(Some(&src_file));
            emit_diagnostics(&[diag], json);
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        }
    }
}

pub fn execute_cli() -> ExitCode {
    // If this binary has an embedded Mora bundle appended, execute it directly.
    match read_embedded_bundle() {
        Ok(Some(EmbeddedBundle::V2Checked {
            filename,
            segments,
            checked,
            hybrid,
        })) => {
            let (trace, json, program_args) =
                split_bundled_runtime_args(std::env::args().skip(1));
            load_dotenv_for_target(None);
            let src_file = SourceFile::with_segments(filename, String::new(), segments);
            return run_prechecked_program(&checked, &src_file, trace, json, program_args, hybrid);
        }
        Ok(Some(EmbeddedBundle::V1Source { filename, source })) => {
            let (trace, json, program_args) =
                split_bundled_runtime_args(std::env::args().skip(1));
            load_dotenv_for_target(None);
            return run_source_text(&filename, &source, trace, json, program_args);
        }
        Ok(None) => {}
        Err(msg) => {
            emit_simple_error(codes::E0401_RUNTIME, "runtime", "<bundle>", msg, false);
            return ExitCode::from(1);
        }
    }

    if let Some((file, trace, vm, json)) = try_parse_fast_run_args(std::env::args().skip(1)) {
        return execute_run(file, trace, vm, false, json, Vec::new());
    }
    if let Some((file, pure, json)) = try_parse_fast_check_args(std::env::args().skip(1)) {
        let filename = file.to_string_lossy().into_owned();
        let res = if pure {
            crate::check_file_pure(&file)
        } else {
            crate::check_file(&file)
        };
        return match res {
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
        };
    }

    execute_clap_cli()
}

fn try_parse_fast_check_args<I>(args: I) -> Option<(PathBuf, bool, bool)>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    if iter.next().as_deref()? != "check" {
        return None;
    }
    let mut file: Option<PathBuf> = None;
    let mut pure = false;
    let mut json = false;
    for arg in iter {
        match arg.as_str() {
            "--pure" => {
                if pure {
                    return None;
                }
                pure = true;
            }
            "--json" => {
                if json {
                    return None;
                }
                json = true;
            }
            s if s.starts_with('-') => return None,
            _ => {
                if file.is_some() {
                    return None;
                }
                file = Some(PathBuf::from(arg));
            }
        }
    }
    Some((file?, pure, json))
}

#[cold]
#[inline(never)]
fn execute_clap_cli() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check { file, pure, json } => {
            let file = match resolve_entry_file(file, json) {
                Ok(f) => f,
                Err(code) => return code,
            };
            let filename = file.to_string_lossy().into_owned();
            let res = if pure {
                crate::check_file_pure(&file)
            } else {
                crate::check_file(&file)
            };
            match res {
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
            hybrid,
            json,
            args,
        } => {
            let file = match resolve_entry_file(file, json) {
                Ok(f) => f,
                Err(code) => return code,
            };
            execute_run(file, trace, vm, hybrid, json, args)
        }
        Command::Build {
            file,
            output,
            slim,
            runtime_bin,
            hybrid,
            native,
            emit_c,
            shared,
            portable,
            fast,
            pure,
            no_cache,
            direct_x64,
            gui,
            timings,
            emit_header,
            link,
            gpu,
            emit_gpu,
            json,
        } => {
            let file = match resolve_entry_file(file, json) {
                Ok(f) => f,
                Err(code) => return code,
            };
            let filename = file.to_string_lossy().into_owned();
            let resolved_gpu = match (gpu, &emit_gpu) {
                (Some(g), _) => g,
                (None, Some(path)) => GpuTarget::from_output_path(path),
                (None, None) => GpuTarget::None,
            };
            let use_native = !hybrid
                && (native
                    || direct_x64
                    || emit_c
                    || shared
                    || emit_header.is_some()
                    || !link.is_empty()
                    || gpu.is_some()
                    || emit_gpu.is_some());
            let mut store_hit: Option<StoreHit> = None;
            let res: Result<usize, BuildError> = if use_native {
                if slim || runtime_bin.is_some() {
                    Err(BuildError::Io(
                        "`--slim` dan `--runtime` hanya berlaku untuk bundle runtime `mora-rt`, bukan mode `--native`/`--shared`".to_string(),
                    ))
                } else {
                    let manifest_links: Result<Vec<String>, BuildError> = if pure {
                        Ok(Vec::new())
                    } else {
                        let search_dir = file
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."));
                        if let Some(mpath) = find_manifest(search_dir) {
                            match load_manifest(&mpath) {
                                Ok(m) => {
                                    let mdir = mpath.parent().unwrap_or_else(|| Path::new("."));
                                    Ok(m.native
                                        .resolved_flags_for_target(mdir, std::env::consts::OS))
                                }
                                Err(msg) => Err(BuildError::Io(msg)),
                            }
                        } else {
                            Ok(Vec::new())
                        }
                    };
                    manifest_links.and_then(|mut all_links| {
                        all_links.extend(link);
                        let opts = NativeBuildOptions {
                            emit_c_only: emit_c,
                            shared,
                            portable,
                            fast,
                            pure_imports: pure,
                            no_cache,
                            direct_x64,
                            gui,
                            timings,
                            emit_header,
                            links: all_links,
                            gpu: resolved_gpu,
                            emit_gpu,
                        };
                        compile_native_with_report(&file, &output, &opts).map(|hit| {
                            store_hit = hit;
                            0
                        })
                    })
                }
            } else {
                let b_opts = BundleOptions {
                    runtime_bin,
                    slim,
                    hybrid,
                    portable,
                    gpu: resolved_gpu,
                };
                build_bundle_with_options_report(&file, &output, &b_opts)
            };
            match res {
                Ok(hybrid_kernels) => {
                    if !json {
                        let gpu_tag = if resolved_gpu.is_enabled() {
                            format!(" (gpu={})", resolved_gpu)
                        } else {
                            String::new()
                        };
                        let cache_tag = match store_hit {
                            Some(StoreHit::UpToDate) => " [store: up-to-date]",
                            Some(StoreHit::Restored) => " [store: restored]",
                            None => "",
                        };
                        if emit_c {
                            println!("Emitted C99{}: {}", gpu_tag, output.display());
                        } else if shared {
                            println!("Built shared library{}{}: {}", gpu_tag, cache_tag, output.display());
                        } else if use_native {
                            println!("Built native{}{}: {}", gpu_tag, cache_tag, output.display());
                        } else if hybrid {
                            println!(
                                "Built hybrid bundle ({} native kernel(s)){}: {}",
                                hybrid_kernels,
                                gpu_tag,
                                output.display()
                            );
                        } else if slim {
                            println!("Built slim bundle: {}", output.display());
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
            let file = match resolve_entry_file(file, json) {
                Ok(f) => f,
                Err(code) => return code,
            };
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
        Command::Init {
            dir,
            name,
            template,
            json,
        } => {
            let target_dir = dir.unwrap_or_else(|| PathBuf::from("."));
            let tpl = match InitTemplate::parse(&template) {
                Ok(t) => t,
                Err(msg) => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &target_dir.to_string_lossy(),
                        msg,
                        json,
                    );
                    return ExitCode::from(1);
                }
            };
            match init_project_with_template(&target_dir, name.as_deref(), tpl) {
                Ok(manifest_path) => {
                    if json {
                        let out = serde_json::json!({
                            "status": "ok",
                            "template": tpl.as_str(),
                            "manifest": manifest_path.to_string_lossy(),
                        });
                        println!("{}", out);
                    } else if tpl == InitTemplate::Default {
                        println!("Initialized Mora package: {}", manifest_path.display());
                    } else {
                        println!(
                            "Initialized Mora package ({}): {}",
                            tpl.as_str(),
                            manifest_path.display()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(msg) => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &target_dir.to_string_lossy(),
                        msg,
                        json,
                    );
                    ExitCode::from(1)
                }
            }
        }
        Command::Pkg { action } => execute_pkg_command(action),
        Command::Publish {
            manifest,
            registry,
            token,
            dry_run,
            no_verify,
            json,
        } => execute_publish_command(manifest, registry, token, dry_run, no_verify, json),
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
                    RuntimeConfig {
                        trace: false,
                        ..Default::default()
                    },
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
        Command::Store { action } => {
            let root = store::resolve_store_dir();
            match action {
                StoreCommand::Status => {
                    let st = store::store_status(&root);
                    let total = st.bin_bytes + st.obj_bytes + st.idx_bytes;
                    println!("Store: {}", st.root.display());
                    println!(
                        "  bin: {} artifact(s) ({:.2} KiB)",
                        st.bin_count,
                        st.bin_bytes as f64 / 1024.0
                    );
                    println!(
                        "  obj: {} object(s)   ({:.2} KiB)",
                        st.obj_count,
                        st.obj_bytes as f64 / 1024.0
                    );
                    println!(
                        "  idx: {} index(es)   ({:.2} KiB)",
                        st.idx_count,
                        st.idx_bytes as f64 / 1024.0
                    );
                    println!("  total: {:.2} KiB", total as f64 / 1024.0);
                    ExitCode::SUCCESS
                }
                StoreCommand::Verify => {
                    let rep = store::store_verify(&root);
                    println!(
                        "Store verify ({}): {} bin(s) ok, {} idx(es) ok, {} obj(s)",
                        rep.root.display(),
                        rep.bins_ok,
                        rep.idx_ok,
                        rep.objs_found
                    );
                    if rep.corrupt.is_empty() {
                        println!("OK: integrity verified");
                        ExitCode::SUCCESS
                    } else {
                        for c in &rep.corrupt {
                            eprintln!("CORRUPT: {}", c);
                        }
                        ExitCode::from(1)
                    }
                }
                StoreCommand::Gc { all } => {
                    let (n, freed) = store::store_gc(&root, all);
                    println!(
                        "Store gc ({}): removed {} file(s), freed {:.2} KiB",
                        root.display(),
                        n,
                        freed as f64 / 1024.0
                    );
                    ExitCode::SUCCESS
                }
            }
        }
        Command::Watch {
            file,
            output,
            portable,
            fast,
            pure,
            link,
            interval_ms,
            json,
        } => {
            let file = match resolve_entry_file(file, json) {
                Ok(f) => f,
                Err(code) => return code,
            };
            let mut all_links = if pure {
                Vec::new()
            } else {
                let search_dir = file
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                find_manifest(search_dir)
                    .and_then(|mp| {
                        load_manifest(&mp).ok().map(|m| {
                            let md = mp.parent().unwrap_or_else(|| Path::new("."));
                            m.native.resolved_flags_for_target(md, std::env::consts::OS)
                        })
                    })
                    .unwrap_or_default()
            };
            all_links.extend(link);
            let opts = NativeBuildOptions {
                portable,
                fast,
                pure_imports: pure,
                links: all_links,
                gpu: GpuTarget::None,
                ..NativeBuildOptions::default()
            };

            let snap_of = |paths: &[PathBuf]| -> BTreeMap<PathBuf, (u64, std::time::SystemTime)> {
                let mut m = BTreeMap::new();
                for p in paths {
                    if let Ok(meta) = fs::metadata(p) {
                        m.insert(
                            p.clone(),
                            (
                                meta.len(),
                                meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                            ),
                        );
                    }
                }
                m
            };

            let run_once = || -> Vec<PathBuf> {
                let t0 = std::time::Instant::now();
                let mut watched = match crate::module_loader::load_source_with_files(&file, pure) {
                    Ok((src, files)) => {
                        if let Some(out) = &output {
                            match compile_native_with_report(&file, out, &opts) {
                                Ok(hit) => {
                                    let tag = match hit {
                                        Some(StoreHit::UpToDate) => "up-to-date [store hit]",
                                        Some(StoreHit::Restored) => "restored [store hit]",
                                        None => "built",
                                    };
                                    println!(
                                        "[watch] {}: {} ({:.3} ms)",
                                        tag,
                                        out.display(),
                                        t0.elapsed().as_secs_f64() * 1000.0
                                    );
                                }
                                Err(BuildError::Diagnostics(d)) => emit_diagnostics(&d, json),
                                Err(BuildError::Io(e)) => eprintln!("[watch] error: {}", e),
                            }
                        } else {
                            match crate::check_loaded_fast(&src) {
                                Ok(_) => println!(
                                    "[watch] OK: {} ({:.3} ms)",
                                    file.display(),
                                    t0.elapsed().as_secs_f64() * 1000.0
                                ),
                                Err(d) => emit_diagnostics(&d, json),
                            }
                        }
                        files
                    }
                    Err(d) => {
                        emit_diagnostics(&d, json);
                        vec![file.clone()]
                    }
                };
                for l in &opts.links {
                    let p = Path::new(l);
                    if l.ends_with(".c") && p.is_file() {
                        watched.push(p.to_path_buf());
                    }
                }
                watched
            };

            let base_ms = interval_ms.max(10);
            let max_ms = base_ms.max(250);
            let mut cur_ms = base_ms;
            println!(
                "[watch] watching {} (backoff={}..{} ms, Ctrl+C to stop)",
                file.display(),
                base_ms,
                max_ms
            );
            let mut watched = run_once();
            let mut snap = snap_of(&watched);
            loop {
                std::thread::sleep(std::time::Duration::from_millis(cur_ms));
                let next = snap_of(&watched);
                if next != snap {
                    watched = run_once();
                    snap = snap_of(&watched);
                    cur_ms = base_ms;
                } else {
                    cur_ms = (cur_ms * 2).min(max_ms);
                }
            }
        }
        Command::Doctor { json } => execute_doctor(json),
    }
}

fn execute_doctor(json: bool) -> ExitCode {
    struct CheckItem {
        name: &'static str,
        status: &'static str,
        detail: String,
    }

    let mut checks = Vec::new();
    let mut has_fail = false;

    let exe_str = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "mora".to_string());
    checks.push(CheckItem {
        name: "mora",
        status: "pass",
        detail: format!(
            "v{} ({}/{}) at {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            exe_str
        ),
    });

    let is_windows = cfg!(target_os = "windows");
    let env_cc = std::env::var("MORA_CC").ok();
    let (cc_bin, is_msvc) =
        crate::codegen_native::driver::select_c_compiler(env_cc.as_deref(), is_windows);
    if crate::codegen_native::driver::command_exists_in_path(&cc_bin) {
        checks.push(CheckItem {
            name: "c_compiler",
            status: "pass",
            detail: format!("{} ({})", cc_bin, if is_msvc { "msvc" } else { "posix" }),
        });
    } else {
        has_fail = true;
        checks.push(CheckItem {
            name: "c_compiler",
            status: "FAIL",
            detail: format!(
                "'{}' not found in PATH; install gcc/clang/MSVC or set MORA_CC",
                cc_bin
            ),
        });
    }

    let store_root = store::resolve_store_dir();
    if let Err(e) = fs::create_dir_all(&store_root) {
        has_fail = true;
        checks.push(CheckItem {
            name: "store",
            status: "FAIL",
            detail: format!("{} not writable: {}", store_root.display(), e),
        });
    } else {
        let st = store::store_status(&store_root);
        let rep = store::store_verify(&store_root);
        if !rep.corrupt.is_empty() {
            checks.push(CheckItem {
                name: "store",
                status: "warn",
                detail: format!(
                    "{} ({} bins, {} corrupt; run 'mora store gc')",
                    store_root.display(),
                    st.bin_count,
                    rep.corrupt.len()
                ),
            });
        } else {
            checks.push(CheckItem {
                name: "store",
                status: "pass",
                detail: format!(
                    "{} ({} bins, {} objects, {} bytes)",
                    store_root.display(),
                    st.bin_count,
                    st.obj_count,
                    st.bin_bytes + st.obj_bytes
                ),
            });
        }
    }

    let rt_env = std::env::var("MORA_RT_BIN").ok().map(PathBuf::from);
    let rt_sibling = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|dir| dir.join(format!("mora-rt{}", std::env::consts::EXE_SUFFIX)))
    });
    let rt_found = rt_env
        .filter(|p| p.is_file())
        .or_else(|| rt_sibling.filter(|p| p.is_file()));
    if let Some(rtp) = rt_found {
        checks.push(CheckItem {
            name: "mora_rt",
            status: "pass",
            detail: format!("found at {}", rtp.display()),
        });
    } else {
        checks.push(CheckItem {
            name: "mora_rt",
            status: "warn",
            detail: "not found next to mora binary (optional; needed for 'mora build' without --slim)".to_string(),
        });
    }

    if json {
        let json_checks: Vec<serde_json::Value> = checks
            .iter()
            .map(|c| {
                serde_json::json!({
                    "name": c.name,
                    "status": c.status,
                    "detail": c.detail,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({
                "ok": !has_fail,
                "checks": json_checks,
            })
        );
    } else {
        for c in &checks {
            println!("[{:>4}] {}: {}", c.status, c.name, c.detail);
        }
    }

    if has_fail {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

type DiscoveredTests = (Vec<(PathBuf, bool)>, Vec<(String, String)>);

fn discover_test_files(paths: &[PathBuf]) -> DiscoveredTests {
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

fn execute_pkg_command(action: PkgCommand) -> ExitCode {
    match action {
        PkgCommand::List { manifest, json } => {
            let mpath = match resolve_manifest_arg(manifest, json) {
                Ok(p) => p,
                Err(code) => return code,
            };
            let m = match load_manifest(&mpath) {
                Ok(m) => m,
                Err(msg) => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &mpath.to_string_lossy(),
                        msg,
                        json,
                    );
                    return ExitCode::from(1);
                }
            };
            if json {
                let deps: Vec<_> = m
                    .dependencies
                    .values()
                    .map(|d| match &d.source {
                        DependencySource::Path(p) => serde_json::json!({
                            "name": d.name,
                            "source": "path",
                            "path": p,
                            "entry": d.entry,
                        }),
                        DependencySource::Git {
                            url,
                            rev,
                            branch,
                            tag,
                            subdir,
                        } => serde_json::json!({
                            "name": d.name,
                            "source": "git",
                            "git": url,
                            "rev": rev,
                            "branch": branch,
                            "tag": tag,
                            "subdir": subdir,
                            "entry": d.entry,
                        }),
                        DependencySource::Registry { version, registry } => serde_json::json!({
                            "name": d.name,
                            "source": "registry",
                            "version": version,
                            "registry": registry,
                            "entry": d.entry,
                        }),
                    })
                    .collect();
                let out = serde_json::json!({
                    "name": m.package.name,
                    "version": m.package.version,
                    "entry": m.package.entry,
                    "dependencies": deps,
                });
                println!("{}", out);
            } else {
                println!(
                    "Package: {} v{} (entry: {})",
                    m.package.name, m.package.version, m.package.entry
                );
                if m.dependencies.is_empty() {
                    println!("Dependencies: (none)");
                } else {
                    println!("Dependencies:");
                    for (k, d) in &m.dependencies {
                        match &d.entry {
                            Some(e) => println!("  - {} = {} (entry: {})", k, d.display_source(), e),
                            None => println!("  - {} = {}", k, d.display_source()),
                        }
                    }
                }
            }
            ExitCode::SUCCESS
        }
        PkgCommand::Check { manifest, json } => {
            let mpath = match resolve_manifest_arg(manifest, json) {
                Ok(p) => p,
                Err(code) => return code,
            };
            let m = match load_manifest(&mpath) {
                Ok(m) => m,
                Err(msg) => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &mpath.to_string_lossy(),
                        msg,
                        json,
                    );
                    return ExitCode::from(1);
                }
            };
            let base = mpath.parent().unwrap_or_else(|| Path::new("."));
            let entry_path = base.join(&m.package.entry);
            match crate::check_file(&entry_path) {
                Ok(_) => {
                    if json {
                        let out = serde_json::json!({
                            "status": "ok",
                            "package": m.package.name,
                            "entry": entry_path.to_string_lossy(),
                            "dependencies": m.dependencies.len(),
                        });
                        println!("{}", out);
                    } else {
                        println!(
                            "OK: package '{}' v{} ({} dependencies, entry: {})",
                            m.package.name,
                            m.package.version,
                            m.dependencies.len(),
                            entry_path.display()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(diags) => {
                    emit_diagnostics(&diags, json);
                    ExitCode::from(1)
                }
            }
        }
        PkgCommand::Add {
            name,
            dep_path,
            git,
            rev,
            branch,
            tag,
            subdir,
            version,
            registry,
            entry,
            manifest,
            json,
        } => {
            let mpath = match resolve_manifest_arg(manifest, json) {
                Ok(p) => p,
                Err(code) => return code,
            };
            let source = match (dep_path, git, version) {
                (Some(p), None, None) => DependencySource::Path(p),
                (None, Some(url), None) => DependencySource::Git {
                    url,
                    rev,
                    branch,
                    tag,
                    subdir,
                },
                (None, None, Some(ver)) => DependencySource::Registry {
                    version: ver,
                    registry,
                },
                _ => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &mpath.to_string_lossy(),
                        "harus menyertakan `--path <dir>`, `--git <url>`, atau `--version <semver>`".to_string(),
                        json,
                    );
                    return ExitCode::from(1);
                }
            };
            let spec = DependencySpec {
                name: name.clone(),
                source: source.clone(),
                entry: entry.clone(),
            };
            match add_dependency_spec(&mpath, spec.clone()) {
                Ok(()) => {
                    if json {
                        let out = match &source {
                            DependencySource::Path(p) => serde_json::json!({
                                "status": "ok",
                                "added": name,
                                "source": "path",
                                "path": p,
                                "manifest": mpath.to_string_lossy(),
                            }),
                            DependencySource::Git {
                                url,
                                rev,
                                branch,
                                tag,
                                subdir,
                            } => serde_json::json!({
                                "status": "ok",
                                "added": name,
                                "source": "git",
                                "git": url,
                                "rev": rev,
                                "branch": branch,
                                "tag": tag,
                                "subdir": subdir,
                                "manifest": mpath.to_string_lossy(),
                            }),
                            DependencySource::Registry { version, registry } => {
                                serde_json::json!({
                                    "status": "ok",
                                    "added": name,
                                    "source": "registry",
                                    "version": version,
                                    "registry": registry,
                                    "manifest": mpath.to_string_lossy(),
                                })
                            }
                        };
                        println!("{}", out);
                    } else {
                        println!(
                            "Added dependency '{}' = {} to {}",
                            name,
                            spec.display_source(),
                            mpath.display()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(msg) => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &mpath.to_string_lossy(),
                        msg,
                        json,
                    );
                    ExitCode::from(1)
                }
            }
        }
        PkgCommand::Lock { manifest, json } => {
            let mpath = match resolve_manifest_arg(manifest, json) {
                Ok(p) => p,
                Err(code) => return code,
            };
            match write_lockfile(&mpath) {
                Ok((lock_path, deps)) => {
                    if json {
                        let items: Vec<_> = deps
                            .iter()
                            .map(|d| {
                                serde_json::json!({
                                    "name": d.name,
                                    "source": d.source_kind,
                                    "path": d.path,
                                    "git": d.git,
                                    "ref": d.git_ref,
                                    "rev": d.rev,
                                    "subdir": d.subdir,
                                    "version": d.version,
                                    "registry": d.registry,
                                    "entry": d.entry_rel,
                                    "sha256": d.sha256,
                                })
                            })
                            .collect();
                        println!(
                            "{}",
                            serde_json::json!({
                                "status": "ok",
                                "lockfile": lock_path.to_string_lossy(),
                                "packages": items,
                            })
                        );
                    } else {
                        println!(
                            "Locked {} package(s) into {}",
                            deps.len(),
                            lock_path.display()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(msg) => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &mpath.to_string_lossy(),
                        msg,
                        json,
                    );
                    ExitCode::from(1)
                }
            }
        }
        PkgCommand::Publish {
            manifest,
            registry,
            token,
            dry_run,
            no_verify,
            json,
        } => execute_publish_command(manifest, registry, token, dry_run, no_verify, json),
    }
}

fn execute_publish_command(
    manifest: Option<PathBuf>,
    registry: Option<String>,
    token: Option<String>,
    dry_run: bool,
    no_verify: bool,
    json: bool,
) -> ExitCode {
    let mpath = match resolve_manifest_arg(manifest, json) {
        Ok(p) => p,
        Err(code) => return code,
    };
    if !no_verify {
        let m = match load_manifest(&mpath) {
            Ok(m) => m,
            Err(msg) => {
                emit_simple_error(
                    codes::E0204_MODULE_ERROR,
                    "manifest",
                    &mpath.to_string_lossy(),
                    msg,
                    json,
                );
                return ExitCode::from(1);
            }
        };
        let base = mpath.parent().unwrap_or_else(|| Path::new("."));
        let entry_path = base.join(&m.package.entry);
        if let Err(diags) = crate::check_file(&entry_path) {
            emit_diagnostics(&diags, json);
            return ExitCode::from(1);
        }
    }
    match publish_package(&mpath, registry.as_deref(), token.as_deref(), dry_run) {
        Ok(report) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "ok",
                        "dry_run": report.dry_run,
                        "name": report.name,
                        "version": report.version,
                        "registry": report.registry,
                        "files": report.files,
                        "bytes": report.bytes,
                        "sha256": report.sha256,
                    })
                );
            } else if report.dry_run {
                println!(
                    "Dry-run: packed '{}@{}' ({} file(s), {} byte(s), sha256: {}) for {}",
                    report.name,
                    report.version,
                    report.files,
                    report.bytes,
                    report.sha256,
                    report.registry
                );
            } else {
                println!(
                    "Published '{}@{}' ({} file(s), {} byte(s), sha256: {}) to {}",
                    report.name,
                    report.version,
                    report.files,
                    report.bytes,
                    report.sha256,
                    report.registry
                );
            }
            ExitCode::SUCCESS
        }
        Err(msg) => {
            emit_simple_error(
                codes::E0204_MODULE_ERROR,
                "registry",
                &mpath.to_string_lossy(),
                msg,
                json,
            );
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
