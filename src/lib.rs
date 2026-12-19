// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

#[cfg(feature = "cli")]
pub mod arena_planner;
pub mod aes_gcm;
pub mod archive;
pub mod ast;
pub mod autograd;
pub mod bundler;
pub mod calibrate;
pub mod checker;
#[cfg(feature = "cli")]
pub mod cli;
#[cfg(feature = "cli")]
pub mod codegen_native;
#[cfg(feature = "cli")]
pub mod codegen_x64;
pub mod native_switch;
pub mod db;
pub mod diagnostic;
pub mod fast_hash;
pub mod fast_lexer;
#[cfg(feature = "cli")]
pub mod fmt;
pub mod fs_ops;
pub mod gguf;
#[cfg(feature = "cli")]
pub mod gpu;
pub mod hybrid;
pub mod interpreter;
#[cfg(feature = "cli")]
pub mod ir;
pub mod kdf;
pub mod lexer;
#[cfg(feature = "cli")]
pub mod lsp;
pub mod manifest;
pub mod mcp;
pub mod module_loader;
pub mod monomorph;
pub mod keccak;
pub mod net_recon;
pub mod net_tls;
pub mod p256;
pub mod x25519;
pub mod parser;
pub mod pty;
pub mod py_bridge;
pub mod regex_engine;
pub mod runtime;
#[cfg(feature = "cli")]
pub mod store;
pub mod span;
pub mod sys_ai;
pub mod tensor;
pub mod term;
pub mod token;
pub mod ws;
pub mod types;
pub mod value;
#[cfg(feature = "cli")]
pub mod vm;
pub mod yaml;

use std::path::Path;

use crate::checker::{check, check_fast, CheckedProgram};
use crate::diagnostic::Diagnostic;
use crate::lexer::lex;
use crate::module_loader::load_source_from_path;
use crate::parser::parse;
use crate::span::SourceFile;

pub fn check_loaded(source: &SourceFile) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let tokens = lex(source)?;
    let program = parse(source, &tokens)?;
    check(source, program)
}

pub fn check_loaded_fast(source: &SourceFile) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let tokens = lex(source)?;
    let program = parse(source, &tokens)?;
    check_fast(source, program)
}

pub fn check_source(filename: &str, content: &str) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let source = SourceFile::new(filename, content);
    check_loaded(&source)
}

pub fn check_file(path: &Path) -> Result<(SourceFile, CheckedProgram), Vec<Diagnostic>> {
    let source = load_source_from_path(path)?;
    let checked = check_loaded(&source)?;
    Ok((source, checked))
}

pub fn check_file_pure(path: &Path) -> Result<(SourceFile, CheckedProgram), Vec<Diagnostic>> {
    let (source, _) = crate::module_loader::load_source_pure_with_files(path)?;
    let checked = check_loaded_fast(&source)?;
    Ok((source, checked))
}
