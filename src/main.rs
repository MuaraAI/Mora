// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::process::ExitCode;

/// The parser and checker recurse on nesting depth, and a Windows main thread has only 1 MB.
/// The stack is reserved, not committed, so it costs nothing until a program is deeply nested.
const CLI_STACK_BYTES: usize = 256 * 1024 * 1024;

fn main() -> ExitCode {
    let worker = std::thread::Builder::new()
        .name("mora-cli".to_string())
        .stack_size(CLI_STACK_BYTES)
        .spawn(mora::cli::execute_cli);
    match worker {
        Ok(handle) => handle.join().unwrap_or(ExitCode::from(101)),
        // The OS refused the big stack (for example a tight virtual memory limit): run on the main thread as before.
        Err(_) => mora::cli::execute_cli(),
    }
}
