// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

#[cfg(not(feature = "pure_std"))]
use serde::Serialize;

use crate::span::{SourceFile, Span};

pub mod codes {
    // Lexer
    pub const E0101_UNEXPECTED_CHAR: &str = "E0101";
    pub const E0102_UNTERMINATED_STRING: &str = "E0102";
    pub const E0103_INVALID_NUMBER: &str = "E0103";
    pub const E0104_UNTERMINATED_COMMENT: &str = "E0104";

    // Parser & Module Loader
    pub const E0201_SYNTAX_ERROR: &str = "E0201";
    pub const E0202_EXPECTED_ELEMENT: &str = "E0202";
    pub const E0203_INVALID_ASSIGN_TARGET: &str = "E0203";
    pub const E0204_MODULE_ERROR: &str = "E0204";

    // Type & Shape Checker
    pub const E0301_MATMUL_SHAPE: &str = "E0301";
    pub const E0302_BROADCAST_SHAPE: &str = "E0302";
    pub const E0303_SYMBOLIC_DIM_CONFLICT: &str = "E0303";
    pub const E0304_UNANNOTATED_BOUNDARY: &str = "E0304";
    pub const E0305_UNBOUND_DIM: &str = "E0305";
    pub const E0306_TYPE_MISMATCH: &str = "E0306";
    pub const E0307_UNDEFINED_SYMBOL: &str = "E0307";
    pub const E0308_IMMUTABILITY: &str = "E0308";
    pub const E0309_DUPLICATE_DECL: &str = "E0309";
    pub const E0310_CONTROL_FLOW: &str = "E0310";
    pub const E0311_INVALID_CALL: &str = "E0311";

    // Runtime
    pub const E0401_RUNTIME: &str = "E0401";
    pub const E0402_SHAPE_RUNTIME: &str = "E0402";
    pub const E0403_JSON: &str = "E0403";
    pub const E0404_HTTP: &str = "E0404";
    pub const E0405_LLM: &str = "E0405";
    pub const E0406_PYTHON: &str = "E0406";
    pub const E0407_AUTOGRAD: &str = "E0407";
    pub const E0408_ASSERTION: &str = "E0408";
    pub const E0409_DB: &str = "E0409";
    pub const E0410_MCP: &str = "E0410";

    // Native AOT Backend
    pub const E0501_NATIVE_UNSUPPORTED: &str = "E0501";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(feature = "pure_std"), derive(Serialize))]
#[cfg_attr(not(feature = "pure_std"), serde(rename_all = "lowercase"))]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(feature = "pure_std"), derive(Serialize))]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub kind: String,
    pub message: String,
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub end_col: usize,
    pub snippet: String,
    pub help: Option<String>,
}

impl Diagnostic {
    pub fn from_source(
        code: impl Into<String>,
        kind: impl Into<String>,
        message: impl Into<String>,
        source: &SourceFile,
        span: Span,
        help: Option<String>,
    ) -> Self {
        let snippet = source.line_text(span.line).unwrap_or("").to_string();
        let end_col = source.end_col_for_span(span);
        let (file_name, local_line) = source.locate_line(span.line);
        Self {
            code: code.into(),
            severity: Severity::Error,
            kind: kind.into(),
            message: message.into(),
            file: file_name.to_string(),
            line: local_line,
            col: span.col,
            end_col,
            snippet,
            help,
        }
    }

    pub fn render_human(&self) -> String {
        let mut out = String::new();
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        out.push_str(&format!("{}[{}]: {}\n", sev, self.code, self.message));
        out.push_str(&format!("  --> {}:{}:{}\n", self.file, self.line, self.col));
        if !self.snippet.is_empty() && self.line > 0 {
            let line_str = self.line.to_string();
            let pad = " ".repeat(line_str.len());
            out.push_str(&format!("{} |\n", pad));
            out.push_str(&format!("{} | {}\n", line_str, self.snippet));
            let caret_offset = self.col.saturating_sub(1);
            let caret_len = self.end_col.saturating_sub(self.col).max(1);
            let spaces = " ".repeat(caret_offset);
            let carets = "^".repeat(caret_len);
            out.push_str(&format!("{} | {}{}\n", pad, spaces, carets));
        }
        if let Some(help) = &self.help {
            out.push_str(&format!("  help: {}\n", help));
        }
        out
    }

    #[cfg(not(feature = "pure_std"))]
    pub fn render_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            format!(
                "{{\"code\":\"{}\",\"severity\":\"error\",\"kind\":\"{}\",\"message\":\"serialization failed\"}}",
                self.code, self.kind
            )
        })
    }

    #[cfg(feature = "pure_std")]
    pub fn render_json(&self) -> String {
        fn esc(s: &str) -> String {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        }
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let help = match &self.help {
            Some(h) => esc(h),
            None => "null".to_string(),
        };
        format!(
            "{{\"code\":{},\"severity\":\"{}\",\"kind\":{},\"message\":{},\"file\":{},\"line\":{},\"col\":{},\"end_col\":{},\"snippet\":{},\"help\":{}}}",
            esc(&self.code),
            sev,
            esc(&self.kind),
            esc(&self.message),
            esc(&self.file),
            self.line,
            self.col,
            self.end_col,
            esc(&self.snippet),
            help
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeError {
    pub kind: String,
    pub code: &'static str,
    pub message: String,
    pub span: Option<Box<Span>>,
    pub help: Option<Box<str>>,
    pub exit_code: Option<i32>,
}

impl RuntimeError {
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        let kind_s = kind.into();
        let code = match kind_s.as_str() {
            "shape" => codes::E0402_SHAPE_RUNTIME,
            "json" => codes::E0403_JSON,
            "http" => codes::E0404_HTTP,
            "llm" => codes::E0405_LLM,
            "python" => codes::E0406_PYTHON,
            "autograd" => codes::E0407_AUTOGRAD,
            "assertion" => codes::E0408_ASSERTION,
            "db" => codes::E0409_DB,
            "mcp" => codes::E0410_MCP,
            "native" => codes::E0501_NATIVE_UNSUPPORTED,
            _ => codes::E0401_RUNTIME,
        };
        Self {
            kind: kind_s,
            code,
            message: message.into(),
            span: None,
            help: None,
            exit_code: None,
        }
    }

    pub fn exit(code: i32) -> Self {
        Self {
            kind: "exit".to_string(),
            code: codes::E0401_RUNTIME,
            message: format!("process exited with status {}", code),
            span: None,
            help: None,
            exit_code: Some(code),
        }
    }

    pub fn with_span(mut self, span: Span) -> Self {
        if self.span.is_none() {
            self.span = Some(Box::new(span));
        }
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into().into_boxed_str());
        self
    }

    pub fn to_diagnostic(&self, source: Option<&SourceFile>) -> Diagnostic {
        let help = self.help.as_deref().map(str::to_string);
        match (source, self.span.as_deref().copied()) {
            (Some(src), Some(sp)) => Diagnostic::from_source(
                self.code,
                self.kind.clone(),
                self.message.clone(),
                src,
                sp,
                help,
            ),
            (Some(src), None) => Diagnostic {
                code: self.code.to_string(),
                severity: Severity::Error,
                kind: self.kind.clone(),
                message: self.message.clone(),
                file: src.name.clone(),
                line: 0,
                col: 0,
                end_col: 0,
                snippet: String::new(),
                help,
            },
            (None, Some(sp)) => Diagnostic {
                code: self.code.to_string(),
                severity: Severity::Error,
                kind: self.kind.clone(),
                message: self.message.clone(),
                file: "<runtime>".to_string(),
                line: sp.line,
                col: sp.col,
                end_col: sp.col + 1,
                snippet: String::new(),
                help,
            },
            (None, None) => Diagnostic {
                code: self.code.to_string(),
                severity: Severity::Error,
                kind: self.kind.clone(),
                message: self.message.clone(),
                file: "<runtime>".to_string(),
                line: 0,
                col: 0,
                end_col: 0,
                snippet: String::new(),
                help,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_human_and_json_formats() {
        let src = SourceFile::new(
            "test.mr",
            "fn main() {\n    let hidden = x @ w + b\n}\n",
        );
        let span = Span::new(29, 34, 2, 18);
        let diag = Diagnostic::from_source(
            codes::E0301_MATMUL_SHAPE,
            "shape",
            "matmul dimension mismatch: [4, 512] @ [256, 128]",
            &src,
            span,
            Some("pastikan inner dimension kiri (512) sama dengan baris kanan (256)".to_string()),
        );
        let human = diag.render_human();
        assert!(human.contains("error[E0301]"));
        assert!(human.contains("--> test.mr:2:18"));
        assert!(human.contains("^^^^^"));
        assert!(human.contains("help:"));

        let json_str = diag.render_json();
        #[cfg(not(feature = "pure_std"))]
        {
            let v: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
            assert_eq!(v["code"], "E0301");
            assert_eq!(v["line"], 2);
            assert_eq!(v["col"], 18);
            assert_eq!(v["file"], "test.mr");
        }
        #[cfg(feature = "pure_std")]
        {
            assert!(json_str.contains("\"code\":\"E0301\""));
            assert!(json_str.contains("\"line\":2"));
            assert!(json_str.contains("\"col\":18"));
            assert!(json_str.contains("\"file\":\"test.mr\""));
        }
    }
}
