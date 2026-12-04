// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};
use crate::token::{Token, TokenKind};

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
        Self {
            source,
            bytes: source.content.as_bytes(),
            pos: 0,
            line: 1,
            col: 1,
            tokens: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn peek_char(&self) -> Option<char> {
        self.source.content[self.pos..].chars().next()
    }

    fn advance_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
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
                    self.advance_char();
                }
                b'\n' => {
                    self.advance_char();
                    let span = Span::new(start_pos, self.pos, start_line, start_col);
                    self.tokens.push(Token::new(TokenKind::Newline, span));
                }
                b'/' => {
                    if self.peek_byte_at(1) == Some(b'/') {
                        while let Some(c) = self.peek_byte() {
                            if c == b'\n' {
                                break;
                            }
                            self.advance_char();
                        }
                    } else if self.peek_byte_at(1) == Some(b'*') {
                        self.advance_char();
                        self.advance_char();
                        let mut depth = 1usize;
                        while !self.is_eof() && depth > 0 {
                            if self.peek_byte() == Some(b'/') && self.peek_byte_at(1) == Some(b'*')
                            {
                                self.advance_char();
                                self.advance_char();
                                depth += 1;
                            } else if self.peek_byte() == Some(b'*')
                                && self.peek_byte_at(1) == Some(b'/')
                            {
                                self.advance_char();
                                self.advance_char();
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
                        self.advance_char();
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
                        let span = Span::new(start_pos, self.pos, start_line, start_col);
                        self.error(
                            codes::E0101_UNEXPECTED_CHAR,
                            span,
                            "operator '&' tunggal tidak didukung",
                            Some("gunakan '&&' untuk logika AND"),
                        );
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
                        let span = Span::new(start_pos, self.pos, start_line, start_col);
                        self.error(
                            codes::E0101_UNEXPECTED_CHAR,
                            span,
                            "operator '|' tunggal tidak didukung",
                            Some("gunakan '||' untuk logika OR"),
                        );
                    }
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
        self.advance_char(); // opening '"'
        let mut buf = String::new();
        let mut closed = false;

        while let Some(ch) = self.peek_char() {
            if ch == '"' {
                self.advance_char();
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
                self.advance_char();
                match self.advance_char() {
                    Some('"') => buf.push('"'),
                    Some('\\') => buf.push('\\'),
                    Some('n') => buf.push('\n'),
                    Some('t') => buf.push('\t'),
                    Some('r') => buf.push('\r'),
                    Some('0') => buf.push('\0'),
                    Some(other) => {
                        let span = Span::new(esc_pos, self.pos, esc_line, esc_col);
                        self.error(
                            codes::E0102_UNTERMINATED_STRING,
                            span,
                            format!("escape sequence tidak dikenal: '\\{}'", other),
                            Some("escape yang didukung: \\\", \\\\, \\n, \\t, \\r, \\0"),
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

        let mut raw = String::new();
        let mut is_float = false;

        while let Some(b) = self.peek_byte() {
            if b.is_ascii_digit() {
                raw.push(b as char);
                self.advance_char();
            } else if b == b'_' {
                self.advance_char();
            } else {
                break;
            }
        }

        // Only consume '.' as decimal point if followed by an ASCII digit (so 0..50 stays Int(0), DotDot, Int(50))
        if self.peek_byte() == Some(b'.')
            && self.peek_byte_at(1).is_some_and(|n| n.is_ascii_digit())
        {
            is_float = true;
            raw.push('.');
            self.advance_char();
            while let Some(b) = self.peek_byte() {
                if b.is_ascii_digit() {
                    raw.push(b as char);
                    self.advance_char();
                } else if b == b'_' {
                    self.advance_char();
                } else {
                    break;
                }
            }
        }

        // Optional exponent (e.g. 1e-4, 2.5e3)
        if matches!(self.peek_byte(), Some(b'e' | b'E')) {
            let exp_valid = match self.peek_byte_at(1) {
                Some(b'0'..=b'9') => true,
                Some(b'+' | b'-') => self.peek_byte_at(2).is_some_and(|d| d.is_ascii_digit()),
                _ => false,
            };
            if exp_valid {
                is_float = true;
                if let Some(ch) = self.advance_char() {
                    raw.push(ch);
                }
                if matches!(self.peek_byte(), Some(b'+' | b'-')) {
                    if let Some(ch) = self.advance_char() {
                        raw.push(ch);
                    }
                }
                while let Some(b) = self.peek_byte() {
                    if b.is_ascii_digit() {
                        raw.push(b as char);
                        self.advance_char();
                    } else if b == b'_' {
                        self.advance_char();
                    } else {
                        break;
                    }
                }
            }
        }

        let span = Span::new(start_pos, self.pos, start_line, start_col);
        if is_float {
            match raw.parse::<f32>() {
                Ok(v) if v.is_finite() => {
                    self.tokens.push(Token::new(TokenKind::Float(v), span));
                }
                _ => {
                    self.error(
                        codes::E0103_INVALID_NUMBER,
                        span,
                        format!("literal float tidak valid: '{}'", raw),
                        None,
                    );
                }
            }
        } else {
            match raw.parse::<i64>() {
                Ok(v) => {
                    self.tokens.push(Token::new(TokenKind::Int(v), span));
                }
                Err(_) => {
                    self.error(
                        codes::E0103_INVALID_NUMBER,
                        span,
                        format!("literal integer tidak valid atau melebihi i64: '{}'", raw),
                        None,
                    );
                }
            }
        }
    }

    fn lex_ident(&mut self, start_pos: usize, start_line: usize, start_col: usize) {
        while let Some(b) = self.peek_byte() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.advance_char();
            } else {
                break;
            }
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
            "match" => TokenKind::Match,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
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
}
