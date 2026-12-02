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

    let mut cmd = match gpu {
        GpuTarget::Cuda => {
            let mut c = Command::new("nvcc");
            c.arg("-O3");
            if shared {
                c.arg("-Xcompiler").arg("-fPIC").arg("-shared");
            }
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
            c
        }
        _ => {
            let mut c = Command::new("cc");
            c.arg("-std=c99").arg("-O3").arg("-pthread");
            if !portable {
                c.arg("-march=native");
            }
            if shared {
                c.arg("-shared").arg("-fPIC");
            }
            c
        }
    };
    cmd.arg("-o").arg(output_path).arg(&tmp_c);
    for link in links {
        if link.starts_with('-')
            || link.ends_with(".c")
            || link.ends_with(".o")
            || link.ends_with(".a")
            || link.ends_with(".so")
        {
            cmd.arg(link);
        } else {
            cmd.arg(format!("-l{}", link));
        }
    }
    cmd.arg("-lm");
    #[cfg(not(target_os = "windows"))]
    if matches!(gpu, GpuTarget::Auto | GpuTarget::Vulkan) {
        cmd.arg("-ldl");
    }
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
                }
                GpuTarget::Metal => {
                    "gagal menjalankan `clang++` Metal SDK (gunakan `--emit-c --gpu=metal` / `--emit-gpu out.metal` di macOS, atau `--gpu=vulkan`)"
                }
                _ => "gagal menjalankan compiler C (`cc`)",
            };
            Err(BuildError::Io(format!("{}: {}", hint, e)))
        }
    }
}

