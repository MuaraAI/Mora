// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;

#[derive(Debug)]
enum TomlNode {
    Table {
        fields: BTreeMap<String, TomlNode>,
        defined_via_header: bool,
        defined_via_dotted: bool,
    },
    ArrayOfTables(Vec<BTreeMap<String, TomlNode>>),
    Scalar(serde_json::Value),
}

impl TomlNode {
    fn new_table(defined_via_header: bool, defined_via_dotted: bool) -> Self {
        Self::Table {
            fields: BTreeMap::new(),
            defined_via_header,
            defined_via_dotted,
        }
    }

    fn into_json(self) -> serde_json::Value {
        match self {
            Self::Table { fields, .. } => {
                let mut map = serde_json::Map::new();
                for (k, v) in fields {
                    map.insert(k, v.into_json());
                }
                serde_json::Value::Object(map)
            }
            Self::ArrayOfTables(items) => {
                let arr = items
                    .into_iter()
                    .map(|fields| {
                        let mut map = serde_json::Map::new();
                        for (k, v) in fields {
                            map.insert(k, v.into_json());
                        }
                        serde_json::Value::Object(map)
                    })
                    .collect();
                serde_json::Value::Array(arr)
            }
            Self::Scalar(v) => v,
        }
    }
}

fn table_insert_dotted(
    mut table: &mut BTreeMap<String, TomlNode>,
    path: &[String],
    val: TomlNode,
    line: usize,
) -> Result<(), String> {
    let Some((leaf, parents)) = path.split_last() else {
        return Err(format!("baris {}: key TOML kosong", line));
    };
    for seg in parents {
        if !table.contains_key(seg) {
            table.insert(seg.clone(), TomlNode::new_table(false, true));
        }
        match table.get_mut(seg) {
            Some(TomlNode::Table {
                fields,
                defined_via_header,
                defined_via_dotted,
            }) => {
                if *defined_via_header {
                    return Err(format!(
                        "baris {}: tidak dapat memperluas tabel '{}' setelah header [..]",
                        line, seg
                    ));
                }
                *defined_via_dotted = true;
                table = fields;
            }
            Some(TomlNode::ArrayOfTables(_)) | Some(TomlNode::Scalar(_)) | None => {
                return Err(format!(
                    "baris {}: konflik tipe pada key '{}'",
                    line, seg
                ));
            }
        }
    }
    if table.contains_key(leaf) {
        return Err(format!("baris {}: key duplikat '{}'", line, leaf));
    }
    table.insert(leaf.clone(), val);
    Ok(())
}

fn resolve_table_header(
    mut table: &mut BTreeMap<String, TomlNode>,
    path: &[String],
    line: usize,
) -> Result<(), String> {
    let Some((leaf, parents)) = path.split_last() else {
        return Err(format!("baris {}: nama tabel TOML kosong", line));
    };
    for seg in parents {
        if !table.contains_key(seg) {
            table.insert(seg.clone(), TomlNode::new_table(false, false));
        }
        table = match table.get_mut(seg) {
            Some(TomlNode::Table { fields, .. }) => fields,
            Some(TomlNode::ArrayOfTables(items)) => items.last_mut().ok_or_else(|| {
                format!("baris {}: array of tables '{}' kosong", line, seg)
            })?,
            _ => {
                return Err(format!(
                    "baris {}: '{}' bukan tabel sehingga tidak dapat dibuka sub-tabel",
                    line, seg
                ));
            }
        };
    }
    if !table.contains_key(leaf) {
        table.insert(leaf.clone(), TomlNode::new_table(true, false));
        return Ok(());
    }
    match table.get_mut(leaf) {
        Some(TomlNode::Table {
            defined_via_header,
            defined_via_dotted,
            ..
        }) => {
            if *defined_via_header || *defined_via_dotted {
                return Err(format!(
                    "baris {}: tabel '{}' sudah didefinisikan sebelumnya",
                    line,
                    path.join(".")
                ));
            }
            *defined_via_header = true;
            Ok(())
        }
        _ => Err(format!(
            "baris {}: tidak dapat mendefinisikan ulang '{}' sebagai tabel",
            line,
            path.join(".")
        )),
    }
}

fn resolve_array_table_header(
    mut table: &mut BTreeMap<String, TomlNode>,
    path: &[String],
    line: usize,
) -> Result<(), String> {
    let Some((leaf, parents)) = path.split_last() else {
        return Err(format!("baris {}: nama [[array_of_tables]] kosong", line));
    };
    for seg in parents {
        if !table.contains_key(seg) {
            table.insert(seg.clone(), TomlNode::new_table(false, false));
        }
        table = match table.get_mut(seg) {
            Some(TomlNode::Table { fields, .. }) => fields,
            Some(TomlNode::ArrayOfTables(items)) => items.last_mut().ok_or_else(|| {
                format!("baris {}: array of tables '{}' kosong", line, seg)
            })?,
            _ => {
                return Err(format!(
                    "baris {}: '{}' bukan tabel sehingga tidak dapat menampung [[{}]]",
                    line, seg, leaf
                ));
            }
        };
    }
    if !table.contains_key(leaf) {
        table.insert(leaf.clone(), TomlNode::ArrayOfTables(Vec::new()));
    }
    match table.get_mut(leaf) {
        Some(TomlNode::ArrayOfTables(items)) => {
            items.push(BTreeMap::new());
            Ok(())
        }
        _ => Err(format!(
            "baris {}: '{}' sudah didefinisikan bukan sebagai [[array_of_tables]]",
            line,
            path.join(".")
        )),
    }
}

fn navigate_table_mut<'a>(
    mut table: &'a mut BTreeMap<String, TomlNode>,
    path: &[String],
) -> Result<&'a mut BTreeMap<String, TomlNode>, String> {
    for seg in path {
        table = match table.get_mut(seg) {
            Some(TomlNode::Table { fields, .. }) => fields,
            Some(TomlNode::ArrayOfTables(items)) => items
                .last_mut()
                .ok_or_else(|| format!("array of tables '{}' kosong", seg))?,
            _ => return Err(format!("path tabel '{}' tidak valid", seg)),
        };
    }
    Ok(table)
}

struct TomlParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
}

impl<'a> TomlParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.src[self.pos..].starts_with(pat)
    }

    fn err(&self, msg: impl Into<String>) -> String {
        format!("baris {}: {}", self.line, msg.into())
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b == b' ' || b == b'\t' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn consume_newline(&mut self) -> bool {
        if self.starts_with("\r\n") {
            self.pos += 2;
            self.line += 1;
            true
        } else if self.peek() == Some(b'\n') {
            self.pos += 1;
            self.line += 1;
            true
        } else {
            false
        }
    }

    fn skip_comment_tail(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'#') {
            while let Some(b) = self.peek() {
                if b == b'\n' || b == b'\r' {
                    break;
                }
                if (b < 0x20 && b != b'\t') || b == 0x7f {
                    return Err(self.err("karakter kontrol ilegal di dalam komentar TOML"));
                }
                self.pos += 1;
            }
        }
        Ok(())
    }

    fn skip_multiline_ws(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws();
            self.skip_comment_tail()?;
            if !self.consume_newline() {
                if self.peek() == Some(b'\r') {
                    return Err(self.err("CR berdiri sendiri tanpa LF dalam TOML"));
                }
                break;
            }
        }
        Ok(())
    }

    fn expect_line_end(&mut self, ctx: &str) -> Result<(), String> {
        self.skip_ws();
        self.skip_comment_tail()?;
        if self.pos == self.bytes.len() || self.consume_newline() {
            Ok(())
        } else {
            Err(self.err(format!("karakter tak terduga setelah {}", ctx)))
        }
    }

    fn parse_escape(&mut self) -> Result<char, String> {
        let Some(ch) = self.src[self.pos..].chars().next() else {
            return Err(self.err("escape string tidak selesai di EOF"));
        };
        self.pos += ch.len_utf8();
        match ch {
            'b' => Ok('\u{0008}'),
            't' => Ok('\t'),
            'n' => Ok('\n'),
            'f' => Ok('\u{000C}'),
            'r' => Ok('\r'),
            '"' => Ok('"'),
            '\\' => Ok('\\'),
            'u' => self.parse_unicode_escape(4),
            'U' => self.parse_unicode_escape(8),
            other => Err(self.err(format!("urutan escape TOML tidak dikenal '\\{}'", other))),
        }
    }

    fn parse_unicode_escape(&mut self, digits: usize) -> Result<char, String> {
        if self.pos + digits > self.bytes.len() {
            return Err(self.err("escape unicode TOML terpotong"));
        }
        let hex = &self.src[self.pos..self.pos + digits];
        let code = u32::from_str_radix(hex, 16)
            .map_err(|_| self.err(format!("escape unicode tidak valid '{}'", hex)))?;
        let ch = char::from_u32(code)
            .ok_or_else(|| self.err(format!("kode skalar unicode tidak valid U+{:X}", code)))?;
        self.pos += digits;
        Ok(ch)
    }

    fn parse_basic_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                '\\' => {
                    self.pos += 1;
                    out.push(self.parse_escape()?);
                }
                '\n' | '\r' => {
                    return Err(format!("baris {}: string TOML tidak boleh multiline tanpa \"\"\"", start_line));
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di dalam string TOML"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!("baris {}: string TOML tidak ditutup", start_line))
    }

    fn parse_literal_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 1; // '\''
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '\'' => {
                    self.pos += 1;
                    return Ok(out);
                }
                '\n' | '\r' => {
                    return Err(format!("baris {}: literal string TOML tidak ditutup", start_line));
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di dalam literal string TOML"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!("baris {}: literal string TOML tidak ditutup", start_line))
    }

    fn parse_multiline_basic_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 3; // """
        let _ = self.consume_newline();
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            if self.starts_with("\"\"\"") {
                let mut qcount = 0usize;
                while self.pos < self.bytes.len() && self.bytes[self.pos] == b'"' {
                    self.pos += 1;
                    qcount += 1;
                }
                if qcount >= 6 {
                    return Err(self.err("terlalu banyak tanda kutip di penutup string multiline"));
                }
                for _ in 0..(qcount - 3) {
                    out.push('"');
                }
                return Ok(out);
            }
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '\\' => {
                    self.pos += 1;
                    // Line-ending backslash trims backslash + ws + newlines + leading ws on next line(s)
                    let saved_pos = self.pos;
                    self.skip_ws();
                    if self.consume_newline() {
                        loop {
                            self.skip_ws();
                            if !self.consume_newline() {
                                break;
                            }
                        }
                        continue;
                    }
                    self.pos = saved_pos;
                    out.push(self.parse_escape()?);
                }
                '\r' if self.starts_with("\r\n") => {
                    self.pos += 2;
                    self.line += 1;
                    out.push('\n');
                }
                '\r' => {
                    return Err(self.err("CR berdiri sendiri tanpa LF di string multiline"));
                }
                '\n' => {
                    self.pos += 1;
                    self.line += 1;
                    out.push('\n');
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di string multiline"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!(
            "baris {}: string multiline \"\"\" tidak ditutup",
            start_line
        ))
    }

    fn parse_multiline_literal_str(&mut self) -> Result<String, String> {
        let start_line = self.line;
        self.pos += 3; // '''
        let _ = self.consume_newline();
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            if self.starts_with("'''") {
                let mut qcount = 0usize;
                while self.pos < self.bytes.len() && self.bytes[self.pos] == b'\'' {
                    self.pos += 1;
                    qcount += 1;
                }
                if qcount >= 6 {
                    return Err(self.err("terlalu banyak tanda kutip tunggal di penutup string multiline"));
                }
                for _ in 0..(qcount - 3) {
                    out.push('\'');
                }
                return Ok(out);
            }
            let ch = self.src[self.pos..].chars().next().unwrap();
            match ch {
                '\r' if self.starts_with("\r\n") => {
                    self.pos += 2;
                    self.line += 1;
                    out.push('\n');
                }
                '\r' => {
                    return Err(self.err("CR berdiri sendiri tanpa LF di literal multiline"));
                }
                '\n' => {
                    self.pos += 1;
                    self.line += 1;
                    out.push('\n');
                }
                c if (c as u32) < 0x20 && c != '\t' || c == '\u{007f}' => {
                    return Err(self.err("karakter kontrol ilegal di literal multiline"));
                }
                c => {
                    self.pos += c.len_utf8();
                    out.push(c);
                }
            }
        }
        Err(format!(
            "baris {}: literal multiline ''' tidak ditutup",
            start_line
        ))
    }

    fn parse_key_segment(&mut self) -> Result<String, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_basic_str(),
            Some(b'\'') => self.parse_literal_str(),
            Some(_) => {
                let start = self.pos;
                while let Some(b) = self.peek() {
                    if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                if self.pos == start {
                    return Err(self.err("key TOML diharapkan"));
                }
                Ok(self.src[start..self.pos].to_string())
            }
            None => Err(self.err("key TOML diharapkan sebelum EOF")),
        }
    }

    fn parse_key_path(&mut self) -> Result<Vec<String>, String> {
        let mut path = vec![self.parse_key_segment()?];
        loop {
            self.skip_ws();
            if self.peek() == Some(b'.') {
                self.pos += 1;
                path.push(self.parse_key_segment()?);
            } else {
                break;
            }
        }
        Ok(path)
    }

    fn strip_underscores_strict(&self, s: &str, radix: u32) -> Result<String, String> {
        if s.is_empty() || s.starts_with('_') || s.ends_with('_') || s.contains("__") {
            return Err(self.err(format!("format angka TOML tidak valid: '{}'", s)));
        }
        let mut out = String::with_capacity(s.len());
        let chars: Vec<char> = s.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if c == '_' {
                let prev_ok = i > 0 && chars[i - 1].is_digit(radix);
                let next_ok = i + 1 < chars.len() && chars[i + 1].is_digit(radix);
                if !prev_ok || !next_ok {
                    return Err(self.err(format!("underscore angka TOML tidak valid: '{}'", s)));
                }
                continue;
            }
            if !c.is_digit(radix) {
                return Err(self.err(format!("digit angka TOML tidak valid: '{}'", s)));
            }
            out.push(c);
        }
        Ok(out)
    }

    fn parse_number_token(&self, tok: &str) -> Result<serde_json::Value, String> {
        if matches!(tok, "inf" | "+inf" | "-inf" | "nan" | "+nan" | "-nan") {
            return Err(self.err(format!("angka float non-finite '{}' tidak didukung di nilai JSON/Mora", tok)));
        }
        if let Some(rest) = tok.strip_prefix("0x") {
            let cleaned = self.strip_underscores_strict(rest, 16)?;
            let n = i64::from_str_radix(&cleaned, 16)
                .map_err(|_| self.err(format!("integer heksadesimal overflow: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(serde_json::Number::from(n)));
        }
        if let Some(rest) = tok.strip_prefix("0o") {
            let cleaned = self.strip_underscores_strict(rest, 8)?;
            let n = i64::from_str_radix(&cleaned, 8)
                .map_err(|_| self.err(format!("integer oktal overflow: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(serde_json::Number::from(n)));
        }
        if let Some(rest) = tok.strip_prefix("0b") {
            let cleaned = self.strip_underscores_strict(rest, 2)?;
            let n = i64::from_str_radix(&cleaned, 2)
                .map_err(|_| self.err(format!("integer biner overflow: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(serde_json::Number::from(n)));
        }

        let (sign, unsigned) = if let Some(r) = tok.strip_prefix('+') {
            ("+", r)
        } else if let Some(r) = tok.strip_prefix('-') {
            ("-", r)
        } else {
            ("", tok)
        };

        let is_float = unsigned.contains('.') || unsigned.contains('e') || unsigned.contains('E');
        if is_float {
            if unsigned.starts_with('_') || unsigned.ends_with('_') || unsigned.contains("__") {
                return Err(self.err(format!("format float TOML tidak valid: '{}'", tok)));
            }
            let (mantissa, exp_opt) = if let Some((m, e)) = unsigned.split_once(['e', 'E']) {
                (m, Some(e))
            } else {
                (unsigned, None)
            };
            let mant_clean = if let Some((int_part, frac_part)) = mantissa.split_once('.') {
                let ic = self.strip_underscores_strict(int_part, 10)?;
                if ic.len() > 1 && ic.starts_with('0') {
                    return Err(self.err(format!("leading zero tidak valid pada float TOML: '{}'", tok)));
                }
                let fc = self.strip_underscores_strict(frac_part, 10)?;
                format!("{}.{}", ic, fc)
            } else {
                let ic = self.strip_underscores_strict(mantissa, 10)?;
                if ic.len() > 1 && ic.starts_with('0') {
                    return Err(self.err(format!("leading zero tidak valid pada float TOML: '{}'", tok)));
                }
                ic
            };
            let full = if let Some(exp_raw) = exp_opt {
                let (esign, edigits) = if let Some(r) = exp_raw.strip_prefix('+') {
                    ("+", r)
                } else if let Some(r) = exp_raw.strip_prefix('-') {
                    ("-", r)
                } else {
                    ("", exp_raw)
                };
                let ec = self.strip_underscores_strict(edigits, 10)?;
                format!("{}{}e{}{}", sign, mant_clean, esign, ec)
            } else {
                format!("{}{}", sign, mant_clean)
            };
            let f: f64 = full
                .parse()
                .map_err(|_| self.err(format!("float TOML tidak valid: '{}'", tok)))?;
            let num = serde_json::Number::from_f64(f)
                .ok_or_else(|| self.err(format!("float non-finite tidak didukung: '{}'", tok)))?;
            return Ok(serde_json::Value::Number(num));
        }

        let cleaned = self.strip_underscores_strict(unsigned, 10)?;
        if cleaned.len() > 1 && cleaned.starts_with('0') {
            return Err(self.err(format!(
                "leading zero tidak diperbolehkan pada integer TOML: '{}'",
                tok
            )));
        }
        let full = format!("{}{}", sign, cleaned);
        let n: i64 = full
            .parse()
            .map_err(|_| self.err(format!("integer TOML tidak valid/overflow: '{}'", tok)))?;
        Ok(serde_json::Value::Number(serde_json::Number::from(n)))
    }

    fn parse_value(&mut self) -> Result<serde_json::Value, String> {
        self.skip_ws();
        if self.starts_with("\"\"\"") {
            return Ok(serde_json::Value::String(self.parse_multiline_basic_str()?));
        }
        if self.peek() == Some(b'"') {
            return Ok(serde_json::Value::String(self.parse_basic_str()?));
        }
        if self.starts_with("'''") {
            return Ok(serde_json::Value::String(self.parse_multiline_literal_str()?));
        }
        if self.peek() == Some(b'\'') {
            return Ok(serde_json::Value::String(self.parse_literal_str()?));
        }
        if self.peek() == Some(b'[') {
            return self.parse_array();
        }
        if self.peek() == Some(b'{') {
            return self.parse_inline_table();
        }

        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(
                b,
                b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}' | b'#'
            ) {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err("nilai TOML diharapkan"));
        }
        let tok = &self.src[start..self.pos];
        match tok {
            "true" => Ok(serde_json::Value::Bool(true)),
            "false" => Ok(serde_json::Value::Bool(false)),
            _ => self.parse_number_token(tok),
        }
    }

    fn parse_array(&mut self) -> Result<serde_json::Value, String> {
        let start_line = self.line;
        self.pos += 1; // '['
        let mut items = Vec::new();
        loop {
            self.skip_multiline_ws()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(serde_json::Value::Array(items));
            }
            if self.pos >= self.bytes.len() {
                return Err(format!("baris {}: array TOML '[' tidak ditutup", start_line));
            }
            items.push(self.parse_value()?);
            self.skip_multiline_ws()?;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(serde_json::Value::Array(items));
                }
                _ => {
                    return Err(self.err("koma ',' atau ']' diharapkan dalam array TOML"));
                }
            }
        }
    }

    fn parse_inline_table(&mut self) -> Result<serde_json::Value, String> {
        let start_line = self.line;
        self.pos += 1; // '{'
        let mut fields = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(TomlNode::Table {
                fields,
                defined_via_header: false,
                defined_via_dotted: false,
            }
            .into_json());
        }
        loop {
            self.skip_ws();
            if self.peek() == Some(b'\n') || self.peek() == Some(b'\r') || self.pos >= self.bytes.len() {
                return Err(format!("baris {}: inline table '{{...}}' harus berada pada satu baris dan ditutup", start_line));
            }
            let key_path = self.parse_key_path()?;
            self.skip_ws();
            if self.peek() != Some(b'=') {
                return Err(self.err("'=' diharapkan setelah key dalam inline table TOML"));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            table_insert_dotted(&mut fields, &key_path, TomlNode::Scalar(val), self.line)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(self.err("koma trailing tidak diizinkan dalam inline table TOML 1.0"));
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(TomlNode::Table {
                        fields,
                        defined_via_header: false,
                        defined_via_dotted: false,
                    }
                    .into_json());
                }
                _ => {
                    return Err(self.err("koma ',' atau '}' diharapkan dalam inline table TOML"));
                }
            }
        }
    }

    fn parse_document(&mut self) -> Result<serde_json::Value, String> {
        let mut root = BTreeMap::new();
        let mut current_path: Vec<String> = Vec::new();
        loop {
            self.skip_multiline_ws()?;
            if self.pos >= self.bytes.len() {
                break;
            }
            if self.starts_with("[[") {
                let hline = self.line;
                self.pos += 2;
                let path = self.parse_key_path()?;
                self.skip_ws();
                if !self.starts_with("]]") {
                    return Err(self.err("penutup ']]' diharapkan pada header array of tables"));
                }
                self.pos += 2;
                self.expect_line_end("header '[[...]]'")?;
                resolve_array_table_header(&mut root, &path, hline)?;
                current_path = path;
            } else if self.peek() == Some(b'[') {
                let hline = self.line;
                self.pos += 1;
                let path = self.parse_key_path()?;
                self.skip_ws();
                if self.peek() != Some(b']') {
                    return Err(self.err("penutup ']' diharapkan pada header tabel"));
                }
                self.pos += 1;
                self.expect_line_end("header '[...]'")?;
                resolve_table_header(&mut root, &path, hline)?;
                current_path = path;
            } else {
                let kline = self.line;
                let key_path = self.parse_key_path()?;
                self.skip_ws();
                if self.peek() != Some(b'=') {
                    return Err(self.err("'=' diharapkan setelah key TOML"));
                }
                self.pos += 1;
                let val = self.parse_value()?;
                self.expect_line_end("nilai TOML")?;
                let active_table = navigate_table_mut(&mut root, &current_path)?;
                table_insert_dotted(active_table, &key_path, TomlNode::Scalar(val), kline)?;
            }
        }
        Ok(TomlNode::Table {
            fields: root,
            defined_via_header: false,
            defined_via_dotted: false,
        }
        .into_json())
    }
}

pub fn parse_toml_to_json(src: &str) -> Result<serde_json::Value, String> {
    TomlParser::new(src).parse_document()
}

