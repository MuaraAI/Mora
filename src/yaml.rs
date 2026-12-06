// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Zero-dependency YAML 1.2 core parser producing `serde_json::Value`.

use serde_json::{Map, Number, Value};

#[derive(Debug, Clone)]
struct Line {
    lineno: usize,
    indent: usize,
    text: String, // trimmed of leading indent and trailing comment/whitespace
    raw_after_indent: String, // preserves trailing spaces for block scalars
}

fn strip_inline_comment(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut in_dq = false;
    let mut in_sq = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_dq {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_sq = false;
            }
        } else if b == b'"' {
            in_dq = true;
        } else if b == b'\'' {
            in_sq = true;
        } else if b == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            return s[..i].trim_end().to_string();
        }
        i += 1;
    }
    s.trim_end().to_string()
}

fn preprocess(raw: &str) -> Result<Vec<Line>, String> {
    let mut out = Vec::new();
    for (idx, raw_line) in raw.lines().enumerate() {
        let lineno = idx + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let mut indent = 0usize;
        for b in line.bytes() {
            if b == b' ' {
                indent += 1;
            } else if b == b'\t' {
                return Err(format!("yaml baris {}: tab indentation tidak didukung", lineno));
            } else {
                break;
            }
        }
        let after = &line[indent..];
        let stripped = strip_inline_comment(after);
        if stripped.is_empty() || stripped == "---" || stripped == "..." {
            // Preserve blank lines for block scalar continuation? Handled by storing empty-text line only if needed,
            // or simpler: keep raw_after_indent in raw lines if block scalar; here skip non-block blank lines.
            continue;
        }
        out.push(Line {
            lineno,
            indent,
            text: stripped,
            raw_after_indent: after.to_string(),
        });
    }
    Ok(out)
}

fn parse_double_quoted(s: &str) -> Result<(String, usize), String> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'"') {
        return Err("diharapkan tanda kutip ganda".to_string());
    }
    let mut out = String::new();
    let mut i = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Ok((out, i + 1));
        }
        if b == b'\\' {
            i += 1;
            if i >= bytes.len() {
                return Err("escape tidak lengkap di dalam string YAML".to_string());
            }
            match bytes[i] {
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'\\' => out.push('\\'),
                b'"' => out.push('"'),
                b'/' => out.push('/'),
                b'0' => out.push('\0'),
                b'u' => {
                    if i + 4 >= bytes.len() {
                        return Err("\\uXXXX tidak lengkap".to_string());
                    }
                    let hex = &s[i + 1..i + 5];
                    let cp = u32::from_str_radix(hex, 16)
                        .map_err(|_| format!("hex \\uXXXX tidak valid: {}", hex))?;
                    let ch = char::from_u32(cp)
                        .ok_or_else(|| format!("kode unicode tidak valid: {}", hex))?;
                    out.push(ch);
                    i += 4;
                }
                other => out.push(other as char),
            }
            i += 1;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Err("string kutip ganda tidak ditutup".to_string())
}

fn parse_single_quoted(s: &str) -> Result<(String, usize), String> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'\'') {
        return Err("diharapkan tanda kutip tunggal".to_string());
    }
    let mut out = String::new();
    let mut i = 1usize;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                out.push('\'');
                i += 2;
                continue;
            }
            return Ok((out, i + 1));
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    Err("string kutip tunggal tidak ditutup".to_string())
}

fn parse_scalar(s: &str) -> Result<Value, String> {
    let t = s.trim();
    if t.is_empty() || t == "null" || t == "Null" || t == "NULL" || t == "~" {
        return Ok(Value::Null);
    }
    if t.starts_with('"') {
        let (val, consumed) = parse_double_quoted(t)?;
        if !t[consumed..].trim().is_empty() {
            return Err(format!("token tak terduga setelah string: {}", &t[consumed..]));
        }
        return Ok(Value::String(val));
    }
    if t.starts_with('\'') {
        let (val, consumed) = parse_single_quoted(t)?;
        if !t[consumed..].trim().is_empty() {
            return Err(format!("token tak terduga setelah string: {}", &t[consumed..]));
        }
        return Ok(Value::String(val));
    }
    if t == "true" || t == "True" || t == "TRUE" {
        return Ok(Value::Bool(true));
    }
    if t == "false" || t == "False" || t == "FALSE" {
        return Ok(Value::Bool(false));
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        if let Ok(n) = i64::from_str_radix(hex, 16) {
            return Ok(Value::Number(Number::from(n)));
        }
    }
    if let Ok(n) = t.parse::<i64>() {
        return Ok(Value::Number(Number::from(n)));
    }
    if let Ok(f) = t.parse::<f64>() {
        if let Some(num) = Number::from_f64(f) {
            return Ok(Value::Number(num));
        }
    }
    Ok(Value::String(t.to_string()))
}

fn split_key_value(s: &str) -> Result<Option<(String, String)>, String> {
    let bytes = s.as_bytes();
    let (key, rest_idx) = if bytes.first() == Some(&b'"') {
        let (k, used) = parse_double_quoted(s)?;
        let after = s[used..].trim_start();
        if let Some(val) = after.strip_prefix(':') {
            if val.is_empty() || val.starts_with(char::is_whitespace) {
                return Ok(Some((k, val.trim_start().to_string())));
            }
        }
        return Ok(None);
    } else if bytes.first() == Some(&b'\'') {
        let (k, used) = parse_single_quoted(s)?;
        let after = s[used..].trim_start();
        if let Some(val) = after.strip_prefix(':') {
            if val.is_empty() || val.starts_with(char::is_whitespace) {
                return Ok(Some((k, val.trim_start().to_string())));
            }
        }
        return Ok(None);
    } else {
        // Find first `:` that is followed by space/tab or end-of-line, outside flow brackets
        let mut depth = 0i32;
        let mut found = None;
        for (i, &b) in bytes.iter().enumerate() {
            match b {
                b'[' | b'{' => depth += 1,
                b']' | b'}' => depth -= 1,
                b':' if depth == 0
                    && (i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace()) =>
                {
                    found = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let Some(colon) = found else {
            return Ok(None);
        };
        (s[..colon].trim().to_string(), colon + 1)
    };
    Ok(Some((key, s[rest_idx..].trim_start().to_string())))
}

struct FlowParser<'a> {
    s: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> FlowParser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s,
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_val(&mut self) -> Result<Value, String> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return Err("nilai YAML flow tidak terduga habis".to_string());
        }
        match self.bytes[self.pos] {
            b'[' => self.parse_seq(),
            b'{' => self.parse_map(),
            b'"' => {
                let (v, used) = parse_double_quoted(&self.s[self.pos..])?;
                self.pos += used;
                Ok(Value::String(v))
            }
            b'\'' => {
                let (v, used) = parse_single_quoted(&self.s[self.pos..])?;
                self.pos += used;
                Ok(Value::String(v))
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if matches!(b, b',' | b']' | b'}') {
                        break;
                    }
                    self.pos += 1;
                }
                parse_scalar(self.s[start..self.pos].trim())
            }
        }
    }

    fn parse_seq(&mut self) -> Result<Value, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("flow sequence '[' tidak ditutup".to_string());
            }
            if self.bytes[self.pos] == b']' {
                self.pos += 1;
                return Ok(Value::Array(items));
            }
            items.push(self.parse_val()?);
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b',' {
                self.pos += 1;
                continue;
            }
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
                self.pos += 1;
                return Ok(Value::Array(items));
            }
            return Err("diharapkan ',' atau ']' di dalam flow sequence".to_string());
        }
    }

    fn parse_map(&mut self) -> Result<Value, String> {
        self.pos += 1; // '{'
        let mut map = Map::new();
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("flow mapping '{' tidak ditutup".to_string());
            }
            if self.bytes[self.pos] == b'}' {
                self.pos += 1;
                return Ok(Value::Object(map));
            }
            let key = match self.bytes[self.pos] {
                b'"' => {
                    let (v, used) = parse_double_quoted(&self.s[self.pos..])?;
                    self.pos += used;
                    v
                }
                b'\'' => {
                    let (v, used) = parse_single_quoted(&self.s[self.pos..])?;
                    self.pos += used;
                    v
                }
                _ => {
                    let start = self.pos;
                    while self.pos < self.bytes.len() && self.bytes[self.pos] != b':' {
                        if matches!(self.bytes[self.pos], b',' | b'}') {
                            return Err("diharapkan ':' di dalam flow mapping".to_string());
                        }
                        self.pos += 1;
                    }
                    self.s[start..self.pos].trim().to_string()
                }
            };
            self.skip_ws();
            if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                return Err("diharapkan ':' setelah key flow mapping".to_string());
            }
            self.pos += 1;
            let val = self.parse_val()?;
            map.insert(key, val);
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b',' {
                self.pos += 1;
                continue;
            }
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
                self.pos += 1;
                return Ok(Value::Object(map));
            }
            return Err("diharapkan ',' atau '}' di dalam flow mapping".to_string());
        }
    }
}

fn parse_inline_value(s: &str) -> Result<Value, String> {
    let t = s.trim();
    if t.starts_with('[') || t.starts_with('{') {
        let mut fp = FlowParser::new(t);
        let val = fp.parse_val()?;
        fp.skip_ws();
        if fp.pos != fp.bytes.len() {
            return Err(format!("token tak terduga di flow YAML: {}", &t[fp.pos..]));
        }
        Ok(val)
    } else {
        parse_scalar(t)
    }
}

fn is_seq_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn parse_block_scalar(lines: &[Line], idx: &mut usize, parent_indent: usize, header: &str) -> Result<Value, String> {
    let folded = header.starts_with('>');
    let strip = header.contains('-');
    let mut collected: Vec<String> = Vec::new();
    let mut block_indent: Option<usize> = None;

    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent <= parent_indent {
            break;
        }
        let base = *block_indent.get_or_insert(line.indent);
        if line.indent < base {
            break;
        }
        let extra = " ".repeat(line.indent - base);
        collected.push(format!("{}{}", extra, line.raw_after_indent.trim_end()));
        *idx += 1;
    }

    let mut out = if folded {
        collected.join(" ")
    } else {
        collected.join("\n")
    };
    if !strip && !out.is_empty() {
        out.push('\n');
    }
    Ok(Value::String(out))
}

fn parse_block(lines: &[Line], idx: &mut usize, min_indent: usize) -> Result<Value, String> {
    if *idx >= lines.len() {
        return Ok(Value::Null);
    }
    let base_indent = lines[*idx].indent;
    if base_indent < min_indent {
        return Ok(Value::Null);
    }

    if is_seq_item(&lines[*idx].text) {
        return parse_sequence(lines, idx, base_indent);
    }
    if split_key_value(&lines[*idx].text)?.is_some() {
        return parse_mapping(lines, idx, base_indent);
    }
    let val = parse_inline_value(&lines[*idx].text)
        .map_err(|e| format!("yaml baris {}: {}", lines[*idx].lineno, e))?;
    *idx += 1;
    Ok(val)
}

fn parse_sequence(lines: &[Line], idx: &mut usize, seq_indent: usize) -> Result<Value, String> {
    let mut arr = Vec::new();
    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent < seq_indent || !is_seq_item(&line.text) {
            break;
        }
        if line.indent > seq_indent {
            return Err(format!("yaml baris {}: indentasi item sequence tidak sejajar", line.lineno));
        }
        let rest = if line.text == "-" {
            ""
        } else {
            line.text[2..].trim_start()
        };
        let item_lineno = line.lineno;
        *idx += 1;

        if rest.is_empty() {
            if *idx < lines.len() && lines[*idx].indent > seq_indent {
                arr.push(parse_block(lines, idx, seq_indent + 1)?);
            } else {
                arr.push(Value::Null);
            }
            continue;
        }

        if let Some((k, v)) = split_key_value(rest).map_err(|e| format!("yaml baris {}: {}", item_lineno, e))? {
            // Inline mapping item inside sequence: `- name: foo\n  port: 80`
            let mut map = Map::new();
            let item_indent = seq_indent + 2;
            let first_val = if v == "|" || v == "|-" || v == "|+" || v == ">" || v == ">-" || v == ">+" {
                parse_block_scalar(lines, idx, seq_indent, &v)?
            } else if v.is_empty() {
                if *idx < lines.len() && (lines[*idx].indent > item_indent || (lines[*idx].indent == item_indent && is_seq_item(&lines[*idx].text))) {
                    parse_block(lines, idx, item_indent)?
                } else {
                    Value::Null
                }
            } else {
                parse_inline_value(&v).map_err(|e| format!("yaml baris {}: {}", item_lineno, e))?
            };
            map.insert(k, first_val);

            // Merge subsequent mapping keys at >= item_indent
            if *idx < lines.len() && lines[*idx].indent >= item_indent && !is_seq_item(&lines[*idx].text) {
                let extra_indent = lines[*idx].indent;
                if let Value::Object(rest_map) = parse_mapping(lines, idx, extra_indent)? {
                    for (ek, ev) in rest_map {
                        map.insert(ek, ev);
                    }
                }
            }
            arr.push(Value::Object(map));
        } else if is_seq_item(rest) {
            // Nested `- - x`
            let synthetic = Line {
                lineno: item_lineno,
                indent: seq_indent + 2,
                text: rest.to_string(),
                raw_after_indent: rest.to_string(),
            };
            let mut sub = vec![synthetic];
            while *idx < lines.len() && lines[*idx].indent >= seq_indent + 2 {
                sub.push(lines[*idx].clone());
                *idx += 1;
            }
            let mut si = 0usize;
            arr.push(parse_sequence(&sub, &mut si, seq_indent + 2)?);
        } else {
            let val = parse_inline_value(rest).map_err(|e| format!("yaml baris {}: {}", item_lineno, e))?;
            arr.push(val);
        }
    }
    Ok(Value::Array(arr))
}

fn parse_mapping(lines: &[Line], idx: &mut usize, map_indent: usize) -> Result<Value, String> {
    let mut map = Map::new();
    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent < map_indent {
            break;
        }
        if line.indent > map_indent {
            return Err(format!("yaml baris {}: indentasi mapping tidak sejajar", line.lineno));
        }
        if is_seq_item(&line.text) {
            break;
        }
        let Some((k, v)) = split_key_value(&line.text).map_err(|e| format!("yaml baris {}: {}", line.lineno, e))? else {
            return Err(format!("yaml baris {}: diharapkan pasangan 'key: value'", line.lineno));
        };
        let cur_lineno = line.lineno;
        *idx += 1;

        let val = if v == "|" || v == "|-" || v == "|+" || v == ">" || v == ">-" || v == ">+" {
            parse_block_scalar(lines, idx, map_indent, &v)?
        } else if v.is_empty() {
            if *idx < lines.len()
                && (lines[*idx].indent > map_indent
                    || (lines[*idx].indent == map_indent && is_seq_item(&lines[*idx].text)))
            {
                parse_block(lines, idx, map_indent)?
            } else {
                Value::Null
            }
        } else {
            parse_inline_value(&v).map_err(|e| format!("yaml baris {}: {}", cur_lineno, e))?
        };
        map.insert(k, val);
    }
    Ok(Value::Object(map))
}

pub fn parse_yaml_to_json(raw: &str) -> Result<Value, String> {
    let lines = preprocess(raw)?;
    if lines.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let mut idx = 0usize;
    let val = parse_block(&lines, &mut idx, 0)?;
    if idx < lines.len() {
        return Err(format!(
            "yaml baris {}: konten tak terduga di tingkat teratas",
            lines[idx].lineno
        ));
    }
    Ok(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yaml_mappings_sequences_flow_and_block_scalars() {
        let raw = r#"
---
# App config
name: mora-app
port: 8080
enabled: true
ratio: 0.75
note: null
tags: [ai, systems, "v0.5"]
meta: { env: prod, retries: 3 }
services:
  - name: api
    port: 3000
  - name: worker
    port: 3001
script: |-
  echo hello
  echo world
"#;
        let v = parse_yaml_to_json(raw).unwrap();
        assert_eq!(v["name"], "mora-app");
        assert_eq!(v["port"], 8080);
        assert_eq!(v["enabled"], true);
        assert_eq!(v["ratio"], 0.75);
        assert!(v["note"].is_null());
        assert_eq!(v["tags"][2], "v0.5");
        assert_eq!(v["meta"]["env"], "prod");
        assert_eq!(v["meta"]["retries"], 3);
        assert_eq!(v["services"][0]["name"], "api");
        assert_eq!(v["services"][1]["port"], 3001);
        assert_eq!(v["script"], "echo hello\necho world");
    }

    #[test]
    fn rejects_tabs_and_unclosed_flow() {
        assert!(parse_yaml_to_json("\tkey: 1").is_err());
        assert!(parse_yaml_to_json("items: [1, 2").is_err());
        assert!(parse_yaml_to_json("name: \"unclosed").is_err());
    }
}
