// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;

use crate::arena_planner::plan_arenas;
use crate::bundler::BuildError;
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::gpu::{emit_gpu_kernels, plan_gpu_offload, GpuTarget};
use crate::ir::lower_program;

use super::{
    emit_c99_runtime_unit, emit_c99_split_user, emit_c99_with_options, emit_c_header,
    NativeBuildOptions, C99_RUNTIME_PREAMBLE, C99_RUNTIME_PREAMBLE_DECL, TMP_C_COUNTER,
};

pub fn compile_native(
    source_path: &Path,
    output_path: &Path,
    opts: &NativeBuildOptions,
) -> Result<(), BuildError> {
    let filename = source_path.to_string_lossy().into_owned();
    let (src_file, checked) = crate::check_file(source_path).map_err(BuildError::Diagnostics)?;

    if !opts.shared && !checked.functions.contains_key("main") {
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
                "tambahkan `fn main() { ... }` atau gunakan flag `--shared` untuk library C"
                    .to_string(),
            ),
        }]));
    }

    let mut ir = lower_program(&src_file, &checked).map_err(BuildError::Diagnostics)?;
    if opts.gpu.is_enabled() {
        let _gpu_stats = plan_gpu_offload(&mut ir, opts.gpu);
    }
    let _stats = plan_arenas(&mut ir);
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
        let c_code = emit_c99_with_options(&ir, opts.shared, opts.gpu);
        fs::write(output_path, c_code).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis C99 ke '{}': {}",
                output_path.display(),
                e
            ))
        })?;
        return Ok(());
    }

    let needs_sqlite = super::sys_types::program_uses_db(&ir);
    let mut effective_links = opts.links.clone();
    if needs_sqlite
        && !effective_links.iter().any(|l| {
            let low = l.to_ascii_lowercase();
            low == "-lsqlite3" || low == "sqlite3" || low.ends_with("sqlite3.lib")
        })
    {
        effective_links.push("-lsqlite3".to_string());
    }

    let is_windows = cfg!(target_os = "windows");
    let env_cc = std::env::var("MORA_CC").ok();
    let (cc_bin, is_msvc) = select_c_compiler(env_cc.as_deref(), is_windows);

    if !opts.gpu.is_enabled() && !is_msvc {
        let rt_obj = ensure_cached_runtime_obj(&cc_bin, is_windows, opts.shared, opts.portable)?;
        let c_code = emit_c99_split_user(&ir, opts.shared, opts.gpu);
        let mut links_with_rt = Vec::with_capacity(1 + effective_links.len());
        links_with_rt.push(rt_obj.to_string_lossy().into_owned());
        links_with_rt.extend(effective_links.iter().cloned());
        return invoke_c_compiler_with(
            &cc_bin,
            is_msvc,
            is_windows,
            &c_code,
            output_path,
            opts.shared,
            opts.portable,
            opts.fast,
            &links_with_rt,
            opts.gpu,
        );
    }

    let c_code = emit_c99_with_options(&ir, opts.shared, opts.gpu);

    invoke_c_compiler_with(
        &cc_bin,
        is_msvc,
        is_windows,
        &c_code,
        output_path,
        opts.shared,
        opts.portable,
        opts.fast,
        &effective_links,
        opts.gpu,
    )
}

fn is_msvc_binary(bin: &str) -> bool {
    let fname = bin
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(bin)
        .to_ascii_lowercase();
    matches!(fname.as_str(), "cl" | "cl.exe")
}

fn command_exists_in_path(bin: &str) -> bool {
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
    links: &[String],
    gpu: GpuTarget,
) {
    if is_msvc {
        cmd.arg("/nologo")
            .arg(if fast { "/O1" } else { "/O2" })
            .arg("/std:c11");
        if shared {
            cmd.arg("/LD");
        }
        cmd.arg(format!("/Fe:{}", output_path.display()));
        cmd.arg(tmp_c);
        for link in links {
            if link.starts_with('/')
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
        return;
    }

    cmd.arg("-std=c99").arg(if fast { "-O1" } else { "-O3" });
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
    }
    cmd.arg("-o").arg(output_path).arg(tmp_c);
    for link in links {
        if link.starts_with('-')
            || link.ends_with(".c")
            || link.ends_with(".o")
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
    format!("{:016x}", hash)
}

fn resolve_runtime_cache_dir() -> std::path::PathBuf {
    let mut candidates = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            candidates.push(Path::new(trimmed).join("mora").join("native-rt"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            candidates.push(Path::new(trimmed).join(".cache").join("mora").join("native-rt"));
        }
    }
    candidates.push(std::env::temp_dir().join("mora-native-rt-cache"));

    for dir in &candidates {
        if fs::create_dir_all(dir).is_ok() {
            let probe = dir.join(format!(".probe_{}", std::process::id()));
            if fs::write(&probe, b"").is_ok() {
                let _ = fs::remove_file(&probe);
                return dir.clone();
            }
        }
    }
    std::env::temp_dir()
}

fn ensure_cached_runtime_obj(
    cc_bin: &str,
    is_windows: bool,
    shared: bool,
    portable: bool,
) -> Result<std::path::PathBuf, BuildError> {
    let key = fnv1a_64_runtime_key(cc_bin, shared, portable);
    let cache_dir = resolve_runtime_cache_dir();
    let obj_path = cache_dir.join(format!("mora_rt_{}.o", key));
    if obj_path.is_file() {
        return Ok(obj_path);
    }

    let seq = TMP_C_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_rt = cache_dir.join(format!("mora_rt_src_{}_{}.c", std::process::id(), seq));
    let tmp_obj = cache_dir.join(format!("mora_rt_tmp_{}_{}.o", std::process::id(), seq));
    fs::write(&tmp_rt, emit_c99_runtime_unit())
        .map_err(|e| BuildError::Io(format!("gagal menulis runtime C sementara: {}", e)))?;

    let mut cmd = Command::new(cc_bin);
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
    let output = cmd.output();
    let _ = fs::remove_file(&tmp_rt);

    match output {
        Ok(out) if out.status.success() => {
            if let Err(err) = fs::rename(&tmp_obj, &obj_path) {
                let _ = fs::remove_file(&tmp_obj);
                if !obj_path.is_file() {
                    return Err(BuildError::Io(format!(
                        "gagal menyimpan cache object runtime '{}': {}",
                        obj_path.display(),
                        err
                    )));
                }
            }
            Ok(obj_path)
        }
        Ok(out) => {
            let _ = fs::remove_file(&tmp_obj);
            Err(BuildError::Io(format!(
                "kompilasi cache runtime C99 gagal (exit {:?}): {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr)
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
            configure_c_compiler_args(
                &mut c,
                is_msvc,
                is_windows,
                &tmp_c,
                output_path,
                shared,
                portable,
                fast,
                links,
                gpu,
            );
            c
        }
    };
    let status = cmd.output();

    let _ = fs::remove_file(&tmp_c);

    match status {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(BuildError::Io(format!(
            "kompilasi {} gagal (exit {:?}): {}",
            if matches!(gpu, GpuTarget::Cuda) {
                "CUDA"
            } else if matches!(gpu, GpuTarget::Metal) {
                "Metal"
            } else {
                "C99"
            },
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        ))),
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
        links,
        gpu,
    )
}

