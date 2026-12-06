// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Zero-dependency RFC 1951 DEFLATE, RFC 1952 Gzip, and PKZIP archive utilities.

use std::collections::HashMap;

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

struct BitWriter {
    buf: Vec<u8>,
    bit_buf: u64,
    bit_cnt: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            buf: Vec::new(),
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    #[inline]
    fn write_bits(&mut self, val: u32, n: u32) {
        self.bit_buf |= (val as u64) << self.bit_cnt;
        self.bit_cnt += n;
        while self.bit_cnt >= 8 {
            self.buf.push((self.bit_buf & 0xFF) as u8);
            self.bit_buf >>= 8;
            self.bit_cnt -= 8;
        }
    }

    #[inline]
    fn write_bits_msb(&mut self, code: u32, len: u32) {
        let mut rev = 0u32;
        for i in 0..len {
            if (code >> (len - 1 - i)) & 1 != 0 {
                rev |= 1 << i;
            }
        }
        self.write_bits(rev, len);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bit_cnt > 0 {
            self.buf.push((self.bit_buf & 0xFF) as u8);
        }
        self.buf
    }
}

fn deflate_stored(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return vec![0x01, 0x00, 0x00, 0xFF, 0xFF];
    }
    let mut out = Vec::with_capacity(data.len() + 5 * (data.len() / 65535 + 1));
    let mut off = 0usize;
    while off < data.len() {
        let chunk = (data.len() - off).min(65535);
        let bfinal = if off + chunk == data.len() { 1u8 } else { 0u8 };
        out.push(bfinal);
        let len = chunk as u16;
        let nlen = !len;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(&data[off..off + chunk]);
        off += chunk;
    }
    out
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
    13, 13,
];

#[inline]
fn emit_fixed_lit(bw: &mut BitWriter, sym: u32) {
    if sym <= 143 {
        bw.write_bits_msb(0x30 + sym, 8);
    } else if sym <= 255 {
        bw.write_bits_msb(0x190 + (sym - 144), 9);
    } else if sym <= 279 {
        bw.write_bits_msb(sym - 256, 7);
    } else {
        bw.write_bits_msb(0xC0 + (sym - 280), 8);
    }
}

fn emit_fixed_match(bw: &mut BitWriter, length: usize, distance: usize) {
    let mut lidx = 0usize;
    while lidx + 1 < LEN_BASE.len() && (LEN_BASE[lidx + 1] as usize) <= length {
        lidx += 1;
    }
    emit_fixed_lit(bw, 257 + lidx as u32);
    let lex = LEN_EXTRA[lidx] as u32;
    if lex > 0 {
        bw.write_bits((length - LEN_BASE[lidx] as usize) as u32, lex);
    }

    let mut didx = 0usize;
    while didx + 1 < DIST_BASE.len() && (DIST_BASE[didx + 1] as usize) <= distance {
        didx += 1;
    }
    bw.write_bits_msb(didx as u32, 5);
    let dex = DIST_EXTRA[didx] as u32;
    if dex > 0 {
        bw.write_bits((distance - DIST_BASE[didx] as usize) as u32, dex);
    }
}

pub fn deflate_compress(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return deflate_stored(data);
    }
    let mut bw = BitWriter::new();
    bw.write_bits(1, 1); // BFINAL = 1
    bw.write_bits(1, 2); // BTYPE = 01 (Fixed Huffman)

    const HASH_BITS: usize = 15;
    const HASH_SIZE: usize = 1 << HASH_BITS;
    let mut head = vec![-1i32; HASH_SIZE];
    let mut prev = vec![-1i32; data.len()];

    let hash3 = |p: usize| -> usize {
        (((data[p] as usize) << 10) ^ ((data[p + 1] as usize) << 5) ^ (data[p + 2] as usize))
            & (HASH_SIZE - 1)
    };

    let mut pos = 0usize;
    while pos < data.len() {
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        if pos + 3 <= data.len() {
            let h = hash3(pos);
            let mut cur = head[h];
            prev[pos] = cur;
            head[h] = pos as i32;

            let mut steps = 0usize;
            while cur >= 0 && steps < 32 {
                let cpos = cur as usize;
                let dist = pos - cpos;
                if dist == 0 || dist > 32768 {
                    break;
                }
                let max_l = (data.len() - pos).min(258);
                if max_l >= 3
                    && (best_len < 3 || data[cpos + best_len.min(max_l - 1)] == data[pos + best_len.min(max_l - 1)])
                {
                    let mut mlen = 0usize;
                    while mlen < max_l && data[cpos + mlen] == data[pos + mlen] {
                        mlen += 1;
                    }
                    if mlen >= 3 && mlen > best_len {
                        best_len = mlen;
                        best_dist = dist;
                        if mlen == 258 {
                            break;
                        }
                    }
                }
                cur = prev[cpos];
                steps += 1;
            }
        }

        if best_len >= 3 {
            emit_fixed_match(&mut bw, best_len, best_dist);
            let end = (pos + best_len).min(data.len());
            for (p, slot) in prev.iter_mut().enumerate().take(end).skip(pos + 1) {
                if p + 3 <= data.len() {
                    let h = hash3(p);
                    *slot = head[h];
                    head[h] = p as i32;
                }
            }
            pos += best_len;
        } else {
            emit_fixed_lit(&mut bw, data[pos] as u32);
            pos += 1;
        }
    }
    emit_fixed_lit(&mut bw, 256); // End-of-block

    let fixed = bw.finish();
    let stored = deflate_stored(data);
    if stored.len() < fixed.len() {
        stored
    } else {
        fixed
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_cnt: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    fn ensure(&mut self, n: u32) -> Result<(), String> {
        while self.bit_cnt < n {
            if self.byte_pos >= self.data.len() {
                return Err("deflate: data terpotong tak terduga".to_string());
            }
            self.bit_buf |= (self.data[self.byte_pos] as u64) << self.bit_cnt;
            self.byte_pos += 1;
            self.bit_cnt += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_cnt % 8;
        self.bit_buf >>= drop;
        self.bit_cnt -= drop;
        // Return unread whole bytes back to byte_pos
        let whole = (self.bit_cnt / 8) as usize;
        self.byte_pos -= whole;
        self.bit_buf = 0;
        self.bit_cnt = 0;
    }

    fn read_u16_aligned(&mut self) -> Result<u16, String> {
        if self.byte_pos + 2 > self.data.len() {
            return Err("deflate: stored block terpotong".to_string());
        }
        let v = u16::from_le_bytes([self.data[self.byte_pos], self.data[self.byte_pos + 1]]);
        self.byte_pos += 2;
        Ok(v)
    }
}

struct HuffTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn build(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l as usize > 15 {
                return Err("deflate: panjang kode Huffman > 15".to_string());
            }
            if l > 0 {
                counts[l as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..=15 {
            offsets[bits] = total;
            total += counts[bits];
        }
        let mut symbols = vec![0u16; total as usize];
        for (sym, &l) in lengths.iter().enumerate() {
            if l > 0 {
                let idx = offsets[l as usize] as usize;
                offsets[l as usize] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..=15 {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("deflate: kode Huffman tidak valid".to_string())
    }
}

fn fixed_tables() -> Result<(HuffTable, HuffTable), String> {
    let mut lit_lens = vec![0u8; 288];
    for l in &mut lit_lens[0..=143] {
        *l = 8;
    }
    for l in &mut lit_lens[144..=255] {
        *l = 9;
    }
    for l in &mut lit_lens[256..=279] {
        *l = 7;
    }
    for l in &mut lit_lens[280..=287] {
        *l = 8;
    }
    let dist_lens = vec![5u8; 32];
    Ok((HuffTable::build(&lit_lens)?, HuffTable::build(&dist_lens)?))
}

fn dynamic_tables(br: &mut BitReader<'_>) -> Result<(HuffTable, HuffTable), String> {
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = br.read_bits(5)? as usize + 257;
    let hdist = br.read_bits(5)? as usize + 1;
    let hclen = br.read_bits(4)? as usize + 4;

    let mut cl_lens = [0u8; 19];
    for i in 0..hclen {
        cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
    }
    let cl_table = HuffTable::build(&cl_lens)?;

    let total = hlit + hdist;
    let mut lens = Vec::with_capacity(total);
    while lens.len() < total {
        let sym = cl_table.decode(br)? as usize;
        match sym {
            0..=15 => lens.push(sym as u8),
            16 => {
                let prev = *lens
                    .last()
                    .ok_or_else(|| "deflate: RLE 16 tanpa simbol sebelumnya".to_string())?;
                let rep = br.read_bits(2)? as usize + 3;
                for _ in 0..rep {
                    lens.push(prev);
                }
            }
            17 => {
                let rep = br.read_bits(3)? as usize + 3;
                lens.resize(lens.len() + rep, 0);
            }
            18 => {
                let rep = br.read_bits(7)? as usize + 11;
                lens.resize(lens.len() + rep, 0);
            }
            _ => return Err("deflate: kode panjang Huffman tidak valid".to_string()),
        }
    }
    if lens.len() != total {
        return Err("deflate: panjang tabel dinamis melebihi batas".to_string());
    }
    Ok((
        HuffTable::build(&lens[..hlit])?,
        HuffTable::build(&lens[hlit..])?,
    ))
}

const MAX_DECOMPRESS_BYTES: usize = 64 * 1024 * 1024;

pub fn deflate_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut br = BitReader::new(data);
    let mut out = Vec::new();
    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                br.align_byte();
                let len = br.read_u16_aligned()?;
                let nlen = br.read_u16_aligned()?;
                if len != !nlen {
                    return Err("deflate: checksum LEN/NLEN stored block tidak cocok".to_string());
                }
                let n = len as usize;
                if br.byte_pos + n > br.data.len() {
                    return Err("deflate: stored block melebihi ukuran input".to_string());
                }
                if out.len().saturating_add(n) > MAX_DECOMPRESS_BYTES {
                    return Err("deflate: output melebihi batas 64 MiB".to_string());
                }
                out.extend_from_slice(&br.data[br.byte_pos..br.byte_pos + n]);
                br.byte_pos += n;
            }
            1 | 2 => {
                let (lit_tbl, dist_tbl) = if btype == 1 {
                    fixed_tables()?
                } else {
                    dynamic_tables(&mut br)?
                };
                loop {
                    let sym = lit_tbl.decode(&mut br)? as usize;
                    if sym < 256 {
                        if out.len() >= MAX_DECOMPRESS_BYTES {
                            return Err("deflate: output melebihi batas 64 MiB".to_string());
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let lidx = sym - 257;
                        if lidx >= LEN_BASE.len() {
                            return Err("deflate: kode panjang tidak valid".to_string());
                        }
                        let length = LEN_BASE[lidx] as usize
                            + br.read_bits(LEN_EXTRA[lidx] as u32)? as usize;
                        let didx = dist_tbl.decode(&mut br)? as usize;
                        if didx >= DIST_BASE.len() {
                            return Err("deflate: kode jarak tidak valid".to_string());
                        }
                        let distance = DIST_BASE[didx] as usize
                            + br.read_bits(DIST_EXTRA[didx] as u32)? as usize;
                        if distance == 0 || distance > out.len() {
                            return Err("deflate: jarak LZ77 keluar batas".to_string());
                        }
                        if out.len().saturating_add(length) > MAX_DECOMPRESS_BYTES {
                            return Err("deflate: output melebihi batas 64 MiB".to_string());
                        }
                        for _ in 0..length {
                            let b = out[out.len() - distance];
                            out.push(b);
                        }
                    }
                }
            }
            _ => return Err("deflate: BTYPE tidak valid (3)".to_string()),
        }
        if bfinal == 1 {
            break;
        }
    }
    Ok(out)
}

pub fn gzip_compress(data: &[u8]) -> Vec<u8> {
    let deflated = deflate_compress(data);
    let mut out = Vec::with_capacity(10 + deflated.len() + 8);
    out.extend_from_slice(&[0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xFF]);
    out.extend_from_slice(&deflated);
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

pub fn gzip_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 18 {
        return Err("gzip: data terlalu pendek".to_string());
    }
    if data[0] != 0x1F || data[1] != 0x8B {
        return Err("gzip: magic header tidak valid".to_string());
    }
    if data[2] != 0x08 {
        return Err("gzip: metode kompresi harus DEFLATE (8)".to_string());
    }
    let flg = data[3];
    let mut pos = 10usize;
    if flg & 0x04 != 0 {
        if pos + 2 > data.len() {
            return Err("gzip: FEXTRA terpotong".to_string());
        }
        let xlen = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    if flg & 0x08 != 0 {
        while pos < data.len() && data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x10 != 0 {
        while pos < data.len() && data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x02 != 0 {
        pos += 2;
    }
    if pos + 8 > data.len() {
        return Err("gzip: header atau trailer terpotong".to_string());
    }
    let payload = &data[pos..data.len() - 8];
    let out = deflate_decompress(payload)?;
    let trailer = &data[data.len() - 8..];
    let exp_crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let exp_isize = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crc32(&out) != exp_crc {
        return Err("gzip: CRC32 tidak cocok".to_string());
    }
    if ((out.len() as u64) & 0xFFFF_FFFF) != (exp_isize as u64) {
        return Err("gzip: ISIZE tidak cocok".to_string());
    }
    Ok(out)
}

pub fn zip_create(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    struct CdRec {
        name: Vec<u8>,
        method: u16,
        crc: u32,
        comp_size: u32,
        uncomp_size: u32,
        local_offset: u32,
    }

    let mut out = Vec::new();
    let mut cd_recs = Vec::with_capacity(entries.len());

    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let deflated = deflate_compress(data);
        let (method, comp): (u16, &[u8]) = if deflated.len() < data.len() {
            (8, &deflated)
        } else {
            (0, data)
        };
        let local_offset = out.len() as u32;
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(comp);

        cd_recs.push(CdRec {
            name: name_bytes.to_vec(),
            method,
            crc,
            comp_size: comp.len() as u32,
            uncomp_size: data.len() as u32,
            local_offset,
        });
    }

    let cd_offset = out.len() as u32;
    for rec in &cd_recs {
        out.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&rec.method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x5421u16.to_le_bytes());
        out.extend_from_slice(&rec.crc.to_le_bytes());
        out.extend_from_slice(&rec.comp_size.to_le_bytes());
        out.extend_from_slice(&rec.uncomp_size.to_le_bytes());
        out.extend_from_slice(&(rec.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // int attr
        out.extend_from_slice(&0u32.to_le_bytes()); // ext attr
        out.extend_from_slice(&rec.local_offset.to_le_bytes());
        out.extend_from_slice(&rec.name);
    }
    let cd_size = out.len() as u32 - cd_offset;
    let count = cd_recs.len() as u16;

    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn validate_zip_name(name: &str) -> Result<(), String> {
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(format!("zip: path absolut ditolak: {}", name));
    }
    for seg in name.split(['/', '\\']) {
        if seg == ".." {
            return Err(format!("zip: path traversal ditolak: {}", name));
        }
    }
    Ok(())
}

struct ZipCdEntry {
    name: String,
    method: u16,
    crc: u32,
    comp_size: usize,
    uncomp_size: usize,
    local_offset: usize,
}

fn parse_zip_cd(archive: &[u8]) -> Result<Vec<ZipCdEntry>, String> {
    if archive.len() < 22 {
        return Err("zip: arsip terlalu pendek".to_string());
    }
    let search_start = archive.len().saturating_sub(22 + 65535);
    let mut eocd_off = None;
    for i in (search_start..=archive.len() - 22).rev() {
        if rd_u32(archive, i) == 0x0605_4B50 {
            eocd_off = Some(i);
            break;
        }
    }
    let eocd = eocd_off.ok_or_else(|| "zip: EOCD signature tidak ditemukan".to_string())?;
    let total_entries = rd_u16(archive, eocd + 10) as usize;
    let cd_size = rd_u32(archive, eocd + 12) as usize;
    let cd_off = rd_u32(archive, eocd + 16) as usize;
    if cd_off.saturating_add(cd_size) > archive.len() {
        return Err("zip: Central Directory keluar batas".to_string());
    }

    let mut pos = cd_off;
    let mut entries = Vec::with_capacity(total_entries);
    for _ in 0..total_entries {
        if pos + 46 > archive.len() || rd_u32(archive, pos) != 0x0201_4B50 {
            return Err("zip: Central Directory header tidak valid".to_string());
        }
        let method = rd_u16(archive, pos + 10);
        let crc = rd_u32(archive, pos + 16);
        let comp_size = rd_u32(archive, pos + 20) as usize;
        let uncomp_size = rd_u32(archive, pos + 24) as usize;
        let name_len = rd_u16(archive, pos + 28) as usize;
        let extra_len = rd_u16(archive, pos + 30) as usize;
        let comment_len = rd_u16(archive, pos + 32) as usize;
        let local_offset = rd_u32(archive, pos + 42) as usize;
        if pos + 46 + name_len + extra_len + comment_len > archive.len() {
            return Err("zip: entri Central Directory terpotong".to_string());
        }
        let name = String::from_utf8_lossy(&archive[pos + 46..pos + 46 + name_len]).into_owned();
        validate_zip_name(&name)?;
        entries.push(ZipCdEntry {
            name,
            method,
            crc,
            comp_size,
            uncomp_size,
            local_offset,
        });
        pos += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

pub fn zip_list(archive: &[u8]) -> Result<Vec<String>, String> {
    Ok(parse_zip_cd(archive)?
        .into_iter()
        .map(|e| e.name)
        .collect())
}

pub fn zip_extract(archive: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let cd = parse_zip_cd(archive)?;
    let mut out = Vec::with_capacity(cd.len().min(1024));
    let mut total_extracted: usize = 0;
    for e in cd {
        if e.uncomp_size > MAX_DECOMPRESS_BYTES {
            return Err(format!("zip: entri '{}' melebihi batas 64 MiB", e.name));
        }
        let lo = e.local_offset;
        if lo + 30 > archive.len() || rd_u32(archive, lo) != 0x0403_4B50 {
            return Err(format!("zip: Local File Header tidak valid untuk {}", e.name));
        }
        let name_len = rd_u16(archive, lo + 26) as usize;
        let extra_len = rd_u16(archive, lo + 28) as usize;
        let data_off = lo + 30 + name_len + extra_len;
        if data_off.saturating_add(e.comp_size) > archive.len() {
            return Err(format!("zip: payload terpotong untuk {}", e.name));
        }
        let comp = &archive[data_off..data_off + e.comp_size];
        let raw = match e.method {
            0 => {
                if comp.len() > MAX_DECOMPRESS_BYTES {
                    return Err(format!("zip: entri '{}' melebihi batas 64 MiB", e.name));
                }
                comp.to_vec()
            }
            8 => deflate_decompress(comp)?,
            m => return Err(format!("zip: metode kompresi {} tidak didukung", m)),
        };
        if raw.len() != e.uncomp_size || crc32(&raw) != e.crc {
            return Err(format!("zip: CRC32/ukuran tidak cocok untuk {}", e.name));
        }
        total_extracted = total_extracted.saturating_add(raw.len());
        if total_extracted > MAX_DECOMPRESS_BYTES {
            return Err("zip: total ukuran ekstraksi melebihi batas 64 MiB".to_string());
        }
        out.push((e.name, raw));
    }
    let _ = HashMap::<String, Vec<u8>>::new();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_roundtrip_and_ratio() {
        assert_eq!(gzip_decompress(&gzip_compress(b"")).unwrap(), b"");
        let text = "Mora fast systems + AI language! ".repeat(40);
        let gz = gzip_compress(text.as_bytes());
        assert!(gz.len() < text.len());
        assert_eq!(gzip_decompress(&gz).unwrap(), text.as_bytes());

        let mut bad = gz.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0xFF;
        assert!(gzip_decompress(&bad).is_err());
    }

    #[test]
    fn zip_create_list_extract_roundtrip() {
        let entries = vec![
            ("a.txt".to_string(), b"hello world ".repeat(20)),
            ("sub/b.bin".to_string(), vec![0u8, 1, 2, 255, 128]),
        ];
        let z = zip_create(&entries);
        assert_eq!(zip_list(&z).unwrap(), vec!["a.txt", "sub/b.bin"]);
        let extracted = zip_extract(&z).unwrap();
        assert_eq!(extracted, entries);
        assert!(zip_extract(&z[..10]).is_err());
    }

    #[test]
    fn zip_rejects_oversized_uncomp_size_header() {
        let mut z = zip_create(&[("a.txt".to_string(), b"hello".to_vec())]);
        // Patch Central Directory uncomp_size (offset 24 into CD entry) to > 64 MiB
        if let Some(cd_pos) = z.windows(4).position(|w| w == [0x50, 0x4B, 0x01, 0x02]) {
            let huge = (MAX_DECOMPRESS_BYTES as u32) + 1;
            z[cd_pos + 24..cd_pos + 28].copy_from_slice(&huge.to_le_bytes());
        }
        let err = zip_extract(&z).unwrap_err();
        assert!(err.contains("64 MiB"), "got: {}", err);
    }
}
