// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::process::ExitCode;

use mora::bundler::read_embedded_bundle;
use mora::diagnostic::{codes, Diagnostic, Severity};
use mora::interpreter::run_program;
use mora::runtime::{load_dotenv_for_target, RuntimeConfig};
use mora::span::SourceFile;

fn parse_rt_args() -> Result<(bool, bool), String> {
    let mut trace = false;
    let mut json = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--trace" if !trace => trace = true,
            "--json" if !json => json = true,
            other => {
                return Err(format!(
                    "argumen runtime tidak dikenal '{}'; hanya --trace dan --json yang didukung",
                    other
                ));
            }
        }
    }
    Ok((trace, json))
}

fn emit_diags(diags: &[Diagnostic], json: bool) {
    for d in diags {
        if json {
            eprintln!("{}", d.render_json());
        } else {
            eprint!("{}", d.render_human());
        }
    }
}

fn main() -> ExitCode {
    let (filename, source) = match read_embedded_bundle() {
        Ok(Some(v)) => v,
        Ok(None) => {
            eprintln!(
                "mora-rt: runtime stub untuk binary hasil `mora build` (tidak berisi bundle tersemat)"
            );
            return ExitCode::from(1);
        }
        Err(msg) => {
            let d = Diagnostic {
                code: codes::E0401_RUNTIME.to_string(),
                severity: Severity::Error,
                kind: "runtime".to_string(),
                message: msg,
                file: "<bundle>".to_string(),
                line: 0,
                col: 0,
                end_col: 0,
                snippet: String::new(),
                help: None,
            };
            emit_diags(&[d], false);
            return ExitCode::from(1);
        }
    };

    let (trace, json) = match parse_rt_args() {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("mora-rt error: {}", msg);
            return ExitCode::from(1);
        }
    };

    load_dotenv_for_target(None);
    let src_file = SourceFile::new(&filename, &source);
    let checked = match mora::check_loaded(&src_file) {
        Ok(c) => c,
        Err(diags) => {
            emit_diags(&diags, json);
            return ExitCode::from(1);
        }
    };
    if let Err(err) = run_program(&checked, RuntimeConfig { trace }) {
        emit_diags(&[err.to_diagnostic(Some(&src_file))], json);
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
