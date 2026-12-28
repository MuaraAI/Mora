// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};
use crate::token::{Token, TokenKind};

// 64-byte cache-line aligned branchless ASCII classification LUT (Models #17, #48)
const CC_WS: u8 = 1 << 0;
const CC_IDENT_CONT: u8 = 1 << 1;
const CC_DIGIT: u8 = 1 << 2;

#[repr(align(64))]
struct CharClassLut([u8; 256]);

const CHAR_CLASS: CharClassLut = {
    let mut t = [0u8; 256];
    t[b' ' as usize] |= CC_WS;
    t[b'\t' as usize] |= CC_WS;
    t[b'\r' as usize] |= CC_WS;
    t[b'_' as usize] |= CC_IDENT_CONT;
    let mut b = b'0';
    while b <= b'9' {
        t[b as usize] |= CC_IDENT_CONT | CC_DIGIT;
        b += 1;
    }
    let mut b = b'A';
    while b <= b'Z' {
        t[b as usize] |= CC_IDENT_CONT;
        b += 1;
    }
    let mut b = b'a';
    while b <= b'z' {
        t[b as usize] |= CC_IDENT_CONT;
        b += 1;
    }
    CharClassLut(t)
};

pub fn lex(source: &SourceFile) -> Result<Vec<Token>, Vec<Diagnostic>> {
    let mut lexer = Lexer::new(source);
    lexer.lex_all();
    if lexer.errors.is_empty() {
        Ok(lexer.tokens)
    } else {
        Err(lexer.errors)
    }
}

struct Lexer<'a> {
    source: &'a SourceFile,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
    tokens: Vec<Token>,
    errors: Vec<Diagnostic>,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a SourceFile) -> Self {
        let bytes = source.content.as_bytes();
        Self {
            source,
            bytes,
            pos: 0,
            line: 1,
            col: 1,
            tokens: Vec::with_capacity(bytes.len() / 4 + 16),
            errors: Vec::new(),
        }
    }

    #[inline(always)]
    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    #[inline(always)]
    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline(always)]
    fn peek_byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    #[inline(always)]
    fn bump_ascii(&mut self) {
        self.pos += 1;
        self.col += 1;
    }

    #[inline(always)]
    fn bump_ascii_n(&mut self, n: usize) {
        self.pos += n;
        self.col += n;
    }

    #[inline(always)]
    fn peek_char(&self) -> Option<char> {
        let b = *self.bytes.get(self.pos)?;
        if b < 0x80 {
            Some(b as char)
        } else {
            self.source.content[self.pos..].chars().next()
        }
    }

    #[inline(always)]
    fn advance_char(&mut self) -> Option<char> {
        let b = *self.bytes.get(self.pos)?;
        if b < 0x80 {
            self.pos += 1;
            if b == b'\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
            Some(b as char)
        } else {
            let ch = self.source.content[self.pos..].chars().next()?;
            self.pos += ch.len_utf8();
            self.col += 1;
            Some(ch)
        }
    }

    fn error(&mut self, code: &str, span: Span, msg: impl Into<String>, help: Option<&str>) {
        self.errors.push(Diagnostic::from_source(
            code,
            "syntax",
            msg,
            self.source,
            span,
            help.map(ToString::to_string),
        ));
    }

    fn lex_all(&mut self) {
        while !self.is_eof() {
            let start_pos = self.pos;
            let start_line = self.line;
            let start_col = self.col;

            let Some(b) = self.peek_byte() else {
                break;
            };

            match b {
                b' ' | b'\t' | b'\r' => {
                    self.bump_ascii();
                    while self.pos < self.bytes.len()
                        && (CHAR_CLASS.0[self.bytes[self.pos] as usize] & CC_WS) != 0
                    {
                        self.bump_ascii();
                    }
                }
                b'\n' => {
                    self.pos += 1;
                    self.line += 1;
                    self.col = 1;
                    let span = Span::new(start_pos, self.pos, start_line, start_col);
                    self.tokens.push(Token::new(TokenKind::Newline, span));
                }
                b'/' => {
                    if self.peek_byte_at(1) == Some(b'/') {
                        self.bump_ascii_n(2);
                        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                            let c = self.bytes[self.pos];
                            if c < 0x80 {
                                self.bump_ascii();
                            } else {
                                self.advance_char();
                            }
                        }
                    } else if self.peek_byte_at(1) == Some(b'*') {
                        self.bump_ascii_n(2);
                        let mut depth = 1usize;
                        while !self.is_eof() && depth > 0 {
                            if self.peek_byte() == Some(b'/') && self.peek_byte_at(1) == Some(b'*')
                            {
                                self.bump_ascii_n(2);
                                depth += 1;
                            } else if self.peek_byte() == Some(b'*')
                                && self.peek_byte_at(1) == Some(b'/')
                            {
                                self.bump_ascii_n(2);
                                depth -= 1;
                            } else {
                                self.advance_char();
                            }
                        }
                        if depth > 0 {
                            let span = Span::new(start_pos, self.pos, start_line, start_col);
                            self.error(
                                codes::E0104_UNTERMINATED_COMMENT,
                                span,
                                "komentar blok '/*' tidak ditutup",
                                Some("tambahkan '*/' untuk menutup komentar blok"),
                            );
                        }
                    } else {
                        self.bump_ascii();
                        let span = Span::new(start_pos, self.pos, start_line, start_col);
                        self.tokens.push(Token::new(TokenKind::Slash, span));
                    }
                }
                b'"' => {
                    self.lex_string(start_pos, start_line, start_col);
                }
                b'0'..=b'9' => {
                    self.lex_number(start_pos, start_line, start_col);
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    self.lex_ident(start_pos, start_line, start_col);
                }
                b'+' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Plus,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'-' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'>') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::Arrow,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Minus,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'*' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Star,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'%' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Percent,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'@' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::At,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'=' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'=') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::EqEq,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else if self.peek_byte() == Some(b'>') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::FatArrow,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Eq,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'!' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'=') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::BangEq,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Bang,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'<' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'=') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::LtEq,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else if self.peek_byte() == Some(b'<') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::Shl,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Lt,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'>' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'=') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::GtEq,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else if self.peek_byte() == Some(b'>') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::Shr,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Gt,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'&' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'&') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::AndAnd,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Amp,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'|' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'|') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::OrOr,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Pipe,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'^' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Caret,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'~' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Tilde,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'.' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b'.') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::DotDot,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Dot,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b',' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Comma,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b':' => {
                    self.advance_char();
                    if self.peek_byte() == Some(b':') {
                        self.advance_char();
                        self.tokens.push(Token::new(
                            TokenKind::ColonColon,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    } else {
                        self.tokens.push(Token::new(
                            TokenKind::Colon,
                            Span::new(start_pos, self.pos, start_line, start_col),
                        ));
                    }
                }
                b'?' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Question,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'(' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::LParen,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b')' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::RParen,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'{' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::LBrace,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'}' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::RBrace,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b'[' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::LBracket,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b']' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::RBracket,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                b';' => {
                    self.advance_char();
                    self.tokens.push(Token::new(
                        TokenKind::Semicolon,
                        Span::new(start_pos, self.pos, start_line, start_col),
                    ));
                }
                _ => {
                    let ch = self.advance_char().unwrap_or('?');
                    let span = Span::new(start_pos, self.pos, start_line, start_col);
                    self.error(
                        codes::E0101_UNEXPECTED_CHAR,
                        span,
                        format!("karakter tidak dikenal: '{}'", ch),
                        None,
                    );
                }
            }
        }

        let eof_span = Span::new(self.pos, self.pos, self.line, self.col);
        self.tokens.push(Token::new(TokenKind::Eof, eof_span));
    }

    fn lex_string(&mut self, start_pos: usize, start_line: usize, start_col: usize) {
        self.bump_ascii(); // opening '"'
        let content_start = self.pos;

        // Fast path for unescaped ASCII strings (avoids char-by-char push)
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                let s = self.source.content[content_start..self.pos].to_owned();
                self.bump_ascii();
                let span = Span::new(start_pos, self.pos, start_line, start_col);
                self.tokens.push(Token::new(TokenKind::Str(s), span));
                return;
            }
            if b == b'\\' || b == b'\n' || b >= 0x80 {
                break;
            }
            self.bump_ascii();
        }

        let mut buf = self.source.content[content_start..self.pos].to_owned();
        let mut closed = false;

        while let Some(ch) = self.peek_char() {
            if ch == '"' {
                self.bump_ascii();
                closed = true;
                break;
            }
            if ch == '\n' {
                let span = Span::new(start_pos, self.pos, start_line, start_col);
                self.error(
                    codes::E0102_UNTERMINATED_STRING,
                    span,
                    "string literal tidak ditutup sebelum akhir baris",
                    Some("tutup dengan '\"' atau gunakan escape '\\n' untuk baris baru"),
                );
                return;
            }
            if ch == '\\' {
                let esc_pos = self.pos;
                let esc_line = self.line;
                let esc_col = self.col;
                self.bump_ascii();
                match self.advance_char() {
                    Some('"') => buf.push('"'),
                    Some('\\') => buf.push('\\'),
                    Some('n') => buf.push('\n'),
                    Some('t') => buf.push('\t'),
                    Some('r') => buf.push('\r'),
                    Some('0') => buf.push('\0'),
                    Some('x') => {
                        let mut hex_digits = String::with_capacity(2);
                        for _ in 0..2 {
                            match self.peek_char() {
                                Some(c) if c != '"' && c != '\n' => {
                                    hex_digits.push(c);
                                    self.advance_char();
                                }
                                _ => break,
                            }
                        }
                        let span = Span::new(esc_pos, self.pos, esc_line, esc_col);
                        if hex_digits.len() != 2
                            || !hex_digits.bytes().all(|b| b.is_ascii_hexdigit())
                        {
                            self.error(
                                codes::E0102_UNTERMINATED_STRING,
                                span,
                                format!(
                                    "escape hex tidak valid: '\\x{}' (harus 2 digit hex, misalnya \\x1b)",
                                    hex_digits
                                ),
                                Some("escape yang didukung: \\\", \\\\, \\n, \\t, \\r, \\0, \\xNN"),
                            );
                        } else {
                            let val = u8::from_str_radix(&hex_digits, 16).unwrap();
                            if val > 0x7f {
                                self.error(
                                    codes::E0102_UNTERMINATED_STRING,
                                    span,
                                    format!(
                                        "escape hex '\\x{}' di luar rentang ASCII (maksimum \\x7f)",
                                        hex_digits
                                    ),
                                    Some("gunakan \\x00 sampai \\x7f"),
                                );
                            } else {
                                buf.push(val as char);
                            }
                        }
                    }
                    Some(other) => {
                        let span = Span::new(esc_pos, self.pos, esc_line, esc_col);
                        self.error(
                            codes::E0102_UNTERMINATED_STRING,
                            span,
                            format!("escape sequence tidak dikenal: '\\{}'", other),
                            Some("escape yang didukung: \\\", \\\\, \\n, \\t, \\r, \\0, \\xNN"),
                        );
                    }
                    None => {
                        let span = Span::new(start_pos, self.pos, start_line, start_col);
                        self.error(
                            codes::E0102_UNTERMINATED_STRING,
                            span,
                            "string literal tidak ditutup sebelum akhir file",
                            Some("tambahkan '\"' di akhir string"),
                        );
                        return;
                    }
                }
            } else {
                self.advance_char();
                buf.push(ch);
            }
        }

        if !closed {
            let span = Span::new(start_pos, self.pos, start_line, start_col);
            self.error(
                codes::E0102_UNTERMINATED_STRING,
                span,
                "string literal tidak ditutup sebelum akhir file",
                Some("tambahkan '\"' di akhir string"),
            );
            return;
        }

        let span = Span::new(start_pos, self.pos, start_line, start_col);
        self.tokens.push(Token::new(TokenKind::Str(buf), span));
    }

    fn lex_number(&mut self, start_pos: usize, start_line: usize, start_col: usize) {
        if self.peek_byte() == Some(b'0')
            && matches!(self.peek_byte_at(1), Some(b'x' | b'X' | b'o' | b'O'))
        {
            self.advance_char(); // '0'
            let prefix = self.advance_char().unwrap_or('o');
            let is_hex = prefix == 'x' || prefix == 'X';
            let radix = if is_hex { 16 } else { 8 };
            let mut raw = String::new();
            let mut invalid_digit = false;
            while let Some(b) = self.peek_byte() {
                let valid = if is_hex {
                    b.is_ascii_hexdigit()
                } else {
                    matches!(b, b'0'..=b'7')
                };
                if valid {
                    raw.push(b as char);
                    self.advance_char();
                } else if b == b'_' {
                    self.advance_char();
                } else if b.is_ascii_alphanumeric() {
                    invalid_digit = true;
                    raw.push(b as char);
                    self.advance_char();
                } else {
                    break;
                }
            }
            if self.peek_byte() == Some(b'.')
                && self.peek_byte_at(1).is_some_and(|n| n.is_ascii_digit())
            {
                invalid_digit = true;
                self.advance_char();
                while let Some(b) = self.peek_byte() {
                    if b.is_ascii_alphanumeric() || b == b'_' {
                        raw.push(b as char);
                        self.advance_char();
                    } else {
                        break;
                    }
                }
            }
            let span = Span::new(start_pos, self.pos, start_line, start_col);
            if raw.is_empty() || invalid_digit {
                self.error(
                    codes::E0103_INVALID_NUMBER,
                    span,
                    format!("literal integer basis {} tidak valid: '0{}{}'", radix, prefix, raw),
                    None,
                );
                return;
            }
            match i64::from_str_radix(&raw, radix) {
                Ok(v) => self.tokens.push(Token::new(TokenKind::Int(v), span)),
                Err(_) => {
                    self.error(
                        codes::E0103_INVALID_NUMBER,
                        span,
                        format!(
                            "literal integer basis {} melebihi i64: '0{}{}'",
                            radix, prefix, raw
                        ),
                        None,
                    );
                }
            }
            return;
        }

        // Allocation-free fast path for plain decimal integers
        let mut acc: i64 = 0;
        let mut overflow = false;
        let mut has_underscore = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() {
                if !overflow {
                    match acc.checked_mul(10).and_then(|v| v.checked_add((b - b'0') as i64)) {
                        Some(v) => acc = v,
                        None => overflow = true,
                    }
                }
                self.bump_ascii();
            } else if b == b'_' {
                has_underscore = true;
                self.bump_ascii();
            } else {
                break;
            }
        }

        let has_frac = self.peek_byte() == Some(b'.')
            && self.peek_byte_at(1).is_some_and(|n| n.is_ascii_digit());
        let has_exp = matches!(self.peek_byte(), Some(b'e' | b'E'))
            && match self.peek_byte_at(1) {
                Some(b'0'..=b'9') => true,
                Some(b'+' | b'-') => self.peek_byte_at(2).is_some_and(|d| d.is_ascii_digit()),
                _ => false,
            };

        if !has_frac && !has_exp {
            let span = Span::new(start_pos, self.pos, start_line, start_col);
            if !overflow {
                self.tokens.push(Token::new(TokenKind::Int(acc), span));
            } else {
                let raw = if has_underscore {
                    self.source.content[start_pos..self.pos].replace('_', "")
                } else {
                    self.source.content[start_pos..self.pos].to_string()
                };
                self.error(
                    codes::E0103_INVALID_NUMBER,
                    span,
                    format!("literal integer tidak valid atau melebihi i64: '{}'", raw),
                    None,
                );
            }
            return;
        }

        if has_frac {
            self.bump_ascii();
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b.is_ascii_digit() {
                    self.bump_ascii();
                } else if b == b'_' {
                    has_underscore = true;
                    self.bump_ascii();
                } else {
                    break;
                }
            }
        }

        if matches!(self.peek_byte(), Some(b'e' | b'E')) {
            let exp_valid = match self.peek_byte_at(1) {
                Some(b'0'..=b'9') => true,
                Some(b'+' | b'-') => self.peek_byte_at(2).is_some_and(|d| d.is_ascii_digit()),
                _ => false,
            };
            if exp_valid {
                self.bump_ascii();
                if matches!(self.peek_byte(), Some(b'+' | b'-')) {
                    self.bump_ascii();
                }
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if b.is_ascii_digit() {
                        self.bump_ascii();
                    } else if b == b'_' {
                        has_underscore = true;
                        self.bump_ascii();
                    } else {
                        break;
                    }
                }
            }
        }

        let span = Span::new(start_pos, self.pos, start_line, start_col);
        let slice = &self.source.content[start_pos..self.pos];
        let parsed = if has_underscore {
            slice.replace('_', "").parse::<f64>()
        } else {
            slice.parse::<f64>()
        };
        match parsed {
            Ok(v) if v.is_finite() => {
                self.tokens.push(Token::new(TokenKind::Float(v), span));
            }
            _ => {
                let raw = if has_underscore {
                    slice.replace('_', "")
                } else {
                    slice.to_string()
                };
                self.error(
                    codes::E0103_INVALID_NUMBER,
                    span,
                    format!("literal float tidak valid: '{}'", raw),
                    None,
                );
            }
        }
    }

    fn lex_ident(&mut self, start_pos: usize, start_line: usize, start_col: usize) {
        self.bump_ascii();
        while self.pos < self.bytes.len()
            && (CHAR_CLASS.0[self.bytes[self.pos] as usize] & CC_IDENT_CONT) != 0
        {
            self.bump_ascii();
        }
        let text = &self.source.content[start_pos..self.pos];
        let span = Span::new(start_pos, self.pos, start_line, start_col);
        let kind = match text {
            "fn" => TokenKind::Fn,
            "extern" => TokenKind::Extern,
            "import" => TokenKind::Import,
            "let" => TokenKind::Let,
            "var" => TokenKind::Var,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "for" => TokenKind::For,
            "in" => TokenKind::In,
            "while" => TokenKind::While,
            "return" => TokenKind::Return,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "schema" => TokenKind::Schema,
            "enum" => TokenKind::Enum,
            "impl" => TokenKind::Impl,
            "trait" => TokenKind::Trait,
            "match" => TokenKind::Match,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "defer" => TokenKind::Defer,
            "spawn" => TokenKind::Spawn,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            _ => TokenKind::Ident(text.to_string()),
        };
        self.tokens.push(Token::new(kind, span));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::approx_constant)]
    fn lex_range_vs_float() {
        let src = SourceFile::new("test.mr", "0..50 3.14 1e-3");
        let tokens = lex(&src).expect("lex should succeed");
        let kinds: Vec<_> = tokens.into_iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Int(0),
                TokenKind::DotDot,
                TokenKind::Int(50),
                TokenKind::Float(3.14),
                TokenKind::Float(1e-3),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn lex_comments_escapes_and_spans() {
        let src = SourceFile::new(
            "test.mr",
            "// comment\nlet s = \"a\\n\\\"b\\\"\" /* block\ncomment */\n?N\n",
        );
        let tokens = lex(&src).expect("lex should succeed");
        let non_nl: Vec<_> = tokens
            .into_iter()
            .filter(|t| t.kind != TokenKind::Newline)
            .collect();
        assert_eq!(non_nl[0].kind, TokenKind::Let);
        assert_eq!(non_nl[0].span.line, 2);
        assert_eq!(non_nl[0].span.col, 1);
        assert_eq!(non_nl[3].kind, TokenKind::Str("a\n\"b\"".to_string()));
        assert_eq!(non_nl[4].kind, TokenKind::Question);
        assert_eq!(non_nl[4].span.line, 4);
        assert_eq!(non_nl[5].kind, TokenKind::Ident("N".to_string()));
    }

    #[test]
    fn lex_hex_escapes_valid_and_invalid() {
        let src = SourceFile::new("test.mr", "\"\\x1b[31m\\x1B\\x41\\x00\\x7f\"");
        let tokens = lex(&src).expect("valid hex escapes should lex");
        assert_eq!(
            tokens[0].kind,
            TokenKind::Str("\x1b[31m\x1bA\0\x7f".to_string())
        );

        for bad in ["\"\\x\"", "\"\\x1\"", "\"\\xzz\"", "\"\\x80\"", "\"\\xff\""] {
            let src = SourceFile::new("test.mr", bad);
            let errs = lex(&src).expect_err(&format!("{bad} should fail lexing"));
            assert_eq!(errs[0].code, codes::E0102_UNTERMINATED_STRING, "{bad}");
        }
    }
}
