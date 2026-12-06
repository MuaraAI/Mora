// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
//
// Zero-allocation 8-byte Compact Token Lexer (Models #17 SoA/64B alignment, #22 Arena, #48 Branchless LUT).
// Every token fits in 8 bytes (8 tokens per 64-byte L1 cache line) with ZERO String heap allocations.

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactKind {
    Ident = 0,
    Int = 1,
    Float = 2,
    Str = 3,
    KwFn = 4,
    KwExtern = 5,
    KwImport = 6,
    KwLet = 7,
    KwVar = 8,
    KwIf = 9,
    KwElse = 10,
    KwFor = 11,
    KwIn = 12,
    KwWhile = 13,
    KwReturn = 14,
    KwBreak = 15,
    KwContinue = 16,
    KwSchema = 17,
    KwEnum = 18,
    KwImpl = 19,
    KwMatch = 20,
    KwTry = 21,
    KwCatch = 22,
    KwSpawn = 23,
    KwTrue = 24,
    KwFalse = 25,
    Punct = 26,
    Newline = 27,
    Eof = 28,
}

/// 8-byte cache-aligned token (8 tokens fit in a single 64-byte L1 cache line; 0 heap allocs).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactToken {
    pub start: u32,
    pub len: u16,
    pub kind: CompactKind,
    pub sub: u8,
}

const _: () = assert!(std::mem::size_of::<CompactToken>() == 8);

const C_WS: u8 = 1 << 0;
const C_ID_START: u8 = 1 << 1;
const C_ID_CONT: u8 = 1 << 2;
const C_DIGIT: u8 = 1 << 3;

#[repr(align(64))]
struct Lut([u8; 256]);

const LUT: Lut = {
    let mut t = [0u8; 256];
    t[b' ' as usize] |= C_WS;
    t[b'\t' as usize] |= C_WS;
    t[b'\r' as usize] |= C_WS;
    t[b'_' as usize] |= C_ID_START | C_ID_CONT;
    let mut b = b'0';
    while b <= b'9' {
        t[b as usize] |= C_DIGIT | C_ID_CONT;
        b += 1;
    }
    let mut b = b'A';
    while b <= b'Z' {
        t[b as usize] |= C_ID_START | C_ID_CONT;
        b += 1;
    }
    let mut b = b'a';
    while b <= b'z' {
        t[b as usize] |= C_ID_START | C_ID_CONT;
        b += 1;
    }
    Lut(t)
};

#[inline(always)]
fn classify_ident(bytes: &[u8]) -> CompactKind {
    match bytes.len() {
        2 => match bytes {
            b"fn" => CompactKind::KwFn,
            b"if" => CompactKind::KwIf,
            b"in" => CompactKind::KwIn,
            _ => CompactKind::Ident,
        },
        3 => match bytes {
            b"let" => CompactKind::KwLet,
            b"var" => CompactKind::KwVar,
            b"for" => CompactKind::KwFor,
            b"try" => CompactKind::KwTry,
            _ => CompactKind::Ident,
        },
        4 => match bytes {
            b"else" => CompactKind::KwElse,
            b"enum" => CompactKind::KwEnum,
            b"impl" => CompactKind::KwImpl,
            b"true" => CompactKind::KwTrue,
            _ => CompactKind::Ident,
        },
        5 => match bytes {
            b"while" => CompactKind::KwWhile,
            b"break" => CompactKind::KwBreak,
            b"match" => CompactKind::KwMatch,
            b"catch" => CompactKind::KwCatch,
            b"spawn" => CompactKind::KwSpawn,
            b"false" => CompactKind::KwFalse,
            _ => CompactKind::Ident,
        },
        6 => match bytes {
            b"return" => CompactKind::KwReturn,
            b"schema" => CompactKind::KwSchema,
            b"extern" => CompactKind::KwExtern,
            b"import" => CompactKind::KwImport,
            _ => CompactKind::Ident,
        },
        8 if bytes == b"continue" => CompactKind::KwContinue,
        _ => CompactKind::Ident,
    }
}

/// Zero-allocation compact lexer: writes 8-byte tokens into caller's reusable `Vec` (0 heap allocs when reused).
pub fn lex_compact_into(src: &[u8], out: &mut Vec<CompactToken>) {
    out.clear();
    let needed = src.len() / 4 + 16;
    if out.capacity() < needed {
        out.reserve(needed - out.len());
    }
    let len = src.len();
    let mut i = 0usize;
    while i < len {
        let b = src[i];
        let cls = LUT.0[b as usize];
        if (cls & C_WS) != 0 {
            i += 1;
            while i < len && (LUT.0[src[i] as usize] & C_WS) != 0 {
                i += 1;
            }
            continue;
        }
        if (cls & C_ID_START) != 0 {
            let start = i;
            i += 1;
            while i < len && (LUT.0[src[i] as usize] & C_ID_CONT) != 0 {
                i += 1;
            }
            let kind = classify_ident(&src[start..i]);
            out.push(CompactToken {
                start: start as u32,
                len: (i - start) as u16,
                kind,
                sub: 0,
            });
            continue;
        }
        if (cls & C_DIGIT) != 0 {
            let start = i;
            i += 1;
            let mut is_float = false;
            while i < len && ((LUT.0[src[i] as usize] & C_ID_CONT) != 0) {
                i += 1;
            }
            if i + 1 < len && src[i] == b'.' && (LUT.0[src[i + 1] as usize] & C_DIGIT) != 0 {
                is_float = true;
                i += 2;
                while i < len && (LUT.0[src[i] as usize] & C_ID_CONT) != 0 {
                    i += 1;
                }
            }
            out.push(CompactToken {
                start: start as u32,
                len: (i - start) as u16,
                kind: if is_float { CompactKind::Float } else { CompactKind::Int },
                sub: 0,
            });
            continue;
        }
        match b {
            b'\n' => {
                out.push(CompactToken {
                    start: i as u32,
                    len: 1,
                    kind: CompactKind::Newline,
                    sub: b'\n',
                });
                i += 1;
            }
            b'/' if i + 1 < len && src[i + 1] == b'/' => {
                i += 2;
                while i < len && src[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < len && src[i + 1] == b'*' => {
                i += 2;
                let mut depth = 1u32;
                while i < len && depth > 0 {
                    if i + 1 < len && src[i] == b'/' && src[i + 1] == b'*' {
                        i += 2;
                        depth += 1;
                    } else if i + 1 < len && src[i] == b'*' && src[i + 1] == b'/' {
                        i += 2;
                        depth -= 1;
                    } else {
                        i += 1;
                    }
                }
            }
            b'"' => {
                let start = i;
                i += 1;
                while i < len {
                    match src[i] {
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\\' if i + 1 < len => i += 2,
                        b'\n' => break,
                        _ => i += 1,
                    }
                }
                out.push(CompactToken {
                    start: start as u32,
                    len: (i - start) as u16,
                    kind: CompactKind::Str,
                    sub: 0,
                });
            }
            _ => {
                let start = i;
                i += 1;
                if i < len {
                    let n = src[i];
                    if matches!(
                        (b, n),
                        (b'=', b'=')
                            | (b'=', b'>')
                            | (b'!', b'=')
                            | (b'<', b'=')
                            | (b'>', b'=')
                            | (b'-', b'>')
                            | (b'&', b'&')
                            | (b'|', b'|')
                            | (b':', b':')
                            | (b'.', b'.')
                    ) {
                        i += 1;
                    }
                }
                out.push(CompactToken {
                    start: start as u32,
                    len: (i - start) as u16,
                    kind: CompactKind::Punct,
                    sub: b,
                });
            }
        }
    }
    out.push(CompactToken {
        start: len as u32,
        len: 0,
        kind: CompactKind::Eof,
        sub: 0,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_lexer_zero_alloc_tokenizes_mora_snippet() {
        let src = b"fn add(a: i64, b: i64) -> i64 { return a + b }\n";
        let mut toks = Vec::new();
        lex_compact_into(src, &mut toks);
        assert_eq!(toks[0].kind, CompactKind::KwFn);
        assert_eq!(toks[1].kind, CompactKind::Ident);
        assert_eq!(&src[toks[1].start as usize..(toks[1].start as usize + toks[1].len as usize)], b"add");
        assert_eq!(toks.last().unwrap().kind, CompactKind::Eof);
    }
}
