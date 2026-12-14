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
use crate::native_switch::{selected, MoracBuild, NativeCompiler};
use crate::store::{self, StoreHit};
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::fmt::format_source;
use crate::gpu::{plan_gpu_offload, GpuTarget};
use crate::hybrid::HybridNativeArtifact;
use crate::interpreter::{run_bench_for_file, run_program, run_tests_for_file};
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
        /// Compile as a C ABI static library (.a / .lib) via ar/lib
        #[arg(long, conflicts_with_all = ["shared", "emit_c"])]
        staticlib: bool,
        /// Omit -march=native for portable binaries across CPUs
        #[arg(long)]
        portable: bool,
        /// Compile native user C99 with -O1 against cached -O3 runtime for Go-like build speed
        #[arg(long)]
        fast: bool,
        /// Enable whole-program Link Time Optimization (-flto / /LTCG) and symbol stripping for native binaries
        #[arg(long, conflicts_with = "fast")]
        lto: bool,
        /// Emit bare-metal freestanding C99 (-ffreestanding -nostdlib -c, no libc/stdio/malloc/pthread)
        #[arg(long)]
        freestanding: bool,
        /// Pure-include mode: resolve local .mr imports only, ignore mora.toml/registry
        #[arg(long)]
        pure: bool,
        /// Bypass content-addressed ~/.mora/store build cache and force a fresh compile
        #[arg(long = "no-cache")]
        no_cache: bool,
        /// Emit native Windows x86-64 PE64 executable directly (Zero GCC / Zero LLVM)
        #[arg(long = "x64")]
        direct_x64: bool,
        /// Compile to WebAssembly (via emcc / clang wasm32-wasi / MORA_WASM_CC, or C99 with --emit-c)
        #[arg(long)]
        wasm: bool,
        /// Cross-compile a shared library for an Android ABI (aarch64-linux-android or x86_64-linux-android) via the NDK
        #[arg(long, conflicts_with_all = ["wasm", "emit_c", "staticlib", "hybrid"])]
        target: Option<String>,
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
        /// Registry base URL (defaults to MORA_REGISTRY_URL or https://mora.muaraai.com)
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
        /// Run discovered test files in parallel across worker threads
        #[arg(long)]
        fast: bool,
        /// Emit machine-readable JSON test summary to stdout (and diagnostics to stderr)
        #[arg(long)]
        json: bool,
    },
    /// Run microbenchmarks (`fn bench_*`) in .mr files
    Bench {
        /// Target .mr files or directories to search (defaults to current directory)
        paths: Vec<PathBuf>,
        /// Only run benchmarks whose name contains this substring
        #[arg(long)]
        filter: Option<String>,
        /// Number of measured iterations per benchmark
        #[arg(long, default_value_t = 100)]
        iters: usize,
        /// Number of untimed warmup iterations per benchmark
        #[arg(long, default_value_t = 5)]
        warmup: usize,
        /// Emit machine-readable JSON benchmark results to stdout
        #[arg(long)]
        json: bool,
    },
    /// Generate a production multi-stage Dockerfile for a Mora project
    Docker {
        /// Project directory (defaults to current directory)
        dir: Option<PathBuf>,
        /// Output Dockerfile path (defaults to <dir>/Dockerfile)
        #[arg(short = 'o', long = "output")]
        output: Option<PathBuf>,
        /// Entry .mr file (defaults to mora.toml [package] entry or src/main.mr)
        #[arg(long)]
        entry: Option<String>,
        /// Port to EXPOSE in the container (default 8080)
        #[arg(long, default_value_t = 8080)]
        port: u16,
        /// Use --slim runtime bundle instead of --native --portable
        #[arg(long)]
        slim: bool,
        /// Emit machine-readable JSON output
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
    /// Inspect binary section sizes (ELF64, PE, Mach-O 64, Wasm) and optional baseline delta
    #[command(alias = "bloat")]
    Size {
        /// Path to the compiled binary or Wasm module
        file: PathBuf,
        /// Optional baseline binary to diff section sizes against
        #[arg(long)]
        baseline: Option<PathBuf>,
        /// Emit machine-readable JSON report
        #[arg(long)]
        json: bool,
    },
    /// Check for or install Mora updates (stable or --dev/--nightly pre-releases) with SHA-256 verification
    #[command(name = "self-update")]
    SelfUpdate {
        /// Target the latest pre-release (-dev / -alpha / -beta / -rc) channel
        #[arg(long)]
        dev: bool,
        /// Alias for --dev (target the latest pre-release channel)
        #[arg(long)]
        nightly: bool,
        /// Pin a specific release tag (e.g. v0.5.0-dev.1)
        #[arg(long)]
        version: Option<String>,
        /// Only check installed vs available version without modifying binaries
        #[arg(long)]
        check: bool,
        /// GitHub repository slug (default: MuaraAI/Mora)
        #[arg(long, default_value = "MuaraAI/Mora")]
        repo: String,
        /// Emit machine-readable JSON output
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
        #[arg(long = "rev", conflicts_with_all = ["branch", "tag"])]
        rev: Option<String>,
        /// Track a git branch
        #[arg(long = "branch", conflicts_with_all = ["rev", "tag"])]
        branch: Option<String>,
        /// Pin git dependency to a git tag
        #[arg(long = "tag", conflicts_with_all = ["rev", "branch"])]
        tag: Option<String>,
        /// Subdirectory inside git repository containing the Mora package
        #[arg(long = "subdir")]
        subdir: Option<String>,
        /// Package version from a Mora package registry (e.g. `0.1.0`)
        #[arg(long = "version", conflicts_with_all = ["dep_path", "git"])]
        version: Option<String>,
        /// Registry base URL (defaults to MORA_REGISTRY_URL or https://mora.muaraai.com)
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
        /// Registry base URL (defaults to MORA_REGISTRY_URL or https://mora.muaraai.com)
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
            staticlib,
            portable,
            fast,
            lto,
            freestanding,
            pure,
            no_cache,
            direct_x64,
            wasm,
            target,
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
            if target.is_some() && !shared {
                eprintln!("error: --target requires --shared (Android builds are JNI libraries)");
                return ExitCode::from(2);
            }
            let resolved_gpu = match (gpu, &emit_gpu) {
                (Some(g), _) => g,
                (None, Some(path)) => GpuTarget::from_output_path(path),
                (None, None) => GpuTarget::None,
            };
            let use_native = !hybrid
                && (native
                    || freestanding
                    || direct_x64
                    || emit_c
                    || shared
                    || staticlib
                    || emit_header.is_some()
                    || !link.is_empty()
                    || gpu.is_some()
                    || emit_gpu.is_some());
            let selected_native = match selected() {
                Ok(v) => v,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            };
            if use_native && !wasm && selected_native == NativeCompiler::Morac {
                let unsupported: [(&str, bool); 11] = [
                    ("--freestanding", freestanding),
                    ("--portable", portable),
                    ("--fast", fast),
                    ("--lto", lto),
                    ("--pure", pure),
                    ("--no-cache", no_cache),
                    ("--x64", direct_x64),
                    ("--gui", gui),
                    ("--timings", timings),
                    ("--emit-header", emit_header.is_some()),
                    ("--gpu", gpu.is_some() || emit_gpu.is_some()),
                ];
                if let Some((flag, _)) = unsupported.iter().find(|(_, on)| *on) {
                    eprintln!(
                        "error: MORA_NATIVE_COMPILER=morac does not support {flag}; use MORA_NATIVE_COMPILER=rust"
                    );
                    return ExitCode::from(2);
                }
                let search_dir = file
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                if let Some(mpath) = find_manifest(search_dir) {
                    match load_manifest(&mpath) {
                        Ok(m) => {
                            let mdir = mpath.parent().unwrap_or_else(|| Path::new("."));
                            if !m
                                .native
                                .resolved_flags_for_target(mdir, std::env::consts::OS)
                                .is_empty()
                            {
                                eprintln!(
                                    "error: MORA_NATIVE_COMPILER=morac does not read [native] links from mora.toml; pass --link explicitly or use MORA_NATIVE_COMPILER=rust"
                                );
                                return ExitCode::from(2);
                            }
                        }
                        Err(msg) => {
                            eprintln!("error: {msg}");
                            return ExitCode::from(2);
                        }
                    }
                }
                let spec = MoracBuild {
                    file: &file,
                    output: &output,
                    emit_c,
                    shared,
                    target: &target,
                    staticlib,
                    links: &link,
                };
                return match crate::native_switch::run_morac(&spec) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(msg) => {
                        eprintln!("error: {msg}");
                        ExitCode::FAILURE
                    }
                };
            }
            let mut store_hit: Option<StoreHit> = None;
            let res: Result<usize, BuildError> = if wasm {
                let mut wasm_opts = NativeBuildOptions {
                    emit_c_only: true,
                    portable: true,
                    pure_imports: pure,
                    no_cache,
                    ..Default::default()
                };
                if emit_c {
                    compile_native_with_report(&file, &output, &wasm_opts).map(|hit| {
                        store_hit = hit;
                        0
                    })
                } else {
                    let tmp_c = std::env::temp_dir().join(format!(
                        "mora_wasm_{}.c",
                        std::process::id()
                    ));
                    wasm_opts.emit_c_only = true;
                    compile_native_with_report(&file, &tmp_c, &wasm_opts).and_then(|hit| {
                        store_hit = hit;
                        let custom_cc = std::env::var("MORA_WASM_CC").ok().filter(|s| !s.is_empty());
                        let status = if let Some(cc) = custom_cc {
                            std::process::Command::new(&cc)
                                .arg(&tmp_c)
                                .arg("-O3")
                                .arg("-std=c99")
                                .arg("-o")
                                .arg(&output)
                                .arg("-lm")
                                .status()
                        } else if let Ok(st) = std::process::Command::new("emcc")
                            .arg(&tmp_c)
                            .arg("-O3")
                            .arg("-std=c99")
                            .arg("-o")
                            .arg(&output)
                            .arg("-lm")
                            .status()
                        {
                            Ok(st)
                        } else {
                            std::process::Command::new("clang")
                                .arg("--target=wasm32-wasi")
                                .arg(&tmp_c)
                                .arg("-O3")
                                .arg("-std=c99")
                                .arg("-o")
                                .arg(&output)
                                .arg("-lm")
                                .status()
                        };
                        let _ = fs::remove_file(&tmp_c);
                        match status {
                            Ok(st) if st.success() => {
                                // A host cc via MORA_WASM_CC can exit 0 and still write an ELF.
                                let is_wasm_ext = output.extension().is_some_and(|e| e.eq_ignore_ascii_case("wasm"));
                                let magic_ok = fs::read(&output).is_ok_and(|b| b.starts_with(b"\0asm"));
                                if is_wasm_ext && !magic_ok {
                                    let _ = fs::remove_file(&output);
                                    Err(BuildError::Io(
                                        "compiler WebAssembly sukses tetapi keluaran bukan modul Wasm (magic `\\0asm` tidak ada); cek `MORA_WASM_CC` menargetkan wasm32".to_string(),
                                    ))
                                } else {
                                    Ok(0)
                                }
                            }
                            Ok(st) => Err(BuildError::Io(format!(
                                "kompilasi WebAssembly gagal (exit {:?})",
                                st.code()
                            ))),
                            Err(_) => Err(BuildError::Io(
                                "compiler WebAssembly tidak ditemukan (`emcc`, `clang --target=wasm32-wasi`, atau `MORA_WASM_CC`); gunakan `--wasm --emit-c` untuk menghasilkan C99 siap-WASM".to_string(),
                            )),
                        }
                    })
                }
            } else if use_native {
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
                            target: target.clone(),
                            staticlib,
                            portable,
                            fast,
                            lto,
                            freestanding,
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
                        } else if staticlib {
                            println!("Built static library{}{}: {}", gpu_tag, cache_tag, output.display());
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
            fast,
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

            if fast && files.len() > 1 {
                enum FastFileOutcome {
                    Skipped,
                    CompileErr(Vec<crate::diagnostic::Diagnostic>),
                    RuntimeErr(crate::diagnostic::Diagnostic),
                    Ran {
                        filename: String,
                        items: Vec<(String, bool, u64, Option<crate::diagnostic::Diagnostic>)>,
                    },
                }

                let filter_ref = filter.as_deref();
                let outcomes: Vec<FastFileOutcome> = std::thread::scope(|s| {
                    let mut handles = Vec::with_capacity(files.len());
                    for (file, explicit) in &files {
                        handles.push(s.spawn(move || {
                            let filename = file.to_string_lossy().into_owned();
                            if !*explicit {
                                if let Ok(raw) = fs::read_to_string(file) {
                                    let sf = SourceFile::new(&filename, &raw);
                                    if let Ok(tokens) = lex(&sf) {
                                        if let Ok(prog) = parse(&sf, &tokens) {
                                            if !prog.items.iter().any(|it| matches!(it, Item::Test(_))) {
                                                return FastFileOutcome::Skipped;
                                            }
                                        }
                                    }
                                }
                            }
                            let (src_file, checked) = match crate::check_file(file) {
                                Ok(v) => v,
                                Err(diags) => return FastFileOutcome::CompileErr(diags),
                            };
                            match run_tests_for_file(
                                &src_file,
                                &checked,
                                &src_file.name,
                                filter_ref,
                                RuntimeConfig {
                                    trace: false,
                                    ..Default::default()
                                },
                            ) {
                                Ok(results) => {
                                    let items = results
                                        .into_iter()
                                        .map(|r| {
                                            let diag = r.error.as_ref().map(|e| e.to_diagnostic(Some(&src_file)));
                                            (r.name, r.passed, r.duration_ms, diag)
                                        })
                                        .collect();
                                    FastFileOutcome::Ran { filename, items }
                                }
                                Err(err) => FastFileOutcome::RuntimeErr(err.to_diagnostic(Some(&src_file))),
                            }
                        }));
                    }
                    handles.into_iter().map(|h| h.join().unwrap()).collect()
                });

                for outcome in outcomes {
                    match outcome {
                        FastFileOutcome::Skipped => {}
                        FastFileOutcome::CompileErr(diags) => {
                            emit_diagnostics(&diags, json);
                            compile_errors += 1;
                            had_error = true;
                        }
                        FastFileOutcome::RuntimeErr(diag) => {
                            emit_diagnostics(&[diag], json);
                            compile_errors += 1;
                            had_error = true;
                        }
                        FastFileOutcome::Ran { filename, items } => {
                            for (name, passed, duration_ms, diag) in items {
                                if passed {
                                    total_passed += 1;
                                    if !json {
                                        println!("  PASS  {} :: {} ({} ms)", filename, name, duration_ms);
                                    }
                                } else {
                                    total_failed += 1;
                                    if !json {
                                        println!("  FAIL  {} :: {} ({} ms)", filename, name, duration_ms);
                                        if let Some(ref d) = diag {
                                            eprint!("{}", d.render_human());
                                        }
                                    }
                                }
                                json_tests.push(serde_json::json!({
                                    "file": filename,
                                    "name": name,
                                    "passed": passed,
                                    "duration_ms": duration_ms,
                                    "error": diag,
                                }));
                            }
                        }
                    }
                }
            } else {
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
        Command::Bench {
            paths,
            filter,
            iters,
            warmup,
            json,
        } => {
            load_dotenv_for_target(paths.first().map(|p| p.as_path()));
            let (files, discovery_errors) = discover_test_files(&paths);
            let mut had_error = !discovery_errors.is_empty();
            for (path_str, msg) in discovery_errors {
                emit_simple_error(codes::E0401_RUNTIME, "io", &path_str, msg, json);
            }

            let mut json_benches: Vec<serde_json::Value> = Vec::new();
            for (file, explicit) in files {
                let filename = file.to_string_lossy().into_owned();
                if !explicit {
                    if let Ok(raw) = fs::read_to_string(&file) {
                        let sf = SourceFile::new(&filename, &raw);
                        if let Ok(tokens) = lex(&sf) {
                            if let Ok(prog) = parse(&sf, &tokens) {
                                let has_bench = prog.items.iter().any(|it| {
                                    matches!(it, Item::Fn(f) if f.name.starts_with("bench_") && f.params.is_empty())
                                });
                                if !has_bench {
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
                        had_error = true;
                        continue;
                    }
                };
                match run_bench_for_file(
                    &src_file,
                    &checked,
                    &src_file.name,
                    filter.as_deref(),
                    warmup,
                    iters,
                    RuntimeConfig {
                        trace: false,
                        ..Default::default()
                    },
                ) {
                    Ok(results) => {
                        for r in results {
                            if !json {
                                println!(
                                    "  BENCH {} :: {:<32} {:>6} iters  {:>12.2} ns/op  {:>12.2} ops/sec",
                                    filename, r.name, r.iters, r.avg_ns, r.ops_per_sec
                                );
                            }
                            json_benches.push(serde_json::json!({
                                "file": filename,
                                "name": r.name,
                                "iters": r.iters,
                                "total_ns": r.total_ns as u64,
                                "avg_ns": r.avg_ns,
                                "min_ns": r.min_ns as u64,
                                "max_ns": r.max_ns as u64,
                                "ops_per_sec": r.ops_per_sec,
                            }));
                        }
                    }
                    Err(err) => {
                        let diag = err.to_diagnostic(Some(&src_file));
                        emit_diagnostics(&[diag], json);
                        had_error = true;
                    }
                }
            }

            if json {
                let summary = serde_json::json!({
                    "benchmarks": json_benches,
                    "total": json_benches.len(),
                });
                println!("{}", summary);
            } else {
                println!("bench result: {} benchmark(s) completed", json_benches.len());
            }

            if had_error {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            }
        }
        Command::Lsp => ExitCode::from(crate::lsp::run_lsp_stdio() as u8),
        Command::Docker {
            dir,
            output,
            entry,
            port,
            slim,
            json,
        } => {
            let project_dir = dir.unwrap_or_else(|| PathBuf::from("."));
            let out_path = output.unwrap_or_else(|| project_dir.join("Dockerfile"));
            let resolved_entry = entry.unwrap_or_else(|| {
                let mpath = project_dir.join("mora.toml");
                if mpath.exists() {
                    if let Ok(m) = load_manifest(&mpath) {
                        return m.package.entry;
                    }
                }
                "src/main.mr".to_string()
            });
            let build_flags = if slim {
                "--slim"
            } else {
                "--native --portable"
            };
            let mode = if slim { "slim" } else { "native" };
            let dockerfile = format!(
                "# Generated by `mora docker` (multi-stage production build)\n\
FROM debian:bookworm-slim AS builder\n\
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates gcc libc6-dev \\\n\
    && rm -rf /var/lib/apt/lists/*\n\
RUN curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh\n\
ENV PATH=\"/root/.local/bin:/root/.mora/bin:${{PATH}}\"\n\
WORKDIR /app\n\
COPY mora.toml* mora.lock* ./\n\
COPY . .\n\
RUN mora build {entry} -o /out/app {flags}\n\
\n\
FROM debian:bookworm-slim AS runtime\n\
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \\\n\
    && rm -rf /var/lib/apt/lists/* \\\n\
    && useradd --create-home --shell /bin/sh mora\n\
COPY --from=builder /out/app /usr/local/bin/app\n\
EXPOSE {port}\n\
USER mora\n\
ENTRYPOINT [\"/usr/local/bin/app\"]\n",
                entry = resolved_entry,
                flags = build_flags,
                port = port
            );
            if let Some(parent) = out_path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            if let Err(err) = fs::write(&out_path, dockerfile) {
                emit_simple_error(
                    codes::E0401_RUNTIME,
                    "io",
                    &out_path.display().to_string(),
                    format!("gagal menulis Dockerfile: {}", err),
                    json,
                );
                return ExitCode::from(1);
            }
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "path": out_path.display().to_string(),
                        "entry": resolved_entry,
                        "mode": mode,
                        "port": port,
                    })
                );
            } else {
                println!(
                    "Generated {} (entry: {}, mode: {}, EXPOSE {})",
                    out_path.display(),
                    resolved_entry,
                    mode,
                    port
                );
            }
            ExitCode::SUCCESS
        }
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
            if cfg!(target_os = "linux") {
                println!(
                    "[watch] watching {} (native inotify, Ctrl+C to stop)",
                    file.display()
                );
            } else {
                println!(
                    "[watch] watching {} (backoff={}..{} ms, Ctrl+C to stop)",
                    file.display(),
                    base_ms,
                    max_ms
                );
            }
            let mut watched = run_once();
            let mut snap = snap_of(&watched);
            loop {
                if matches!(crate::fs_ops::wait_for_paths_change(&watched), Ok(true)) {
                    let next = snap_of(&watched);
                    if next != snap {
                        watched = run_once();
                        snap = snap_of(&watched);
                    }
                    continue;
                }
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
        Command::Size {
            file,
            baseline,
            json,
        } => execute_size(&file, baseline.as_deref(), json),
        Command::SelfUpdate {
            dev,
            nightly,
            version,
            check,
            repo,
            json,
        } => execute_self_update(dev || nightly, version, check, &repo, json),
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

fn read_u16_le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64_le(b: &[u8], off: usize) -> Option<u64> {
    let s = b.get(off..off + 8)?;
    Some(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn read_cstr(b: &[u8], off: usize) -> String {
    if off >= b.len() {
        return String::new();
    }
    let slice = &b[off..];
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

fn read_leb_u32(b: &[u8], pos: &mut usize) -> Option<u32> {
    let mut res = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let byte = *b.get(*pos)?;
        *pos += 1;
        res |= ((byte & 0x7F) as u32) << shift;
        if (byte & 0x80) == 0 {
            return Some(res);
        }
        shift += 7;
    }
    None
}

pub(crate) fn analyze_binary_sections(bytes: &[u8]) -> (&'static str, Vec<(String, u64)>) {
    let mut out = Vec::new();
    // ELF64 little-endian
    if bytes.len() >= 64 && &bytes[0..4] == b"\x7fELF" && bytes[4] == 2 && bytes[5] == 1 {
        let shoff = read_u64_le(bytes, 40).unwrap_or(0) as usize;
        let shentsize = read_u16_le(bytes, 58).unwrap_or(0) as usize;
        let shnum = read_u16_le(bytes, 60).unwrap_or(0) as usize;
        let shstrndx = read_u16_le(bytes, 62).unwrap_or(0) as usize;
        if shoff > 0 && shentsize >= 64 && shstrndx < shnum {
            let str_hdr = shoff.saturating_add(shstrndx.saturating_mul(shentsize));
            let str_off = read_u64_le(bytes, str_hdr + 24).unwrap_or(0) as usize;
            let str_sz = read_u64_le(bytes, str_hdr + 32).unwrap_or(0) as usize;
            let shstr = bytes.get(str_off..str_off.saturating_add(str_sz)).unwrap_or(&[]);
            for idx in 0..shnum {
                let hdr = shoff.saturating_add(idx.saturating_mul(shentsize));
                if hdr + 64 > bytes.len() {
                    break;
                }
                let name_off = read_u32_le(bytes, hdr).unwrap_or(0) as usize;
                let sh_size = read_u64_le(bytes, hdr + 32).unwrap_or(0);
                if sh_size > 0 {
                    let name = read_cstr(shstr, name_off);
                    if !name.is_empty() {
                        out.push((name, sh_size));
                    }
                }
            }
        }
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        return ("ELF64", out);
    }

    // PE32 / PE64
    if bytes.len() >= 64 && &bytes[0..2] == b"MZ" {
        let pe_off = read_u32_le(bytes, 60).unwrap_or(0) as usize;
        if bytes.get(pe_off..pe_off + 4) == Some(b"PE\0\0") {
            let coff = pe_off + 4;
            let num_sec = read_u16_le(bytes, coff + 2).unwrap_or(0) as usize;
            let opt_sz = read_u16_le(bytes, coff + 16).unwrap_or(0) as usize;
            let sec_off = coff + 20 + opt_sz;
            for i in 0..num_sec {
                let sh = sec_off + i * 40;
                if sh + 40 > bytes.len() {
                    break;
                }
                let raw_name = &bytes[sh..sh + 8];
                let end = raw_name.iter().position(|&c| c == 0).unwrap_or(8);
                let name = String::from_utf8_lossy(&raw_name[..end]).into_owned();
                let raw_sz = read_u32_le(bytes, sh + 16).unwrap_or(0) as u64;
                if raw_sz > 0 {
                    out.push((name, raw_sz));
                }
            }
            out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            return ("PE", out);
        }
    }

    // Mach-O 64 little-endian (0xFEEDFACF)
    if bytes.len() >= 32 && read_u32_le(bytes, 0) == Some(0xFEED_FACF) {
        let ncmds = read_u32_le(bytes, 16).unwrap_or(0) as usize;
        let mut off = 32usize;
        for _ in 0..ncmds {
            let Some(cmd) = read_u32_le(bytes, off) else {
                break;
            };
            let Some(cmdsize) = read_u32_le(bytes, off + 4) else {
                break;
            };
            if cmdsize < 8 || off + cmdsize as usize > bytes.len() {
                break;
            }
            // LC_SEGMENT_64 == 0x19
            if cmd == 0x19 && cmdsize as usize >= 72 {
                let nsects = read_u32_le(bytes, off + 64).unwrap_or(0) as usize;
                let mut soff = off + 72;
                for _ in 0..nsects {
                    if soff + 80 > off + cmdsize as usize {
                        break;
                    }
                    let sectname = read_cstr(&bytes[soff..soff + 16], 0);
                    let segname = read_cstr(&bytes[soff + 16..soff + 32], 0);
                    let sz = read_u64_le(bytes, soff + 40).unwrap_or(0);
                    if sz > 0 {
                        out.push((format!("{}.{}", segname, sectname), sz));
                    }
                    soff += 80;
                }
            }
            off += cmdsize as usize;
        }
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        return ("Mach-O64", out);
    }

    // WebAssembly (\0asm)
    if bytes.len() >= 8 && &bytes[0..4] == b"\0asm" {
        let mut pos = 8usize;
        while pos < bytes.len() {
            let sec_id = bytes[pos];
            pos += 1;
            let Some(sec_len) = read_leb_u32(bytes, &mut pos) else {
                break;
            };
            let label = match sec_id {
                0 => "custom",
                1 => "type",
                2 => "import",
                3 => "function",
                4 => "table",
                5 => "memory",
                6 => "global",
                7 => "export",
                8 => "start",
                9 => "element",
                10 => "code",
                11 => "data",
                12 => "datacount",
                _ => "unknown",
            };
            out.push((label.to_string(), sec_len as u64));
            pos = pos.saturating_add(sec_len as usize);
        }
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        return ("Wasm", out);
    }

    ("raw", out)
}

fn execute_size(file: &Path, baseline: Option<&Path>, json: bool) -> ExitCode {
    let bytes = match fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            emit_simple_error(
                codes::E0204_MODULE_ERROR,
                "io",
                &file.to_string_lossy(),
                format!("gagal membaca '{}': {}", file.display(), e),
                json,
            );
            return ExitCode::from(1);
        }
    };
    let total = bytes.len() as u64;
    let (format, sections) = analyze_binary_sections(&bytes);

    let base_data = if let Some(bp) = baseline {
        match fs::read(bp) {
            Ok(bb) => {
                let bt = bb.len() as u64;
                let (_bf, bs) = analyze_binary_sections(&bb);
                let mut map = BTreeMap::new();
                for (name, sz) in bs {
                    *map.entry(name).or_insert(0u64) += sz;
                }
                Some((bt, map))
            }
            Err(e) => {
                emit_simple_error(
                    codes::E0204_MODULE_ERROR,
                    "io",
                    &bp.to_string_lossy(),
                    format!("gagal membaca baseline '{}': {}", bp.display(), e),
                    json,
                );
                return ExitCode::from(1);
            }
        }
    } else {
        None
    };

    if json {
        let secs_json: Vec<serde_json::Value> = sections
            .iter()
            .map(|(name, sz)| {
                let pct = if total > 0 {
                    (*sz as f64 / total as f64) * 100.0
                } else {
                    0.0
                };
                if let Some((_, ref bmap)) = base_data {
                    let bsz = bmap.get(name).copied().unwrap_or(0);
                    serde_json::json!({
                        "name": name,
                        "bytes": sz,
                        "percent": (pct * 100.0).round() / 100.0,
                        "delta_bytes": (*sz as i64) - (bsz as i64),
                    })
                } else {
                    serde_json::json!({
                        "name": name,
                        "bytes": sz,
                        "percent": (pct * 100.0).round() / 100.0,
                    })
                }
            })
            .collect();
        let mut obj = serde_json::json!({
            "file": file.display().to_string(),
            "format": format,
            "total_bytes": total,
            "sections": secs_json,
        });
        if let Some((bt, _)) = &base_data {
            obj["baseline_bytes"] = serde_json::json!(bt);
            obj["delta_bytes"] = serde_json::json!((total as i64) - (*bt as i64));
        }
        println!("{}", obj);
        return ExitCode::SUCCESS;
    }

    if let Some((bt, _)) = &base_data {
        let delta = (total as i64) - (*bt as i64);
        println!(
            "{} ({}): {} bytes ({:+} vs baseline)",
            file.display(),
            format,
            total,
            delta
        );
    } else {
        println!("{} ({}): {} bytes", file.display(), format, total);
    }
    for (name, sz) in sections.iter().take(20) {
        let pct = if total > 0 {
            (*sz as f64 / total as f64) * 100.0
        } else {
            0.0
        };
        if let Some((_, ref bmap)) = base_data {
            let bsz = bmap.get(name).copied().unwrap_or(0);
            let delta = (*sz as i64) - (bsz as i64);
            println!("  {:>10} B  ({:5.1}%)  [{:+}]  {}", sz, pct, delta, name);
        } else {
            println!("  {:>10} B  ({:5.1}%)  {}", sz, pct, name);
        }
    }
    ExitCode::SUCCESS
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpdateChannel {
    Stable,
    Dev,
    Version(String),
}

pub(crate) fn resolve_release_tag_from_json(
    raw: &str,
    channel: &UpdateChannel,
) -> Result<(String, bool), String> {
    match channel {
        UpdateChannel::Version(v) => {
            let tag = if v.starts_with('v') {
                v.clone()
            } else {
                format!("v{}", v)
            };
            let is_pre = tag.contains("-dev")
                || tag.contains("-alpha")
                || tag.contains("-beta")
                || tag.contains("-rc")
                || tag.contains("nightly");
            Ok((tag, is_pre))
        }
        UpdateChannel::Stable => {
            let val: serde_json::Value =
                serde_json::from_str(raw).map_err(|e| format!("JSON release tidak valid: {}", e))?;
            let tag = val
                .get("tag_name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "tag_name tidak ditemukan pada response release".to_string())?;
            let pre = val
                .get("prerelease")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            Ok((tag.to_string(), pre))
        }
        UpdateChannel::Dev => {
            let arr: Vec<serde_json::Value> = serde_json::from_str(raw)
                .map_err(|e| format!("JSON releases list tidak valid: {}", e))?;
            for item in &arr {
                let pre = item
                    .get("prerelease")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let tag = item.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
                if pre
                    || tag.contains("-dev")
                    || tag.contains("-alpha")
                    || tag.contains("-beta")
                    || tag.contains("-rc")
                    || tag.contains("nightly")
                {
                    return Ok((tag.to_string(), true));
                }
            }
            Err("belum ada pre-release (-dev/-alpha/-beta/-rc) yang dipublikasikan".to_string())
        }
    }
}

fn execute_self_update(
    dev_channel: bool,
    version: Option<String>,
    check_only: bool,
    repo: &str,
    json: bool,
) -> ExitCode {
    #[cfg(not(feature = "tls"))]
    {
        let _ = (dev_channel, version, check_only, repo);
        emit_simple_error(
            codes::E0204_MODULE_ERROR,
            "cli",
            "self-update",
            "mora self-update membutuhkan fitur 'tls' aktif saat kompilasi".to_string(),
            json,
        );
        ExitCode::from(1)
    }

    #[cfg(feature = "tls")]
    {
        let channel = if let Some(v) = version {
            UpdateChannel::Version(v)
        } else if dev_channel {
            UpdateChannel::Dev
        } else {
            UpdateChannel::Stable
        };

        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                emit_simple_error(
                    codes::E0204_MODULE_ERROR,
                    "cli",
                    "self-update",
                    format!("gagal inisialisasi runtime HTTP: {}", e),
                    json,
                );
                return ExitCode::from(1);
            }
        };

        let current_ver = env!("CARGO_PKG_VERSION");
        let current_tag = format!("v{}", current_ver);

        let res: Result<(String, bool, bool), String> = rt.block_on(async {
            let client = reqwest::Client::builder()
                .user_agent(format!("mora-cli/{}", current_ver))
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .map_err(|e| format!("gagal membuat HTTP client: {}", e))?;

            let (tag, is_pre) = match &channel {
                UpdateChannel::Version(_) => resolve_release_tag_from_json("", &channel)?,
                UpdateChannel::Stable => {
                    let api_url = std::env::var("MORA_RELEASES_API_URL").unwrap_or_else(|_| {
                        format!("https://api.github.com/repos/{}/releases/latest", repo)
                    });
                    let body = client
                        .get(&api_url)
                        .header("Accept", "application/vnd.github+json")
                        .send()
                        .await
                        .map_err(|e| format!("gagal query {}: {}", api_url, e))?
                        .error_for_status()
                        .map_err(|e| format!("HTTP error {}: {}", api_url, e))?
                        .text()
                        .await
                        .map_err(|e| format!("gagal membaca respons: {}", e))?;
                    resolve_release_tag_from_json(&body, &channel)?
                }
                UpdateChannel::Dev => {
                    let api_url = std::env::var("MORA_RELEASES_API_URL").unwrap_or_else(|_| {
                        format!(
                            "https://api.github.com/repos/{}/releases?per_page=20",
                            repo
                        )
                    });
                    let body = client
                        .get(&api_url)
                        .header("Accept", "application/vnd.github+json")
                        .send()
                        .await
                        .map_err(|e| format!("gagal query {}: {}", api_url, e))?
                        .error_for_status()
                        .map_err(|e| format!("HTTP error {}: {}", api_url, e))?
                        .text()
                        .await
                        .map_err(|e| format!("gagal membaca respons: {}", e))?;
                    resolve_release_tag_from_json(&body, &channel)?
                }
            };

            if check_only {
                return Ok((tag, is_pre, false));
            }

            let target_triple = match (std::env::consts::ARCH, std::env::consts::OS) {
                ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
                ("aarch64", "linux") => "aarch64-unknown-linux-gnu",
                ("x86_64", "macos") => "x86_64-apple-darwin",
                ("aarch64", "macos") => "aarch64-apple-darwin",
                ("x86_64", "windows") => "x86_64-pc-windows-msvc",
                (a, o) => return Err(format!("platform {}-{} belum didukung self-update", a, o)),
            };
            let ext = if cfg!(target_os = "windows") {
                "zip"
            } else {
                "tar.gz"
            };
            let ver_num = tag.strip_prefix('v').unwrap_or(&tag);
            let asset_name = format!("mora-{}-{}.{}", ver_num, target_triple, ext);
            let base_url = format!("https://github.com/{}/releases/download/{}", repo, tag);
            let sums_txt = client
                .get(format!("{}/SHA256SUMS.txt", base_url))
                .send()
                .await
                .map_err(|e| format!("gagal mengunduh SHA256SUMS.txt: {}", e))?
                .error_for_status()
                .map_err(|e| format!("SHA256SUMS.txt tidak ditemukan: {}", e))?
                .text()
                .await
                .map_err(|e| format!("gagal membaca SHA256SUMS.txt: {}", e))?;

            let expected_sha = sums_txt
                .lines()
                .find_map(|line| {
                    let mut parts = line.split_whitespace();
                    let sha = parts.next()?;
                    let name = parts.next()?.trim_start_matches('*');
                    if name == asset_name {
                        Some(sha.to_string())
                    } else {
                        None
                    }
                })
                .ok_or_else(|| format!("entri '{}' tidak ada di SHA256SUMS.txt", asset_name))?;

            let archive_bytes = client
                .get(format!("{}/{}", base_url, asset_name))
                .send()
                .await
                .map_err(|e| format!("gagal mengunduh {}: {}", asset_name, e))?
                .error_for_status()
                .map_err(|e| format!("gagal mengunduh {}: {}", asset_name, e))?
                .bytes()
                .await
                .map_err(|e| format!("gagal membaca {}: {}", asset_name, e))?;

            let actual_sha = store::sha256_hex(&archive_bytes);
            if actual_sha != expected_sha {
                return Err(format!(
                    "SHA-256 mismatch untuk {} (expected {}, got {})",
                    asset_name, expected_sha, actual_sha
                ));
            }

            let cur_exe = std::env::current_exe()
                .map_err(|e| format!("gagal mendeteksi path executable: {}", e))?;
            let install_dir = cur_exe
                .parent()
                .ok_or_else(|| "direktori executable tidak valid".to_string())?;
            let tmp_dir =
                std::env::temp_dir().join(format!("mora_self_update_{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp_dir);
            fs::create_dir_all(&tmp_dir)
                .map_err(|e| format!("gagal membuat temp dir: {}", e))?;
            let archive_path = tmp_dir.join(&asset_name);
            fs::write(&archive_path, &archive_bytes)
                .map_err(|e| format!("gagal menulis archive: {}", e))?;

            let unpack_dir = tmp_dir.join("unpack");
            fs::create_dir_all(&unpack_dir)
                .map_err(|e| format!("gagal membuat unpack dir: {}", e))?;

            let extract_ok = if ext == "tar.gz" {
                std::process::Command::new("tar")
                    .args(["-xzf"])
                    .arg(&archive_path)
                    .arg("-C")
                    .arg(&unpack_dir)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            } else {
                std::process::Command::new("tar")
                    .args(["-xf"])
                    .arg(&archive_path)
                    .arg("-C")
                    .arg(&unpack_dir)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            };
            if !extract_ok {
                let _ = fs::remove_dir_all(&tmp_dir);
                return Err(format!("gagal mengekstrak {}", asset_name));
            }

            let exe_suffix = std::env::consts::EXE_SUFFIX;
            for bin_name in ["mora", "mora-rt", "mora-rt-slim"] {
                let fname = format!("{}{}", bin_name, exe_suffix);
                let src_bin = unpack_dir.join(&fname);
                if src_bin.is_file() {
                    let dst_bin = install_dir.join(&fname);
                    let stage_bin = install_dir.join(format!("{}.new", fname));
                    fs::copy(&src_bin, &stage_bin)
                        .map_err(|e| format!("gagal menyalin {}: {}", fname, e))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&stage_bin, fs::Permissions::from_mode(0o755));
                    }
                    if cfg!(target_os = "windows") && dst_bin.exists() {
                        let old_bin = install_dir.join(format!("{}.old", fname));
                        let _ = fs::remove_file(&old_bin);
                        let _ = fs::rename(&dst_bin, &old_bin);
                    }
                    fs::rename(&stage_bin, &dst_bin)
                        .map_err(|e| format!("gagal mengganti {}: {}", fname, e))?;
                }
            }
            let _ = fs::remove_dir_all(&tmp_dir);
            Ok((tag, is_pre, true))
        });

        match res {
            Ok((tag, is_pre, updated)) => {
                let update_available = tag != current_tag;
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "installed": current_tag,
                            "target": tag,
                            "prerelease": is_pre,
                            "update_available": update_available,
                            "updated": updated,
                        })
                    );
                } else if check_only {
                    println!(
                        "Installed: {} | Target{}: {} ({})",
                        current_tag,
                        if is_pre { " [pre-release]" } else { "" },
                        tag,
                        if update_available {
                            "update available"
                        } else {
                            "up to date"
                        }
                    );
                } else {
                    println!("Updated Mora from {} to {}", current_tag, tag);
                }
                ExitCode::SUCCESS
            }
            Err(msg) => {
                emit_simple_error(
                    codes::E0204_MODULE_ERROR,
                    "cli",
                    "self-update",
                    msg,
                    json,
                );
                ExitCode::from(1)
            }
        }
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

fn parse_shorthand_pkg_spec(raw: &str) -> Option<(String, String, Option<String>)> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (base, inline_tag) = match trimmed.rsplit_once('@') {
        Some((left, right)) if !right.is_empty() && !left.ends_with("git") && !right.contains('/') => {
            (left.trim_end_matches('/'), Some(right.to_string()))
        }
        _ => (trimmed, None),
    };
    let url = if let Some(rest) = base.strip_prefix("git+") {
        rest.to_string()
    } else if base.starts_with("https://")
        || base.starts_with("http://")
        || base.starts_with("ssh://")
        || base.starts_with("file://")
    {
        base.to_string()
    } else if base.starts_with("github.com/")
        || base.starts_with("gitlab.com/")
        || base.starts_with("bitbucket.org/")
    {
        format!("https://{}", base)
    } else {
        return None;
    };
    let repo_seg = url
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .strip_suffix(".git")
        .unwrap_or_else(|| url.trim_end_matches('/').rsplit('/').next().unwrap_or(""));
    if repo_seg.is_empty() {
        return None;
    }
    Some((repo_seg.to_string(), url, inline_tag))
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
            let (resolved_name, source) = match (dep_path, git, version) {
                (Some(p), None, None) => {
                    if rev.is_some() || branch.is_some() || tag.is_some() || subdir.is_some() {
                        emit_simple_error(
                            codes::E0204_MODULE_ERROR,
                            "manifest",
                            &mpath.to_string_lossy(),
                            "flag --rev/--branch/--tag/--subdir hanya berlaku untuk dependency git".to_string(),
                            json,
                        );
                        return ExitCode::from(1);
                    }
                    (name.clone(), DependencySource::Path(p))
                }
                (None, Some(url), None) => (
                    name.clone(),
                    DependencySource::Git {
                        url,
                        rev,
                        branch,
                        tag,
                        subdir,
                    },
                ),
                (None, None, Some(ver)) => {
                    if rev.is_some() || branch.is_some() || tag.is_some() || subdir.is_some() {
                        emit_simple_error(
                            codes::E0204_MODULE_ERROR,
                            "manifest",
                            &mpath.to_string_lossy(),
                            "flag --rev/--branch/--tag/--subdir hanya berlaku untuk dependency git".to_string(),
                            json,
                        );
                        return ExitCode::from(1);
                    }
                    (
                        name.clone(),
                        DependencySource::Registry {
                            version: ver,
                            registry,
                        },
                    )
                }
                (None, None, None) => {
                    if let Some((pkg_name, url, inline_tag)) = parse_shorthand_pkg_spec(&name) {
                        let effective_tag = if rev.is_none() && branch.is_none() {
                            tag.or(inline_tag)
                        } else {
                            tag
                        };
                        (
                            pkg_name,
                            DependencySource::Git {
                                url,
                                rev,
                                branch,
                                tag: effective_tag,
                                subdir,
                            },
                        )
                    } else {
                        emit_simple_error(
                            codes::E0204_MODULE_ERROR,
                            "manifest",
                            &mpath.to_string_lossy(),
                            "harus menyertakan `--path <dir>`, `--git <url>`, `--version <semver>`, atau repo shorthand seperti `github.com/owner/repo`".to_string(),
                            json,
                        );
                        return ExitCode::from(1);
                    }
                }
                _ => {
                    emit_simple_error(
                        codes::E0204_MODULE_ERROR,
                        "manifest",
                        &mpath.to_string_lossy(),
                        "hanya boleh memilih salah satu dari `--path`, `--git`, atau `--version`".to_string(),
                        json,
                    );
                    return ExitCode::from(1);
                }
            };
            let spec = DependencySpec {
                name: resolved_name.clone(),
                source: source.clone(),
                entry: entry.clone(),
            };
            match add_dependency_spec(&mpath, spec.clone()) {
                Ok(()) => {
                    if json {
                        let out = match &source {
                            DependencySource::Path(p) => serde_json::json!({
                                "status": "ok",
                                "added": resolved_name,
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
                                "added": resolved_name,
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
                                    "added": resolved_name,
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
                            resolved_name,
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

    #[test]
    fn size_analyzer_parses_elf64_wasm_and_pe_headers() {
        // Minimal valid Wasm header + type(id=1,len=4) + code(id=10,len=12)
        let wasm = [
            0x00, b'a', b's', b'm', 0x01, 0x00, 0x00, 0x00, 0x01, 0x04, 0x01, 0x60, 0x00, 0x00,
            0x0a, 0x0c, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let (fmt_w, secs_w) = analyze_binary_sections(&wasm);
        assert_eq!(fmt_w, "Wasm");
        assert_eq!(secs_w, vec![("code".to_string(), 12), ("type".to_string(), 4)]);

        // Minimal ELF64 little-endian with .shstrtab (17 bytes) & .text (128 bytes)
        let mut elf = vec![0u8; 280];
        elf[0..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2; // 64-bit
        elf[5] = 1; // little-endian
        elf[40..48].copy_from_slice(&64u64.to_le_bytes()); // e_shoff = 64
        elf[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize = 64
        elf[60..62].copy_from_slice(&3u16.to_le_bytes()); // e_shnum = 3
        elf[62..64].copy_from_slice(&2u16.to_le_bytes()); // e_shstrndx = 2
        // Section 1 (.text) at 64 + 64 = 128
        elf[128..132].copy_from_slice(&1u32.to_le_bytes()); // sh_name = 1
        elf[128 + 32..128 + 40].copy_from_slice(&128u64.to_le_bytes()); // sh_size = 128
        // Section 2 (.shstrtab) at 64 + 128 = 192
        elf[192..196].copy_from_slice(&7u32.to_le_bytes()); // sh_name = 7
        elf[192 + 24..192 + 32].copy_from_slice(&256u64.to_le_bytes()); // sh_offset = 256
        elf[192 + 32..192 + 40].copy_from_slice(&17u64.to_le_bytes()); // sh_size = 17
        // String table at offset 256: "\0.text\0.shstrtab\0" (17 bytes)
        elf[256..273].copy_from_slice(b"\0.text\0.shstrtab\0");
        let (fmt_e, secs_e) = analyze_binary_sections(&elf);
        assert_eq!(fmt_e, "ELF64");
        assert_eq!(
            secs_e,
            vec![(".text".to_string(), 128), (".shstrtab".to_string(), 17)]
        );
    }

    #[test]
    fn self_update_tag_resolution_covers_stable_and_dev() {
        let stable_json = r#"{"tag_name":"v0.4.1","prerelease":false}"#;
        assert_eq!(
            resolve_release_tag_from_json(stable_json, &UpdateChannel::Stable).unwrap(),
            ("v0.4.1".to_string(), false)
        );

        let list_json = r#"[
            {"tag_name":"v0.4.1","prerelease":false},
            {"tag_name":"v0.5.0-dev.2","prerelease":true},
            {"tag_name":"v0.5.0-dev.1","prerelease":true}
        ]"#;
        assert_eq!(
            resolve_release_tag_from_json(list_json, &UpdateChannel::Dev).unwrap(),
            ("v0.5.0-dev.2".to_string(), true)
        );

        assert_eq!(
            resolve_release_tag_from_json("", &UpdateChannel::Version("0.5.0-dev.3".to_string()))
                .unwrap(),
            ("v0.5.0-dev.3".to_string(), true)
        );
    }

    #[test]
    fn parse_shorthand_pkg_spec_cases() {
        assert_eq!(
            parse_shorthand_pkg_spec("github.com/MuaraAI/mediora"),
            Some((
                "mediora".to_string(),
                "https://github.com/MuaraAI/mediora".to_string(),
                None
            ))
        );
        assert_eq!(
            parse_shorthand_pkg_spec("github.com/MuaraAI/mediora@v0.2.0"),
            Some((
                "mediora".to_string(),
                "https://github.com/MuaraAI/mediora".to_string(),
                Some("v0.2.0".to_string())
            ))
        );
        assert_eq!(
            parse_shorthand_pkg_spec("https://github.com/MuaraAI/mediora.git"),
            Some((
                "mediora".to_string(),
                "https://github.com/MuaraAI/mediora.git".to_string(),
                None
            ))
        );
        assert_eq!(parse_shorthand_pkg_spec("mediora"), None);
    }
}
