// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

fn main() {
    // Windows gives the main thread 1 MB; the debug interpreter and compiler need a bit more than that.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:16777216");
    }
    println!("cargo:rerun-if-env-changed=DEP_SQLITE3_INCLUDE");
    if let Ok(inc) = std::env::var("DEP_SQLITE3_INCLUDE") {
        println!("cargo:rustc-env=MORA_SQLITE_INCLUDE_DIR={}", inc);
    }
}
