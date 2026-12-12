// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Android NDK target resolution for `mora build --target`.
//!
//! Only the shared-library path is supported: the NDK clang wrapper for the
//! requested triple is used directly, so the caller does not need to build a
//! `MORA_CC` wrapper script.

use std::path::{Path, PathBuf};

/// API level used to pick the NDK clang wrapper.
pub const DEFAULT_API: &str = "34";

const TARGETS: [&str; 2] = ["aarch64-linux-android", "x86_64-linux-android"];

pub struct AndroidToolchain {
    pub clang: String,
}

pub fn is_supported(target: &str) -> bool {
    TARGETS.contains(&target)
}

fn arch(target: &str) -> Option<&'static str> {
    match target {
        "aarch64-linux-android" => Some("aarch64"),
        "x86_64-linux-android" => Some("x86_64"),
        _ => None,
    }
}

fn host_tag() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some("linux-x86_64")
    } else if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
        Some("darwin-arm64")
    } else if cfg!(target_os = "macos") {
        Some("darwin-x86_64")
    } else if cfg!(target_os = "windows") {
        Some("windows-x86_64")
    } else {
        None
    }
}

fn latest_ndk(sdk_ndk: &Path) -> Option<PathBuf> {
    let mut versions: Vec<PathBuf> = std::fs::read_dir(sdk_ndk)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    versions.pop()
}

fn ndk_root() -> Result<PathBuf, String> {
    for key in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT"] {
        if let Ok(value) = std::env::var(key) {
            if !value.trim().is_empty() {
                return Ok(PathBuf::from(value));
            }
        }
    }
    let sdk = std::env::var("ANDROID_SDK_ROOT")
        .or_else(|_| std::env::var("ANDROID_HOME"))
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|home| Path::new(&home).join(".android-sdk"))
        });
    if let Some(sdk) = sdk {
        if let Some(path) = latest_ndk(&sdk.join("ndk")) {
            return Ok(path);
        }
    }
    Err(
        "Android NDK not found; set ANDROID_NDK_HOME (or ANDROID_NDK_ROOT), or install an NDK under $ANDROID_SDK_ROOT/ndk"
            .to_string(),
    )
}

pub fn clang_name(target: &str, api: &str) -> Option<String> {
    arch(target).map(|arch| format!("{arch}-linux-android{api}-clang"))
}

pub fn resolve_target(target: &str) -> Result<AndroidToolchain, String> {
    if !is_supported(target) {
        return Err(format!(
            "unsupported --target '{target}' (supported: {})",
            TARGETS.join(", ")
        ));
    }
    let api = std::env::var("ANDROID_API").unwrap_or_else(|_| DEFAULT_API.to_string());
    if api.is_empty() || !api.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!(
            "ANDROID_API must be a numeric API level, got '{api}'"
        ));
    }
    let host = host_tag().ok_or_else(|| "unsupported Android build host".to_string())?;
    let name = clang_name(target, &api).expect("supported target");
    let clang = ndk_root()?
        .join("toolchains/llvm/prebuilt")
        .join(host)
        .join("bin")
        .join(&name);
    if !clang.is_file() {
        return Err(format!(
            "Android clang not found at '{}'; check ANDROID_NDK_HOME and ANDROID_API (wanted {name})",
            clang.display()
        ));
    }
    Ok(AndroidToolchain {
        clang: clang.to_string_lossy().into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_android_shared_targets_are_supported() {
        assert!(is_supported("aarch64-linux-android"));
        assert!(is_supported("x86_64-linux-android"));
        assert!(!is_supported("armv7-linux-androideabi"));
        assert!(!is_supported("aarch64-apple-ios"));
        assert_eq!(
            clang_name("aarch64-linux-android", "34").as_deref(),
            Some("aarch64-linux-android34-clang")
        );
        assert_eq!(clang_name("riscv64-linux-android", "34"), None);
    }
}
