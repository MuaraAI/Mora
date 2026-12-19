// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::process::ExitCode;

fn main() -> ExitCode {
    mora::runtime::run_on_big_stack(mora::cli::execute_cli)
}
