// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::autograd::GradRef;
use crate::diagnostic::RuntimeError;

static RNG_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
    pub grad: Option<GradRef>,
}

impl PartialEq for Tensor {
    fn eq(&self, other: &Self) -> bool {
        self.shape == other.shape && self.data == other.data
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MatmulOut {
    Tensor(Tensor),
    Scalar(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementwiseOp {
    Add,
    Sub,
    Mul,
    Div,
}

impl ElementwiseOp {
    fn apply(self, a: f32, b: f32) -> f32 {
        match self {
            ElementwiseOp::Add => a + b,
            ElementwiseOp::Sub => a - b,
            ElementwiseOp::Mul => a * b,
            ElementwiseOp::Div => a / b,
        }
    }
}

fn checked_numel(shape: &[usize]) -> Result<usize, RuntimeError> {
    let mut total = 1usize;
    for &d in shape {
        total = total.checked_mul(d).ok_or_else(|| {
            RuntimeError::new("shape", "ukuran tensor terlalu besar (overflow usize)")
        })?;
    }
    Ok(total)
}

fn next_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let seq = RNG_COUNTER.fetch_add(1, Ordering::Relaxed);
    nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Tensor {
    pub fn detached(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            data: self.data.clone(),
            grad: None,
        }
    }

    pub fn zeros(shape: Vec<usize>) -> Result<Self, RuntimeError> {
        let len = checked_numel(&shape)?;
        Ok(Self {
            shape,
            data: vec![0.0; len],
            grad: None,
        })
    }

    pub fn ones(shape: Vec<usize>) -> Result<Self, RuntimeError> {
        let len = checked_numel(&shape)?;
        Ok(Self {
            shape,
            data: vec![1.0; len],
            grad: None,
        })
    }

    pub fn rand(shape: Vec<usize>) -> Result<Self, RuntimeError> {
        let len = checked_numel(&shape)?;
        let mut seed = next_seed();
        let mut data = Vec::with_capacity(len);
        for _ in 0..len {
            let bits = splitmix64(&mut seed) >> 40; // top 24 bits -> [0, 1)
            let val = (bits as f32) / ((1u32 << 24) as f32);
            data.push(val);
        }
        Ok(Self {
            shape,
            data,
            grad: None,
        })
    }

    pub fn from_vec(shape: Vec<usize>, data: Vec<f32>) -> Result<Self, RuntimeError> {
        let expected = checked_numel(&shape)?;
        if data.len() != expected {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "jumlah elemen tensor tidak cocok: shape {:?} membutuhkan {} elemen, ditemukan {}",
                    shape,
                    expected,
                    data.len()
                ),
            ));
        }
        Ok(Self {
            shape,
            data,
            grad: None,
        })
    }

    pub fn neg(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            data: self.data.iter().map(|x| -x).collect(),
            grad: None,
        }
    }

    pub fn relu(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            data: self.data.iter().map(|x| x.max(0.0)).collect(),
            grad: None,
        }
    }

    pub fn exp(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            data: self.data.iter().map(|x| x.exp()).collect(),
            grad: None,
        }
    }

    pub fn log(&self) -> Result<Self, RuntimeError> {
        Ok(Self {
            shape: self.shape.clone(),
            data: self.data.iter().map(|x| x.ln()).collect(),
            grad: None,
        })
    }

    pub fn sigmoid(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            data: self
                .data
                .iter()
                .map(|&x| {
                    if x >= 0.0 {
                        1.0 / (1.0 + (-x).exp())
                    } else {
                        let e = x.exp();
                        e / (1.0 + e)
                    }
                })
                .collect(),
            grad: None,
        }
    }

    pub fn tanh(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            data: self.data.iter().map(|x| x.tanh()).collect(),
            grad: None,
        }
    }

    pub fn silu(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            data: self
                .data
                .iter()
                .map(|&x| {
                    let s = if x >= 0.0 {
                        1.0 / (1.0 + (-x).exp())
                    } else {
                        let e = x.exp();
                        e / (1.0 + e)
                    };
                    x * s
                })
                .collect(),
            grad: None,
        }
    }

    pub fn rmsnorm(&self, weight: &Self, eps: f32) -> Result<Self, RuntimeError> {
        let (rows, cols) = match self.shape.as_slice() {
            [d] => (1usize, *d),
            [s, d] => (*s, *d),
            _ => {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "rmsnorm hanya mendukung tensor 1D atau 2D, ditemukan {:?}",
                        self.shape
                    ),
                ));
            }
        };
        if weight.shape.as_slice() != [cols] {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "rmsnorm mengharapkan shape weight [{}], ditemukan {:?}",
                    cols, weight.shape
                ),
            ));
        }
        if rows == 0 || cols == 0 {
            return Err(RuntimeError::new(
                "runtime",
                "rmsnorm dipanggil pada tensor kosong",
            ));
        }
        if !eps.is_finite() || eps < 0.0 {
            return Err(RuntimeError::new(
                "runtime",
                format!("rmsnorm membutuhkan eps >= 0 yang valid, ditemukan {}", eps),
            ));
        }
        let mut out = vec![0.0f32; self.data.len()];
        for r in 0..rows {
            let off = r * cols;
            let row = &self.data[off..off + cols];
            let sq_sum: f32 = row.iter().map(|&v| v * v).sum();
            let denom = sq_sum / (cols as f32) + eps;
            if denom <= 0.0 || !denom.is_finite() {
                return Err(RuntimeError::new(
                    "runtime",
                    "rmsnorm menghasilkan varians nol atau tidak valid",
                ));
            }
            let inv_rms = 1.0f32 / denom.sqrt();
            for c in 0..cols {
                out[off + c] = row[c] * inv_rms * weight.data[c];
            }
        }
        Ok(Self {
            shape: self.shape.clone(),
            data: out,
            grad: None,
        })
    }

    pub fn embed(&self, id: i64) -> Result<Self, RuntimeError> {
        let [vocab, dim] = self.shape.as_slice() else {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "embed mengharapkan tabel 2D [Vocab, Dim], ditemukan {:?}",
                    self.shape
                ),
            ));
        };
        if id < 0 || (id as usize) >= *vocab {
            return Err(RuntimeError::new(
                "runtime",
                format!(
                    "indeks token embed {} di luar batas untuk ukuran vocab {}",
                    id, vocab
                ),
            ));
        }
        let d = *dim;
        let off = (id as usize) * d;
        Ok(Self {
            shape: vec![d],
            data: self.data[off..off + d].to_vec(),
            grad: None,
        })
    }

    pub fn rope(&self, pos: i64, theta_base: f32) -> Result<Self, RuntimeError> {
        let (rows, cols) = match self.shape.as_slice() {
            [d] => (1usize, *d),
            [n, d] => (*n, *d),
            _ => {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "rope hanya mendukung tensor 1D atau 2D, ditemukan {:?}",
                        self.shape
                    ),
                ));
            }
        };
        if cols == 0 || cols % 2 != 0 {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "rope membutuhkan dimensi fitur D genap dan > 0, ditemukan {}",
                    cols
                ),
            ));
        }
        if !theta_base.is_finite() || theta_base <= 0.0 {
            return Err(RuntimeError::new(
                "runtime",
                format!("rope membutuhkan theta_base > 0, ditemukan {}", theta_base),
            ));
        }
        let half = cols / 2;
        let pos_f = pos as f32;
        let mut cos_tbl = vec![0.0f32; half];
        let mut sin_tbl = vec![0.0f32; half];
        for i in 0..half {
            let exp_val = (2 * i) as f32 / (cols as f32);
            let angle = pos_f / theta_base.powf(exp_val);
            cos_tbl[i] = angle.cos();
            sin_tbl[i] = angle.sin();
        }
        let mut out = vec![0.0f32; self.data.len()];
        for r in 0..rows {
            let off = r * cols;
            for i in 0..half {
                let x0 = self.data[off + i];
                let x1 = self.data[off + i + half];
                let c = cos_tbl[i];
                let s = sin_tbl[i];
                out[off + i] = x0 * c - x1 * s;
                out[off + i + half] = x0 * s + x1 * c;
            }
        }
        Ok(Self {
            shape: self.shape.clone(),
            data: out,
            grad: None,
        })
    }

    pub fn cache_write(&self, pos: i64, row: &Self) -> Result<Self, RuntimeError> {
        let [max_seq, d] = self.shape.as_slice() else {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "cache_write mengharapkan cache 2D [MaxSeq, D], ditemukan {:?}",
                    self.shape
                ),
            ));
        };
        if row.shape.as_slice() != [*d] {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "cache_write mengharapkan shape row [{}], ditemukan {:?}",
                    d, row.shape
                ),
            ));
        }
        if pos < 0 || (pos as usize) >= *max_seq {
            return Err(RuntimeError::new(
                "runtime",
                format!(
                    "posisi cache_write {} di luar batas untuk MaxSeq={}",
                    pos, max_seq
                ),
            ));
        }
        let mut out = self.data.clone();
        let off = (pos as usize) * (*d);
        out[off..off + (*d)].copy_from_slice(&row.data);
        Ok(Self {
            shape: self.shape.clone(),
            data: out,
            grad: None,
        })
    }

    pub fn kv_attention(
        &self,
        k_cache: &Self,
        v_cache: &Self,
        kv_len: i64,
    ) -> Result<Self, RuntimeError> {
        let (rows_q, d) = match self.shape.as_slice() {
            [dim] => (1usize, *dim),
            [rq, dim] => (*rq, *dim),
            _ => {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "kv_attention mengharapkan q 1D atau 2D, ditemukan {:?}",
                        self.shape
                    ),
                ));
            }
        };
        let ([k_seq, k_dim], [v_seq, v_dim]) =
            (k_cache.shape.as_slice(), v_cache.shape.as_slice())
        else {
            return Err(RuntimeError::new(
                "shape",
                "kv_attention mengharapkan k_cache dan v_cache 2D [MaxSeq, D]",
            ));
        };
        if *k_seq != *v_seq || *k_dim != *v_dim || *k_dim != d || d == 0 || rows_q == 0 {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "kv_attention shape tidak cocok: q={:?}, k_cache={:?}, v_cache={:?}",
                    self.shape, k_cache.shape, v_cache.shape
                ),
            ));
        }
        if kv_len <= 0 || (kv_len as usize) > *k_seq {
            return Err(RuntimeError::new(
                "runtime",
                format!(
                    "kv_attention membutuhkan 1 <= kv_len <= MaxSeq ({}), ditemukan {}",
                    k_seq, kv_len
                ),
            ));
        }
        let klen = kv_len as usize;
        let scale = 1.0f32 / (d as f32).sqrt();
        let mut out = vec![0.0f32; rows_q * d];
        let mut scores = vec![0.0f32; klen];
        for r in 0..rows_q {
            let q_row = &self.data[r * d..(r + 1) * d];
            let mut max_s = f32::NEG_INFINITY;
            for (t, score) in scores.iter_mut().enumerate().take(klen) {
                let k_row = &k_cache.data[t * d..(t + 1) * d];
                let dot: f32 = q_row.iter().zip(k_row.iter()).map(|(&a, &b)| a * b).sum();
                let s = dot * scale;
                *score = s;
                if s > max_s {
                    max_s = s;
                }
            }
            let mut sum_e = 0.0f32;
            for w in &mut scores {
                let e = (*w - max_s).exp();
                *w = e;
                sum_e += e;
            }
            let inv = 1.0f32 / sum_e;
            let o_row = &mut out[r * d..(r + 1) * d];
            for (t, &score) in scores.iter().enumerate().take(klen) {
                let w = score * inv;
                let v_row = &v_cache.data[t * d..(t + 1) * d];
                for c in 0..d {
                    o_row[c] += w * v_row[c];
                }
            }
        }
        Ok(Self {
            shape: self.shape.clone(),
            data: out,
            grad: None,
        })
    }

    pub fn causal_attention(&self, k: &Self, v: &Self) -> Result<Self, RuntimeError> {
        let ([s, d], [ks, kd], [vs, vd]) =
            (self.shape.as_slice(), k.shape.as_slice(), v.shape.as_slice())
        else {
            return Err(RuntimeError::new(
                "shape",
                "causal_attention mengharapkan q, k, v 2D [S, D]",
            ));
        };
        if *s != *ks || *s != *vs || *d != *kd || *d != *vd {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "causal_attention membutuhkan shape q, k, v identik, ditemukan {:?}, {:?}, {:?}",
                    self.shape, k.shape, v.shape
                ),
            ));
        }
        let (seq, dim) = (*s, *d);
        if seq == 0 || dim == 0 {
            return Err(RuntimeError::new(
                "runtime",
                "causal_attention dipanggil pada tensor kosong",
            ));
        }
        let scale = 1.0f32 / (dim as f32).sqrt();
        let mut out = vec![0.0f32; seq * dim];
        let mut scores = vec![0.0f32; seq];
        for i in 0..seq {
            let q_row = &self.data[i * dim..(i + 1) * dim];
            let mut max_s = f32::NEG_INFINITY;
            for (j, score) in scores.iter_mut().enumerate().take(i + 1) {
                let k_row = &k.data[j * dim..(j + 1) * dim];
                let dot: f32 = q_row.iter().zip(k_row.iter()).map(|(&a, &b)| a * b).sum();
                let sc = dot * scale;
                *score = sc;
                if sc > max_s {
                    max_s = sc;
                }
            }
            let mut sum_e = 0.0f32;
            for sc in &mut scores[..=i] {
                let e = (*sc - max_s).exp();
                *sc = e;
                sum_e += e;
            }
            let inv = 1.0f32 / sum_e;
            let o_row = &mut out[i * dim..(i + 1) * dim];
            for (j, &score) in scores.iter().enumerate().take(i + 1) {
                let w = score * inv;
                let v_row = &v.data[j * dim..(j + 1) * dim];
                for c in 0..dim {
                    o_row[c] += w * v_row[c];
                }
            }
        }
        Ok(Self {
            shape: vec![seq, dim],
            data: out,
            grad: None,
        })
    }

    pub fn transpose(&self) -> Result<Self, RuntimeError> {
        let [m, n] = self.shape.as_slice() else {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "transpose hanya mendukung tensor 2D [M, N], ditemukan {:?}",
                    self.shape
                ),
            ));
        };
        let (m, n) = (*m, *n);
        let mut out = vec![0.0f32; m * n];
        for r in 0..m {
            for c in 0..n {
                out[c * m + r] = self.data[r * n + c];
            }
        }
        Ok(Self {
            shape: vec![n, m],
            data: out,
            grad: None,
        })
    }

    pub fn reshape(&self, new_shape: Vec<usize>) -> Result<Self, RuntimeError> {
        if new_shape.is_empty() || new_shape.contains(&0) {
            return Err(RuntimeError::new(
                "shape",
                format!("reshape membutuhkan dimensi > 0, ditemukan {:?}", new_shape),
            ));
        }
        let expected: usize = new_shape.iter().product();
        if expected != self.data.len() {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "reshape tidak cocok: jumlah elemen {:?} ({}) != {:?} ({})",
                    self.shape,
                    self.data.len(),
                    new_shape,
                    expected
                ),
            ));
        }
        Ok(Self {
            shape: new_shape,
            data: self.data.clone(),
            grad: None,
        })
    }

    pub fn permute(&self, axes: &[usize]) -> Result<Self, RuntimeError> {
        let rank = self.shape.len();
        if axes.len() != rank {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "permute membutuhkan {} sumbu untuk tensor rank {}, ditemukan {}",
                    rank,
                    rank,
                    axes.len()
                ),
            ));
        }
        let mut seen = vec![false; rank];
        for &ax in axes {
            if ax >= rank || seen[ax] {
                return Err(RuntimeError::new(
                    "shape",
                    format!("sumbu permute {:?} tidak valid untuk rank {}", axes, rank),
                ));
            }
            seen[ax] = true;
        }
        let out_shape: Vec<usize> = axes.iter().map(|&ax| self.shape[ax]).collect();
        let mut in_strides = vec![1usize; rank];
        for i in (0..rank.saturating_sub(1)).rev() {
            in_strides[i] = in_strides[i + 1] * self.shape[i + 1];
        }
        let mut out_strides = vec![1usize; rank];
        for i in (0..rank.saturating_sub(1)).rev() {
            out_strides[i] = out_strides[i + 1] * out_shape[i + 1];
        }
        let total = self.data.len();
        let mut out = vec![0.0f32; total];
        for (out_idx, out_slot) in out.iter_mut().enumerate() {
            let mut rem = out_idx;
            let mut in_idx = 0usize;
            for d in 0..rank {
                let coord = rem / out_strides[d];
                rem %= out_strides[d];
                in_idx += coord * in_strides[axes[d]];
            }
            *out_slot = self.data[in_idx];
        }
        Ok(Self {
            shape: out_shape,
            data: out,
            grad: None,
        })
    }

    pub fn concat(a: &Self, b: &Self, axis: usize) -> Result<Self, RuntimeError> {
        if a.shape.len() != b.shape.len() {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "concat membutuhkan rank yang sama, ditemukan {:?} vs {:?}",
                    a.shape, b.shape
                ),
            ));
        }
        let rank = a.shape.len();
        if axis >= rank {
            return Err(RuntimeError::new(
                "shape",
                format!("sumbu concat {} di luar rank {}", axis, rank),
            ));
        }
        for d in 0..rank {
            if d != axis && a.shape[d] != b.shape[d] {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "concat dimensi sumbu {} tidak cocok: {:?} vs {:?}",
                        d, a.shape, b.shape
                    ),
                ));
            }
        }
        let mut out_shape = a.shape.clone();
        out_shape[axis] = a.shape[axis] + b.shape[axis];
        let outer: usize = a.shape[..axis].iter().product();
        let inner: usize = a.shape[axis + 1..].iter().product();
        let a_chunk = a.shape[axis] * inner;
        let b_chunk = b.shape[axis] * inner;
        let mut out = Vec::with_capacity(outer * (a_chunk + b_chunk));
        for o in 0..outer {
            let a_off = o * a_chunk;
            let b_off = o * b_chunk;
            out.extend_from_slice(&a.data[a_off..a_off + a_chunk]);
            out.extend_from_slice(&b.data[b_off..b_off + b_chunk]);
        }
        Ok(Self {
            shape: out_shape,
            data: out,
            grad: None,
        })
    }

    pub fn split(&self, axis: usize, chunks: usize) -> Result<Vec<Self>, RuntimeError> {
        let rank = self.shape.len();
        if axis >= rank {
            return Err(RuntimeError::new(
                "shape",
                format!("sumbu split {} di luar rank {}", axis, rank),
            ));
        }
        if chunks == 0 || !self.shape[axis].is_multiple_of(chunks) {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "split dimensi {} ({}) tidak habis dibagi {}",
                    axis, self.shape[axis], chunks
                ),
            ));
        }
        let chunk_dim = self.shape[axis] / chunks;
        let mut part_shape = self.shape.clone();
        part_shape[axis] = chunk_dim;
        let outer: usize = self.shape[..axis].iter().product();
        let inner: usize = self.shape[axis + 1..].iter().product();
        let full_axis_stride = self.shape[axis] * inner;
        let part_chunk = chunk_dim * inner;
        let mut out = Vec::with_capacity(chunks);
        for c in 0..chunks {
            let mut data = Vec::with_capacity(outer * part_chunk);
            for o in 0..outer {
                let start = o * full_axis_stride + c * part_chunk;
                data.extend_from_slice(&self.data[start..start + part_chunk]);
            }
            out.push(Self {
                shape: part_shape.clone(),
                data,
                grad: None,
            });
        }
        Ok(out)
    }

    pub fn softmax(&self) -> Result<Self, RuntimeError> {
        let (rows, cols) = match self.shape.as_slice() {
            [d] => (1usize, *d),
            [b, d] => (*b, *d),
            _ => {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "softmax hanya mendukung tensor 1D atau 2D, ditemukan {:?}",
                        self.shape
                    ),
                ));
            }
        };
        if rows == 0 || cols == 0 {
            return Err(RuntimeError::new(
                "runtime",
                "softmax dipanggil pada tensor kosong",
            ));
        }
        let mut out = vec![0.0f32; self.data.len()];
        for r in 0..rows {
            let off = r * cols;
            let row = &self.data[off..off + cols];
            let mut max_v = row[0];
            for &v in &row[1..] {
                if v > max_v {
                    max_v = v;
                }
            }
            let mut sum_e = 0.0f32;
            for c in 0..cols {
                let e = (row[c] - max_v).exp();
                out[off + c] = e;
                sum_e += e;
            }
            let inv = 1.0 / sum_e;
            for c in 0..cols {
                out[off + c] *= inv;
            }
        }
        Ok(Self {
            shape: self.shape.clone(),
            data: out,
            grad: None,
        })
    }

    pub fn sum(&self) -> f32 {
        self.data.iter().copied().sum()
    }

    pub fn mean(&self) -> Result<f32, RuntimeError> {
        if self.data.is_empty() {
            return Err(RuntimeError::new(
                "runtime",
                "mean dipanggil pada tensor kosong (panjang 0)",
            ));
        }
        Ok(self.sum() / (self.data.len() as f32))
    }

    pub fn mse_loss(&self, target: &Self) -> Result<f32, RuntimeError> {
        if self.shape != target.shape {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "mse_loss mengharapkan shape yang sama, ditemukan {:?} vs {:?}",
                    self.shape, target.shape
                ),
            ));
        }
        if self.data.is_empty() {
            return Err(RuntimeError::new(
                "runtime",
                "mse_loss dipanggil pada tensor kosong",
            ));
        }
        let sq_sum: f32 = self
            .data
            .iter()
            .zip(target.data.iter())
            .map(|(&p, &t)| {
                let d = p - t;
                d * d
            })
            .sum();
        Ok(sq_sum / (self.data.len() as f32))
    }

    pub fn cross_entropy_with_cache(
        &self,
        targets: &Self,
    ) -> Result<(f32, Self, Self), RuntimeError> {
        let [b, c] = self.shape.as_slice() else {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "cross_entropy mengharapkan logits 2D [Batch, Classes], ditemukan {:?}",
                    self.shape
                ),
            ));
        };
        if self.shape != targets.shape {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "cross_entropy mengharapkan shape logits dan targets sama, ditemukan {:?} vs {:?}",
                    self.shape, targets.shape
                ),
            ));
        }
        let (rows, cols) = (*b, *c);
        if rows == 0 || cols == 0 {
            return Err(RuntimeError::new(
                "runtime",
                "cross_entropy dipanggil pada tensor kosong",
            ));
        }
        let mut probs = vec![0.0f32; rows * cols];
        let mut log_probs = vec![0.0f32; rows * cols];
        let mut total_loss = 0.0f32;
        for r in 0..rows {
            let off = r * cols;
            let row = &self.data[off..off + cols];
            let mut max_v = row[0];
            for &v in &row[1..] {
                if v > max_v {
                    max_v = v;
                }
            }
            let mut sum_e = 0.0f32;
            for j in 0..cols {
                let e = (row[j] - max_v).exp();
                probs[off + j] = e;
                sum_e += e;
            }
            let log_z = max_v + sum_e.ln();
            let inv = 1.0 / sum_e;
            for j in 0..cols {
                probs[off + j] *= inv;
                let lp = row[j] - log_z;
                log_probs[off + j] = lp;
                total_loss -= targets.data[off + j] * lp;
            }
        }
        Ok((
            total_loss / (rows as f32),
            Self {
                shape: self.shape.clone(),
                data: probs,
                grad: None,
            },
            Self {
                shape: self.shape.clone(),
                data: log_probs,
                grad: None,
            },
        ))
    }

    pub fn cross_entropy(&self, targets: &Self) -> Result<f32, RuntimeError> {
        self.cross_entropy_with_cache(targets)
            .map(|(loss, _, _)| loss)
    }

    pub fn argmax(&self) -> Result<i64, RuntimeError> {
        if self.data.is_empty() {
            return Err(RuntimeError::new(
                "runtime",
                "argmax dipanggil pada tensor kosong (panjang 0)",
            ));
        }
        let mut best_idx = 0usize;
        let mut best_val = self.data[0];
        for (i, &val) in self.data.iter().enumerate().skip(1) {
            if val > best_val || best_val.is_nan() && !val.is_nan() {
                best_val = val;
                best_idx = i;
            }
        }
        Ok(best_idx as i64)
    }

    pub fn l2_norm_scalar(&self) -> Result<f32, RuntimeError> {
        if self.shape.len() != 1 {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "l2_norm skalar membutuhkan tensor 1D, ditemukan shape {:?}",
                    self.shape
                ),
            ));
        }
        let sum_sq: f64 = self.data.iter().map(|&v| (v as f64) * (v as f64)).sum();
        Ok(sum_sq.sqrt() as f32)
    }

    pub fn l2_norm_rows(&self) -> Result<Self, RuntimeError> {
        let [rows, cols] = *self.shape.as_slice() else {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "l2_norm baris membutuhkan tensor 2D [N, D], ditemukan shape {:?}",
                    self.shape
                ),
            ));
        };
        let mut out = Vec::with_capacity(rows);
        for r in 0..rows {
            let row = &self.data[r * cols..(r + 1) * cols];
            let sum_sq: f64 = row.iter().map(|&v| (v as f64) * (v as f64)).sum();
            out.push(sum_sq.sqrt() as f32);
        }
        Self::from_vec(vec![rows], out)
    }

    pub fn cosine_sim(&self, rhs: &Self) -> Result<MatmulOut, RuntimeError> {
        const EPS: f64 = 1e-12;
        match (self.shape.as_slice(), rhs.shape.as_slice()) {
            ([d1], [d2]) => {
                if d1 != d2 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "dimensi cosine_sim 1D tidak cocok: {:?} vs {:?}",
                            self.shape, rhs.shape
                        ),
                    ));
                }
                let mut dot = 0.0f64;
                let mut na = 0.0f64;
                let mut nb = 0.0f64;
                for (&a, &b) in self.data.iter().zip(rhs.data.iter()) {
                    let (af, bf) = (a as f64, b as f64);
                    dot += af * bf;
                    na += af * af;
                    nb += bf * bf;
                }
                let denom = na.sqrt() * nb.sqrt();
                let val = if denom <= EPS { 0.0 } else { (dot / denom) as f32 };
                Ok(MatmulOut::Scalar(val))
            }
            ([rows, d1], [d2]) => {
                if d1 != d2 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "dimensi cosine_sim [N, D] vs [D] tidak cocok: {:?} vs {:?}",
                            self.shape, rhs.shape
                        ),
                    ));
                }
                let (rows, dim) = (*rows, *d1);
                let mut norm_q = 0.0f64;
                for &b in &rhs.data {
                    let bf = b as f64;
                    norm_q += bf * bf;
                }
                let norm_q = norm_q.sqrt();
                let mut out = vec![0.0f32; rows];
                if norm_q > EPS {
                    for (r, out_r) in out.iter_mut().enumerate().take(rows) {
                        let row = &self.data[r * dim..(r + 1) * dim];
                        let mut dot = 0.0f64;
                        let mut nr = 0.0f64;
                        for (&a, &b) in row.iter().zip(rhs.data.iter()) {
                            let (af, bf) = (a as f64, b as f64);
                            dot += af * bf;
                            nr += af * af;
                        }
                        let denom = nr.sqrt() * norm_q;
                        *out_r = if denom <= EPS { 0.0 } else { (dot / denom) as f32 };
                    }
                }
                Ok(MatmulOut::Tensor(Self::from_vec(vec![rows], out)?))
            }
            ([m, d1], [n, d2]) => {
                if d1 != d2 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "dimensi cosine_sim [M, D] vs [N, D] tidak cocok: {:?} vs {:?}",
                            self.shape, rhs.shape
                        ),
                    ));
                }
                let (m, n, dim) = (*m, *n, *d1);
                let mut norms_b = Vec::with_capacity(n);
                for c in 0..n {
                    let row = &rhs.data[c * dim..(c + 1) * dim];
                    let sq: f64 = row.iter().map(|&v| (v as f64) * (v as f64)).sum();
                    norms_b.push(sq.sqrt());
                }
                let mut out = vec![0.0f32; m * n];
                for r in 0..m {
                    let row_a = &self.data[r * dim..(r + 1) * dim];
                    let sq_a: f64 = row_a.iter().map(|&v| (v as f64) * (v as f64)).sum();
                    let na = sq_a.sqrt();
                    if na <= EPS {
                        continue;
                    }
                    for c in 0..n {
                        let nb = norms_b[c];
                        if nb <= EPS {
                            continue;
                        }
                        let row_b = &rhs.data[c * dim..(c + 1) * dim];
                        let mut dot = 0.0f64;
                        for (&a, &b) in row_a.iter().zip(row_b.iter()) {
                            dot += (a as f64) * (b as f64);
                        }
                        out[r * n + c] = (dot / (na * nb)) as f32;
                    }
                }
                Ok(MatmulOut::Tensor(Self::from_vec(vec![m, n], out)?))
            }
            _ => Err(RuntimeError::new(
                "shape",
                format!(
                    "cosine_sim tidak mendukung kombinasi shape {:?} dan {:?}",
                    self.shape, rhs.shape
                ),
            )),
        }
    }

    pub fn topk(&self, k: i64) -> Result<Vec<i64>, RuntimeError> {
        if self.shape.len() != 1 {
            return Err(RuntimeError::new(
                "shape",
                format!("topk membutuhkan tensor 1D, ditemukan shape {:?}", self.shape),
            ));
        }
        if k < 0 {
            return Err(RuntimeError::new(
                "shape",
                format!("nilai k topk tidak boleh negatif ({})", k),
            ));
        }
        let take_n = (k as usize).min(self.data.len());
        if take_n == 0 {
            return Ok(Vec::new());
        }
        let mut indices: Vec<usize> = (0..self.data.len()).collect();
        indices.sort_by(|&a, &b| {
            let va = self.data[a];
            let vb = self.data[b];
            match (va.is_nan(), vb.is_nan()) {
                (true, true) => a.cmp(&b),
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                (false, false) => vb
                    .total_cmp(&va)
                    .then_with(|| a.cmp(&b)),
            }
        });
        indices.truncate(take_n);
        Ok(indices.into_iter().map(|i| i as i64).collect())
    }

    pub fn scalar_op(&self, scalar: f32, scalar_left: bool, op: ElementwiseOp) -> Self {
        let data = self
            .data
            .iter()
            .map(|&v| {
                if scalar_left {
                    op.apply(scalar, v)
                } else {
                    op.apply(v, scalar)
                }
            })
            .collect();
        Self {
            shape: self.shape.clone(),
            data,
            grad: None,
        }
    }

    pub fn broadcast_op(&self, rhs: &Self, op: ElementwiseOp) -> Result<Self, RuntimeError> {
        let max_rank = self.shape.len().max(rhs.shape.len());
        let mut out_shape = Vec::with_capacity(max_rank);
        for i in 0..max_rank {
            let a = i
                .checked_sub(max_rank - self.shape.len())
                .map(|idx| self.shape[idx])
                .unwrap_or(1);
            let b = i
                .checked_sub(max_rank - rhs.shape.len())
                .map(|idx| rhs.shape[idx])
                .unwrap_or(1);
            if a == b || a == 1 || b == 1 {
                out_shape.push(if a == 1 { b } else { a });
            } else {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "broadcasting runtime gagal antara shape {:?} dan {:?} pada axis {}",
                        self.shape, rhs.shape, i
                    ),
                ));
            }
        }

        let out_len = checked_numel(&out_shape)?;
        if out_len == 0 {
            return Ok(Self {
                shape: out_shape,
                data: Vec::new(),
                grad: None,
            });
        }

        let l_strides = broadcast_strides(&self.shape, max_rank);
        let r_strides = broadcast_strides(&rhs.shape, max_rank);
        let mut out_data = Vec::with_capacity(out_len);
        let mut coords = vec![0usize; max_rank];

        for _ in 0..out_len {
            let mut l_off = 0usize;
            let mut r_off = 0usize;
            for axis in 0..max_rank {
                l_off += coords[axis] * l_strides[axis];
                r_off += coords[axis] * r_strides[axis];
            }
            out_data.push(op.apply(self.data[l_off], rhs.data[r_off]));

            for axis in (0..max_rank).rev() {
                coords[axis] += 1;
                if coords[axis] < out_shape[axis] {
                    break;
                }
                coords[axis] = 0;
            }
        }

        Ok(Self {
            shape: out_shape,
            data: out_data,
            grad: None,
        })
    }

    pub fn matmul(&self, rhs: &Self) -> Result<MatmulOut, RuntimeError> {
        match (self.shape.as_slice(), rhs.shape.as_slice()) {
            ([m, k1], [k2, n]) => {
                if k1 != k2 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "dimensi matmul tidak cocok saat runtime: {:?} @ {:?}",
                            self.shape, rhs.shape
                        ),
                    ));
                }
                let (m, k, n) = (*m, *k1, *n);
                let mut out = vec![0.0f32; m * n];
                matmul_2d_f32(&self.data, &rhs.data, &mut out, m, k, n);
                Ok(MatmulOut::Tensor(Self {
                    shape: vec![m, n],
                    data: out,
                    grad: None,
                }))
            }
            ([m, k1], [k2]) => {
                if k1 != k2 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "dimensi matmul tidak cocok saat runtime: {:?} @ {:?}",
                            self.shape, rhs.shape
                        ),
                    ));
                }
                let (m, k) = (*m, *k1);
                let mut out = vec![0.0f32; m];
                for (i, out_i) in out.iter_mut().enumerate().take(m) {
                    let mut acc = 0.0f32;
                    let row_a = i * k;
                    for p in 0..k {
                        acc += self.data[row_a + p] * rhs.data[p];
                    }
                    *out_i = acc;
                }
                Ok(MatmulOut::Tensor(Self {
                    shape: vec![m],
                    data: out,
                    grad: None,
                }))
            }
            ([k1], [k2]) => {
                if k1 != k2 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "dimensi dot product tidak cocok saat runtime: {:?} @ {:?}",
                            self.shape, rhs.shape
                        ),
                    ));
                }
                let mut acc = 0.0f32;
                for p in 0..*k1 {
                    acc += self.data[p] * rhs.data[p];
                }
                Ok(MatmulOut::Scalar(acc))
            }
            ([k1], [k2, n]) => {
                if k1 != k2 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "dimensi matmul tidak cocok saat runtime: {:?} @ {:?}",
                            self.shape, rhs.shape
                        ),
                    ));
                }
                let (k, n) = (*k1, *n);
                let mut out = vec![0.0f32; n];
                for (p, &a_p) in self.data.iter().enumerate().take(k) {
                    let row_b = p * n;
                    for (j, out_j) in out.iter_mut().enumerate().take(n) {
                        *out_j += a_p * rhs.data[row_b + j];
                    }
                }
                Ok(MatmulOut::Tensor(Self {
                    shape: vec![n],
                    data: out,
                    grad: None,
                }))
            }
            _ => Err(RuntimeError::new(
                "shape",
                format!(
                    "rank matmul tidak didukung: {:?} @ {:?}",
                    self.shape, rhs.shape
                ),
            )),
        }
    }
}

pub fn broadcast_strides(shape: &[usize], max_rank: usize) -> Vec<usize> {
    let rank = shape.len();
    let mut raw_strides = vec![0usize; rank];
    let mut stride = 1usize;
    for i in (0..rank).rev() {
        raw_strides[i] = if shape[i] == 1 { 0 } else { stride };
        stride *= shape[i];
    }
    let mut padded = vec![0usize; max_rank];
    let offset = max_rank - rank;
    padded[offset..(rank + offset)].copy_from_slice(&raw_strides[..rank]);
    padded
}

fn matmul_2d_f32(a: &[f32], b: &[f32], out: &mut [f32], m: usize, k: usize, n: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            // Safety: CPUID verified AVX2 + FMA support, and all slice bounds are checked.
            unsafe {
                matmul_2d_avx2_fma(a, b, out, m, k, n);
            }
            return;
        }
    }
    matmul_2d_tiled_scalar(a, b, out, m, k, n);
}

fn matmul_2d_tiled_scalar(a: &[f32], b: &[f32], out: &mut [f32], m: usize, k: usize, n: usize) {
    const BM: usize = 32;
    const BK: usize = 64;
    const BN: usize = 64;
    for ii in (0..m).step_by(BM) {
        let i_end = (ii + BM).min(m);
        for pp in (0..k).step_by(BK) {
            let p_end = (pp + BK).min(k);
            for jj in (0..n).step_by(BN) {
                let j_end = (jj + BN).min(n);
                for i in ii..i_end {
                    let row_c = &mut out[i * n + jj..i * n + j_end];
                    let row_a = &a[i * k + pp..i * k + p_end];
                    for (p_off, &a_ip) in row_a.iter().enumerate() {
                        let p = pp + p_off;
                        let row_b = &b[p * n + jj..p * n + j_end];
                        for (c_val, &b_pj) in row_c.iter_mut().zip(row_b.iter()) {
                            *c_val += a_ip * b_pj;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn matmul_2d_avx2_fma(
    a: &[f32],
    b: &[f32],
    out: &mut [f32],
    m: usize,
    k: usize,
    n: usize,
) {
    use std::arch::x86_64::*;

    assert!(a.len() >= m * k && b.len() >= k * n && out.len() >= m * n);
    const BM: usize = 48;
    const BK: usize = 64;
    const BN: usize = 64;

    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let pc = out.as_mut_ptr();

    for ii in (0..m).step_by(BM) {
        let i_end = (ii + BM).min(m);
        for pp in (0..k).step_by(BK) {
            let p_end = (pp + BK).min(k);
            for jj in (0..n).step_by(BN) {
                let j_end = (jj + BN).min(n);
                let mut i = ii;
                while i + 6 <= i_end {
                    let mut j = jj;
                    while j + 16 <= j_end {
                        let c0 = pc.add(i * n + j);
                        let c1 = pc.add((i + 1) * n + j);
                        let c2 = pc.add((i + 2) * n + j);
                        let c3 = pc.add((i + 3) * n + j);
                        let c4 = pc.add((i + 4) * n + j);
                        let c5 = pc.add((i + 5) * n + j);

                        let mut c00 = _mm256_loadu_ps(c0);
                        let mut c01 = _mm256_loadu_ps(c0.add(8));
                        let mut c10 = _mm256_loadu_ps(c1);
                        let mut c11 = _mm256_loadu_ps(c1.add(8));
                        let mut c20 = _mm256_loadu_ps(c2);
                        let mut c21 = _mm256_loadu_ps(c2.add(8));
                        let mut c30 = _mm256_loadu_ps(c3);
                        let mut c31 = _mm256_loadu_ps(c3.add(8));
                        let mut c40 = _mm256_loadu_ps(c4);
                        let mut c41 = _mm256_loadu_ps(c4.add(8));
                        let mut c50 = _mm256_loadu_ps(c5);
                        let mut c51 = _mm256_loadu_ps(c5.add(8));

                        for p in pp..p_end {
                            let bp = pb.add(p * n + j);
                            let b0 = _mm256_loadu_ps(bp);
                            let b1 = _mm256_loadu_ps(bp.add(8));

                            let va0 = _mm256_set1_ps(*pa.add(i * k + p));
                            let va1 = _mm256_set1_ps(*pa.add((i + 1) * k + p));
                            let va2 = _mm256_set1_ps(*pa.add((i + 2) * k + p));
                            let va3 = _mm256_set1_ps(*pa.add((i + 3) * k + p));
                            let va4 = _mm256_set1_ps(*pa.add((i + 4) * k + p));
                            let va5 = _mm256_set1_ps(*pa.add((i + 5) * k + p));

                            c00 = _mm256_fmadd_ps(va0, b0, c00);
                            c01 = _mm256_fmadd_ps(va0, b1, c01);
                            c10 = _mm256_fmadd_ps(va1, b0, c10);
                            c11 = _mm256_fmadd_ps(va1, b1, c11);
                            c20 = _mm256_fmadd_ps(va2, b0, c20);
                            c21 = _mm256_fmadd_ps(va2, b1, c21);
                            c30 = _mm256_fmadd_ps(va3, b0, c30);
                            c31 = _mm256_fmadd_ps(va3, b1, c31);
                            c40 = _mm256_fmadd_ps(va4, b0, c40);
                            c41 = _mm256_fmadd_ps(va4, b1, c41);
                            c50 = _mm256_fmadd_ps(va5, b0, c50);
                            c51 = _mm256_fmadd_ps(va5, b1, c51);
                        }

                        _mm256_storeu_ps(c0, c00);
                        _mm256_storeu_ps(c0.add(8), c01);
                        _mm256_storeu_ps(c1, c10);
                        _mm256_storeu_ps(c1.add(8), c11);
                        _mm256_storeu_ps(c2, c20);
                        _mm256_storeu_ps(c2.add(8), c21);
                        _mm256_storeu_ps(c3, c30);
                        _mm256_storeu_ps(c3.add(8), c31);
                        _mm256_storeu_ps(c4, c40);
                        _mm256_storeu_ps(c4.add(8), c41);
                        _mm256_storeu_ps(c5, c50);
                        _mm256_storeu_ps(c5.add(8), c51);

                        j += 16;
                    }
                    if j < j_end {
                        for r in 0..6 {
                            for p in pp..p_end {
                                let a_ip = *pa.add((i + r) * k + p);
                                for jj_rem in j..j_end {
                                    *pc.add((i + r) * n + jj_rem) += a_ip * *pb.add(p * n + jj_rem);
                                }
                            }
                        }
                    }
                    i += 6;
                }
                while i < i_end {
                    for p in pp..p_end {
                        let a_ip = *pa.add(i * k + p);
                        for j in jj..j_end {
                            *pc.add(i * n + j) += a_ip * *pb.add(p * n + j);
                        }
                    }
                    i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tensor_matmul_broadcast_relu_argmax() {
        let a = Tensor::from_vec(vec![2, 3], vec![1.0, 2.0, 3.0, -1.0, 0.0, 2.0]).unwrap();
        let b = Tensor::from_vec(vec![3, 2], vec![1.0, 0.0, 0.0, 1.0, 1.0, -1.0]).unwrap();
        let MatmulOut::Tensor(c) = a.matmul(&b).unwrap() else {
            panic!("expected tensor");
        };
        assert_eq!(c.shape, vec![2, 2]);
        assert_eq!(c.data, vec![4.0, -1.0, 1.0, -2.0]);

        let bias = Tensor::from_vec(vec![2], vec![1.0, 2.0]).unwrap();
        let added = c.broadcast_op(&bias, ElementwiseOp::Add).unwrap();
        assert_eq!(added.shape, vec![2, 2]);
        assert_eq!(added.data, vec![5.0, 1.0, 2.0, 0.0]);

        let mat_vec = a
            .matmul(&Tensor::from_vec(vec![3], vec![1.0, 0.0, 2.0]).unwrap())
            .unwrap();
        let MatmulOut::Tensor(scores) = mat_vec else {
            panic!("expected 1d tensor");
        };
        assert_eq!(scores.data, vec![7.0, 3.0]);
        assert_eq!(scores.argmax().unwrap(), 0);
    }

    #[test]
    fn tensor_argmax_empty_errors_cleanly() {
        let empty = Tensor::zeros(vec![0]).unwrap();
        let err = empty.argmax().unwrap_err();
        assert_eq!(err.kind, "runtime");
    }

    #[test]
    fn tensor_math_activations_and_losses() {
        let o = Tensor::ones(vec![2, 3]).unwrap();
        assert_eq!(o.data, vec![1.0; 6]);
        assert!((o.mean().unwrap() - 1.0).abs() < 1e-6);

        let m = Tensor::from_vec(vec![2, 3], vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]).unwrap();
        let mt = m.transpose().unwrap();
        assert_eq!(mt.shape, vec![3, 2]);
        assert_eq!(mt.data, vec![1.0, 4.0, 2.0, 5.0, 3.0, 6.0]);

        let e = Tensor::from_vec(vec![2], vec![0.0, 1.0]).unwrap().exp();
        assert!((e.data[0] - 1.0).abs() < 1e-5);
        assert!((e.data[1] - std::f32::consts::E).abs() < 1e-5);
        let l = e.log().unwrap();
        assert!((l.data[0] - 0.0).abs() < 1e-5);
        assert!((l.data[1] - 1.0).abs() < 1e-5);

        let sig = Tensor::from_vec(vec![2], vec![0.0, 2.0]).unwrap().sigmoid();
        assert!((sig.data[0] - 0.5).abs() < 1e-5);
        assert!(sig.data[1] > 0.88 && sig.data[1] < 0.89);

        let th = Tensor::from_vec(vec![2], vec![0.0, 1.0]).unwrap().tanh();
        assert!((th.data[0] - 0.0).abs() < 1e-5);
        assert!((th.data[1] - 1.0f32.tanh()).abs() < 1e-5);

        let sm = Tensor::from_vec(vec![2, 2], vec![1.0, 2.0, 100.0, 100.0])
            .unwrap()
            .softmax()
            .unwrap();
        assert!((sm.data[0] + sm.data[1] - 1.0).abs() < 1e-5);
        assert!((sm.data[2] - 0.5).abs() < 1e-5);
        assert!((sm.data[3] - 0.5).abs() < 1e-5);

        let pred = Tensor::from_vec(vec![2, 2], vec![1.0, 3.0, 2.0, 0.0]).unwrap();
        let tgt = Tensor::from_vec(vec![2, 2], vec![1.0, 1.0, 0.0, 0.0]).unwrap();
        assert!((pred.mse_loss(&tgt).unwrap() - 2.0).abs() < 1e-5);

        let logits = Tensor::from_vec(vec![2, 2], vec![2.0, 0.0, 0.0, 2.0]).unwrap();
        let one_hot = Tensor::from_vec(vec![2, 2], vec![1.0, 0.0, 0.0, 1.0]).unwrap();
        let ce = logits.cross_entropy(&one_hot).unwrap();
        let expected_ce = -(1.0f32 / (1.0f32 + (-2.0f32).exp())).ln();
        assert!((ce - expected_ce).abs() < 1e-5);
    }

    #[test]
    fn tensor_transformer_primitives() {
        let s = Tensor::from_vec(vec![3], vec![-1.0, 0.0, 2.0]).unwrap().silu();
        assert!((s.data[0] - (-1.0 / (1.0 + 1.0f32.exp()))).abs() < 1e-5);
        assert!((s.data[1] - 0.0).abs() < 1e-6);
        assert!((s.data[2] - (2.0 / (1.0 + (-2.0f32).exp()))).abs() < 1e-5);

        let x = Tensor::from_vec(vec![2, 2], vec![3.0, 4.0, 0.0, 2.0]).unwrap();
        let w = Tensor::from_vec(vec![2], vec![1.0, 2.0]).unwrap();
        let rn = x.rmsnorm(&w, 0.0).unwrap();
        let rms0 = ((9.0f32 + 16.0) / 2.0).sqrt();
        assert!((rn.data[0] - 3.0 / rms0).abs() < 1e-5);
        assert!((rn.data[1] - (4.0 / rms0) * 2.0).abs() < 1e-5);
        assert!((rn.data[3] - (2.0 / 2.0f32.sqrt()) * 2.0).abs() < 1e-5);

        let table = Tensor::from_vec(vec![3, 2], vec![10.0, 11.0, 20.0, 21.0, 30.0, 31.0]).unwrap();
        let e1 = table.embed(1).unwrap();
        assert_eq!(e1.shape, vec![2]);
        assert_eq!(e1.data, vec![20.0, 21.0]);
        assert!(table.embed(3).is_err());

        let r0 = Tensor::from_vec(vec![4], vec![1.0, 2.0, 3.0, 4.0]).unwrap().rope(0, 10000.0).unwrap();
        assert_eq!(r0.data, vec![1.0, 2.0, 3.0, 4.0]);
        let r1 = Tensor::from_vec(vec![2], vec![1.0, 0.0]).unwrap().rope(1, 10000.0).unwrap();
        assert!((r1.data[0] - 1.0f32.cos()).abs() < 1e-5);
        assert!((r1.data[1] - 1.0f32.sin()).abs() < 1e-5);

        // Prefill causal_attention == incremental cache_write + kv_attention!
        let q = Tensor::from_vec(vec![3, 2], vec![1.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let k = Tensor::from_vec(vec![3, 2], vec![1.0, 0.0, 0.0, 2.0, 1.0, 1.0]).unwrap();
        let v = Tensor::from_vec(vec![3, 2], vec![1.0, 10.0, 2.0, 20.0, 3.0, 30.0]).unwrap();
        let causal = q.causal_attention(&k, &v).unwrap();

        let mut kc = Tensor::zeros(vec![4, 2]).unwrap();
        let mut vc = Tensor::zeros(vec![4, 2]).unwrap();
        for pos in 0..3 {
            let q_row = Tensor::from_vec(vec![2], q.data[pos * 2..(pos + 1) * 2].to_vec()).unwrap();
            let k_row = Tensor::from_vec(vec![2], k.data[pos * 2..(pos + 1) * 2].to_vec()).unwrap();
            let v_row = Tensor::from_vec(vec![2], v.data[pos * 2..(pos + 1) * 2].to_vec()).unwrap();
            kc = kc.cache_write(pos as i64, &k_row).unwrap();
            vc = vc.cache_write(pos as i64, &v_row).unwrap();
            let step = q_row.kv_attention(&kc, &vc, (pos + 1) as i64).unwrap();
            assert!((step.data[0] - causal.data[pos * 2]).abs() < 1e-5);
            assert!((step.data[1] - causal.data[pos * 2 + 1]).abs() < 1e-5);
        }
    }

    #[test]
    fn tensor_l2_norm_cosine_sim_and_topk() {
        let v = Tensor::from_vec(vec![2], vec![3.0, 4.0]).unwrap();
        assert!((v.l2_norm_scalar().unwrap() - 5.0).abs() < 1e-5);

        let mat = Tensor::from_vec(vec![3, 2], vec![3.0, 4.0, 0.0, 0.0, 1.0, 0.0]).unwrap();
        let norms = mat.l2_norm_rows().unwrap();
        assert_eq!(norms.shape, vec![3]);
        assert!((norms.data[0] - 5.0).abs() < 1e-5);
        assert_eq!(norms.data[1], 0.0);
        assert!((norms.data[2] - 1.0).abs() < 1e-5);

        let a = Tensor::from_vec(vec![2], vec![1.0, 0.0]).unwrap();
        let b = Tensor::from_vec(vec![2], vec![0.0, 1.0]).unwrap();
        let zero = Tensor::from_vec(vec![2], vec![0.0, 0.0]).unwrap();
        match a.cosine_sim(&a).unwrap() {
            MatmulOut::Scalar(s) => assert!((s - 1.0).abs() < 1e-5),
            _ => panic!("expected scalar"),
        }
        match a.cosine_sim(&b).unwrap() {
            MatmulOut::Scalar(s) => assert!(s.abs() < 1e-5),
            _ => panic!("expected scalar"),
        }
        match a.cosine_sim(&zero).unwrap() {
            MatmulOut::Scalar(s) => assert_eq!(s, 0.0),
            _ => panic!("expected scalar"),
        }

        let q = Tensor::from_vec(vec![2], vec![1.0, 0.0]).unwrap();
        match mat.cosine_sim(&q).unwrap() {
            MatmulOut::Tensor(t) => {
                assert_eq!(t.shape, vec![3]);
                assert!((t.data[0] - 0.6).abs() < 1e-5);
                assert_eq!(t.data[1], 0.0);
                assert!((t.data[2] - 1.0).abs() < 1e-5);
            }
            _ => panic!("expected 1D tensor"),
        }

        let bank = Tensor::from_vec(vec![2, 2], vec![1.0, 0.0, 0.0, 1.0]).unwrap();
        match mat.cosine_sim(&bank).unwrap() {
            MatmulOut::Tensor(t) => {
                assert_eq!(t.shape, vec![3, 2]);
                assert!((t.data[0] - 0.6).abs() < 1e-5);
                assert!((t.data[1] - 0.8).abs() < 1e-5);
                assert_eq!(t.data[2], 0.0);
                assert!((t.data[4] - 1.0).abs() < 1e-5);
            }
            _ => panic!("expected 2D tensor"),
        }

        let scores = Tensor::from_vec(vec![5], vec![0.2, 0.9, 0.9, f32::NAN, -0.5]).unwrap();
        assert_eq!(scores.topk(3).unwrap(), vec![1, 2, 0]);
        assert_eq!(scores.topk(10).unwrap(), vec![1, 2, 0, 4, 3]);
        assert_eq!(scores.topk(0).unwrap(), Vec::<i64>::new());
        assert!(scores.topk(-1).is_err());
    }
}
