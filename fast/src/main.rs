// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
//
// `mora-fast`: Zero-dependency pure-std Forge-inspired Mora compiler.
// Uses pure local `.mr` includes only (no mora.toml/registry/external crates)
// with content-addressed `~/.mora/store` caching and in-process watch/bench modes.

#![allow(dead_code)]

#[path = "../../src/arena_planner.rs"]
pub mod arena_planner;
#[path = "../../src/ast.rs"]
pub mod ast;
#[path = "../../src/checker/mod.rs"]
pub mod checker;
#[path = "../../src/codegen_native/mod.rs"]
pub mod codegen_native;
#[path = "../../src/codegen_x64.rs"]
pub mod codegen_x64;
#[path = "../../src/diagnostic.rs"]
pub mod diagnostic;
#[path = "../../src/fast_hash.rs"]
pub mod fast_hash;
#[path = "../../src/fast_lexer.rs"]
pub mod fast_lexer;
#[path = "../../src/gpu.rs"]
pub mod gpu;
#[path = "../../src/ir/mod.rs"]
pub mod ir;
#[path = "../../src/lexer.rs"]
pub mod lexer;
#[path = "../../src/module_loader.rs"]
pub mod module_loader;
#[path = "../../src/monomorph.rs"]
pub mod monomorph;
#[path = "../../src/parser.rs"]
pub mod parser;
#[path = "../../src/span.rs"]
pub mod span;
#[path = "../../src/store.rs"]
pub mod store;
#[path = "../../src/token.rs"]
pub mod token;
#[path = "../../src/types.rs"]
pub mod types;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::checker::{check, check_fast, CheckedProgram};
use crate::codegen_native::{compile_native_with_report, emit_c99_split_user, NativeBuildOptions};
use crate::diagnostic::Diagnostic;
use crate::gpu::GpuTarget;
use crate::lexer::lex;
use crate::module_loader::load_source_pure_with_files;
use crate::parser::parse;
use crate::span::SourceFile;
use crate::store::StoreHit;

#[derive(Debug)]
pub enum BuildError {
    Diagnostics(Vec<Diagnostic>),
    Io(String),
}

pub fn check_loaded(source: &SourceFile) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let tokens = lex(source)?;
    let program = parse(source, &tokens)?;
    check(source, program)
}

pub fn check_loaded_fast(source: &SourceFile) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let tokens = lex(source)?;
    let program = parse(source, &tokens)?;
    check_fast(source, program)
}

pub fn check_source(filename: &str, content: &str) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let source = SourceFile::new(filename, content);
    check_loaded(&source)
}

pub fn check_file(path: &Path) -> Result<(SourceFile, CheckedProgram), Vec<Diagnostic>> {
    let (source, _) = load_source_pure_with_files(path)?;
    let checked = check_loaded_fast(&source)?;
    Ok((source, checked))
}

fn print_usage() {
    println!(
        "mora-fast {} (zero-dependency pure-include Mora compiler, direct x64 PE64 & build store)\n\n\
         Usage:\n\
         \x20 mora-fast check <file.mr> [--json]\n\
         \x20 mora-fast build <file.mr> -o <output> [--x64] [--portable] [--fast] [--shared] [--emit-c] [--no-cache] [--link <arg>]...\n\
         \x20 mora-fast watch <file.mr> [-o <output> [--x64] [--portable] [--fast] [--link <arg>]...] [--interval-ms N]\n\
         \x20 mora-fast store <status|verify|gc [--all]>\n\
         \x20 mora-fast bench <file.mr> [--iters N]\n\
         \x20 mora-fast --version",
        env!("CARGO_PKG_VERSION")
    );
}

fn emit_diags(diags: &[Diagnostic], json: bool) {
    for d in diags {
        if json {
            eprintln!("{}", d.render_json());
        } else {
            eprint!("{}", d.render_human());
        }
    }
}

fn fmt_us(dur: Duration) -> String {
    let ns = dur.as_secs_f64() * 1_000_000_000.0;
    if ns < 1000.0 {
        format!("{:.0} ns ({:.4} us)", ns, ns / 1000.0)
    } else if ns < 1_000_000.0 {
        format!("{:.1} us ({:.4} ms)", ns / 1000.0, ns / 1_000_000.0)
    } else {
        format!("{:.2} ms", ns / 1_000_000.0)
    }
}

fn cmd_check(args: &[String]) -> ExitCode {
    let mut file: Option<PathBuf> = None;
    let mut json = false;
    for a in args {
        if a == "--json" {
            json = true;
        } else if a.starts_with('-') {
            eprintln!("error: unknown flag '{}'", a);
            return ExitCode::from(2);
        } else {
            file = Some(PathBuf::from(a));
        }
    }
    let Some(path) = file else {
        eprintln!("error: expected <file.mr>");
        return ExitCode::from(2);
    };
    let t0 = Instant::now();
    match check_file(&path) {
        Ok(_) => {
            if !json {
                println!("OK: {} ({})", path.display(), fmt_us(t0.elapsed()));
            }
            ExitCode::SUCCESS
        }
        Err(diags) => {
            emit_diags(&diags, json);
            ExitCode::from(1)
        }
    }
}

fn parse_build_args(
    args: &[String],
    require_output: bool,
) -> Result<(PathBuf, Option<PathBuf>, NativeBuildOptions, bool), String> {
    let mut file: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut json = false;
    let mut opts = NativeBuildOptions {
        pure_imports: true,
        gpu: GpuTarget::None,
        ..NativeBuildOptions::default()
    };

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "-o" || a == "--output" {
            i += 1;
            let val = args.get(i).ok_or_else(|| "missing value for -o".to_string())?;
            output = Some(PathBuf::from(val));
        } else if let Some(val) = a.strip_prefix("--output=") {
            output = Some(PathBuf::from(val));
        } else if a == "--portable" {
            opts.portable = true;
        } else if a == "--fast" {
            opts.fast = true;
        } else if a == "--shared" {
            opts.shared = true;
        } else if a == "--emit-c" {
            opts.emit_c_only = true;
        } else if a == "--no-cache" {
            opts.no_cache = true;
        } else if a == "--x64" {
            opts.direct_x64 = true;
        } else if a == "--json" {
            json = true;
        } else if a == "--link" {
            i += 1;
            let val = args
                .get(i)
                .ok_or_else(|| "missing value for --link".to_string())?;
            opts.links.push(val.clone());
        } else if let Some(val) = a.strip_prefix("--link=") {
            opts.links.push(val.to_string());
        } else if a == "--native" || a == "--pure" {
            // Accepted for drop-in CLI parity with `mora build`
        } else if a.starts_with('-') {
            return Err(format!("unknown flag '{}'", a));
        } else if file.is_none() {
            file = Some(PathBuf::from(a));
        } else {
            return Err(format!("unexpected positional argument '{}'", a));
        }
        i += 1;
    }

    let path = file.ok_or_else(|| "expected <file.mr>".to_string())?;
    if require_output && output.is_none() {
        return Err("expected -o <output>".to_string());
    }
    Ok((path, output, opts, json))
}

fn cmd_build(args: &[String]) -> ExitCode {
    let (path, output_opt, opts, json) = match parse_build_args(args, true) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("error: {}", msg);
            return ExitCode::from(2);
        }
    };
    let output = output_opt.unwrap();
    let t0 = Instant::now();
    match compile_native_with_report(&path, &output, &opts) {
        Ok(hit) => {
            if !json {
                let tag = match hit {
                    Some(StoreHit::UpToDate) => "up-to-date [store hit]",
                    Some(StoreHit::Restored) => "restored [store hit]",
                    None if opts.emit_c_only => "emitted C99",
                    None if opts.direct_x64 => "built native x64 PE64 [zero-gcc]",
                    None => "built native",
                };
                println!("{}: {} ({})", tag, output.display(), fmt_us(t0.elapsed()));
            }
            ExitCode::SUCCESS
        }
        Err(BuildError::Diagnostics(diags)) => {
            emit_diags(&diags, json);
            ExitCode::from(1)
        }
        Err(BuildError::Io(msg)) => {
            eprintln!("error: {}", msg);
            ExitCode::from(1)
        }
    }
}

fn snapshot_mtimes(paths: &[PathBuf]) -> HashMap<PathBuf, (u64, SystemTime)> {
    let mut map = HashMap::with_capacity(paths.len());
    for p in paths {
        if let Ok(meta) = fs::metadata(p) {
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            map.insert(p.clone(), (meta.len(), mtime));
        }
    }
    map
}

fn cmd_watch(args: &[String]) -> ExitCode {
    let mut interval_ms: u64 = 50;
    let mut filtered = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--interval-ms" {
            i += 1;
            if let Some(v) = args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                interval_ms = v.max(10);
            }
        } else if let Some(v) = args[i]
            .strip_prefix("--interval-ms=")
            .and_then(|s| s.parse::<u64>().ok())
        {
            interval_ms = v.max(10);
        } else {
            filtered.push(args[i].clone());
        }
        i += 1;
    }

    let (path, output_opt, opts, json) = match parse_build_args(&filtered, false) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("error: {}", msg);
            return ExitCode::from(2);
        }
    };

    let run_once = |entry: &Path| -> Vec<PathBuf> {
        let t0 = Instant::now();
        let mut watched = match load_source_pure_with_files(entry) {
            Ok((src, files)) => {
                if let Some(out) = &output_opt {
                    match compile_native_with_report(entry, out, &opts) {
                        Ok(hit) => {
                            let tag = match hit {
                                Some(StoreHit::UpToDate) => "up-to-date [store hit]",
                                Some(StoreHit::Restored) => "restored [store hit]",
                                None => "built",
                            };
                            println!("[watch] {}: {} ({})", tag, out.display(), fmt_us(t0.elapsed()));
                        }
                        Err(BuildError::Diagnostics(d)) => emit_diags(&d, json),
                        Err(BuildError::Io(e)) => eprintln!("[watch] error: {}", e),
                    }
                } else {
                    match check_loaded_fast(&src) {
                        Ok(_) => println!("[watch] OK: {} ({})", entry.display(), fmt_us(t0.elapsed())),
                        Err(d) => emit_diags(&d, json),
                    }
                }
                files
            }
            Err(d) => {
                emit_diags(&d, json);
                vec![entry.to_path_buf()]
            }
        };
        for link in &opts.links {
            let p = Path::new(link);
            if link.ends_with(".c") && p.is_file() {
                watched.push(p.to_path_buf());
            }
        }
        watched
    };

    // Exponential backoff polling (Models #9, #17): fast 20ms after edit, relaxes to 250ms idle for C-states
    let base_ms = interval_ms.max(10);
    let max_ms = base_ms.max(250);
    let mut cur_ms = base_ms;
    println!(
        "[watch] watching {} (backoff={}..{} ms, pure-include, Ctrl+C to stop)",
        path.display(),
        base_ms,
        max_ms
    );
    let mut watched = run_once(&path);
    let mut snap = snapshot_mtimes(&watched);
    loop {
        thread::sleep(Duration::from_millis(cur_ms));
        let next = snapshot_mtimes(&watched);
        if next != snap {
            watched = run_once(&path);
            snap = snapshot_mtimes(&watched);
            cur_ms = base_ms;
        } else {
            cur_ms = (cur_ms * 2).min(max_ms);
        }
    }
}

fn cmd_store(args: &[String]) -> ExitCode {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    let root = store::resolve_store_dir();
    match sub {
        "status" => {
            let st = store::store_status(&root);
            let total = st.bin_bytes + st.obj_bytes + st.idx_bytes;
            println!("Store: {}", st.root.display());
            println!("  bin: {} artifact(s) ({:.2} KiB)", st.bin_count, st.bin_bytes as f64 / 1024.0);
            println!("  obj: {} object(s)   ({:.2} KiB)", st.obj_count, st.obj_bytes as f64 / 1024.0);
            println!("  idx: {} index(es)   ({:.2} KiB)", st.idx_count, st.idx_bytes as f64 / 1024.0);
            println!("  total: {:.2} KiB", total as f64 / 1024.0);
            ExitCode::SUCCESS
        }
        "verify" => {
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
        "gc" => {
            let all = args.iter().any(|a| a == "--all");
            let (n, freed) = store::store_gc(&root, all);
            println!(
                "Store gc ({}): removed {} file(s), freed {:.2} KiB",
                root.display(),
                n,
                freed as f64 / 1024.0
            );
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("error: unknown store subcommand '{}' (use status, verify, gc)", other);
            ExitCode::from(2)
        }
    }
}

fn cmd_bench(args: &[String]) -> ExitCode {
    let mut file: Option<PathBuf> = None;
    let mut iters: usize = 200;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--iters" {
            i += 1;
            if let Some(v) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                iters = v.max(1);
            }
        } else if let Some(v) = args[i]
            .strip_prefix("--iters=")
            .and_then(|s| s.parse::<usize>().ok())
        {
            iters = v.max(1);
        } else if !args[i].starts_with('-') {
            file = Some(PathBuf::from(&args[i]));
        }
        i += 1;
    }
    let Some(path) = file else {
        eprintln!("error: expected <file.mr>");
        return ExitCode::from(2);
    };

    let (src, files) = match load_source_pure_with_files(&path) {
        Ok(v) => v,
        Err(d) => {
            emit_diags(&d, false);
            return ExitCode::from(1);
        }
    };
    let tokens = match lex(&src) {
        Ok(t) => t,
        Err(d) => {
            emit_diags(&d, false);
            return ExitCode::from(1);
        }
    };
    let checked = match check_loaded_fast(&src) {
        Ok(c) => c,
        Err(d) => {
            emit_diags(&d, false);
            return ExitCode::from(1);
        }
    };
    let parsed_ast = match parse(&src, &tokens) {
        Ok(p) => p,
        Err(d) => {
            emit_diags(&d, false);
            return ExitCode::from(1);
        }
    };

    let bench_stage = |label: &str, mut f: Box<dyn FnMut()>| {
        // Warmup
        for _ in 0..10 {
            f();
        }
        let mut samples = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            f();
            samples.push(t0.elapsed());
        }
        samples.sort();
        let median = samples[samples.len() / 2];
        let p95 = samples[(samples.len() * 95) / 100];
        println!(
            "  {:<24} median {:>18} | p95 {:>18}",
            label,
            fmt_us(median),
            fmt_us(p95)
        );
    };

    println!(
        "mora-fast in-process bench: {} ({} file(s), {} bytes merged, {} iters)",
        path.display(),
        files.len(),
        src.content.len(),
        iters
    );
    let mut compact_toks = Vec::with_capacity(src.content.len() / 4 + 16);
    let src_bytes = src.content.as_bytes();
    let expected_wy = fast_hash::wyhash128(src_bytes);
    let mut mem_cache = fast_hash::fast_map();
    mem_cache.insert(expected_wy, checked.functions.len());

    bench_stage(
        "wyhash64 content-key",
        Box::new(|| {
            let h = fast_hash::wyhash64(src_bytes, 0);
            std::hint::black_box(h);
        }),
    );
    bench_stage(
        "in-mem cache hit (wy128)",
        Box::new(|| {
            let key = fast_hash::wyhash128(src_bytes);
            let hit = mem_cache.get(&key).copied();
            std::hint::black_box(hit);
        }),
    );
    bench_stage(
        "compact-lex (8B SoA)",
        Box::new(|| {
            fast_lexer::lex_compact_into(src_bytes, &mut compact_toks);
            std::hint::black_box(compact_toks.len());
        }),
    );
    bench_stage(
        "lex (full AST tokens)",
        Box::new(|| {
            let t = lex(&src).unwrap();
            std::hint::black_box(t.len());
        }),
    );
    bench_stage(
        "parse",
        Box::new(|| {
            let p = parse(&src, &tokens).unwrap();
            std::hint::black_box(p.items.len());
        }),
    );
    bench_stage(
        "check_fast (only)",
        Box::new(|| {
            let c = check_fast(&src, parsed_ast.clone()).unwrap();
            std::hint::black_box(c.functions.len());
        }),
    );
    bench_stage(
        "lex+parse+check (mem)",
        Box::new(|| {
            let c = check_loaded_fast(&src).unwrap();
            std::hint::black_box(c.functions.len());
        }),
    );
    bench_stage(
        "pure-load+check (disk)",
        Box::new(|| {
            let (_, c) = check_file(&path).unwrap();
            std::hint::black_box(c.functions.len());
        }),
    );
    let ir_sample = ir::lower_program(&src, &checked).ok();
    if let Some(ref ir_p) = ir_sample {
        if codegen_x64::can_compile_x64(ir_p).is_ok() {
            bench_stage(
                "direct x64 PE64 (0-gcc)",
                Box::new(|| {
                    let pe = codegen_x64::emit_pe64_exe(ir_p).unwrap();
                    std::hint::black_box(pe.len());
                }),
            );
            bench_stage(
                "FULL cold .mr->.exe x64",
                Box::new(|| {
                    let c = check_loaded_fast(&src).unwrap();
                    let ir_local = ir::lower_program(&src, &c).unwrap();
                    let pe = codegen_x64::emit_pe64_exe(&ir_local).unwrap();
                    std::hint::black_box(pe.len());
                }),
            );
        }
    }
    bench_stage(
        "ir+arena+emit-c99",
        Box::new(|| {
            let mut ir_p = ir::lower_program(&src, &checked).unwrap();
            arena_planner::plan_arenas(&mut ir_p);
            let c99 = emit_c99_split_user(&ir_p, false, GpuTarget::None);
            std::hint::black_box(c99.len());
        }),
    );
    bench_stage(
        "sha256 content-key",
        Box::new(|| {
            let h = store::sha256_hex(src_bytes);
            std::hint::black_box(h.len());
        }),
    );
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return ExitCode::SUCCESS;
    }
    match args[0].as_str() {
        "-V" | "--version" => {
            println!("mora-fast {} (zero-dep pure-std)", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "-h" | "--help" | "help" => {
            print_usage();
            ExitCode::SUCCESS
        }
        "check" => cmd_check(&args[1..]),
        "build" => cmd_build(&args[1..]),
        "watch" => cmd_watch(&args[1..]),
        "store" => cmd_store(&args[1..]),
        "bench" => cmd_bench(&args[1..]),
        other => {
            eprintln!("error: unknown command '{}' (run `mora-fast --help`)", other);
            ExitCode::from(2)
        }
    }
}
