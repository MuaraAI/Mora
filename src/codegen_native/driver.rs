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

use super::{emit_c99_with_options, emit_c_header, NativeBuildOptions, TMP_C_COUNTER};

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
    let c_code = emit_c99_with_options(&ir, opts.shared, opts.gpu);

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
        fs::write(output_path, c_code).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis C99 ke '{}': {}",
                output_path.display(),
                e
            ))
        })?;
        return Ok(());
    }

    invoke_c_compiler(&c_code, output_path, opts.shared, opts.portable, &opts.links, opts.gpu)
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
    links: &[String],
    gpu: GpuTarget,
) {
    if is_msvc {
        cmd.arg("/nologo").arg("/O2").arg("/std:c11");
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

    cmd.arg("-std=c99").arg("-O3");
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

pub(super) fn invoke_c_compiler(
    c_code: &str,
    output_path: &Path,
    shared: bool,
    portable: bool,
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

    let is_windows = cfg!(target_os = "windows");
    let env_cc = std::env::var("MORA_CC").ok();
    let (cc_bin, is_msvc) = select_c_compiler(env_cc.as_deref(), is_windows);

    let mut cmd = match gpu {
        GpuTarget::Cuda => {
            let mut c = Command::new("nvcc");
            c.arg("-O3");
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
                .arg("-O3")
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
            let mut c = Command::new(&cc_bin);
            configure_c_compiler_args(
                &mut c,
                is_msvc,
                is_windows,
                &tmp_c,
                output_path,
                shared,
                portable,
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

