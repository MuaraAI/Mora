// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

use crate::arena_planner::plan_arenas;
#[cfg(not(feature = "pure_std"))]
use crate::bundler::BuildError;
#[cfg(feature = "pure_std")]
use crate::BuildError;
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::gpu::{emit_gpu_kernels, plan_gpu_offload, GpuTarget};
use crate::ir::lower_program;
use crate::module_loader::load_source_with_files;
use crate::store::{self, StoreHit};

use super::{
    emit_c99_runtime_unit, emit_c99_split_user, emit_c99_with_options, emit_c_header,
    NativeBuildOptions, C99_AUTOGRAD_RUNTIME, C99_CONC_RUNTIME, C99_DB_RUNTIME, C99_GGUF_RUNTIME,
    C99_HTTP_RUNTIME, C99_MCP_RUNTIME, C99_NET_RUNTIME, C99_OS_RUNTIME, C99_PROD_RUNTIME, C99_RUNTIME_PREAMBLE,
    C99_RUNTIME_PREAMBLE_DECL, C99_SYS_RUNTIME, C99_UNIX_RUNTIME, TMP_C_COUNTER,
};

pub fn compile_native(
    source_path: &Path,
    output_path: &Path,
    opts: &NativeBuildOptions,
) -> Result<(), BuildError> {
    compile_native_with_report(source_path, output_path, opts).map(|_| ())
}

pub fn compile_native_with_report(
    source_path: &Path,
    output_path: &Path,
    opts: &NativeBuildOptions,
) -> Result<Option<StoreHit>, BuildError> {
    let t_total = std::time::Instant::now();
    let filename = source_path.to_string_lossy().into_owned();
    let t0 = std::time::Instant::now();
    let (src_file, _loaded_files) =
        load_source_with_files(source_path, opts.pure_imports).map_err(BuildError::Diagnostics)?;
    let load_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let android = match opts.target.as_deref() {
        Some(target) => Some(super::android::resolve_target(target).map_err(BuildError::Io)?),
        None => None,
    };
    let is_android = android.is_some();
    let is_windows = cfg!(target_os = "windows") && !is_android;
    let env_cc = std::env::var("MORA_CC").ok();
    let (cc_bin, is_msvc) = match android {
        Some(toolchain) => (toolchain.clang, false),
        None => select_c_compiler(env_cc.as_deref(), is_windows),
    };

    let use_store = !opts.no_cache
        && !store::cache_disabled_by_env()
        && !opts.emit_c_only
        && !opts.staticlib
        && opts.emit_header.is_none()
        && opts.emit_gpu.is_none()
        && !opts.gpu.is_enabled();

    let store_root = store::resolve_store_dir();
    let mut store_input_key: Option<String> = None;
    let t_store = std::time::Instant::now();
    if use_store {
        let mut rt_fp = if opts.direct_x64 && !opts.gui {
            "direct-x64-pe64-v1".to_string()
        } else {
            fnv1a_64_runtime_key(&cc_bin, opts.shared, opts.portable)
        };
        if opts.gui && is_windows {
            rt_fp.push_str("-gui");
        }
        if opts.lto && !opts.fast {
            rt_fp.push_str("-lto");
        }
        if let Ok(key) = store::compute_build_input_key(
            &src_file.content,
            if opts.direct_x64 && !opts.gui { "mora-x64" } else { &cc_bin },
            opts.shared,
            opts.portable,
            opts.fast,
            &rt_fp,
            &opts.links,
        ) {
            if let Some(hit) = store::try_materialize_from_store(&store_root, &key, output_path) {
                if opts.timings {
                    eprintln!(
                        "timings: load={:.2}ms store_hit={:.2}ms total={:.2}ms ({:?})",
                        load_ms,
                        t_store.elapsed().as_secs_f64() * 1000.0,
                        t_total.elapsed().as_secs_f64() * 1000.0,
                        hit
                    );
                }
                return Ok(Some(hit));
            }
            store_input_key = Some(key);
        }
    }

    let t_check = std::time::Instant::now();
    let checked = crate::check_loaded_fast(&src_file).map_err(BuildError::Diagnostics)?;
    let check_ms = t_check.elapsed().as_secs_f64() * 1000.0;

    let is_lib = opts.shared || opts.staticlib;
    if !is_lib && !checked.functions.contains_key("main") {
        return Err(BuildError::Diagnostics(vec![Diagnostic {
            code: codes::E0307_UNDEFINED_SYMBOL.to_string(),
            severity: Severity::Error,
            kind: "type".to_string(),
            message: "fungsi 'main()' wajib ada untuk `mora build --native`".to_string(),
            file: filename,
            line: 1,
            col: 1,
            end_col: 1,
            snippet: String::new(),
            help: Some(
                "tambahkan `fn main() { ... }` atau gunakan flag `--shared` / `--staticlib` untuk library C"
                    .to_string(),
            ),
        }]));
    }

    let t_ir = std::time::Instant::now();
    let mut ir = lower_program(&src_file, &checked).map_err(BuildError::Diagnostics)?;
    let ir_ms = t_ir.elapsed().as_secs_f64() * 1000.0;
    if opts.gpu.is_enabled() {
        let _gpu_stats = plan_gpu_offload(&mut ir, opts.gpu);
    }
    let t_arena = std::time::Instant::now();
    let _stats = plan_arenas(&mut ir);
    let arena_ms = t_arena.elapsed().as_secs_f64() * 1000.0;

    // Zero-GCC / Zero-LLVM Direct x86-64 Windows PE64 fast backend (with graceful C99 fallback)
    if opts.direct_x64 {
        if !cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            return Err(BuildError::Io(
                "--x64 direct PE64 backend hanya tersedia di Windows x86_64".to_string(),
            ));
        }
        let unsupported_reason = if opts.shared {
            Some("--shared")
        } else if opts.staticlib {
            Some("--staticlib")
        } else if !opts.links.is_empty() {
            Some("--link eksternal")
        } else if opts.gpu.is_enabled() {
            Some("--gpu")
        } else if opts.emit_c_only {
            Some("--emit-c")
        } else if opts.gui {
            Some("--gui")
        } else {
            None
        };
        if let Some(reason) = unsupported_reason {
            eprintln!("mora: warning: --x64 fallback ke backend C99 ({})", reason);
        } else {
            let t_x64 = std::time::Instant::now();
            match crate::codegen_x64::compile_x64_pe_to_file(&ir, output_path) {
                Ok(()) => {
                    if let Some(key) = &store_input_key {
                        let _ = store::record_artifact_in_store(&store_root, key, output_path);
                    }
                    if opts.timings {
                        eprintln!(
                            "timings: load={:.2}ms check={:.2}ms ir={:.2}ms arena={:.2}ms x64={:.2}ms total={:.2}ms",
                            load_ms,
                            check_ms,
                            ir_ms,
                            arena_ms,
                            t_x64.elapsed().as_secs_f64() * 1000.0,
                            t_total.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    return Ok(None);
                }
                Err(msg) => {
                    eprintln!("mora: warning: --x64 fallback ke backend C99 ({})", msg);
                }
            }
        }
    }
    if let Some(gpu_path) = &opts.emit_gpu {
        if let Some(parent) = gpu_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    BuildError::Io(format!(
                        "gagal membuat direktori GPU '{}': {}",
                        parent.display(),
                        e
                    ))
                })?;
            }
        }
        let target = if opts.gpu.is_enabled() {
            opts.gpu
        } else {
            GpuTarget::from_output_path(gpu_path)
        };
        fs::write(gpu_path, emit_gpu_kernels(&ir, target)).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis kernel GPU ke '{}': {}",
                gpu_path.display(),
                e
            ))
        })?;
    }
    if let Some(hdr_path) = &opts.emit_header {
        if let Some(parent) = hdr_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    BuildError::Io(format!(
                        "gagal membuat direktori header '{}': {}",
                        parent.display(),
                        e
                    ))
                })?;
            }
        }
        fs::write(hdr_path, emit_c_header(&ir)).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis header C ke '{}': {}",
                hdr_path.display(),
                e
            ))
        })?;
    }

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                BuildError::Io(format!(
                    "gagal membuat direktori '{}': {}",
                    parent.display(),
                    e
                ))
            })?;
        }
    }

    if opts.emit_c_only {
        let c_code = if opts.freestanding {
            super::emit_c99_freestanding(&ir)
        } else {
            emit_c99_with_options(&ir, opts.shared, opts.gpu)
        };
        fs::write(output_path, c_code).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis C99 ke '{}': {}",
                output_path.display(),
                e
            ))
        })?;
        return Ok(None);
    }

    if opts.freestanding {
        let c_code = super::emit_c99_freestanding(&ir);
        let tmp_c = std::env::temp_dir().join(format!(
            "mora_freestanding_{}_{}.c",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::write(&tmp_c, &c_code).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis C99 freestanding sementara '{}': {}",
                tmp_c.display(),
                e
            ))
        })?;
        let mut cmd = Command::new(&cc_bin);
        if is_msvc {
            cmd.arg("/nologo")
                .arg(if opts.fast { "/O1" } else { "/O2" })
                .arg("/std:c11")
                .arg("/c")
                .arg(format!("/Fo:{}", output_path.display()))
                .arg(&tmp_c);
        } else {
            cmd.arg("-std=c99")
                .arg(if opts.fast { "-O1" } else { "-O3" })
                .arg("-ffreestanding")
                .arg("-nostdlib")
                .arg("-fno-builtin")
                .arg("-c")
                .arg("-o")
                .arg(output_path)
                .arg(&tmp_c);
            if !opts.portable {
                cmd.arg("-march=native");
            }
            if opts.lto && !opts.fast {
                cmd.arg("-flto");
            }
        }
        let out = cmd.output().map_err(|e| {
            let _ = fs::remove_file(&tmp_c);
            BuildError::Io(format!("gagal menjalankan C compiler '{}': {}", cc_bin, e))
        })?;
        let _ = fs::remove_file(&tmp_c);
        if !out.status.success() {
            return Err(BuildError::Io(format!(
                "kompilasi C99 --freestanding gagal:\n{}",
                String::from_utf8_lossy(&out.stderr)
            )));
        }
        if let Some(key) = &store_input_key {
            let _ = store::record_artifact_in_store(&store_root, key, output_path);
        }
        return Ok(None);
    }

    let needs_sqlite = super::sys_types::program_uses_db(&ir);
    let needs_prod = super::sys_types::program_uses_prod(&ir);
    let needs_http = super::sys_types::program_uses_http(&ir);
    let needs_unix = super::sys_types::program_uses_unix(&ir);
    let needs_net = super::sys_types::program_uses_net(&ir);
    let needs_conc = super::sys_types::program_uses_conc(&ir);

    let mut effective_links = opts.links.clone();
    if is_windows {
        if needs_prod && !has_link_named(&effective_links, "bcrypt") {
            effective_links.push("bcrypt".to_string());
        }
        if (needs_http || needs_unix || needs_net || needs_conc) && !has_link_named(&effective_links, "ws2_32") {
            effective_links.push("ws2_32".to_string());
        }
        if needs_http && !has_link_named(&effective_links, "winhttp") {
            effective_links.push("winhttp".to_string());
        }
    } else if (needs_http || super::sys_types::program_uses_dl(&ir)) && !has_link_named(&effective_links, "dl") {
        effective_links.push("-ldl".to_string());
    }
    if needs_sqlite {
        if let Some(sqlite_dir) = resolve_bundled_sqlite_dir() {
            let inc_flag = format!(
                "{}{}",
                if is_msvc { "/I" } else { "-I" },
                sqlite_dir.display()
            );
            effective_links.push(inc_flag);
            let sqlite_obj =
                ensure_cached_sqlite_obj(&cc_bin, is_msvc, is_windows, opts.shared, opts.portable || is_android, &sqlite_dir)?;
            effective_links.push(sqlite_obj.to_string_lossy().into_owned());
        } else if !has_link_named(&effective_links, "sqlite3") {
            effective_links.push("-lsqlite3".to_string());
        }
    }

    // Cache linked external `.c` sources (e.g. platform/windows/win32.c) as reusable `.o`/`.obj`
    if !opts.no_cache && !store::cache_disabled_by_env() && !opts.gpu.is_enabled() {
        effective_links = cache_linked_c_sources(
            &store_root,
            &cc_bin,
            is_msvc,
            is_windows,
            opts.shared,
            opts.portable || is_android,
            opts.fast,
            &effective_links,
        );
    }

    if !opts.gpu.is_enabled() && !opts.staticlib && !opts.lto {
        let rt_obj =
            ensure_cached_runtime_obj(&cc_bin, is_msvc, is_windows, opts.shared, opts.portable || is_android)?;
        let t_emit = std::time::Instant::now();
        let c_code = emit_c99_split_user(&ir, opts.shared, opts.gpu);
        let emit_ms = t_emit.elapsed().as_secs_f64() * 1000.0;
        let mut links_with_rt = Vec::with_capacity(1 + effective_links.len());
        links_with_rt.push(rt_obj.to_string_lossy().into_owned());
        links_with_rt.extend(effective_links.iter().cloned());
        let t_cc = std::time::Instant::now();
        invoke_c_compiler_with(
            &cc_bin,
            is_msvc,
            is_windows,
            &c_code,
            output_path,
            opts.shared,
            opts.portable || is_android,
            opts.fast,
            opts.lto,
            opts.gui,
            &links_with_rt,
            opts.gpu,
        )?;
        let cc_ms = t_cc.elapsed().as_secs_f64() * 1000.0;
        if let Some(key) = &store_input_key {
            let _ = store::record_artifact_in_store(&store_root, key, output_path);
        }
        if opts.timings {
            eprintln!(
                "timings: load={:.2}ms check={:.2}ms ir={:.2}ms arena={:.2}ms emit_c={:.2}ms cc={:.2}ms total={:.2}ms",
                load_ms,
                check_ms,
                ir_ms,
                arena_ms,
                emit_ms,
                cc_ms,
                t_total.elapsed().as_secs_f64() * 1000.0
            );
        }
        return Ok(None);
    }

    let t_emit = std::time::Instant::now();
    let c_code = emit_c99_with_options(&ir, is_lib, opts.gpu);
    let emit_ms = t_emit.elapsed().as_secs_f64() * 1000.0;

    let t_cc = std::time::Instant::now();
    if opts.staticlib {
        compile_staticlib(&cc_bin, is_msvc, is_windows, &c_code, output_path)?;
    } else {
        invoke_c_compiler_with(
            &cc_bin,
            is_msvc,
            is_windows,
            &c_code,
            output_path,
            opts.shared,
            opts.portable || is_android,
            opts.fast,
            opts.lto,
            opts.gui,
            &effective_links,
            opts.gpu,
        )?;
    }
    if opts.timings {
        eprintln!(
            "timings: load={:.2}ms check={:.2}ms ir={:.2}ms arena={:.2}ms emit_c={:.2}ms cc={:.2}ms total={:.2}ms",
            load_ms,
            check_ms,
            ir_ms,
            arena_ms,
            emit_ms,
            t_cc.elapsed().as_secs_f64() * 1000.0,
            t_total.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(None)
}

fn is_msvc_binary(bin: &str) -> bool {
    let fname = bin
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(bin)
        .to_ascii_lowercase();
    matches!(fname.as_str(), "cl" | "cl.exe")
}

pub(crate) fn command_exists_in_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        if dir.join(bin).is_file() || dir.join(format!("{}.exe", bin)).is_file() {
            return true;
        }
    }
    false
}

pub(crate) fn select_c_compiler(override_cc: Option<&str>, is_windows: bool) -> (String, bool) {
    if let Some(raw) = override_cc.map(str::trim).filter(|s| !s.is_empty()) {
        return (raw.to_string(), is_msvc_binary(raw));
    }
    if !is_windows {
        return ("cc".to_string(), false);
    }
    for cand in ["cl", "clang", "gcc", "cc"] {
        if command_exists_in_path(cand) {
            return (cand.to_string(), cand == "cl");
        }
    }
    ("cc".to_string(), false)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn configure_c_compiler_args(
    cmd: &mut Command,
    is_msvc: bool,
    is_windows: bool,
    tmp_c: &Path,
    output_path: &Path,
    shared: bool,
    portable: bool,
    fast: bool,
    lto: bool,
    gui: bool,
    links: &[String],
    gpu: GpuTarget,
) {
    if is_msvc {
        cmd.arg("/nologo")
            .arg(if fast { "/O1" } else { "/O2" })
            .arg("/std:c11");
        if lto && !fast {
            cmd.arg("/GL");
        }
        if shared {
            cmd.arg("/LD");
        }
        cmd.arg(format!("/Fe:{}", output_path.display()));
        cmd.arg(tmp_c);
        let mut linker_flags = Vec::new();
        if lto && !fast {
            linker_flags.push("/LTCG".to_string());
        }
        if gui && !shared && is_windows {
            linker_flags.push("/SUBSYSTEM:WINDOWS".to_string());
            linker_flags.push("/ENTRY:mainCRTStartup".to_string());
        }
        if !shared {
            linker_flags.push("/STACK:16777216".to_string());
        }
        for link in links {
            if let Some(rest) = link.strip_prefix("/I").or_else(|| link.strip_prefix("-I")) {
                cmd.arg(format!("/I{}", rest));
            } else if let Some(rest) = link.strip_prefix("/D").or_else(|| link.strip_prefix("-D")) {
                cmd.arg(format!("/D{}", rest));
            } else if let Some(rest) = link
                .strip_prefix("-L")
                .or_else(|| link.strip_prefix("/LIBPATH:"))
            {
                linker_flags.push(format!("/LIBPATH:{}", rest));
            } else if link.starts_with('/')
                || link.ends_with(".lib")
                || link.ends_with(".obj")
                || link.ends_with(".c")
                || link.ends_with(".dll")
            {
                cmd.arg(link);
            } else if let Some(rest) = link.strip_prefix("-l") {
                cmd.arg(format!("{}.lib", rest));
            } else {
                cmd.arg(format!("{}.lib", link));
            }
        }
        if !linker_flags.is_empty() {
            cmd.arg("/link");
            for lf in linker_flags {
                cmd.arg(lf);
            }
        }
        return;
    }

    cmd.arg("-std=c99").arg(if fast { "-O1" } else { "-O3" });
    if lto && !fast {
        cmd.arg("-flto");
        if !shared && !is_windows && !cfg!(target_os = "macos") {
            cmd.arg("-Wl,-s");
        }
    }
    if !is_windows {
        cmd.arg("-pthread");
    }
    if !portable {
        cmd.arg("-march=native");
    }
    if shared {
        cmd.arg("-shared");
        if !is_windows {
            cmd.arg("-fPIC");
        }
    } else if gui && is_windows {
        cmd.arg("-mwindows");
    }
    cmd.arg("-o").arg(output_path).arg(tmp_c);
    let mut prev_is_framework = false;
    for link in links {
        if prev_is_framework {
            cmd.arg(link);
            prev_is_framework = false;
            continue;
        }
        if link == "-framework" {
            cmd.arg(link);
            prev_is_framework = true;
        } else if let Some(rest) = link.strip_prefix("/I") {
            cmd.arg(format!("-I{}", rest));
        } else if let Some(rest) = link.strip_prefix("/D") {
            cmd.arg(format!("-D{}", rest));
        } else if let Some(rest) = link.strip_prefix("/LIBPATH:") {
            cmd.arg(format!("-L{}", rest));
        } else if link.starts_with('-')
            || link.ends_with(".c")
            || link.ends_with(".o")
            || link.ends_with(".obj")
            || link.ends_with(".a")
            || link.ends_with(".so")
            || link.ends_with(".lib")
            || link.ends_with(".dll")
        {
            cmd.arg(link);
        } else {
            cmd.arg(format!("-l{}", link));
        }
    }
    cmd.arg("-lm");
    if !is_windows && matches!(gpu, GpuTarget::Auto | GpuTarget::Vulkan) {
        cmd.arg("-ldl");
    }
}

fn has_link_named(links: &[String], base: &str) -> bool {
    let base_low = base.to_ascii_lowercase();
    let l_flag = format!("-l{}", base_low);
    let lib_suffix = format!("{}.lib", base_low);
    links.iter().any(|l| {
        let low = l.to_ascii_lowercase();
        low == l_flag || low == base_low || low.ends_with(&lib_suffix)
    })
}

fn fnv1a_64_runtime_key(cc_bin: &str, shared: bool, portable: bool) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    let feed = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= b as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    feed(&mut hash, cc_bin.as_bytes());
    feed(&mut hash, &[u8::from(shared), u8::from(portable)]);
    feed(&mut hash, C99_RUNTIME_PREAMBLE_DECL.as_bytes());
    feed(&mut hash, C99_RUNTIME_PREAMBLE.as_bytes());
    feed(&mut hash, C99_GGUF_RUNTIME.as_bytes());
    feed(&mut hash, C99_AUTOGRAD_RUNTIME.as_bytes());
    feed(&mut hash, C99_SYS_RUNTIME.as_bytes());
    feed(&mut hash, C99_OS_RUNTIME.as_bytes());
    feed(&mut hash, C99_PROD_RUNTIME.as_bytes());
    feed(&mut hash, C99_DB_RUNTIME.as_bytes());
    feed(&mut hash, C99_HTTP_RUNTIME.as_bytes());
    feed(&mut hash, C99_MCP_RUNTIME.as_bytes());
    feed(&mut hash, C99_UNIX_RUNTIME.as_bytes());
    feed(&mut hash, C99_NET_RUNTIME.as_bytes());
    feed(&mut hash, C99_CONC_RUNTIME.as_bytes());
    format!("{:016x}", hash)
}

fn resolve_runtime_cache_dir() -> std::path::PathBuf {
    let dir = store::store_obj_dir(&store::resolve_store_dir());
    if fs::create_dir_all(&dir).is_ok() {
        return dir;
    }
    std::env::temp_dir()
}

#[allow(clippy::too_many_arguments)]
fn cache_linked_c_sources(
    store_root: &Path,
    cc_bin: &str,
    is_msvc: bool,
    is_windows: bool,
    shared: bool,
    portable: bool,
    fast: bool,
    links: &[String],
) -> Vec<String> {
    let mut include_dirs = Vec::new();
    let mut pp_flags = Vec::new();
    for link in links {
        if let Some(rest) = link.strip_prefix("-I").or_else(|| link.strip_prefix("/I")) {
            if !rest.is_empty() {
                include_dirs.push(PathBuf::from(rest));
            }
            pp_flags.push(link.clone());
        } else if link.starts_with("-D") || link.starts_with("/D") {
            pp_flags.push(link.clone());
        }
    }

    let obj_dir = store::store_obj_dir(store_root);
    let obj_ext = if is_msvc { "obj" } else { "o" };

    links
        .iter()
        .map(|link| {
            let p = Path::new(link);
            if !link.ends_with(".c") || !p.is_file() {
                return link.clone();
            }
            let mut h = store::Sha256::new();
            h.update_len_prefixed(b"mora-ext-c-obj-v1");
            h.update_len_prefixed(cc_bin.as_bytes());
            h.update(&[
                u8::from(is_msvc),
                u8::from(is_windows),
                u8::from(shared),
                u8::from(portable),
                u8::from(fast),
            ]);
            for f in &pp_flags {
                h.update_len_prefixed(f.as_bytes());
            }
            if store::hash_c_file_with_local_headers(p, &include_dirs, &mut h).is_err() {
                return link.clone();
            }
            let digest = h.finalize_hex();
            let obj_path = obj_dir.join(format!("extc_{}.{}", &digest[..32], obj_ext));
            if obj_path.is_file() {
                return obj_path.to_string_lossy().into_owned();
            }

            let seq = TMP_C_COUNTER.fetch_add(1, Ordering::Relaxed);
            let tmp_obj = obj_dir.join(format!(
                "extc_tmp_{}_{}.{}",
                std::process::id(),
                seq,
                obj_ext
            ));
            let mut cmd = Command::new(cc_bin);
            if is_msvc {
                cmd.arg("/nologo")
                    .arg(if fast { "/O1" } else { "/O2" })
                    .arg("/std:c11");
                for f in &pp_flags {
                    if let Some(r) = f.strip_prefix("-I").or_else(|| f.strip_prefix("/I")) {
                        cmd.arg(format!("/I{}", r));
                    } else if let Some(r) = f.strip_prefix("-D").or_else(|| f.strip_prefix("/D")) {
                        cmd.arg(format!("/D{}", r));
                    }
                }
                cmd.arg("/c")
                    .arg(p)
                    .arg(format!("/Fo:{}", tmp_obj.display()));
            } else {
                cmd.arg("-std=c99").arg(if fast { "-O1" } else { "-O3" });
                if !is_windows {
                    cmd.arg("-pthread");
                }
                if !portable {
                    cmd.arg("-march=native");
                }
                if shared && !is_windows {
                    cmd.arg("-fPIC");
                }
                for f in &pp_flags {
                    if let Some(r) = f.strip_prefix("/I") {
                        cmd.arg(format!("-I{}", r));
                    } else if let Some(r) = f.strip_prefix("/D") {
                        cmd.arg(format!("-D{}", r));
                    } else {
                        cmd.arg(f);
                    }
                }
                cmd.arg("-c").arg(p).arg("-o").arg(&tmp_obj);
            }

            match cmd.output() {
                Ok(out) if out.status.success() => {
                    if finalize_cached_obj(&tmp_obj, &obj_path).is_ok() {
                        obj_path.to_string_lossy().into_owned()
                    } else {
                        link.clone()
                    }
                }
                _ => {
                    let _ = fs::remove_file(&tmp_obj);
                    link.clone()
                }
            }
        })
        .collect()
}

fn resolve_bundled_sqlite_dir() -> Option<std::path::PathBuf> {
    let env_dir = std::env::var("MORA_SQLITE_DIR").ok();
    let candidates = [
        env_dir.as_deref(),
        option_env!("MORA_SQLITE_INCLUDE_DIR"),
    ];
    for cand in candidates.into_iter().flatten() {
        let trimmed = cand.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = Path::new(trimmed);
        if p.join("sqlite3.h").is_file() && p.join("sqlite3.c").is_file() {
            return Some(p.to_path_buf());
        }
    }
    None
}

fn finalize_cached_obj(tmp_obj: &Path, obj_path: &Path) -> Result<std::path::PathBuf, BuildError> {
    if let Err(err) = fs::rename(tmp_obj, obj_path) {
        let _ = fs::remove_file(tmp_obj);
        if !obj_path.is_file() {
            return Err(BuildError::Io(format!(
                "gagal menyimpan cache object '{}': {}",
                obj_path.display(),
                err
            )));
        }
    }
    Ok(obj_path.to_path_buf())
}

fn ensure_cached_sqlite_obj(
    cc_bin: &str,
    is_msvc: bool,
    is_windows: bool,
    shared: bool,
    portable: bool,
    sqlite_dir: &Path,
) -> Result<std::path::PathBuf, BuildError> {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in cc_bin
        .as_bytes()
        .iter()
        .chain(sqlite_dir.to_string_lossy().as_bytes().iter())
    {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash ^= (u64::from(shared) << 1) | u64::from(portable);
    let cache_dir = resolve_runtime_cache_dir();
    let obj_ext = if is_msvc { "obj" } else { "o" };
    let obj_path = cache_dir.join(format!("mora_sqlite3_{:016x}.{}", hash, obj_ext));
    if obj_path.is_file() {
        return Ok(obj_path);
    }

    let seq = TMP_C_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_obj = cache_dir.join(format!(
        "mora_sqlite3_tmp_{}_{}.{}",
        std::process::id(),
        seq,
        obj_ext
    ));
    let sqlite_c = sqlite_dir.join("sqlite3.c");

    let mut cmd = Command::new(cc_bin);
    if is_msvc {
        cmd.arg("/nologo")
            .arg("/O2")
            .arg("/w")
            .arg("/DSQLITE_THREADSAFE=1")
            .arg("/DSQLITE_OMIT_LOAD_EXTENSION")
            .arg(format!("/I{}", sqlite_dir.display()))
            .arg("/c")
            .arg(&sqlite_c)
            .arg(format!("/Fo:{}", tmp_obj.display()));
    } else {
        cmd.arg("-O2")
            .arg("-w")
            .arg("-DSQLITE_THREADSAFE=1")
            .arg("-DSQLITE_OMIT_LOAD_EXTENSION")
            .arg(format!("-I{}", sqlite_dir.display()));
        if !is_windows {
            cmd.arg("-pthread");
        }
        if !portable {
            cmd.arg("-march=native");
        }
        if shared && !is_windows {
            cmd.arg("-fPIC");
        }
        cmd.arg("-c").arg(&sqlite_c).arg("-o").arg(&tmp_obj);
    }

    match cmd.output() {
        Ok(out) if out.status.success() => finalize_cached_obj(&tmp_obj, &obj_path),
        Ok(out) => {
            let _ = fs::remove_file(&tmp_obj);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() { stdout } else { stderr };
            Err(BuildError::Io(format!(
                "kompilasi cache bundled SQLite gagal (exit {:?}): {}",
                out.status.code(),
                detail
            )))
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp_obj);
            Err(BuildError::Io(format!(
                "gagal menjalankan compiler C (`{}`; dapat diubah lewat `MORA_CC`): {}",
                cc_bin, e
            )))
        }
    }
}

fn ensure_cached_runtime_obj(
    cc_bin: &str,
    is_msvc: bool,
    is_windows: bool,
    shared: bool,
    portable: bool,
) -> Result<std::path::PathBuf, BuildError> {
    let key = fnv1a_64_runtime_key(cc_bin, shared, portable);
    let cache_dir = resolve_runtime_cache_dir();
    let obj_ext = if is_msvc { "obj" } else { "o" };
    let obj_path = cache_dir.join(format!("mora_rt_{}.{}", key, obj_ext));
    if obj_path.is_file() {
        return Ok(obj_path);
    }

    let seq = TMP_C_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_rt = cache_dir.join(format!("mora_rt_src_{}_{}.c", std::process::id(), seq));
    let tmp_obj = cache_dir.join(format!("mora_rt_tmp_{}_{}.{}", std::process::id(), seq, obj_ext));
    fs::write(&tmp_rt, emit_c99_runtime_unit())
        .map_err(|e| BuildError::Io(format!("gagal menulis runtime C sementara: {}", e)))?;

    let mut cmd = Command::new(cc_bin);
    if is_msvc {
        cmd.arg("/nologo")
            .arg("/O2")
            .arg("/std:c11")
            .arg("/c")
            .arg(&tmp_rt)
            .arg(format!("/Fo:{}", tmp_obj.display()));
    } else {
        cmd.arg("-std=c99").arg("-O3");
        if !is_windows {
            cmd.arg("-pthread");
        }
        if !portable {
            cmd.arg("-march=native");
        }
        if shared && !is_windows {
            cmd.arg("-fPIC");
        }
        cmd.arg("-c").arg(&tmp_rt).arg("-o").arg(&tmp_obj);
    }
    let output = cmd.output();
    let _ = fs::remove_file(&tmp_rt);

    match output {
        Ok(out) if out.status.success() => finalize_cached_obj(&tmp_obj, &obj_path),
        Ok(out) => {
            let _ = fs::remove_file(&tmp_obj);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() { stdout } else { stderr };
            Err(BuildError::Io(format!(
                "kompilasi cache runtime C99 gagal (exit {:?}): {}",
                out.status.code(),
                detail
            )))
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp_obj);
            Err(BuildError::Io(format!(
                "gagal menjalankan compiler C (`{}`; dapat diubah lewat `MORA_CC`): {}",
                cc_bin, e
            )))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn invoke_c_compiler_with(
    cc_bin: &str,
    is_msvc: bool,
    is_windows: bool,
    c_code: &str,
    output_path: &Path,
    shared: bool,
    portable: bool,
    fast: bool,
    lto: bool,
    gui: bool,
    links: &[String],
    gpu: GpuTarget,
) -> Result<(), BuildError> {
    let seq = TMP_C_COUNTER.fetch_add(1, Ordering::Relaxed);
    let ext = match gpu {
        GpuTarget::Cuda => "cu",
        GpuTarget::Metal => "mm",
        _ => "c",
    };
    let tmp_c =
        std::env::temp_dir().join(format!("mora_aot_{}_{}.{}", std::process::id(), seq, ext));
    fs::write(&tmp_c, c_code)
        .map_err(|e| BuildError::Io(format!("gagal menulis file C sementara: {}", e)))?;

    let msvc_obj_dir = if is_msvc && !matches!(gpu, GpuTarget::Cuda | GpuTarget::Metal) {
        let dir =
            std::env::temp_dir().join(format!("mora_aot_obj_{}_{}", std::process::id(), seq));
        let _ = fs::create_dir_all(&dir);
        Some(dir)
    } else {
        None
    };

    let mut cmd = match gpu {
        GpuTarget::Cuda => {
            let mut c = Command::new("nvcc");
            c.arg(if fast { "-O1" } else { "-O3" });
            if shared {
                c.arg("-Xcompiler").arg("-fPIC").arg("-shared");
            }
            c.arg("-o").arg(output_path).arg(&tmp_c);
            for link in links {
                if link.starts_with('-')
                    || link.ends_with(".c")
                    || link.ends_with(".o")
                    || link.ends_with(".a")
                    || link.ends_with(".so")
                {
                    c.arg(link);
                } else {
                    c.arg(format!("-l{}", link));
                }
            }
            c.arg("-lm");
            c
        }
        GpuTarget::Metal => {
            let mut c = Command::new("clang++");
            c.arg("-ObjC++")
                .arg(if fast { "-O1" } else { "-O3" })
                .arg("-framework")
                .arg("Metal")
                .arg("-framework")
                .arg("Foundation");
            if shared {
                c.arg("-shared").arg("-fPIC");
            }
            c.arg("-o").arg(output_path).arg(&tmp_c);
            c.arg("-lm");
            c
        }
        _ => {
            let mut c = Command::new(cc_bin);
            if let Some(dir) = &msvc_obj_dir {
                c.arg(format!("/Fo:{}/", dir.display()));
            }
            configure_c_compiler_args(
                &mut c,
                is_msvc,
                is_windows,
                &tmp_c,
                output_path,
                shared,
                portable,
                fast,
                lto,
                gui,
                links,
                gpu,
            );
            c
        }
    };
    let status = cmd.output();

    let _ = fs::remove_file(&tmp_c);
    if let Some(dir) = msvc_obj_dir {
        let _ = fs::remove_dir_all(dir);
    }

    match status {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() { stdout } else { stderr };
            Err(BuildError::Io(format!(
                "kompilasi {} gagal (exit {:?}): {}",
                if matches!(gpu, GpuTarget::Cuda) {
                    "CUDA"
                } else if matches!(gpu, GpuTarget::Metal) {
                    "Metal"
                } else {
                    "C99"
                },
                out.status.code(),
                detail
            )))
        }
        Err(e) => {
            let hint = match gpu {
                GpuTarget::Cuda => {
                    "gagal menjalankan `nvcc` (gunakan `--emit-c --gpu=cuda` / `--emit-gpu out.cu` atau `--gpu=vulkan`)"
                        .to_string()
                }
                GpuTarget::Metal => {
                    "gagal menjalankan `clang++` Metal SDK (gunakan `--emit-c --gpu=metal` / `--emit-gpu out.metal` di macOS, atau `--gpu=vulkan`)"
                        .to_string()
                }
                _ if is_windows => format!(
                    "gagal menjalankan compiler C `{}` (pasang Visual Studio / MSVC Build Tools `cl`, `clang`, atau `gcc`, atau set `MORA_CC`)",
                    cc_bin
                ),
                _ => format!("gagal menjalankan compiler C (`{}`; dapat diubah lewat `MORA_CC`)", cc_bin),
            };
            Err(BuildError::Io(format!("{}: {}", hint, e)))
        }
    }
}

pub(super) fn invoke_c_compiler(
    c_code: &str,
    output_path: &Path,
    shared: bool,
    portable: bool,
    links: &[String],
    gpu: GpuTarget,
) -> Result<(), BuildError> {
    let is_windows = cfg!(target_os = "windows");
    let env_cc = std::env::var("MORA_CC").ok();
    let (cc_bin, is_msvc) = select_c_compiler(env_cc.as_deref(), is_windows);
    invoke_c_compiler_with(
        &cc_bin,
        is_msvc,
        is_windows,
        c_code,
        output_path,
        shared,
        portable,
        false,
        false,
        false,
        links,
        gpu,
    )
}

fn compile_staticlib(
    cc_bin: &str,
    is_msvc: bool,
    is_windows: bool,
    c_code: &str,
    output_path: &Path,
) -> Result<(), BuildError> {
    let seq = TMP_C_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_c = std::env::temp_dir().join(format!("mora_staticlib_{}_{}.c", pid, seq));
    let obj_ext = if is_msvc { "obj" } else { "o" };
    let tmp_obj = std::env::temp_dir().join(format!("mora_staticlib_{}_{}.{}", pid, seq, obj_ext));
    std::fs::write(&tmp_c, c_code)
        .map_err(|e| BuildError::Io(format!("gagal menulis C99 sementara: {}", e)))?;

    let mut cc_cmd = std::process::Command::new(cc_bin);
    if is_msvc {
        cc_cmd
            .arg("/nologo")
            .arg("/O2")
            .arg("/c")
            .arg(&tmp_c)
            .arg(format!("/Fo:{}", tmp_obj.display()));
    } else {
        cc_cmd.arg("-O2").arg("-std=c99").arg("-c");
        if !is_windows {
            cc_cmd.arg("-fPIC");
        }
        cc_cmd.arg(&tmp_c).arg("-o").arg(&tmp_obj);
    }
    let cc_out = cc_cmd.output().map_err(|e| {
        let _ = std::fs::remove_file(&tmp_c);
        BuildError::Io(format!("gagal menjalankan compiler C '{}': {}", cc_bin, e))
    })?;
    let _ = std::fs::remove_file(&tmp_c);
    if !cc_out.status.success() {
        let _ = std::fs::remove_file(&tmp_obj);
        return Err(BuildError::Io(format!(
            "kompilasi objek staticlib gagal: {}",
            String::from_utf8_lossy(&cc_out.stderr)
        )));
    }

    let _ = std::fs::remove_file(output_path);
    let mut ar_cmd = if is_msvc {
        let mut c = std::process::Command::new("lib");
        c.arg("/NOLOGO")
            .arg(format!("/OUT:{}", output_path.display()))
            .arg(&tmp_obj);
        c
    } else {
        let mut c = std::process::Command::new("ar");
        c.arg("rcs").arg(output_path).arg(&tmp_obj);
        c
    };
    let ar_out = ar_cmd.output().map_err(|e| {
        let _ = std::fs::remove_file(&tmp_obj);
        BuildError::Io(format!("gagal menjalankan archiver staticlib: {}", e))
    })?;
    let _ = std::fs::remove_file(&tmp_obj);
    if !ar_out.status.success() {
        return Err(BuildError::Io(format!(
            "pengarsipan staticlib gagal: {}",
            String::from_utf8_lossy(&ar_out.stderr)
        )));
    }
    Ok(())
}

