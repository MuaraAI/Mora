// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

fn main() {
    println!("cargo:rerun-if-env-changed=DEP_SQLITE3_INCLUDE");
    if let Ok(inc) = std::env::var("DEP_SQLITE3_INCLUDE") {
        println!("cargo:rustc-env=MORA_SQLITE_INCLUDE_DIR={}", inc);
    }
}
