// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use crate::diagnostic::Diagnostic;
use crate::lexer::lex;
use crate::parser::parse;
use crate::span::SourceFile;

#[derive(Debug, Clone, PartialEq, Eq)]
enum FmtKind {
    Word(String),
    Number(String),
    StrLit(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    At,
    Eq,
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
    Bang,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Shl,
    Shr,
    Arrow,
    FatArrow,
    ColonColon,
    DotDot,
    Dot,
    Comma,
    Colon,
    Question,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semicolon,
    Newline,
    LineComment(String),
    BlockComment(String),
}

impl FmtKind {
    fn text(&self) -> &str {
        match self {
            FmtKind::Word(s) | FmtKind::Number(s) | FmtKind::StrLit(s) => s.as_str(),
            FmtKind::Plus => "+",
            FmtKind::Minus => "-",
            FmtKind::Star => "*",
            FmtKind::Slash => "/",
            FmtKind::Percent => "%",
            FmtKind::At => "@",
            FmtKind::Eq => "=",
            FmtKind::EqEq => "==",
            FmtKind::BangEq => "!=",
            FmtKind::Lt => "<",
            FmtKind::LtEq => "<=",
            FmtKind::Gt => ">",
            FmtKind::GtEq => ">=",
            FmtKind::AndAnd => "&&",
            FmtKind::OrOr => "||",
            FmtKind::Bang => "!",
            FmtKind::Amp => "&",
            FmtKind::Pipe => "|",
            FmtKind::Caret => "^",
            FmtKind::Tilde => "~",
            FmtKind::Shl => "<<",
            FmtKind::Shr => ">>",
            FmtKind::Arrow => "->",
            FmtKind::FatArrow => "=>",
            FmtKind::ColonColon => "::",
            FmtKind::DotDot => "..",
            FmtKind::Dot => ".",
            FmtKind::Comma => ",",
            FmtKind::Colon => ":",
            FmtKind::Question => "?",
            FmtKind::LParen => "(",
            FmtKind::RParen => ")",
            FmtKind::LBrace => "{",
            FmtKind::RBrace => "}",
            FmtKind::LBracket => "[",
            FmtKind::RBracket => "]",
            FmtKind::Semicolon => ";",
            FmtKind::Newline => "\n",
            FmtKind::LineComment(s) | FmtKind::BlockComment(s) => s.as_str(),
        }
    }

    fn is_comment(&self) -> bool {
        matches!(self, FmtKind::LineComment(_) | FmtKind::BlockComment(_))
    }

    fn is_binary_op(&self) -> bool {
        matches!(
            self,
            FmtKind::Plus
                | FmtKind::Minus
                | FmtKind::Star
                | FmtKind::Slash
                | FmtKind::Percent
                | FmtKind::At
                | FmtKind::Eq
                | FmtKind::EqEq
                | FmtKind::BangEq
                | FmtKind::Lt
                | FmtKind::LtEq
                | FmtKind::Gt
                | FmtKind::GtEq
                | FmtKind::AndAnd
                | FmtKind::OrOr
                | FmtKind::Amp
                | FmtKind::Pipe
                | FmtKind::Caret
                | FmtKind::Shl
                | FmtKind::Shr
                | FmtKind::Arrow
                | FmtKind::FatArrow
        )
    }

    fn is_unary_prefix_ctx(&self) -> bool {
        matches!(
            self,
            FmtKind::Eq
                | FmtKind::LParen
                | FmtKind::LBracket
                | FmtKind::LBrace
                | FmtKind::Comma
                | FmtKind::Colon
                | FmtKind::DotDot
                | FmtKind::Plus
                | FmtKind::Minus
                | FmtKind::Star
                | FmtKind::Slash
                | FmtKind::Percent
                | FmtKind::At
                | FmtKind::EqEq
                | FmtKind::BangEq
                | FmtKind::Lt
                | FmtKind::LtEq
                | FmtKind::Gt
                | FmtKind::GtEq
                | FmtKind::AndAnd
                | FmtKind::OrOr
                | FmtKind::Bang
                | FmtKind::Amp
                | FmtKind::Pipe
                | FmtKind::Caret
                | FmtKind::Tilde
                | FmtKind::Shl
                | FmtKind::Shr
                | FmtKind::Arrow
                | FmtKind::FatArrow
        ) || matches!(
            self,
            FmtKind::Word(w) if matches!(w.as_str(), "return" | "if" | "while" | "in" | "match" | "defer")
        )
    }
}

fn scan_fmt_items(content: &str) -> Vec<FmtKind> {
    let bytes = content.as_bytes();
    let mut items = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        let b = bytes[pos];
        match b {
            b' ' | b'\t' | b'\r' => {
                pos += 1;
            }
            b'\n' => {
                pos += 1;
                items.push(FmtKind::Newline);
            }
            b'/' if bytes.get(pos + 1) == Some(&b'/') => {
                let start = pos;
                pos += 2;
                while pos < bytes.len() && bytes[pos] != b'\n' {
                    pos += 1;
                }
                let text = content[start..pos].trim_end().to_string();
                items.push(FmtKind::LineComment(text));
            }
            b'/' if bytes.get(pos + 1) == Some(&b'*') => {
                let start = pos;
                pos += 2;
                let mut depth = 1usize;
                while pos < bytes.len() && depth > 0 {
                    if bytes[pos] == b'/' && bytes.get(pos + 1) == Some(&b'*') {
                        pos += 2;
                        depth += 1;
                    } else if bytes[pos] == b'*' && bytes.get(pos + 1) == Some(&b'/') {
                        pos += 2;
                        depth -= 1;
                    } else {
                        pos += 1;
                    }
                }
                items.push(FmtKind::BlockComment(content[start..pos].to_string()));
            }
            b'"' => {
                let start = pos;
                pos += 1;
                while pos < bytes.len() {
                    if bytes[pos] == b'\\' {
                        pos += 2;
                    } else if bytes[pos] == b'"' {
                        pos += 1;
                        break;
                    } else {
                        pos += 1;
                    }
                }
                items.push(FmtKind::StrLit(content[start..pos].to_string()));
            }
            b'0'..=b'9' => {
                let start = pos;
                if bytes[pos] == b'0'
                    && matches!(bytes.get(pos + 1), Some(b'x' | b'X' | b'o' | b'O'))
                {
                    let is_hex = matches!(bytes[pos + 1], b'x' | b'X');
                    pos += 2;
                    while pos < bytes.len()
                        && (bytes[pos] == b'_'
                            || if is_hex {
                                bytes[pos].is_ascii_hexdigit()
                            } else {
                                matches!(bytes[pos], b'0'..=b'7')
                            })
                    {
                        pos += 1;
                    }
                    items.push(FmtKind::Number(content[start..pos].to_string()));
                } else {
                    while pos < bytes.len()
                        && (bytes[pos].is_ascii_digit() || bytes[pos] == b'_')
                    {
                        pos += 1;
                    }
                    if bytes.get(pos) == Some(&b'.')
                        && bytes.get(pos + 1).is_some_and(|d| d.is_ascii_digit())
                    {
                        pos += 1;
                        while pos < bytes.len()
                            && (bytes[pos].is_ascii_digit() || bytes[pos] == b'_')
                        {
                            pos += 1;
                        }
                    }
                    if matches!(bytes.get(pos), Some(b'e' | b'E')) {
                        let valid = match bytes.get(pos + 1) {
                            Some(b'0'..=b'9') => true,
                            Some(b'+' | b'-') => {
                                bytes.get(pos + 2).is_some_and(|d| d.is_ascii_digit())
                            }
                            _ => false,
                        };
                        if valid {
                            pos += 1;
                            if matches!(bytes.get(pos), Some(b'+' | b'-')) {
                                pos += 1;
                            }
                            while pos < bytes.len()
                                && (bytes[pos].is_ascii_digit() || bytes[pos] == b'_')
                            {
                                pos += 1;
                            }
                        }
                    }
                    items.push(FmtKind::Number(content[start..pos].to_string()));
                }
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = pos;
                while pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_')
                {
                    pos += 1;
                }
                items.push(FmtKind::Word(content[start..pos].to_string()));
            }
            b'+' => {
                pos += 1;
                items.push(FmtKind::Plus);
            }
            b'-' => {
                if bytes.get(pos + 1) == Some(&b'>') {
                    pos += 2;
                    items.push(FmtKind::Arrow);
                } else {
                    pos += 1;
                    items.push(FmtKind::Minus);
                }
            }
            b'*' => {
                pos += 1;
                items.push(FmtKind::Star);
            }
            b'/' => {
                pos += 1;
                items.push(FmtKind::Slash);
            }
            b'%' => {
                pos += 1;
                items.push(FmtKind::Percent);
            }
            b'@' => {
                pos += 1;
                items.push(FmtKind::At);
            }
            b'=' => {
                if bytes.get(pos + 1) == Some(&b'=') {
                    pos += 2;
                    items.push(FmtKind::EqEq);
                } else if bytes.get(pos + 1) == Some(&b'>') {
                    pos += 2;
                    items.push(FmtKind::FatArrow);
                } else {
                    pos += 1;
                    items.push(FmtKind::Eq);
                }
            }
            b'!' => {
                if bytes.get(pos + 1) == Some(&b'=') {
                    pos += 2;
                    items.push(FmtKind::BangEq);
                } else {
                    pos += 1;
                    items.push(FmtKind::Bang);
                }
            }
            b'<' => {
                if bytes.get(pos + 1) == Some(&b'=') {
                    pos += 2;
                    items.push(FmtKind::LtEq);
                } else if bytes.get(pos + 1) == Some(&b'<') {
                    pos += 2;
                    items.push(FmtKind::Shl);
                } else {
                    pos += 1;
                    items.push(FmtKind::Lt);
                }
            }
            b'>' => {
                if bytes.get(pos + 1) == Some(&b'=') {
                    pos += 2;
                    items.push(FmtKind::GtEq);
                } else if bytes.get(pos + 1) == Some(&b'>') {
                    pos += 2;
                    items.push(FmtKind::Shr);
                } else {
                    pos += 1;
                    items.push(FmtKind::Gt);
                }
            }
            b'&' => {
                if bytes.get(pos + 1) == Some(&b'&') {
                    pos += 2;
                    items.push(FmtKind::AndAnd);
                } else {
                    pos += 1;
                    items.push(FmtKind::Amp);
                }
            }
            b'|' => {
                if bytes.get(pos + 1) == Some(&b'|') {
                    pos += 2;
                    items.push(FmtKind::OrOr);
                } else {
                    pos += 1;
                    items.push(FmtKind::Pipe);
                }
            }
            b'^' => {
                pos += 1;
                items.push(FmtKind::Caret);
            }
            b'~' => {
                pos += 1;
                items.push(FmtKind::Tilde);
            }
            b'.' => {
                if bytes.get(pos + 1) == Some(&b'.') {
                    pos += 2;
                    items.push(FmtKind::DotDot);
                } else {
                    pos += 1;
                    items.push(FmtKind::Dot);
                }
            }
            b',' => {
                pos += 1;
                items.push(FmtKind::Comma);
            }
            b':' => {
                if bytes.get(pos + 1) == Some(&b':') {
                    pos += 2;
                    items.push(FmtKind::ColonColon);
                } else {
                    pos += 1;
                    items.push(FmtKind::Colon);
                }
            }
            b'?' => {
                pos += 1;
                items.push(FmtKind::Question);
            }
            b'(' => {
                pos += 1;
                items.push(FmtKind::LParen);
            }
            b')' => {
                pos += 1;
                items.push(FmtKind::RParen);
            }
            b'{' => {
                pos += 1;
                items.push(FmtKind::LBrace);
            }
            b'}' => {
                pos += 1;
                items.push(FmtKind::RBrace);
            }
            b'[' => {
                pos += 1;
                items.push(FmtKind::LBracket);
            }
            b']' => {
                pos += 1;
                items.push(FmtKind::RBracket);
            }
            b';' => {
                pos += 1;
                items.push(FmtKind::Semicolon);
            }
            _ => {
                let ch_len = content[pos..].chars().next().map(char::len_utf8).unwrap_or(1);
                pos += ch_len;
            }
        }
    }
    items
}

pub fn format_source(filename: &str, content: &str) -> Result<String, Vec<Diagnostic>> {
    let src = SourceFile::new(filename, content);
    let tokens = lex(&src)?;
    let _program = parse(&src, &tokens)?;

    let items = scan_fmt_items(content);
    let mut formatter = Formatter::new(&items);
    let formatted = formatter.format();

    // Verify formatted output still parses cleanly
    let formatted_src = SourceFile::new(filename, &formatted);
    let formatted_tokens = lex(&formatted_src)?;
    let _ = parse(&formatted_src, &formatted_tokens)?;

    Ok(formatted)
}

struct Formatter<'a> {
    items: &'a [FmtKind],
    out: String,
    brace_depth: usize,
    paren_depth: usize,
    line_buf: Vec<(FmtKind, bool)>, // (item, is_unary)
    inline_brace_depth: usize,
    pending_blank: bool,
    need_top_level_sep: bool,
    at_start_of_file: bool,
    just_flushed_structural: bool,
}

impl<'a> Formatter<'a> {
    fn new(items: &'a [FmtKind]) -> Self {
        Self {
            items,
            out: String::new(),
            brace_depth: 0,
            paren_depth: 0,
            line_buf: Vec::new(),
            inline_brace_depth: 0,
            pending_blank: false,
            need_top_level_sep: false,
            at_start_of_file: true,
            just_flushed_structural: false,
        }
    }

    fn next_non_nl(&self, from: usize) -> Option<&FmtKind> {
        let mut idx = from;
        while let Some(it) = self.items.get(idx) {
            if matches!(it, FmtKind::Newline | FmtKind::Semicolon) {
                idx += 1;
            } else {
                return Some(it);
            }
        }
        None
    }

    fn is_single_line_brace_lit(&self, open_idx: usize) -> bool {
        let prev = self
            .line_buf
            .iter()
            .rev()
            .find(|(k, _)| !k.is_comment())
            .map(|(k, _)| k);
        let line_has_decl_kw = self
            .line_buf
            .iter()
            .any(|(k, _)| matches!(k, FmtKind::Word(w) if matches!(w.as_str(), "schema" | "enum" | "impl")));
        if line_has_decl_kw {
            return false;
        }
        let is_struct_head = matches!(
            prev,
            Some(FmtKind::Word(w)) if !matches!(w.as_str(), "else" | "try" | "catch" | "return" | "defer")
        );
        let is_map_expr_head = matches!(
            prev,
            Some(
                FmtKind::Eq
                    | FmtKind::LParen
                    | FmtKind::LBracket
                    | FmtKind::Comma
                    | FmtKind::Colon
            )
        ) || matches!(prev, Some(FmtKind::Word(w)) if w == "return");
        if !is_struct_head && !is_map_expr_head {
            return false;
        }

        // Check inside `{ ... }` up to matching `}`: no Newline/Semicolon, and either empty `{}` or key/field followed by `:`
        let mut j = open_idx + 1;
        let first_inner = self.items.get(j);
        let second_inner = self.items.get(j + 1);
        let looks_like_lit = if matches!(first_inner, Some(FmtKind::RBrace)) {
            true
        } else if is_struct_head {
            matches!(
                (first_inner, second_inner),
                (Some(FmtKind::Word(_)), Some(FmtKind::Colon))
            )
        } else {
            // Map literal expression before first `:` at brace depth 1
            let mut k = j;
            let mut inner_paren = 0usize;
            let mut inner_bracket = 0usize;
            let mut saw_colon = false;
            while let Some(it) = self.items.get(k) {
                match it {
                    FmtKind::Newline | FmtKind::Semicolon | FmtKind::LBrace => break,
                    FmtKind::RBrace if inner_paren == 0 && inner_bracket == 0 => break,
                    FmtKind::LParen => inner_paren += 1,
                    FmtKind::RParen => inner_paren = inner_paren.saturating_sub(1),
                    FmtKind::LBracket => inner_bracket += 1,
                    FmtKind::RBracket => inner_bracket = inner_bracket.saturating_sub(1),
                    FmtKind::Colon if inner_paren == 0 && inner_bracket == 0 => {
                        saw_colon = true;
                        break;
                    }
                    _ => {}
                }
                k += 1;
            }
            saw_colon
        };
        if !looks_like_lit {
            return false;
        }

        let mut depth = 1usize;
        while j < self.items.len() {
            match &self.items[j] {
                FmtKind::Newline | FmtKind::Semicolon => return false,
                FmtKind::LBrace => depth += 1,
                FmtKind::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return true;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        false
    }

    fn flush_line(&mut self) {
        if self.line_buf.is_empty() {
            return;
        }

        if self.brace_depth == 0 && self.need_top_level_sep && !self.at_start_of_file {
            self.out.push('\n');
            self.need_top_level_sep = false;
            self.pending_blank = false;
        } else if self.pending_blank && !self.at_start_of_file {
            self.out.push('\n');
            self.pending_blank = false;
        } else {
            self.pending_blank = false;
        }

        // Compute leading dedent for closing '}' / ')' / ']' at start of line
        let mut leading_close_braces = 0usize;
        let mut leading_close_parens = 0usize;
        for (k, _) in &self.line_buf {
            match k {
                FmtKind::RBrace => leading_close_braces += 1,
                FmtKind::RParen | FmtKind::RBracket => leading_close_parens += 1,
                _ => break,
            }
        }
        let eff_brace = self.brace_depth.saturating_sub(leading_close_braces);
        let eff_paren = self.paren_depth.saturating_sub(leading_close_parens);
        let indent = eff_brace + eff_paren;
        for _ in 0..indent {
            self.out.push_str("    ");
        }

        for idx in 0..self.line_buf.len() {
            let (ref curr, curr_unary) = self.line_buf[idx];
            if idx > 0 {
                let (ref prev, prev_unary) = self.line_buf[idx - 1];
                let prev_is_member =
                    idx >= 2 && matches!(self.line_buf[idx - 2].0, FmtKind::Dot);
                if Self::needs_space(prev, prev_unary, prev_is_member, curr, curr_unary) {
                    self.out.push(' ');
                }
            }
            self.out.push_str(curr.text());
        }
        self.out.push('\n');
        self.at_start_of_file = false;

        // Update persistent brace/paren depth after rendering this line
        let mut closed_top = false;
        for (k, _) in self.line_buf.drain(..) {
            match k {
                FmtKind::LBrace => self.brace_depth += 1,
                FmtKind::RBrace => {
                    self.brace_depth = self.brace_depth.saturating_sub(1);
                    if self.brace_depth == 0 {
                        closed_top = true;
                    }
                }
                FmtKind::LParen | FmtKind::LBracket => self.paren_depth += 1,
                FmtKind::RParen | FmtKind::RBracket => {
                    self.paren_depth = self.paren_depth.saturating_sub(1);
                }
                _ => {}
            }
        }
        if closed_top {
            self.need_top_level_sep = true;
        }
    }

    fn needs_space(
        prev: &FmtKind,
        prev_unary: bool,
        prev_is_member: bool,
        curr: &FmtKind,
        curr_unary: bool,
    ) -> bool {
        if curr.is_comment() {
            return true;
        }
        if prev.is_comment() {
            return true;
        }
        if prev_unary {
            return false;
        }

        // Tight punctuation after prev
        if matches!(
            prev,
            FmtKind::LParen
                | FmtKind::LBracket
                | FmtKind::Dot
                | FmtKind::DotDot
                | FmtKind::ColonColon
        ) {
            return false;
        }
        if matches!(prev, FmtKind::Question) && matches!(curr, FmtKind::Word(_)) {
            return false;
        }

        // Tight punctuation before curr
        if matches!(
            curr,
            FmtKind::Comma
                | FmtKind::Colon
                | FmtKind::RParen
                | FmtKind::RBracket
                | FmtKind::Dot
                | FmtKind::DotDot
                | FmtKind::ColonColon
        ) {
            return false;
        }
        if matches!(curr, FmtKind::Question)
            && matches!(
                prev,
                FmtKind::Word(_)
                    | FmtKind::RParen
                    | FmtKind::RBracket
                    | FmtKind::RBrace
                    | FmtKind::Question
            )
        {
            return false;
        }

        // Inside single-line `{ a: 1 }`
        if matches!(prev, FmtKind::LBrace) {
            return !matches!(curr, FmtKind::RBrace);
        }
        if matches!(curr, FmtKind::RBrace) {
            return !matches!(prev, FmtKind::LBrace);
        }

        if matches!(curr, FmtKind::LBrace) {
            return true;
        }

        if matches!(curr, FmtKind::LParen) {
            return match prev {
                FmtKind::Word(w) => {
                    !prev_is_member
                        && matches!(
                            w.as_str(),
                            "if" | "while" | "for" | "return" | "catch" | "spawn" | "in" | "match" | "defer"
                        )
                }
                FmtKind::RParen | FmtKind::RBracket | FmtKind::Question => false,
                _ => true,
            };
        }

        if matches!(curr, FmtKind::LBracket) {
            return match prev {
                FmtKind::Word(w) => {
                    matches!(w.as_str(), "return" | "in" | "if" | "while")
                }
                FmtKind::RParen | FmtKind::RBracket | FmtKind::Question => false,
                _ => true,
            };
        }

        if matches!(prev, FmtKind::Comma | FmtKind::Colon) {
            return true;
        }

        if curr_unary {
            return true;
        }

        if prev.is_binary_op() || curr.is_binary_op() {
            return true;
        }

        if matches!(prev, FmtKind::RParen | FmtKind::RBracket) {
            return true;
        }

        true
    }

    fn push_token_to_line(&mut self, kind: FmtKind) {
        let is_unary = matches!(kind, FmtKind::Minus | FmtKind::Bang | FmtKind::Tilde)
            && self
                .line_buf
                .iter()
                .rev()
                .find(|(k, _)| !k.is_comment())
                .is_none_or(|(prev, _)| prev.is_unary_prefix_ctx());
        self.line_buf.push((kind, is_unary));
    }

    fn format(&mut self) -> String {
        let mut i = 0usize;
        while i < self.items.len() {
            let item = self.items[i].clone();
            match item {
                FmtKind::Newline => {
                    if self.just_flushed_structural {
                        self.just_flushed_structural = false;
                    } else if self.line_buf.is_empty() {
                        if self.brace_depth > 0 && !self.need_top_level_sep {
                            self.pending_blank = true;
                        }
                    } else {
                        self.flush_line();
                    }
                    i += 1;
                }
                FmtKind::Semicolon => {
                    if !self.line_buf.is_empty() {
                        // Consume trailing comment on the same line before breaking
                        if let Some(next) = self.items.get(i + 1) {
                            if next.is_comment() {
                                self.push_token_to_line(next.clone());
                                i += 1;
                            }
                        }
                        self.flush_line();
                        self.just_flushed_structural = true;
                    }
                    i += 1;
                }
                FmtKind::LBrace => {
                    self.just_flushed_structural = false;
                    if self.inline_brace_depth > 0 || self.is_single_line_brace_lit(i) {
                        self.inline_brace_depth += 1;
                        self.push_token_to_line(FmtKind::LBrace);
                        i += 1;
                        continue;
                    }
                    // Empty block `{}` stays `{}` if next non-nl token is `}` and no comment/newline between
                    if self.items.get(i + 1) == Some(&FmtKind::RBrace) {
                        self.push_token_to_line(FmtKind::LBrace);
                        self.push_token_to_line(FmtKind::RBrace);
                        i += 2;
                        continue;
                    }
                    self.push_token_to_line(FmtKind::LBrace);
                    // Preserve same-line trailing comment after `{`
                    if let Some(next) = self.items.get(i + 1) {
                        if next.is_comment() {
                            self.push_token_to_line(next.clone());
                            i += 1;
                        }
                    }
                    self.flush_line();
                    self.just_flushed_structural = true;
                    i += 1;
                }
                FmtKind::RBrace => {
                    self.just_flushed_structural = false;
                    if self.inline_brace_depth > 0 {
                        self.inline_brace_depth -= 1;
                        self.push_token_to_line(FmtKind::RBrace);
                        i += 1;
                        continue;
                    }
                    if !self.line_buf.is_empty() {
                        self.flush_line();
                    }
                    self.pending_blank = false;
                    self.push_token_to_line(FmtKind::RBrace);
                    let keep_same_line_else = matches!(
                        self.next_non_nl(i + 1),
                        Some(FmtKind::Word(w)) if w == "else" || w == "catch"
                    );
                    if keep_same_line_else {
                        // Skip newlines between `}` and `else`/`catch`
                        let mut j = i + 1;
                        while matches!(self.items.get(j), Some(FmtKind::Newline)) {
                            j += 1;
                        }
                        i = j;
                        continue;
                    }
                    // Preserve same-line trailing comment after `}`
                    if let Some(next) = self.items.get(i + 1) {
                        if next.is_comment() {
                            self.push_token_to_line(next.clone());
                            i += 1;
                        }
                    }
                    self.flush_line();
                    self.just_flushed_structural = true;
                    i += 1;
                }
                other => {
                    self.just_flushed_structural = false;
                    self.push_token_to_line(other);
                    i += 1;
                }
            }
        }

        if !self.line_buf.is_empty() {
            self.flush_line();
        }
        while self.out.ends_with("\n\n") {
            self.out.pop();
        }
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        std::mem::take(&mut self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_messy_code_preserves_comments_and_is_idempotent() {
        let messy = r#"// top comment
schema   Answer{text:str,confidence:f32}
fn   calc(x:f32[Batch,4],w:f32[4,2])->f32[Batch,2]{
let neg=-1;
let ok=!false;
var i=0; // loop counter
while i<3{
i=i+1;
}
/* block comment */
for k in 0..5{
print(k);
}
try{let t:f32[?N,2]=json.parse("[[1.0,2.0]]",f32[?N,2]);}
catch e{
print(e.kind);
}
return x@w;
}
"#;
        let expected = r#"// top comment
schema Answer {
    text: str, confidence: f32
}

fn calc(x: f32[Batch, 4], w: f32[4, 2]) -> f32[Batch, 2] {
    let neg = -1
    let ok = !false
    var i = 0 // loop counter
    while i < 3 {
        i = i + 1
    }
    /* block comment */
    for k in 0..5 {
        print(k)
    }
    try {
        let t: f32[?N, 2] = json.parse("[[1.0,2.0]]", f32[?N, 2])
    } catch e {
        print(e.kind)
    }
    return x @ w
}
"#;
        let formatted = format_source("messy.mr", messy).expect("format ok");
        assert_eq!(formatted, expected);
        // Idempotent
        let second = format_source("messy.mr", &formatted).expect("re-format ok");
        assert_eq!(second, formatted);
    }

    #[test]
    fn format_preserves_inline_struct_literals_and_rejects_syntax_errors() {
        let code = r#"
schema Ping { ok: bool }
fn handle(req: Request) -> Response {
return http.json(200,Ping{ok:true})
}
"#;
        let formatted = format_source("srv.mr", code).expect("format ok");
        assert!(formatted.contains("http.json(200, Ping { ok: true })"));
        assert!(format_source("bad.mr", "fn { broken").is_err());
    }

    #[test]
    fn format_preserves_test_blocks() {
        let code = "test \"alpha\"{\nlet x=1+2;\nassert_eq(x,3)\n}\ntest \"beta\"{\nassert(true,\"ok\")\n}\n";
        let expected = "test \"alpha\" {\n    let x = 1 + 2\n    assert_eq(x, 3)\n}\n\ntest \"beta\" {\n    assert(true, \"ok\")\n}\n";
        let formatted = format_source("tests.mr", code).expect("format ok");
        assert_eq!(formatted, expected);
        assert_eq!(format_source("tests.mr", &formatted).unwrap(), expected);
    }

    #[test]
    fn format_preserves_inline_map_literals() {
        let code = "fn f() -> i64 {\nlet empty: map[str, i64]={}\nlet counts={\"a\":1,\"b\":2}\nreturn counts[\"a\"]\n}\n";
        let formatted = format_source("map.mr", code).expect("format ok");
        assert!(formatted.contains("let empty: map[str, i64] = {}"));
        assert!(formatted.contains("let counts = { \"a\": 1, \"b\": 2 }"));
        assert_eq!(format_source("map.mr", &formatted).unwrap(), formatted);
    }

    #[test]
    fn format_preserves_dim_arithmetic() {
        let code = "fn f(x: f32[Batch,D*4],y: f32[Batch,(H*Dh)/H])->f32[Batch,D*4]{\nreturn x\n}\n";
        let formatted = format_source("dim.mr", code).expect("format ok");
        assert!(formatted.contains("f32[Batch, D * 4]"));
        assert!(formatted.contains("f32[Batch, (H * Dh) / H]"));
        assert_eq!(format_source("dim.mr", &formatted).unwrap(), formatted);
    }

    #[test]
    fn format_preserves_enum_option_result_and_match() {
        let code = "enum Reply{\nText(str)\nPair(str,i64)\nEmpty\n}\nfn f(r:Result[Option[Reply],str],n:i64)->str{\nmatch n{\n-1=>{return \"neg\"}\n_=>{}\n}\nreturn match r{\nOk(o)=>match o{\nSome(rep)=>match rep{\nReply::Text(s)=>s\nReply::Pair(k,v)=>k+str(v)\nReply::Empty=>\"empty\"\n}\nNone=>\"none\"\n}\nErr(e)=>\"err:\"+e\n}\n}\n";
        let formatted = format_source("enum.mr", code).expect("format ok");
        assert!(formatted.contains("enum Reply {"));
        assert!(formatted.contains("Result[Option[Reply], str]"));
        assert!(formatted.contains("Reply::Pair(k, v) => k + str(v)"));
        assert!(formatted.contains("-1 => {"));
        assert_eq!(format_source("enum.mr", &formatted).unwrap(), formatted);
    }

    #[test]
    fn format_preserves_try_op_and_runtime_dims() {
        let code = "fn calc(a:Result[i64,str],b:Result[i64,str],xs:Result[list[i64],str])->Result[i64,str]{\nlet v:f32[?N,?D]=zeros(2,3)\nlet s=a?+b?+xs?[0]\nreturn Ok(s)\n}\n";
        let formatted = format_source("try_op.mr", code).expect("format ok");
        assert!(formatted.contains("f32[?N, ?D]"));
        assert!(formatted.contains("let s = a? + b? + xs?[0]"));
        assert_eq!(format_source("try_op.mr", &formatted).unwrap(), formatted);
    }

    #[test]
    fn format_preserves_proc_spawn_without_space() {
        let code = "fn main() {\nlet p:ChildProc=proc.spawn(\"sh\",[\"-c\",\"cat\"])\nlet x=p.pid()\n}\n";
        let formatted = format_source("proc_spawn.mr", code).expect("format ok");
        assert!(formatted.contains("let p: ChildProc = proc.spawn(\"sh\", [\"-c\", \"cat\"])"));
        assert_eq!(format_source("proc_spawn.mr", &formatted).unwrap(), formatted);
    }

    #[test]
    fn format_preserves_chan_and_select() {
        let code = "fn main(){\nlet c:chan[i64]=chan(2)\nlet d:chan[str]=chan.new(str,4)\nlet out=select{\nlet v=c.recv()=>v.unwrap_or(0)\nd.recv()=>s{\nprint(s)\n}\ntimeout(10)=>0\ndefault=>-1\n}\n}\n";
        let formatted = format_source("chan_select.mr", code).expect("format ok");
        assert!(formatted.contains("let c: chan[i64] = chan(2)"));
        assert!(formatted.contains("let d: chan[str] = chan.new(str, 4)"));
        assert!(formatted.contains("select {"));
        assert_eq!(format_source("chan_select.mr", &formatted).unwrap(), formatted);
    }

    #[test]
    fn format_preserves_os_chmod_signals_and_unix_sockets() {
        let code = "fn main(){\nlet m=0o600\nlet x=0xFF\nos.chmod(\"/tmp/a\",m)\nlet pid=os.pid()\nlet sigs=os.signal_chan([\"SIGTERM\"])\nlet srv:UnixListener=unix.listen(\"/tmp/s.sock\",0o600)\nlet cli:UnixStream=unix.connect(srv.path())\nselect{\nsrv.accept()=>c{\nprint(pid+x)\n}\ncli.read_line()=>l{\nprint(l)\n}\nsigs.recv()=>_ {}\ndefault=>{}\n}\n}\n";
        let formatted = format_source("unix_daemon.mr", code).expect("format ok");
        assert!(formatted.contains("let m = 0o600"));
        assert!(formatted.contains("let x = 0xFF"));
        assert!(formatted.contains("let srv: UnixListener = unix.listen(\"/tmp/s.sock\", 0o600)"));
        assert!(formatted.contains("let cli: UnixStream = unix.connect(srv.path())"));
        assert_eq!(
            format_source("unix_daemon.mr", &formatted).unwrap(),
            formatted
        );
    }

    #[test]
    fn format_preserves_impl_blocks_and_var_self() {
        let code = "schema Point{x:i64}\nimpl Point{\nfn origin()->Self{return Self{x:0}}\nfn bump(var self,d:i64){self.x=self.x+d}\n}\n";
        let formatted = format_source("impl_fmt.mr", code).expect("format ok");
        assert!(formatted.contains("impl Point {"));
        assert!(formatted.contains("fn bump(var self, d: i64) {"));
        assert!(formatted.contains("Self { x: 0 }"));
        assert_eq!(format_source("impl_fmt.mr", &formatted).unwrap(), formatted);
    }

    #[test]
    fn format_preserves_bitwise_bytes_and_defer() {
        let code = "fn f(b:Bytes)->i64{\nvar x=~0\ndefer print(b.len())\ndefer{\nlet y=(x&255)|(1^3)<<2>>1\nprint(y)\n}\nreturn b[0]\n}\n";
        let formatted = format_source("p4a_fmt.mr", code).expect("format ok");
        assert!(formatted.contains("fn f(b: Bytes) -> i64 {"));
        assert!(formatted.contains("var x = ~0"));
        assert!(formatted.contains("defer print(b.len())"));
        assert!(formatted.contains("defer {"));
        assert!(formatted.contains("(x & 255) | (1 ^ 3) << 2 >> 1"));
        assert_eq!(format_source("p4a_fmt.mr", &formatted).unwrap(), formatted);
    }
}
