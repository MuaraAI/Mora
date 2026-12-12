// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! `MORA_NATIVE_COMPILER` dispatch tests (P0 default-switch mechanism).
#![cfg(unix)]

mod common;

#[allow(unused_imports)]
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn harness(dir: &TempDirGuard) -> (PathBuf, PathBuf, PathBuf) {
    let src = dir.file("probe.mr");
    fs::write(&src, "fn main() {\n    print(\"ok\")\n}\n").unwrap();
    let args = dir.file("morac-args.txt");
    let fake = dir.file("fake-morac");
    fs::write(
        &fake,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$FAKE_MORAC_ARGS\"\nout=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"-o\" ] && [ $# -gt 1 ]; then out=\"$2\"; fi\n  shift\ndone\n[ -n \"$out\" ] && printf 'fake-binary' > \"$out\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    (src, args, fake)
}

fn build(dir: &TempDirGuard, src: &Path, env: &[(&str, &str)]) -> std::process::Output {
    let out = dir.file("out.bin");
    let mut cmd = Command::new(mora_bin());
    cmd.args(["build", "--native"])
        .arg(src)
        .args(["-o"])
        .arg(&out);
    for (key, value) in env {
        cmd.env(key, value);
    }
    cmd.output().unwrap()
}

#[test]
fn morac_selection_delegates_with_flags() {
    let dir = TempDirGuard::new("native_switch_delegate");
    let (src, args, fake) = harness(&dir);
    let out = build(
        &dir,
        &src,
        &[
            ("MORA_NATIVE_COMPILER", "morac"),
            ("MORAC", fake.to_str().unwrap()),
            ("FAKE_MORAC_ARGS", args.to_str().unwrap()),
        ],
    );
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let recorded = fs::read_to_string(&args).unwrap();
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(lines[0], "build");
    assert_eq!(lines[1], src.to_str().unwrap());
    assert!(lines.windows(2).any(|w| w == ["-o", dir.file("out.bin").to_str().unwrap()]));
}

#[test]
fn morac_selection_forwards_links() {
    let dir = TempDirGuard::new("native_switch_links");
    let (src, args, fake) = harness(&dir);
    let out = dir.file("linked.bin");
    let result = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&src)
        .args(["-o"])
        .arg(&out)
        .args(["--link", "libfoo.a"])
        .env("MORA_NATIVE_COMPILER", "morac")
        .env("MORAC", &fake)
        .env("FAKE_MORAC_ARGS", &args)
        .output()
        .unwrap();
    assert!(result.status.success(), "stderr: {}", String::from_utf8_lossy(&result.stderr));
    let recorded = fs::read_to_string(&args).unwrap();
    assert!(recorded.lines().any(|line| line == "libfoo.a"), "{recorded}");
}

#[test]
fn morac_selection_never_falls_back_silently() {
    let dir = TempDirGuard::new("native_switch_missing");
    let (src, _args, _fake) = harness(&dir);
    let out = build(
        &dir,
        &src,
        &[
            ("MORA_NATIVE_COMPILER", "morac"),
            ("MORAC", "/nonexistent/morac-binary"),
        ],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("could not run"), "{stderr}");
    assert!(stderr.contains("MORAC"), "{stderr}");
}

#[test]
fn morac_selection_rejects_unsupported_flags() {
    let dir = TempDirGuard::new("native_switch_flags");
    let (src, _args, fake) = harness(&dir);
    let out = dir.file("x64.out");
    let result = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&src)
        .args(["-o"])
        .arg(&out)
        .arg("--x64")
        .env("MORA_NATIVE_COMPILER", "morac")
        .env("MORAC", &fake)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("does not support --x64"), "{stderr}");
}

#[test]
fn unknown_selection_fails_loudly() {
    let dir = TempDirGuard::new("native_switch_unknown");
    let (src, _args, _fake) = harness(&dir);
    let out = build(&dir, &src, &[("MORA_NATIVE_COMPILER", "clang")]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("expected 'rust' or 'morac'"), "{stderr}");
}
