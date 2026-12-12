// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Target-scoped native compiler selection (P0 default-switch mechanism).
//!
//! `MORA_NATIVE_COMPILER` selects the compiler for `mora build --native`:
//! unset/empty/`rust` keeps the Rust C99 backend, `morac` delegates to a
//! self-hosted compiler binary (`MORAC`, a sibling `morac`, or `morac` on
//! `PATH`). Release packages opt a target into the morac default by shipping
//! a `mora-native-default` marker next to the `mora` binary; the env var
//! always wins, so `MORA_NATIVE_COMPILER=rust` is the immediate rollback.
//! There is no silent fallback: a missing binary or an unsupported flag is an
//! error.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeCompiler {
    Rust,
    Morac,
}

pub const ENV_SELECT: &str = "MORA_NATIVE_COMPILER";
pub const ENV_MORAC: &str = "MORAC";
pub const MARKER_FILE: &str = "mora-native-default";
const MARKER_MORAC: &str = "morac";

pub fn selected_from(value: Option<&str>, marker: Option<&str>) -> Result<NativeCompiler, String> {
    match value.map(str::trim) {
        Some("") | None => match marker.map(str::trim) {
            None | Some("") => Ok(NativeCompiler::Rust),
            Some(MARKER_MORAC) => Ok(NativeCompiler::Morac),
            Some(other) => Err(format!(
                "unknown {MARKER_FILE} value '{other}' (expected 'morac'); set {ENV_SELECT}=rust to bypass"
            )),
        },
        Some("rust") => Ok(NativeCompiler::Rust),
        Some("morac") => Ok(NativeCompiler::Morac),
        Some(other) => Err(format!(
            "unknown {ENV_SELECT} value '{other}' (expected 'rust' or 'morac')"
        )),
    }
}

fn executable_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

fn read_marker(dir: Option<&Path>) -> Option<String> {
    let dir = dir?;
    std::fs::read_to_string(dir.join(MARKER_FILE)).ok()
}

pub fn selected() -> Result<NativeCompiler, String> {
    let env_value = std::env::var(ENV_SELECT).ok();
    let dir = executable_dir();
    let marker = read_marker(dir.as_deref());
    selected_from(env_value.as_deref(), marker.as_deref())
}

/// Resolve `MORAC`, then a sibling `morac` next to the running binary, then
/// the bare name for `PATH` lookup.
pub fn morac_program_with(env_value: Option<OsString>, exe_dir: Option<&Path>) -> OsString {
    if let Some(value) = env_value {
        return value;
    }
    if let Some(dir) = exe_dir {
        let sibling = dir.join("morac");
        if sibling.is_file() {
            return sibling.into_os_string();
        }
    }
    OsString::from("morac")
}

pub fn morac_program() -> OsString {
    morac_program_with(std::env::var_os(ENV_MORAC), executable_dir().as_deref())
}

pub struct MoracBuild<'a> {
    pub file: &'a Path,
    pub output: &'a Path,
    pub emit_c: bool,
    pub shared: bool,
    pub target: &'a Option<String>,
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
    if let Some(target) = spec.target {
        cmd.arg("--target").arg(target);
    }
    if spec.staticlib {
        cmd.arg("--staticlib");
    }
    for link in spec.links {
        cmd.arg("--link").arg(link);
    }
    let status = cmd.status().map_err(|err| {
        format!(
            "MORA_NATIVE_COMPILER=morac but the morac binary could not run ({}): {err}; set {ENV_MORAC}, ship a sibling morac, or set {ENV_SELECT}=rust",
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
        assert_eq!(selected_from(None, None), Ok(NativeCompiler::Rust));
        assert_eq!(selected_from(Some(""), None), Ok(NativeCompiler::Rust));
        assert_eq!(selected_from(Some(" rust "), None), Ok(NativeCompiler::Rust));
    }

    #[test]
    fn morac_is_explicit_and_unknown_values_fail() {
        assert_eq!(selected_from(Some("morac"), None), Ok(NativeCompiler::Morac));
        let err = selected_from(Some("clang"), None).unwrap_err();
        assert!(err.contains("expected 'rust' or 'morac'"), "{err}");
    }

    #[test]
    fn marker_sets_the_release_default_and_env_overrides_it() {
        assert_eq!(selected_from(None, Some("morac\n")), Ok(NativeCompiler::Morac));
        assert_eq!(
            selected_from(Some("rust"), Some("morac\n")),
            Ok(NativeCompiler::Rust)
        );
        let err = selected_from(None, Some("clang")).unwrap_err();
        assert!(err.contains("mora-native-default"), "{err}");
    }

    #[test]
    fn sibling_morac_wins_over_path_and_env_wins_over_sibling() {
        let dir = std::env::temp_dir().join(format!("mora-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sibling = dir.join("morac");
        std::fs::write(&sibling, b"fake").unwrap();
        assert_eq!(
            morac_program_with(None, Some(&dir)),
            sibling.clone().into_os_string()
        );
        assert_eq!(
            morac_program_with(Some(OsString::from("/custom/morac")), Some(&dir)),
            OsString::from("/custom/morac")
        );
        assert_eq!(morac_program_with(None, Some(Path::new("/nonexistent"))), OsString::from("morac"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
