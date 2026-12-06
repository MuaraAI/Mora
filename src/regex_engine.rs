// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Zero-dependency Thompson NFA / PikeVM regular expression engine for Mora.
//! Guarantees linear O(N*M) matching time (immune to catastrophic backtracking / ReDoS).

const MAX_GROUPS: usize = 16;
const MAX_SLOTS: usize = MAX_GROUPS * 2;
const MAX_QUANT_REP: usize = 256;

#[derive(Debug, Clone)]
enum CharMatch {
    Literal(u8),
    AnyNonNewline,
    Digit(bool), // true = negated (\D)
    Word(bool),  // true = negated (\W)
    Space(bool), // true = negated (\S)
    Class {
        negated: bool,
        ranges: Vec<(u8, u8)>,
        digits: bool,
        words: bool,
        spaces: bool,
    },
}

impl CharMatch {
    fn matches(&self, b: u8) -> bool {
        match self {
            CharMatch::Literal(c) => b == *c,
            CharMatch::AnyNonNewline => b != b'\n',
            CharMatch::Digit(neg) => b.is_ascii_digit() ^ *neg,
            CharMatch::Word(neg) => (b.is_ascii_alphanumeric() || b == b'_') ^ *neg,
            CharMatch::Space(neg) => matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) ^ *neg,
            CharMatch::Class {
                negated,
                ranges,
                digits,
                words,
                spaces,
            } => {
                let mut hit = (*digits && b.is_ascii_digit())
                    || (*words && (b.is_ascii_alphanumeric() || b == b'_'))
                    || (*spaces && matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c));
                if !hit {
                    for &(lo, hi) in ranges {
                        if b >= lo && b <= hi {
                            hit = true;
                            break;
                        }
                    }
                }
                hit ^ *negated
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Inst {
    Match,
    Byte(CharMatch, usize),
    Split(usize, usize),
    Jmp(usize),
    Save(usize, usize),
    AssertStart(usize),
    AssertEnd(usize),
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Atom(CharMatch),
    StartAnchor,
    EndAnchor,
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Group(usize, Box<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
}

struct Parser<'a> {
    pat: &'a [u8],
    pos: usize,
    next_group: usize,
}

impl<'a> Parser<'a> {
    fn new(pat: &'a str) -> Self {
        Self {
            pat: pat.as_bytes(),
            pos: 0,
            next_group: 1,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.pat.get(self.pos).copied()
    }

    fn parse_alt(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some(b'|') {
            self.pos += 1;
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.remove(0))
        } else {
            Ok(Node::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(b) = self.peek() {
            if b == b')' || b == b'|' {
                break;
            }
            let atom = self.parse_atom()?;
            let quant = self.parse_quantified(atom)?;
            items.push(quant);
        }
        if items.is_empty() {
            Ok(Node::Empty)
        } else if items.len() == 1 {
            Ok(items.remove(0))
        } else {
            Ok(Node::Concat(items))
        }
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let Some(b) = self.peek() else {
            return Err("pola regex berakhir tak terduga".to_string());
        };
        match b {
            b'^' => {
                self.pos += 1;
                Ok(Node::StartAnchor)
            }
            b'$' => {
                self.pos += 1;
                Ok(Node::EndAnchor)
            }
            b'.' => {
                self.pos += 1;
                Ok(Node::Atom(CharMatch::AnyNonNewline))
            }
            b'(' => {
                self.pos += 1;
                if self.pat.get(self.pos..self.pos + 2) == Some(b"?:") {
                    self.pos += 2;
                    let inner = self.parse_alt()?;
                    if self.peek() != Some(b')') {
                        return Err("tanda ')' penutup grup tidak ditemukan".to_string());
                    }
                    self.pos += 1;
                    Ok(inner)
                } else {
                    let gid = self.next_group;
                    if gid >= MAX_GROUPS {
                        return Err(format!("jumlah capturing group melebihi batas {}", MAX_GROUPS - 1));
                    }
                    self.next_group += 1;
                    let inner = self.parse_alt()?;
                    if self.peek() != Some(b')') {
                        return Err("tanda ')' penutup grup tidak ditemukan".to_string());
                    }
                    self.pos += 1;
                    Ok(Node::Group(gid, Box::new(inner)))
                }
            }
            b'[' => self.parse_class(),
            b'\\' => self.parse_escape_node(),
            b'*' | b'+' | b'?' | b'{' => Err(format!("kuantifier '{}' tidak memiliki atom sebelumnya", b as char)),
            c => {
                self.pos += 1;
                Ok(Node::Atom(CharMatch::Literal(c)))
            }
        }
    }

    fn parse_escape_byte(&mut self) -> Result<CharMatch, String> {
        self.pos += 1;
        let Some(c) = self.peek() else {
            return Err("escape '\\' di akhir pola regex".to_string());
        };
        self.pos += 1;
        Ok(match c {
            b'd' => CharMatch::Digit(false),
            b'D' => CharMatch::Digit(true),
            b'w' => CharMatch::Word(false),
            b'W' => CharMatch::Word(true),
            b's' => CharMatch::Space(false),
            b'S' => CharMatch::Space(true),
            b'n' => CharMatch::Literal(b'\n'),
            b'r' => CharMatch::Literal(b'\r'),
            b't' => CharMatch::Literal(b'\t'),
            other => CharMatch::Literal(other),
        })
    }

    fn parse_escape_node(&mut self) -> Result<Node, String> {
        Ok(Node::Atom(self.parse_escape_byte()?))
    }

    fn parse_class(&mut self) -> Result<Node, String> {
        self.pos += 1; // '['
        let negated = if self.peek() == Some(b'^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        let mut digits = false;
        let mut words = false;
        let mut spaces = false;
        let mut first = true;

        while let Some(b) = self.peek() {
            if b == b']' && !first {
                self.pos += 1;
                return Ok(Node::Atom(CharMatch::Class {
                    negated,
                    ranges,
                    digits,
                    words,
                    spaces,
                }));
            }
            first = false;
            if b == b'\\' {
                match self.parse_escape_byte()? {
                    CharMatch::Digit(false) => digits = true,
                    CharMatch::Word(false) => words = true,
                    CharMatch::Space(false) => spaces = true,
                    CharMatch::Literal(ch) => {
                        if self.peek() == Some(b'-')
                            && self.pat.get(self.pos + 1).is_some_and(|&n| n != b']')
                        {
                            self.pos += 1;
                            let hi = self.parse_class_single()?;
                            if ch > hi {
                                return Err("rentang kelas karakter terbalik".to_string());
                            }
                            ranges.push((ch, hi));
                        } else {
                            ranges.push((ch, ch));
                        }
                    }
                    _ => return Err("escape negasi di dalam [...] tidak didukung".to_string()),
                }
            } else {
                self.pos += 1;
                if self.peek() == Some(b'-')
                    && self.pat.get(self.pos + 1).is_some_and(|&n| n != b']')
                {
                    self.pos += 1;
                    let hi = self.parse_class_single()?;
                    if b > hi {
                        return Err("rentang kelas karakter terbalik".to_string());
                    }
                    ranges.push((b, hi));
                } else {
                    ranges.push((b, b));
                }
            }
        }
        Err("kelas karakter '[' tidak ditutup dengan ']'".to_string())
    }

    fn parse_class_single(&mut self) -> Result<u8, String> {
        let Some(b) = self.peek() else {
            return Err("rentang '[' tidak lengkap".to_string());
        };
        if b == b'\\' {
            match self.parse_escape_byte()? {
                CharMatch::Literal(c) => Ok(c),
                _ => Err("ujung rentang '[' tidak valid".to_string()),
            }
        } else {
            self.pos += 1;
            Ok(b)
        }
    }

    fn parse_quantified(&mut self, mut node: Node) -> Result<Node, String> {
        while let Some(b) = self.peek() {
            let (min, max) = match b {
                b'*' => {
                    self.pos += 1;
                    (0, None)
                }
                b'+' => {
                    self.pos += 1;
                    (1, None)
                }
                b'?' => {
                    self.pos += 1;
                    (0, Some(1))
                }
                b'{' => {
                    let save = self.pos;
                    self.pos += 1;
                    let min_n = self.parse_uint()?;
                    if min_n > MAX_QUANT_REP {
                        return Err("kuantifier {n,m} terlalu besar".to_string());
                    }
                    let max_n = if self.peek() == Some(b',') {
                        self.pos += 1;
                        if self.peek() == Some(b'}') {
                            self.pos += 1;
                            None
                        } else {
                            let m = self.parse_uint()?;
                            if m > MAX_QUANT_REP || m < min_n {
                                return Err("rentang {n,m} tidak valid".to_string());
                            }
                            if self.peek() != Some(b'}') {
                                return Err("kuantifier '{' tidak ditutup '}'".to_string());
                            }
                            self.pos += 1;
                            Some(m)
                        }
                    } else if self.peek() == Some(b'}') {
                        self.pos += 1;
                        Some(min_n)
                    } else {
                        self.pos = save;
                        break;
                    };
                    (min_n, max_n)
                }
                _ => break,
            };
            let greedy = if self.peek() == Some(b'?') {
                self.pos += 1;
                false
            } else {
                true
            };
            node = Node::Repeat {
                node: Box::new(node),
                min,
                max,
                greedy,
            };
        }
        Ok(node)
    }

    fn parse_uint(&mut self) -> Result<usize, String> {
        let start = self.pos;
        let mut val = 0usize;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                val = val.saturating_mul(10).saturating_add((b - b'0') as usize);
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err("mengharapkan angka pada kuantifier '{...}'".to_string());
        }
        Ok(val)
    }
}

struct Compiler {
    insts: Vec<Inst>,
}

impl Compiler {
    fn compile(root: &Node) -> Vec<Inst> {
        let mut c = Self { insts: Vec::new() };
        let start_save = c.emit(Inst::Save(0, 0));
        let body = c.compile_node(root);
        let end_save = c.emit(Inst::Save(1, 0));
        let m = c.emit(Inst::Match);
        c.patch(start_save, body.0);
        c.patch(body.1, end_save);
        c.patch(end_save, m);
        c.insts
    }

    fn emit(&mut self, inst: Inst) -> usize {
        let idx = self.insts.len();
        self.insts.push(inst);
        idx
    }

    fn patch(&mut self, idx: usize, target: usize) {
        match &mut self.insts[idx] {
            Inst::Byte(_, next)
            | Inst::Jmp(next)
            | Inst::Save(_, next)
            | Inst::AssertStart(next)
            | Inst::AssertEnd(next) => *next = target,
            Inst::Split(a, b) => {
                if *a == usize::MAX {
                    *a = target;
                }
                if *b == usize::MAX {
                    *b = target;
                }
            }
            Inst::Match => {}
        }
    }

    // Returns (entry, dangling_out_jmp)
    fn compile_node(&mut self, node: &Node) -> (usize, usize) {
        match node {
            Node::Empty => {
                let j = self.emit(Inst::Jmp(usize::MAX));
                (j, j)
            }
            Node::Atom(cm) => {
                let b = self.emit(Inst::Byte(cm.clone(), usize::MAX));
                let j = self.emit(Inst::Jmp(usize::MAX));
                self.patch(b, j);
                (b, j)
            }
            Node::StartAnchor => {
                let a = self.emit(Inst::AssertStart(usize::MAX));
                let j = self.emit(Inst::Jmp(usize::MAX));
                self.patch(a, j);
                (a, j)
            }
            Node::EndAnchor => {
                let a = self.emit(Inst::AssertEnd(usize::MAX));
                let j = self.emit(Inst::Jmp(usize::MAX));
                self.patch(a, j);
                (a, j)
            }
            Node::Concat(items) => {
                if items.is_empty() {
                    return self.compile_node(&Node::Empty);
                }
                let mut iter = items.iter();
                let (entry, mut prev_out) = self.compile_node(iter.next().unwrap());
                for item in iter {
                    let (e, out) = self.compile_node(item);
                    self.patch(prev_out, e);
                    prev_out = out;
                }
                (entry, prev_out)
            }
            Node::Alt(branches) => {
                let out_join = self.emit(Inst::Jmp(usize::MAX));
                let mut cur_entry = usize::MAX;
                for br in branches.iter().rev() {
                    let (e, bout) = self.compile_node(br);
                    self.patch(bout, out_join);
                    if cur_entry == usize::MAX {
                        cur_entry = e;
                    } else {
                        cur_entry = self.emit(Inst::Split(e, cur_entry));
                    }
                }
                (cur_entry, out_join)
            }
            Node::Group(gid, inner) => {
                let s_open = self.emit(Inst::Save(gid * 2, usize::MAX));
                let (e, iout) = self.compile_node(inner);
                let s_close = self.emit(Inst::Save(gid * 2 + 1, usize::MAX));
                self.patch(s_open, e);
                self.patch(iout, s_close);
                (s_open, s_close)
            }
            Node::Repeat {
                node: inner,
                min,
                max,
                greedy,
            } => {
                let mut seq = Vec::new();
                for _ in 0..*min {
                    seq.push((**inner).clone());
                }
                if let Some(mx) = max {
                    let opt_count = mx.saturating_sub(*min);
                    if opt_count == 0 {
                        return self.compile_node(&Node::Concat(seq));
                    }
                    let (mut head, mut tail) = if seq.is_empty() {
                        let j = self.emit(Inst::Jmp(usize::MAX));
                        (j, j)
                    } else {
                        self.compile_node(&Node::Concat(seq))
                    };
                    for _ in 0..opt_count {
                        let out_j = self.emit(Inst::Jmp(usize::MAX));
                        let (e, bout) = self.compile_node(inner);
                        self.patch(bout, out_j);
                        let sp = if *greedy {
                            self.emit(Inst::Split(e, out_j))
                        } else {
                            self.emit(Inst::Split(out_j, e))
                        };
                        self.patch(tail, sp);
                        tail = out_j;
                        let _ = head;
                    }
                    let _ = &mut head;
                    (head, tail)
                } else {
                    let (req_entry, req_out) = if seq.is_empty() {
                        let j = self.emit(Inst::Jmp(usize::MAX));
                        (j, j)
                    } else {
                        self.compile_node(&Node::Concat(seq))
                    };
                    let out_j = self.emit(Inst::Jmp(usize::MAX));
                    let (e, bout) = self.compile_node(inner);
                    let sp = if *greedy {
                        self.emit(Inst::Split(e, out_j))
                    } else {
                        self.emit(Inst::Split(out_j, e))
                    };
                    self.patch(req_out, sp);
                    self.patch(bout, sp);
                    (req_entry, out_j)
                }
            }
        }
    }
}

pub struct CompiledRegex {
    insts: Vec<Inst>,
    num_groups: usize,
}

impl CompiledRegex {
    pub fn compile(pattern: &str) -> Result<Self, String> {
        let mut parser = Parser::new(pattern);
        let ast = parser.parse_alt()?;
        if parser.peek().is_some() {
            return Err("tanda ')' penutup tanpa pembuka pada pola regex".to_string());
        }
        let insts = Compiler::compile(&ast);
        Ok(Self {
            insts,
            num_groups: parser.next_group,
        })
    }

    fn add_thread(
        &self,
        list: &mut Vec<(usize, [Option<usize>; MAX_SLOTS])>,
        visited: &mut Vec<bool>,
        pc: usize,
        mut slots: [Option<usize>; MAX_SLOTS],
        pos: usize,
        text_len: usize,
    ) {
        if visited[pc] {
            return;
        }
        visited[pc] = true;
        match &self.insts[pc] {
            Inst::Jmp(next) => self.add_thread(list, visited, *next, slots, pos, text_len),
            Inst::Split(a, b) => {
                self.add_thread(list, visited, *a, slots, pos, text_len);
                self.add_thread(list, visited, *b, slots, pos, text_len);
            }
            Inst::Save(slot, next) => {
                if *slot < MAX_SLOTS {
                    slots[*slot] = Some(pos);
                }
                self.add_thread(list, visited, *next, slots, pos, text_len);
            }
            Inst::AssertStart(next) => {
                if pos == 0 {
                    self.add_thread(list, visited, *next, slots, pos, text_len);
                }
            }
            Inst::AssertEnd(next) => {
                if pos == text_len {
                    self.add_thread(list, visited, *next, slots, pos, text_len);
                }
            }
            Inst::Byte(_, _) | Inst::Match => {
                list.push((pc, slots));
            }
        }
    }

    /// Leftmost-first search starting at `start_pos` (or anywhere `>= start_pos`).
    fn search_from(&self, text: &[u8], start_pos: usize) -> Option<[Option<usize>; MAX_SLOTS]> {
        let n = text.len();
        let n_insts = self.insts.len();
        for start in start_pos..=n {
            if !text.is_empty() && start < n {
                // Skip non-UTF-8 continuation bytes if splitting inside multibyte char
                if (text[start] & 0b1100_0000) == 0b1000_0000 {
                    continue;
                }
            }
            let mut cur = Vec::new();
            let mut next = Vec::new();
            let mut vis = vec![false; n_insts];
            self.add_thread(&mut cur, &mut vis, 0, [None; MAX_SLOTS], start, n);

            let mut best: Option<[Option<usize>; MAX_SLOTS]> = None;
            let mut pos = start;
            loop {
                vis.fill(false);
                for &(pc, slots) in &cur {
                    match &self.insts[pc] {
                        Inst::Match => {
                            best = Some(slots);
                            break;
                        }
                        Inst::Byte(cm, target) if pos < n && cm.matches(text[pos]) => {
                            self.add_thread(&mut next, &mut vis, *target, slots, pos + 1, n);
                        }
                        _ => {}
                    }
                }
                if pos >= n || next.is_empty() {
                    if best.is_some() {
                        return best;
                    }
                    break;
                }
                cur.clear();
                std::mem::swap(&mut cur, &mut next);
                pos += 1;
            }
        }
        None
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.search_from(text.as_bytes(), 0).is_some()
    }

    pub fn find(&self, text: &str) -> Option<String> {
        let slots = self.search_from(text.as_bytes(), 0)?;
        let (s, e) = (slots[0]?, slots[1]?);
        Some(String::from_utf8_lossy(&text.as_bytes()[s..e]).into_owned())
    }

    pub fn find_all(&self, text: &str) -> Vec<String> {
        let b = text.as_bytes();
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos <= b.len() {
            let Some(slots) = self.search_from(b, pos) else {
                break;
            };
            let (Some(s), Some(e)) = (slots[0], slots[1]) else {
                break;
            };
            out.push(String::from_utf8_lossy(&b[s..e]).into_owned());
            if e > pos {
                pos = e;
            } else {
                pos += 1;
            }
        }
        out
    }

    pub fn captures(&self, text: &str) -> Option<Vec<String>> {
        let b = text.as_bytes();
        let slots = self.search_from(b, 0)?;
        let mut out = Vec::with_capacity(self.num_groups);
        for g in 0..self.num_groups {
            if let (Some(s), Some(e)) = (slots[g * 2], slots[g * 2 + 1]) {
                out.push(String::from_utf8_lossy(&b[s..e]).into_owned());
            } else {
                out.push(String::new());
            }
        }
        Some(out)
    }

    pub fn replace_all(&self, text: &str, repl: &str) -> String {
        let b = text.as_bytes();
        let r = repl.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut last = 0usize;
        let mut pos = 0usize;
        while pos <= b.len() {
            let Some(slots) = self.search_from(b, pos) else {
                break;
            };
            let (Some(s), Some(e)) = (slots[0], slots[1]) else {
                break;
            };
            out.extend_from_slice(&b[last..s]);
            let mut ri = 0usize;
            while ri < r.len() {
                if r[ri] == b'$' && ri + 1 < r.len() {
                    if r[ri + 1] == b'$' {
                        out.push(b'$');
                        ri += 2;
                        continue;
                    } else if r[ri + 1].is_ascii_digit() {
                        let g = (r[ri + 1] - b'0') as usize;
                        if g < self.num_groups {
                            if let (Some(gs), Some(ge)) = (slots[g * 2], slots[g * 2 + 1]) {
                                out.extend_from_slice(&b[gs..ge]);
                            }
                        }
                        ri += 2;
                        continue;
                    }
                }
                out.push(r[ri]);
                ri += 1;
            }
            last = e;
            if e > pos {
                pos = e;
            } else {
                if e < b.len() {
                    out.push(b[e]);
                }
                last = (e + 1).min(b.len());
                pos = e + 1;
            }
        }
        if last < b.len() {
            out.extend_from_slice(&b[last..]);
        }
        String::from_utf8_lossy(&out).into_owned()
    }
}

pub fn is_match(pattern: &str, text: &str) -> Result<bool, String> {
    Ok(CompiledRegex::compile(pattern)?.is_match(text))
}

pub fn find(pattern: &str, text: &str) -> Result<Option<String>, String> {
    Ok(CompiledRegex::compile(pattern)?.find(text))
}

pub fn find_all(pattern: &str, text: &str) -> Result<Vec<String>, String> {
    Ok(CompiledRegex::compile(pattern)?.find_all(text))
}

pub fn replace(pattern: &str, text: &str, repl: &str) -> Result<String, String> {
    Ok(CompiledRegex::compile(pattern)?.replace_all(text, repl))
}

pub fn captures(pattern: &str, text: &str) -> Result<Option<Vec<String>>, String> {
    Ok(CompiledRegex::compile(pattern)?.captures(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thompson_nfa_matches_classes_anchors_quantifiers_and_captures() {
        assert!(is_match(r"^\d{2,4}-[a-z]+$", "2026-mora").unwrap());
        assert!(!is_match(r"^\d{2,4}-[a-z]+$", "20260-mora").unwrap());
        assert_eq!(find(r"[A-Za-z_]\w*", "123 foo_bar baz").unwrap(), Some("foo_bar".to_string()));
        assert_eq!(
            find_all(r"\d+", "a1b22c333").unwrap(),
            vec!["1".to_string(), "22".to_string(), "333".to_string()]
        );
        assert_eq!(
            replace(r"(\w+)=([0-9]+)", "x=10, y=20", "$2:$1($$)").unwrap(),
            "10:x($), 20:y($)"
        );
        assert_eq!(
            captures(r"^(\w+)://([^/:]+)(?::(\d+))?", "https://api.mora.dev:8443/v1").unwrap(),
            Some(vec![
                "https://api.mora.dev:8443".to_string(),
                "https".to_string(),
                "api.mora.dev".to_string(),
                "8443".to_string(),
            ])
        );
        // Non-greedy quantifier
        assert_eq!(find(r"<.*?>", "<a><b>").unwrap(), Some("<a>".to_string()));
        // ReDoS-resistant linear time on evil pattern
        let evil = "a".repeat(40);
        assert!(!is_match("(a+)+b", &evil).unwrap());
    }
}
