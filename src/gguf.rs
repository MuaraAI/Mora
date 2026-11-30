// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use crate::diagnostic::RuntimeError;
use crate::tensor::Tensor;

const GGUF_MAGIC: &[u8; 4] = b"GGUF";
const DEFAULT_ALIGNMENT: usize = 32;
const MAX_COUNT: u64 = 1_000_000;
const MAX_STRING_LEN: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum GgmlType {
    F32 = 0,
    F16 = 1,
    Q4_0 = 2,
    Q8_0 = 8,
    BF16 = 30,
}

impl GgmlType {
    pub fn from_u32(v: u32) -> Result<Self, RuntimeError> {
        match v {
            0 => Ok(GgmlType::F32),
            1 => Ok(GgmlType::F16),
            2 => Ok(GgmlType::Q4_0),
            8 => Ok(GgmlType::Q8_0),
            30 => Ok(GgmlType::BF16),
            other => Err(RuntimeError::new(
                "runtime",
                format!(
                    "tipe tensor GGUF '{}' tidak didukung pada MVP (didukung: F32=0, F16=1, Q4_0=2, Q8_0=8, BF16=30)",
                    other
                ),
            )),
        }
    }

    pub fn from_str_name(name: &str) -> Result<Self, RuntimeError> {
        match name.trim().to_ascii_lowercase().as_str() {
            "f32" => Ok(GgmlType::F32),
            "f16" => Ok(GgmlType::F16),
            "bf16" => Ok(GgmlType::BF16),
            "q8_0" | "q8" => Ok(GgmlType::Q8_0),
            "q4_0" | "q4" => Ok(GgmlType::Q4_0),
            other => Err(RuntimeError::new(
                "runtime",
                format!(
                    "format kuantisasi GGUF '{}' tidak dikenal (gunakan: f32, f16, bf16, q8_0, q4_0)",
                    other
                ),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum GgufMetaValue {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    F32(f32),
    Bool(bool),
    Str(String),
    Array(Vec<GgufMetaValue>),
    U64(u64),
    I64(i64),
    F64(f64),
}

impl GgufMetaValue {
    pub fn as_display_string(&self) -> String {
        match self {
            GgufMetaValue::U8(v) => v.to_string(),
            GgufMetaValue::I8(v) => v.to_string(),
            GgufMetaValue::U16(v) => v.to_string(),
            GgufMetaValue::I16(v) => v.to_string(),
            GgufMetaValue::U32(v) => v.to_string(),
            GgufMetaValue::I32(v) => v.to_string(),
            GgufMetaValue::F32(v) => v.to_string(),
            GgufMetaValue::Bool(v) => v.to_string(),
            GgufMetaValue::Str(s) => s.clone(),
            GgufMetaValue::U64(v) => v.to_string(),
            GgufMetaValue::I64(v) => v.to_string(),
            GgufMetaValue::F64(v) => v.to_string(),
            GgufMetaValue::Array(items) => {
                let parts: Vec<String> = items.iter().map(|i| i.as_display_string()).collect();
                format!("[{}]", parts.join(", "))
            }
        }
    }

    pub fn as_alignment(&self) -> Option<usize> {
        match self {
            GgufMetaValue::U32(v) => Some(*v as usize),
            GgufMetaValue::I32(v) if *v > 0 => Some(*v as usize),
            GgufMetaValue::U64(v) => usize::try_from(*v).ok(),
            GgufMetaValue::I64(v) if *v > 0 => usize::try_from(*v).ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GgufTensorInfo {
    pub name: String,
    pub shape: Vec<usize>,
    pub ggml_type: u32,
    pub offset: u64,
}

#[derive(Debug, Clone)]
pub struct GgufFile {
    pub version: u32,
    pub alignment: usize,
    pub metadata: BTreeMap<String, GgufMetaValue>,
    pub tensors: Vec<GgufTensorInfo>,
    tensor_map: HashMap<String, usize>,
    data_start: usize,
    bytes: Vec<u8>,
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], RuntimeError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| RuntimeError::new("runtime", "offset GGUF overflow"))?;
        if end > self.bytes.len() {
            return Err(RuntimeError::new(
                "runtime",
                format!(
                    "file GGUF terpotong: butuh {} byte di offset {}, ukuran file {}",
                    n,
                    self.pos,
                    self.bytes.len()
                ),
            ));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, RuntimeError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8, RuntimeError> {
        Ok(self.read_u8()? as i8)
    }

    fn read_u16(&mut self) -> Result<u16, RuntimeError> {
        let b: [u8; 2] = self.read_bytes(2)?.try_into().unwrap();
        Ok(u16::from_le_bytes(b))
    }

    fn read_i16(&mut self) -> Result<i16, RuntimeError> {
        let b: [u8; 2] = self.read_bytes(2)?.try_into().unwrap();
        Ok(i16::from_le_bytes(b))
    }

    fn read_u32(&mut self) -> Result<u32, RuntimeError> {
        let b: [u8; 4] = self.read_bytes(4)?.try_into().unwrap();
        Ok(u32::from_le_bytes(b))
    }

    fn read_i32(&mut self) -> Result<i32, RuntimeError> {
        let b: [u8; 4] = self.read_bytes(4)?.try_into().unwrap();
        Ok(i32::from_le_bytes(b))
    }

    fn read_u64(&mut self) -> Result<u64, RuntimeError> {
        let b: [u8; 8] = self.read_bytes(8)?.try_into().unwrap();
        Ok(u64::from_le_bytes(b))
    }

    fn read_i64(&mut self) -> Result<i64, RuntimeError> {
        let b: [u8; 8] = self.read_bytes(8)?.try_into().unwrap();
        Ok(i64::from_le_bytes(b))
    }

    fn read_f32(&mut self) -> Result<f32, RuntimeError> {
        let b: [u8; 4] = self.read_bytes(4)?.try_into().unwrap();
        Ok(f32::from_le_bytes(b))
    }

    fn read_f64(&mut self) -> Result<f64, RuntimeError> {
        let b: [u8; 8] = self.read_bytes(8)?.try_into().unwrap();
        Ok(f64::from_le_bytes(b))
    }

    fn read_str(&mut self) -> Result<String, RuntimeError> {
        let len = self.read_u64()?;
        if len > MAX_STRING_LEN {
            return Err(RuntimeError::new(
                "runtime",
                format!("string GGUF terlalu panjang: {} byte", len),
            ));
        }
        let raw = self.read_bytes(len as usize)?;
        String::from_utf8(raw.to_vec())
            .map_err(|_| RuntimeError::new("runtime", "string GGUF bukan UTF-8 valid"))
    }

    fn read_meta_value(&mut self, vtype: u32) -> Result<GgufMetaValue, RuntimeError> {
        match vtype {
            0 => Ok(GgufMetaValue::U8(self.read_u8()?)),
            1 => Ok(GgufMetaValue::I8(self.read_i8()?)),
            2 => Ok(GgufMetaValue::U16(self.read_u16()?)),
            3 => Ok(GgufMetaValue::I16(self.read_i16()?)),
            4 => Ok(GgufMetaValue::U32(self.read_u32()?)),
            5 => Ok(GgufMetaValue::I32(self.read_i32()?)),
            6 => Ok(GgufMetaValue::F32(self.read_f32()?)),
            7 => Ok(GgufMetaValue::Bool(self.read_u8()? != 0)),
            8 => Ok(GgufMetaValue::Str(self.read_str()?)),
            9 => {
                let elem_type = self.read_u32()?;
                let count = self.read_u64()?;
                if count > MAX_COUNT {
                    return Err(RuntimeError::new(
                        "runtime",
                        format!("array metadata GGUF terlalu besar: {}", count),
                    ));
                }
                let mut items = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    items.push(self.read_meta_value(elem_type)?);
                }
                Ok(GgufMetaValue::Array(items))
            }
            10 => Ok(GgufMetaValue::U64(self.read_u64()?)),
            11 => Ok(GgufMetaValue::I64(self.read_i64()?)),
            12 => Ok(GgufMetaValue::F64(self.read_f64()?)),
            other => Err(RuntimeError::new(
                "runtime",
                format!("tipe metadata GGUF tidak dikenal: {}", other),
            )),
        }
    }
}

fn align_up(val: usize, alignment: usize) -> Result<usize, RuntimeError> {
    if alignment == 0 || !alignment.is_power_of_two() {
        return Err(RuntimeError::new(
            "runtime",
            format!("alignment GGUF tidak valid: {}", alignment),
        ));
    }
    let mask = alignment - 1;
    val.checked_add(mask)
        .map(|v| v & !mask)
        .ok_or_else(|| RuntimeError::new("runtime", "alignment GGUF overflow"))
}

impl GgufFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, RuntimeError> {
        let p = path.as_ref();
        let bytes = fs::read(p).map_err(|e| {
            RuntimeError::new(
                "runtime",
                format!("gagal membaca file GGUF '{}': {}", p.display(), e),
            )
        })?;
        Self::from_bytes(bytes)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, RuntimeError> {
        let mut cur = Cursor::new(&bytes);
        let magic = cur.read_bytes(4)?;
        if magic != GGUF_MAGIC {
            return Err(RuntimeError::new(
                "runtime",
                "file bukan GGUF valid (magic header bukan 'GGUF')",
            ));
        }

        let version = cur.read_u32()?;
        if version != 2 && version != 3 {
            return Err(RuntimeError::new(
                "runtime",
                format!(
                    "versi GGUF {} tidak didukung (hanya GGUF v2 dan v3)",
                    version
                ),
            ));
        }

        let tensor_count = cur.read_u64()?;
        let kv_count = cur.read_u64()?;
        if tensor_count > MAX_COUNT || kv_count > MAX_COUNT {
            return Err(RuntimeError::new(
                "runtime",
                "jumlah tensor atau metadata GGUF melebihi batas wajar",
            ));
        }

        let mut metadata = BTreeMap::new();
        for _ in 0..kv_count {
            let key = cur.read_str()?;
            let vtype = cur.read_u32()?;
            let val = cur.read_meta_value(vtype)?;
            metadata.insert(key, val);
        }

        let alignment = metadata
            .get("general.alignment")
            .and_then(|v| v.as_alignment())
            .unwrap_or(DEFAULT_ALIGNMENT);

        let mut tensors = Vec::with_capacity(tensor_count as usize);
        let mut tensor_map = HashMap::with_capacity(tensor_count as usize);
        for idx in 0..(tensor_count as usize) {
            let name = cur.read_str()?;
            let n_dims = cur.read_u32()?;
            if n_dims == 0 || n_dims > 8 {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("jumlah dimensi tensor '{}' tidak valid: {}", name, n_dims),
                ));
            }
            let mut ggml_dims = Vec::with_capacity(n_dims as usize);
            for _ in 0..n_dims {
                let d = cur.read_u64()?;
                let d_usize = usize::try_from(d).map_err(|_| {
                    RuntimeError::new("runtime", format!("dimensi tensor '{}' overflow", name))
                })?;
                ggml_dims.push(d_usize);
            }
            // GGML stores innermost dimension first ([ne0, ne1, ...]); reverse to row-major [rows, cols]
            ggml_dims.reverse();
            let ggml_type = cur.read_u32()?;
            let offset = cur.read_u64()?;
            tensor_map.insert(name.clone(), idx);
            tensors.push(GgufTensorInfo {
                name,
                shape: ggml_dims,
                ggml_type,
                offset,
            });
        }

        let data_start = align_up(cur.pos, alignment)?;
        if data_start > bytes.len() {
            return Err(RuntimeError::new(
                "runtime",
                "header GGUF melewati akhir file sebelum data tensor",
            ));
        }

        Ok(Self {
            version,
            alignment,
            metadata,
            tensors,
            tensor_map,
            data_start,
            bytes,
        })
    }

    pub fn meta_string(&self, key: &str) -> Result<String, RuntimeError> {
        self.metadata
            .get(key)
            .map(|v| v.as_display_string())
            .ok_or_else(|| {
                RuntimeError::new(
                    "runtime",
                    format!("metadata key '{}' tidak ditemukan di file GGUF", key),
                )
            })
    }

    pub fn tensor_names(&self) -> Vec<String> {
        self.tensors.iter().map(|t| t.name.clone()).collect()
    }

    pub fn tensor_raw_slice(
        &self,
        info: &GgufTensorInfo,
    ) -> Result<(GgmlType, usize, &[u8]), RuntimeError> {
        let gtype = GgmlType::from_u32(info.ggml_type)?;
        let mut numel = 1usize;
        for &d in &info.shape {
            numel = numel
                .checked_mul(d)
                .ok_or_else(|| RuntimeError::new("shape", "ukuran tensor GGUF overflow"))?;
        }

        let rel_off = usize::try_from(info.offset)
            .map_err(|_| RuntimeError::new("runtime", "offset tensor GGUF overflow"))?;
        let start = self
            .data_start
            .checked_add(rel_off)
            .ok_or_else(|| RuntimeError::new("runtime", "offset data tensor overflow"))?;

        let byte_len = match gtype {
            GgmlType::F32 => numel.checked_mul(4),
            GgmlType::F16 | GgmlType::BF16 => numel.checked_mul(2),
            GgmlType::Q8_0 => {
                if numel % 32 != 0 {
                    return Err(RuntimeError::new(
                        "runtime",
                        format!(
                            "jumlah elemen tensor Q8_0 '{}' ({}) tidak habis dibagi block size 32",
                            info.name, numel
                        ),
                    ));
                }
                (numel / 32).checked_mul(34)
            }
            GgmlType::Q4_0 => {
                if numel % 32 != 0 {
                    return Err(RuntimeError::new(
                        "runtime",
                        format!(
                            "jumlah elemen tensor Q4_0 '{}' ({}) tidak habis dibagi block size 32",
                            info.name, numel
                        ),
                    ));
                }
                (numel / 32).checked_mul(18)
            }
        }
        .ok_or_else(|| RuntimeError::new("runtime", "panjang byte tensor GGUF overflow"))?;

        let end = start
            .checked_add(byte_len)
            .ok_or_else(|| RuntimeError::new("runtime", "akhir byte tensor GGUF overflow"))?;
        if end > self.bytes.len() {
            return Err(RuntimeError::new(
                "runtime",
                format!(
                    "data tensor '{}' terpotong (butuh byte {}..{}, ukuran file {})",
                    info.name,
                    start,
                    end,
                    self.bytes.len()
                ),
            ));
        }
        Ok((gtype, numel, &self.bytes[start..end]))
    }

    pub fn load_tensor(&self, name: &str) -> Result<Tensor, RuntimeError> {
        let &idx = self.tensor_map.get(name).ok_or_else(|| {
            RuntimeError::new(
                "runtime",
                format!("tensor '{}' tidak ditemukan di file GGUF", name),
            )
        })?;
        let info = &self.tensors[idx];
        let (gtype, numel, raw) = self.tensor_raw_slice(info)?;
        let data = match gtype {
            GgmlType::F32 => dequantize_f32(raw, numel),
            GgmlType::F16 => dequantize_f16(raw, numel),
            GgmlType::BF16 => dequantize_bf16(raw, numel),
            GgmlType::Q8_0 => dequantize_q8_0(raw, numel),
            GgmlType::Q4_0 => dequantize_q4_0(raw, numel),
        };
        Tensor::from_vec(info.shape.clone(), data)
    }
}

pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = (bits >> 10) & 0x1F;
    let frac = (bits & 0x03FF) as u32;

    if exp == 0 {
        if frac == 0 {
            return f32::from_bits(sign);
        }
        let mut f = frac;
        let mut e = -14i32;
        while (f & 0x0400) == 0 {
            f <<= 1;
            e -= 1;
        }
        f &= 0x03FF;
        let f32_exp = ((e + 127) as u32) << 23;
        return f32::from_bits(sign | f32_exp | (f << 13));
    }
    if exp == 31 {
        let nan_bits = if frac == 0 { 0 } else { (frac << 13) | 0x0040_0000 };
        return f32::from_bits(sign | 0x7F80_0000 | nan_bits);
    }

    let f32_exp = (((exp as i32) - 15 + 127) as u32) << 23;
    f32::from_bits(sign | f32_exp | (frac << 13))
}

pub fn f32_to_f16(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let frac = bits & 0x007F_FFFF;

    if exp <= 0 {
        if exp < -10 {
            return sign;
        }
        let m = (frac | 0x0080_0000) >> (14 - exp);
        return sign | (m as u16);
    }
    if exp >= 31 {
        return sign | 0x7C00;
    }
    let rounded = (frac + 0x1000) >> 13;
    if rounded >= 0x0400 {
        return sign | (((exp as u16) + 1) << 10);
    }
    sign | ((exp as u16) << 10) | (rounded as u16)
}

pub fn bf16_to_f32(bits: u16) -> f32 {
    f32::from_bits((bits as u32) << 16)
}

pub fn f32_to_bf16(val: f32) -> u16 {
    (val.to_bits() >> 16) as u16
}

fn dequantize_f32(raw: &[u8], numel: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(numel);
    for chunk in raw.chunks_exact(4) {
        let b: [u8; 4] = chunk.try_into().unwrap();
        out.push(f32::from_le_bytes(b));
    }
    out
}

fn dequantize_f16(raw: &[u8], numel: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(numel);
    for chunk in raw.chunks_exact(2) {
        let b: [u8; 2] = chunk.try_into().unwrap();
        out.push(f16_to_f32(u16::from_le_bytes(b)));
    }
    out
}

fn dequantize_bf16(raw: &[u8], numel: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(numel);
    for chunk in raw.chunks_exact(2) {
        let b: [u8; 2] = chunk.try_into().unwrap();
        out.push(bf16_to_f32(u16::from_le_bytes(b)));
    }
    out
}

fn dequantize_q8_0(raw: &[u8], numel: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(numel);
    for block in raw.chunks_exact(34) {
        let scale = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
        for &q in &block[2..34] {
            out.push((q as i8 as f32) * scale);
        }
    }
    out
}

fn dequantize_q4_0(raw: &[u8], numel: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; numel];
    for (b_idx, block) in raw.chunks_exact(18).enumerate() {
        let scale = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
        let base = b_idx * 32;
        for j in 0..16 {
            let byte = block[2 + j];
            let x0 = (byte & 0x0F) as i32 - 8;
            let x1 = (byte >> 4) as i32 - 8;
            out[base + j] = (x0 as f32) * scale;
            out[base + j + 16] = (x1 as f32) * scale;
        }
    }
    out
}

pub fn quantize_q8_0(data: &[f32]) -> Result<Vec<u8>, String> {
    if data.len() % 32 != 0 {
        return Err("quantize_q8_0 membutuhkan panjang data kelipatan 32".to_string());
    }
    let mut out = Vec::with_capacity((data.len() / 32) * 34);
    for block in data.chunks_exact(32) {
        let amax = block.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        let d = amax / 127.0;
        let id = if d != 0.0 { 1.0 / d } else { 0.0 };
        out.extend_from_slice(&f32_to_f16(d).to_le_bytes());
        for &v in block {
            let q = (v * id).round().clamp(-127.0, 127.0) as i8;
            out.push(q as u8);
        }
    }
    Ok(out)
}

pub fn quantize_q4_0(data: &[f32]) -> Result<Vec<u8>, String> {
    if data.len() % 32 != 0 {
        return Err("quantize_q4_0 membutuhkan panjang data kelipatan 32".to_string());
    }
    let mut out = Vec::with_capacity((data.len() / 32) * 18);
    for block in data.chunks_exact(32) {
        let mut amax = 0.0f32;
        let mut max_signed = 0.0f32;
        for &v in block {
            if v.abs() > amax {
                amax = v.abs();
                max_signed = v;
            }
        }
        let d = max_signed / -8.0;
        let id = if d != 0.0 { 1.0 / d } else { 0.0 };
        out.extend_from_slice(&f32_to_f16(d).to_le_bytes());
        for j in 0..16 {
            let xi0 = ((block[j] * id + 8.5) as i32).clamp(0, 15) as u8;
            let xi1 = ((block[j + 16] * id + 8.5) as i32).clamp(0, 15) as u8;
            out.push(xi0 | (xi1 << 4));
        }
    }
    Ok(out)
}

pub struct GgufWriteTensor<'a> {
    pub name: &'a str,
    pub shape: Vec<usize>,
    pub ggml_type: GgmlType,
    pub raw_bytes: Vec<u8>,
}

fn write_gguf_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
}

fn write_meta_kv(buf: &mut Vec<u8>, key: &str, val: &GgufMetaValue) {
    write_gguf_str(buf, key);
    match val {
        GgufMetaValue::U8(v) => {
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.push(*v);
        }
        GgufMetaValue::I8(v) => {
            buf.extend_from_slice(&1u32.to_le_bytes());
            buf.push(*v as u8);
        }
        GgufMetaValue::U16(v) => {
            buf.extend_from_slice(&2u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::I16(v) => {
            buf.extend_from_slice(&3u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::U32(v) => {
            buf.extend_from_slice(&4u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::I32(v) => {
            buf.extend_from_slice(&5u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::F32(v) => {
            buf.extend_from_slice(&6u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::Bool(v) => {
            buf.extend_from_slice(&7u32.to_le_bytes());
            buf.push(if *v { 1 } else { 0 });
        }
        GgufMetaValue::Str(s) => {
            buf.extend_from_slice(&8u32.to_le_bytes());
            write_gguf_str(buf, s);
        }
        GgufMetaValue::U64(v) => {
            buf.extend_from_slice(&10u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::I64(v) => {
            buf.extend_from_slice(&11u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::F64(v) => {
            buf.extend_from_slice(&12u32.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        GgufMetaValue::Array(items) => {
            buf.extend_from_slice(&9u32.to_le_bytes());
            buf.extend_from_slice(&8u32.to_le_bytes());
            buf.extend_from_slice(&(items.len() as u64).to_le_bytes());
            for item in items {
                write_gguf_str(buf, &item.as_display_string());
            }
        }
    }
}

pub fn write_gguf_v3(
    metadata: &[(&str, GgufMetaValue)],
    tensors: &[GgufWriteTensor<'_>],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(GGUF_MAGIC);
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
    out.extend_from_slice(&(metadata.len() as u64).to_le_bytes());

    for (k, v) in metadata {
        write_meta_kv(&mut out, k, v);
    }

    let mut cur_offset = 0usize;
    for t in tensors {
        write_gguf_str(&mut out, t.name);
        out.extend_from_slice(&(t.shape.len() as u32).to_le_bytes());
        for &d in t.shape.iter().rev() {
            out.extend_from_slice(&(d as u64).to_le_bytes());
        }
        out.extend_from_slice(&(t.ggml_type as u32).to_le_bytes());
        out.extend_from_slice(&(cur_offset as u64).to_le_bytes());
        let padded_len = align_up(t.raw_bytes.len(), DEFAULT_ALIGNMENT).unwrap();
        cur_offset += padded_len;
    }

    let data_start = align_up(out.len(), DEFAULT_ALIGNMENT).unwrap();
    out.resize(data_start, 0);

    for t in tensors {
        let start = out.len();
        out.extend_from_slice(&t.raw_bytes);
        let padded_end = start + align_up(t.raw_bytes.len(), DEFAULT_ALIGNMENT).unwrap();
        out.resize(padded_end, 0);
    }

    out
}

pub fn encode_tensor_bytes(tensor: &Tensor, quant: GgmlType) -> Result<Vec<u8>, RuntimeError> {
    match quant {
        GgmlType::F32 => Ok(tensor.data.iter().flat_map(|v| v.to_le_bytes()).collect()),
        GgmlType::F16 => Ok(tensor
            .data
            .iter()
            .flat_map(|v| f32_to_f16(*v).to_le_bytes())
            .collect()),
        GgmlType::BF16 => Ok(tensor
            .data
            .iter()
            .flat_map(|v| f32_to_bf16(*v).to_le_bytes())
            .collect()),
        GgmlType::Q8_0 => quantize_q8_0(&tensor.data)
            .map_err(|msg| RuntimeError::new("runtime", msg)),
        GgmlType::Q4_0 => quantize_q4_0(&tensor.data)
            .map_err(|msg| RuntimeError::new("runtime", msg)),
    }
}

fn load_existing_gguf_parts(
    path: &Path,
) -> Result<(BTreeMap<String, GgufMetaValue>, Vec<(String, Vec<usize>, GgmlType, Vec<u8>)>), RuntimeError> {
    if !path.exists() {
        return Ok((BTreeMap::new(), Vec::new()));
    }
    let existing = GgufFile::open(path)?;
    let mut tensors = Vec::with_capacity(existing.tensors.len());
    for info in &existing.tensors {
        let (gtype, _numel, slice) = existing.tensor_raw_slice(info)?;
        tensors.push((info.name.clone(), info.shape.clone(), gtype, slice.to_vec()));
    }
    Ok((existing.metadata, tensors))
}

fn write_gguf_parts(
    path: &Path,
    metadata: &BTreeMap<String, GgufMetaValue>,
    tensors: &[(String, Vec<usize>, GgmlType, Vec<u8>)],
) -> Result<(), RuntimeError> {
    let meta_refs: Vec<(&str, GgufMetaValue)> = metadata
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    let tensor_refs: Vec<GgufWriteTensor<'_>> = tensors
        .iter()
        .map(|(name, shape, gtype, raw)| GgufWriteTensor {
            name: name.as_str(),
            shape: shape.clone(),
            ggml_type: *gtype,
            raw_bytes: raw.clone(),
        })
        .collect();
    let bytes = write_gguf_v3(&meta_refs, &tensor_refs);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                RuntimeError::new(
                    "runtime",
                    format!("gagal membuat direktori '{}': {}", parent.display(), e),
                )
            })?;
        }
    }
    fs::write(path, bytes).map_err(|e| {
        RuntimeError::new(
            "runtime",
            format!("gagal menulis file GGUF '{}': {}", path.display(), e),
        )
    })
}

pub fn save_tensor_upsert(
    path: &Path,
    name: &str,
    tensor: &Tensor,
    quant: GgmlType,
) -> Result<(), RuntimeError> {
    let (metadata, mut tensors) = load_existing_gguf_parts(path)?;
    let encoded = encode_tensor_bytes(tensor, quant)?;
    if let Some(slot) = tensors.iter_mut().find(|(n, _, _, _)| n == name) {
        slot.1 = tensor.shape.clone();
        slot.2 = quant;
        slot.3 = encoded;
    } else {
        tensors.push((name.to_string(), tensor.shape.clone(), quant, encoded));
    }
    write_gguf_parts(path, &metadata, &tensors)
}

pub fn set_meta_upsert(path: &Path, key: &str, value: &str) -> Result<(), RuntimeError> {
    let (mut metadata, tensors) = load_existing_gguf_parts(path)?;
    metadata.insert(key.to_string(), GgufMetaValue::Str(value.to_string()));
    write_gguf_parts(path, &metadata, &tensors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gguf_roundtrip_f32_f16_bf16_q8_0_q4_0() {
        let src_f32: Vec<f32> = (0..64).map(|i| (i as f32 - 31.5) * 0.1).collect();
        let raw_f32: Vec<u8> = src_f32.iter().flat_map(|v| v.to_le_bytes()).collect();
        let raw_f16: Vec<u8> = src_f32.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect();
        let raw_bf16: Vec<u8> = src_f32.iter().flat_map(|v| f32_to_bf16(*v).to_le_bytes()).collect();
        let raw_q8 = quantize_q8_0(&src_f32).unwrap();
        let raw_q4 = quantize_q4_0(&src_f32).unwrap();

        let bytes = write_gguf_v3(
            &[
                ("general.architecture", GgufMetaValue::Str("mora-test".into())),
                ("mora.layers", GgufMetaValue::U32(4)),
            ],
            &[
                GgufWriteTensor {
                    name: "w_f32",
                    shape: vec![2, 32],
                    ggml_type: GgmlType::F32,
                    raw_bytes: raw_f32,
                },
                GgufWriteTensor {
                    name: "w_f16",
                    shape: vec![2, 32],
                    ggml_type: GgmlType::F16,
                    raw_bytes: raw_f16,
                },
                GgufWriteTensor {
                    name: "w_bf16",
                    shape: vec![2, 32],
                    ggml_type: GgmlType::BF16,
                    raw_bytes: raw_bf16,
                },
                GgufWriteTensor {
                    name: "w_q8",
                    shape: vec![2, 32],
                    ggml_type: GgmlType::Q8_0,
                    raw_bytes: raw_q8,
                },
                GgufWriteTensor {
                    name: "w_q4",
                    shape: vec![2, 32],
                    ggml_type: GgmlType::Q4_0,
                    raw_bytes: raw_q4,
                },
            ],
        );

        let gguf = GgufFile::from_bytes(bytes).unwrap();
        assert_eq!(gguf.version, 3);
        assert_eq!(gguf.meta_string("general.architecture").unwrap(), "mora-test");
        assert_eq!(gguf.meta_string("mora.layers").unwrap(), "4");
        assert_eq!(
            gguf.tensor_names(),
            vec!["w_f32", "w_f16", "w_bf16", "w_q8", "w_q4"]
        );

        let t_f32 = gguf.load_tensor("w_f32").unwrap();
        assert_eq!(t_f32.shape, vec![2, 32]);
        assert_eq!(t_f32.data, src_f32);

        let t_f16 = gguf.load_tensor("w_f16").unwrap();
        let max_err_f16 = t_f16
            .data
            .iter()
            .zip(src_f32.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err_f16 < 0.01, "f16 err too high: {}", max_err_f16);

        let t_bf16 = gguf.load_tensor("w_bf16").unwrap();
        let max_err_bf16 = t_bf16
            .data
            .iter()
            .zip(src_f32.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err_bf16 < 0.05, "bf16 err too high: {}", max_err_bf16);

        let t_q8 = gguf.load_tensor("w_q8").unwrap();
        let max_err_q8 = t_q8
            .data
            .iter()
            .zip(src_f32.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err_q8 < 0.05, "q8_0 err too high: {}", max_err_q8);

        let t_q4 = gguf.load_tensor("w_q4").unwrap();
        let max_err_q4 = t_q4
            .data
            .iter()
            .zip(src_f32.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err_q4 < 0.5, "q4_0 err too high: {}", max_err_q4);
    }

    #[test]
    fn gguf_rejects_bad_or_truncated_files() {
        assert!(GgufFile::from_bytes(b"NOPE".to_vec()).is_err());
        assert!(GgufFile::from_bytes(b"GGUF\x03\x00\x00\x00".to_vec()).is_err());
    }

    #[test]
    fn gguf_upsert_save_and_set_meta_roundtrip() {
        let p = std::env::temp_dir().join(format!("mora_upsert_test_{}.gguf", std::process::id()));
        let _ = fs::remove_file(&p);

        let w1 = Tensor::from_vec(vec![2, 16], (0..32).map(|i| i as f32 * 0.25).collect()).unwrap();
        let w2 = Tensor::from_vec(vec![16], vec![1.5f32; 16]).unwrap();
        set_meta_upsert(&p, "general.architecture", "mora-ckpt").unwrap();
        save_tensor_upsert(&p, "blk.0.w", &w1, GgmlType::Q8_0).unwrap();
        save_tensor_upsert(&p, "blk.0.b", &w2, GgmlType::F16).unwrap();

        // Update existing key & replace existing tensor
        set_meta_upsert(&p, "mora.epoch", "10").unwrap();
        let w2_new = Tensor::from_vec(vec![16], vec![-2.0f32; 16]).unwrap();
        save_tensor_upsert(&p, "blk.0.b", &w2_new, GgmlType::F32).unwrap();

        let gf = GgufFile::open(&p).unwrap();
        assert_eq!(gf.meta_string("general.architecture").unwrap(), "mora-ckpt");
        assert_eq!(gf.meta_string("mora.epoch").unwrap(), "10");
        assert_eq!(gf.tensor_names(), vec!["blk.0.w", "blk.0.b"]);
        assert_eq!(gf.load_tensor("blk.0.b").unwrap().data, vec![-2.0f32; 16]);
        let loaded_w1 = gf.load_tensor("blk.0.w").unwrap();
        assert_eq!(loaded_w1.shape, vec![2, 16]);
        let _ = fs::remove_file(&p);
    }
}
