// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Target-scoped native compiler selection (P0 default-switch mechanism).
//!
//! `MORA_NATIVE_COMPILER` selects the compiler for `mora build --native`:
//! unset/empty/`rust` keeps the Rust C99 backend, `morac` delegates to a
//! self-hosted compiler binary (`MORAC`, or `morac` on `PATH`). There is no
//! silent fallback: a missing binary or an unsupported flag is an error.

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeCompiler {
    Rust,
    Morac,
}

pub const ENV_SELECT: &str = "MORA_NATIVE_COMPILER";
pub const ENV_MORAC: &str = "MORAC";

pub fn selected_from(value: Option<&str>) -> Result<NativeCompiler, String> {
    match value.map(str::trim) {
        None | Some("") | Some("rust") => Ok(NativeCompiler::Rust),
        Some("morac") => Ok(NativeCompiler::Morac),
        Some(other) => Err(format!(
            "unknown {ENV_SELECT} value '{other}' (expected 'rust' or 'morac')"
        )),
    }
}

pub fn selected() -> Result<NativeCompiler, String> {
    selected_from(std::env::var(ENV_SELECT).ok().as_deref())
}

pub fn morac_program() -> OsString {
    std::env::var_os(ENV_MORAC).unwrap_or_else(|| OsString::from("morac"))
}

pub struct MoracBuild<'a> {
    pub file: &'a Path,
    pub output: &'a Path,
    pub emit_c: bool,
    pub shared: bool,
    pub staticlib: bool,
    pub links: &'a [String],
}

pub fn run_morac(spec: &MoracBuild<'_>) -> Result<(), String> {
    let program = morac_program();
    let action = if spec.emit_c { "emit-c" } else { "build" };
    let mut cmd = Command::new(&program);
    cmd.arg(action).arg(spec.file).arg("-o").arg(spec.output);
    if spec.shared {
        cmd.arg("--shared");
    }
    if spec.staticlib {
        cmd.arg("--staticlib");
    }
    for link in spec.links {
        cmd.arg("--link").arg(link);
    }
    let status = cmd.status().map_err(|err| {
        format!(
            "{ENV_SELECT}=morac but the morac binary could not run ({}): {err}; set {ENV_MORAC} or put morac on PATH",
            program.to_string_lossy()
        )
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("morac {action} failed with {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_empty_and_rust_select_the_rust_backend() {
        assert_eq!(selected_from(None), Ok(NativeCompiler::Rust));
        assert_eq!(selected_from(Some("")), Ok(NativeCompiler::Rust));
        assert_eq!(selected_from(Some(" rust ")), Ok(NativeCompiler::Rust));
    }

    #[test]
    fn morac_is_explicit_and_unknown_values_fail() {
        assert_eq!(selected_from(Some("morac")), Ok(NativeCompiler::Morac));
        let err = selected_from(Some("clang")).unwrap_err();
        assert!(err.contains("expected 'rust' or 'morac'"), "{err}");
    }
}
