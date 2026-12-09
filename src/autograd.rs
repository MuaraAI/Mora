// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use crate::diagnostic::RuntimeError;
use crate::tensor::{broadcast_strides, ElementwiseOp, Tensor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GradRef {
    pub tape_gen: u64,
    pub node_id: usize,
}

#[derive(Debug, Clone)]
pub enum TapeOp {
    Leaf,
    Neg {
        a: Option<usize>,
    },
    ElemBin {
        op: ElementwiseOp,
        a: Option<usize>,
        b: Option<usize>,
        a_val: Tensor,
        b_val: Tensor,
    },
    ScalarBin {
        op: ElementwiseOp,
        t: Option<usize>,
        s: Option<usize>,
        t_val: Tensor,
        s_val: f32,
        scalar_left: bool,
    },
    ScalarScalarBin {
        op: ElementwiseOp,
        a: Option<usize>,
        b: Option<usize>,
        a_val: f32,
        b_val: f32,
    },
    ScalarNeg {
        a: Option<usize>,
    },
    MatMul {
        a: Option<usize>,
        b: Option<usize>,
        a_val: Tensor,
        b_val: Tensor,
    },
    Relu {
        a: Option<usize>,
        a_val: Tensor,
    },
    Transpose {
        a: Option<usize>,
    },
    Exp {
        a: Option<usize>,
        out_val: Tensor,
    },
    Log {
        a: Option<usize>,
        a_val: Tensor,
    },
    Sigmoid {
        a: Option<usize>,
        out_val: Tensor,
    },
    Silu {
        a: Option<usize>,
        a_val: Tensor,
    },
    Tanh {
        a: Option<usize>,
        out_val: Tensor,
    },
    Softmax {
        a: Option<usize>,
        out_val: Tensor,
    },
    Sum {
        a: Option<usize>,
        a_shape: Vec<usize>,
    },
    Mean {
        a: Option<usize>,
        a_shape: Vec<usize>,
    },
    MseLoss {
        pred: Option<usize>,
        target: Option<usize>,
        pred_val: Tensor,
        target_val: Tensor,
    },
    CrossEntropy {
        logits: Option<usize>,
        targets: Option<usize>,
        probs: Tensor,
        log_probs: Tensor,
        targets_val: Tensor,
    },
    ScalarSqrt {
        a: Option<usize>,
        out_val: f32,
    },
    L2NormScalar {
        a: Option<usize>,
        a_val: Tensor,
        out_val: f32,
    },
    L2NormRows {
        a: Option<usize>,
        a_val: Tensor,
        out_val: Tensor,
    },
    RmsNorm {
        x: Option<usize>,
        w: Option<usize>,
        x_val: Tensor,
        w_val: Tensor,
        eps: f32,
    },
    Embed {
        tbl: Option<usize>,
        vocab: usize,
        dim: usize,
        id: usize,
    },
    CausalAttention {
        q: Option<usize>,
        k: Option<usize>,
        v: Option<usize>,
        q_val: Tensor,
        k_val: Tensor,
        v_val: Tensor,
    },
    Concat {
        a: Option<usize>,
        b: Option<usize>,
        a_shape: Vec<usize>,
        b_shape: Vec<usize>,
        axis: usize,
    },
    Reshape {
        a: Option<usize>,
    },
}

#[derive(Debug, Clone)]
struct TapeNode {
    shape: Option<Vec<usize>>, // None => scalar f32
    op: TapeOp,
    grad_tensor: Option<Vec<f32>>,
    grad_scalar: f32,
}

#[derive(Debug)]
pub struct AutogradTape {
    generation: u64,
    nodes: Vec<TapeNode>,
}

impl Default for AutogradTape {
    fn default() -> Self {
        Self::new()
    }
}

impl AutogradTape {
    pub fn new() -> Self {
        Self {
            generation: 1,
            nodes: Vec::new(),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn reset(&mut self) {
        self.nodes.clear();
        self.generation = self.generation.saturating_add(1);
    }

    pub fn track_tensor(&mut self, t: &Tensor) -> Tensor {
        let node_id = self.nodes.len();
        self.nodes.push(TapeNode {
            shape: Some(t.shape.clone()),
            op: TapeOp::Leaf,
            grad_tensor: None,
            grad_scalar: 0.0,
        });
        let mut out = t.detached();
        out.grad = Some(GradRef {
            tape_gen: self.generation,
            node_id,
        });
        out
    }

    pub fn validate_gen(&self, r: GradRef) -> Result<usize, RuntimeError> {
        if r.tape_gen != self.generation || r.node_id >= self.nodes.len() {
            return Err(RuntimeError::new(
                "autograd",
                format!(
                    "referensi autograd tidak valid (generasi {}, aktif {}): panggil autograd.track(...) setelah autograd.reset()",
                    r.tape_gen, self.generation
                ),
            ));
        }
        Ok(r.node_id)
    }

    /// Returns node_id if `r` belongs to the current active generation; `None` otherwise.
    pub fn active_node(&self, r: Option<GradRef>) -> Option<usize> {
        r.and_then(|g| {
            if g.tape_gen == self.generation && g.node_id < self.nodes.len() {
                Some(g.node_id)
            } else {
                None
            }
        })
    }

    pub fn record_tensor(&mut self, shape: Vec<usize>, op: TapeOp) -> GradRef {
        let node_id = self.nodes.len();
        self.nodes.push(TapeNode {
            shape: Some(shape),
            op,
            grad_tensor: None,
            grad_scalar: 0.0,
        });
        GradRef {
            tape_gen: self.generation,
            node_id,
        }
    }

    pub fn record_scalar(&mut self, op: TapeOp) -> GradRef {
        let node_id = self.nodes.len();
        self.nodes.push(TapeNode {
            shape: None,
            op,
            grad_tensor: None,
            grad_scalar: 0.0,
        });
        GradRef {
            tape_gen: self.generation,
            node_id,
        }
    }

    fn accum_tensor(&mut self, node_id: usize, contrib: &[f32]) {
        let slot = &mut self.nodes[node_id].grad_tensor;
        match slot {
            Some(buf) => {
                for (dst, &c) in buf.iter_mut().zip(contrib.iter()) {
                    *dst += c;
                }
            }
            None => {
                *slot = Some(contrib.to_vec());
            }
        }
    }

    fn accum_scalar(&mut self, node_id: usize, contrib: f32) {
        self.nodes[node_id].grad_scalar += contrib;
    }

    pub fn backward_scalar(&mut self, loss_ref: GradRef) -> Result<(), RuntimeError> {
        let root = self.validate_gen(loss_ref)?;
        if self.nodes[root].shape.is_some() {
            return Err(RuntimeError::new(
                "autograd",
                "autograd.backward hanya dapat dipanggil pada skalar loss bertipe f32",
            ));
        }

        for node in &mut self.nodes {
            node.grad_tensor = None;
            node.grad_scalar = 0.0;
        }
        self.nodes[root].grad_scalar = 1.0;

        for idx in (0..=root).rev() {
            let is_scalar = self.nodes[idx].shape.is_none();
            if is_scalar {
                let g = self.nodes[idx].grad_scalar;
                if g == 0.0 {
                    continue;
                }
                let op = self.nodes[idx].op.clone();
                match op {
                    TapeOp::Leaf => {}
                    TapeOp::ScalarNeg { a: Some(pa) } => {
                        self.accum_scalar(pa, -g);
                    }
                    TapeOp::ScalarSqrt { a: Some(pa), out_val } => {
                        if out_val > 1e-12 {
                            self.accum_scalar(pa, g * 0.5 / out_val);
                        }
                    }
                    TapeOp::L2NormScalar {
                        a: Some(pa),
                        a_val,
                        out_val,
                    } => {
                        if out_val > 1e-12 {
                            let inv = g / out_val;
                            let ga: Vec<f32> = a_val.data.iter().map(|&v| v * inv).collect();
                            self.accum_tensor(pa, &ga);
                        }
                    }
                    TapeOp::ScalarScalarBin {
                        op,
                        a,
                        b,
                        a_val,
                        b_val,
                    } => {
                        match op {
                            ElementwiseOp::Add => {
                                if let Some(pa) = a {
                                    self.accum_scalar(pa, g);
                                }
                                if let Some(pb) = b {
                                    self.accum_scalar(pb, g);
                                }
                            }
                            ElementwiseOp::Sub => {
                                if let Some(pa) = a {
                                    self.accum_scalar(pa, g);
                                }
                                if let Some(pb) = b {
                                    self.accum_scalar(pb, -g);
                                }
                            }
                            ElementwiseOp::Mul => {
                                if let Some(pa) = a {
                                    self.accum_scalar(pa, g * b_val);
                                }
                                if let Some(pb) = b {
                                    self.accum_scalar(pb, g * a_val);
                                }
                            }
                            ElementwiseOp::Div => {
                                if let Some(pa) = a {
                                    self.accum_scalar(pa, g / b_val);
                                }
                                if let Some(pb) = b {
                                    self.accum_scalar(pb, -g * a_val / (b_val * b_val));
                                }
                            }
                        }
                    }
                    TapeOp::MatMul { a, b, a_val, b_val } => {
                        // 1D dot product: [K] @ [K] -> scalar
                        if let Some(pa) = a {
                            let ga: Vec<f32> = b_val.data.iter().map(|&bv| g * bv).collect();
                            self.accum_tensor(pa, &ga);
                        }
                        if let Some(pb) = b {
                            let gb: Vec<f32> = a_val.data.iter().map(|&av| g * av).collect();
                            self.accum_tensor(pb, &gb);
                        }
                    }
                    TapeOp::Sum { a: Some(pa), a_shape } => {
                        let len: usize = a_shape.iter().product();
                        let ga = vec![g; len];
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::Mean { a: Some(pa), a_shape } => {
                        let len: usize = a_shape.iter().product();
                        let scale = if len > 0 { g / (len as f32) } else { 0.0 };
                        let ga = vec![scale; len];
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::MseLoss {
                        pred,
                        target,
                        pred_val,
                        target_val,
                    } => {
                        let n = pred_val.data.len();
                        let scale = if n > 0 { g * 2.0 / (n as f32) } else { 0.0 };
                        if pred.is_some() || target.is_some() {
                            let diff: Vec<f32> = pred_val
                                .data
                                .iter()
                                .zip(target_val.data.iter())
                                .map(|(&p, &t)| scale * (p - t))
                                .collect();
                            if let Some(pp) = pred {
                                self.accum_tensor(pp, &diff);
                            }
                            if let Some(pt) = target {
                                let neg_diff: Vec<f32> = diff.iter().map(|&v| -v).collect();
                                self.accum_tensor(pt, &neg_diff);
                            }
                        }
                    }
                    TapeOp::CrossEntropy {
                        logits,
                        targets,
                        probs,
                        log_probs,
                        targets_val,
                    } => {
                        let rows = probs.shape[0];
                        let cols = probs.shape[1];
                        let inv_b = if rows > 0 { g / (rows as f32) } else { 0.0 };
                        if let Some(pl) = logits {
                            let mut gl = vec![0.0f32; rows * cols];
                            for r in 0..rows {
                                let row_off = r * cols;
                                let row_sum: f32 =
                                    targets_val.data[row_off..row_off + cols].iter().sum();
                                for c in 0..cols {
                                    let p = probs.data[row_off + c];
                                    let t = targets_val.data[row_off + c];
                                    gl[row_off + c] = inv_b * (row_sum * p - t);
                                }
                            }
                            self.accum_tensor(pl, &gl);
                        }
                        if let Some(pt) = targets {
                            let gt: Vec<f32> =
                                log_probs.data.iter().map(|&lp| -inv_b * lp).collect();
                            self.accum_tensor(pt, &gt);
                        }
                    }
                    _ => {}
                }
            } else {
                let Some(grad_out) = self.nodes[idx].grad_tensor.take() else {
                    continue;
                };
                // Put it back so user `autograd.grad` can inspect any intermediate/leaf node if needed
                self.nodes[idx].grad_tensor = Some(grad_out.clone());
                let out_shape = self.nodes[idx].shape.clone().unwrap_or_default();
                let op = self.nodes[idx].op.clone();

                match op {
                    TapeOp::Leaf => {}
                    TapeOp::Neg { a: Some(pa) } => {
                        let ga: Vec<f32> = grad_out.iter().map(|&v| -v).collect();
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::ElemBin {
                        op,
                        a,
                        b,
                        a_val,
                        b_val,
                    } => {
                        let max_rank = out_shape.len();
                        let out_len = grad_out.len();
                        let l_strides = broadcast_strides(&a_val.shape, max_rank);
                        let r_strides = broadcast_strides(&b_val.shape, max_rank);
                        let mut ga = a.map(|_| vec![0.0f32; a_val.data.len()]);
                        let mut gb = b.map(|_| vec![0.0f32; b_val.data.len()]);
                        let mut coords = vec![0usize; max_rank];

                        for &g in &grad_out {
                            let mut l_off = 0usize;
                            let mut r_off = 0usize;
                            for axis in 0..max_rank {
                                l_off += coords[axis] * l_strides[axis];
                                r_off += coords[axis] * r_strides[axis];
                            }
                            let av = a_val.data[l_off];
                            let bv = b_val.data[r_off];
                            match op {
                                ElementwiseOp::Add => {
                                    if let Some(ref mut buf) = ga {
                                        buf[l_off] += g;
                                    }
                                    if let Some(ref mut buf) = gb {
                                        buf[r_off] += g;
                                    }
                                }
                                ElementwiseOp::Sub => {
                                    if let Some(ref mut buf) = ga {
                                        buf[l_off] += g;
                                    }
                                    if let Some(ref mut buf) = gb {
                                        buf[r_off] -= g;
                                    }
                                }
                                ElementwiseOp::Mul => {
                                    if let Some(ref mut buf) = ga {
                                        buf[l_off] += g * bv;
                                    }
                                    if let Some(ref mut buf) = gb {
                                        buf[r_off] += g * av;
                                    }
                                }
                                ElementwiseOp::Div => {
                                    if let Some(ref mut buf) = ga {
                                        buf[l_off] += g / bv;
                                    }
                                    if let Some(ref mut buf) = gb {
                                        buf[r_off] -= g * av / (bv * bv);
                                    }
                                }
                            }
                            if out_len > 0 {
                                for axis in (0..max_rank).rev() {
                                    coords[axis] += 1;
                                    if coords[axis] < out_shape[axis] {
                                        break;
                                    }
                                    coords[axis] = 0;
                                }
                            }
                        }

                        if let (Some(pa), Some(buf)) = (a, ga) {
                            self.accum_tensor(pa, &buf);
                        }
                        if let (Some(pb), Some(buf)) = (b, gb) {
                            self.accum_tensor(pb, &buf);
                        }
                    }
                    TapeOp::ScalarBin {
                        op,
                        t,
                        s,
                        t_val,
                        s_val,
                        scalar_left,
                    } => {
                        let mut gt = t.map(|_| vec![0.0f32; t_val.data.len()]);
                        let mut gs = 0.0f32;
                        for (i, (&g, &tv)) in grad_out.iter().zip(t_val.data.iter()).enumerate() {
                            match op {
                                ElementwiseOp::Add => {
                                    if let Some(ref mut buf) = gt {
                                        buf[i] = g;
                                    }
                                    gs += g;
                                }
                                ElementwiseOp::Sub => {
                                    if scalar_left {
                                        gs += g;
                                        if let Some(ref mut buf) = gt {
                                            buf[i] = -g;
                                        }
                                    } else {
                                        if let Some(ref mut buf) = gt {
                                            buf[i] = g;
                                        }
                                        gs -= g;
                                    }
                                }
                                ElementwiseOp::Mul => {
                                    if let Some(ref mut buf) = gt {
                                        buf[i] = g * s_val;
                                    }
                                    gs += g * tv;
                                }
                                ElementwiseOp::Div => {
                                    if scalar_left {
                                        gs += g / tv;
                                        if let Some(ref mut buf) = gt {
                                            buf[i] = -g * s_val / (tv * tv);
                                        }
                                    } else {
                                        if let Some(ref mut buf) = gt {
                                            buf[i] = g / s_val;
                                        }
                                        gs -= g * tv / (s_val * s_val);
                                    }
                                }
                            }
                        }
                        if let (Some(pt), Some(buf)) = (t, gt) {
                            self.accum_tensor(pt, &buf);
                        }
                        if let Some(ps) = s {
                            self.accum_scalar(ps, gs);
                        }
                    }
                    TapeOp::MatMul { a, b, a_val, b_val } => {
                        match (a_val.shape.as_slice(), b_val.shape.as_slice()) {
                            ([m, k], [_, n]) => {
                                let (m, k, n) = (*m, *k, *n);
                                if let Some(pa) = a {
                                    let mut ga = vec![0.0f32; m * k];
                                    for i in 0..m {
                                        for j in 0..n {
                                            let gij = grad_out[i * n + j];
                                            for p in 0..k {
                                                ga[i * k + p] += gij * b_val.data[p * n + j];
                                            }
                                        }
                                    }
                                    self.accum_tensor(pa, &ga);
                                }
                                if let Some(pb) = b {
                                    let mut gb = vec![0.0f32; k * n];
                                    for i in 0..m {
                                        for p in 0..k {
                                            let aip = a_val.data[i * k + p];
                                            for j in 0..n {
                                                gb[p * n + j] += aip * grad_out[i * n + j];
                                            }
                                        }
                                    }
                                    self.accum_tensor(pb, &gb);
                                }
                            }
                            ([m, k], [_]) => {
                                let (m, k) = (*m, *k);
                                if let Some(pa) = a {
                                    let mut ga = vec![0.0f32; m * k];
                                    for i in 0..m {
                                        let gi = grad_out[i];
                                        for p in 0..k {
                                            ga[i * k + p] = gi * b_val.data[p];
                                        }
                                    }
                                    self.accum_tensor(pa, &ga);
                                }
                                if let Some(pb) = b {
                                    let mut gb = vec![0.0f32; k];
                                    for (i, &gi) in grad_out.iter().enumerate().take(m) {
                                        for (p, gb_p) in gb.iter_mut().enumerate().take(k) {
                                            *gb_p += a_val.data[i * k + p] * gi;
                                        }
                                    }
                                    self.accum_tensor(pb, &gb);
                                }
                            }
                            ([k], [_, n]) => {
                                let (k, n) = (*k, *n);
                                if let Some(pa) = a {
                                    let mut ga = vec![0.0f32; k];
                                    for (p, ga_p) in ga.iter_mut().enumerate().take(k) {
                                        let mut acc = 0.0f32;
                                        for (j, &gj) in grad_out.iter().enumerate().take(n) {
                                            acc += b_val.data[p * n + j] * gj;
                                        }
                                        *ga_p = acc;
                                    }
                                    self.accum_tensor(pa, &ga);
                                }
                                if let Some(pb) = b {
                                    let mut gb = vec![0.0f32; k * n];
                                    for p in 0..k {
                                        let ap = a_val.data[p];
                                        for j in 0..n {
                                            gb[p * n + j] = ap * grad_out[j];
                                        }
                                    }
                                    self.accum_tensor(pb, &gb);
                                }
                            }
                            _ => {}
                        }
                    }
                    TapeOp::Relu { a: Some(pa), a_val } => {
                        let ga: Vec<f32> = grad_out
                            .iter()
                            .zip(a_val.data.iter())
                            .map(|(&g, &x)| if x > 0.0 { g } else { 0.0 })
                            .collect();
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::Transpose { a: Some(pa) } => {
                        if out_shape.len() == 2 {
                            let rows_out = out_shape[0]; // original N
                            let cols_out = out_shape[1]; // original M
                            let mut ga = vec![0.0f32; rows_out * cols_out];
                            for r in 0..rows_out {
                                for c in 0..cols_out {
                                    ga[c * rows_out + r] = grad_out[r * cols_out + c];
                                }
                            }
                            self.accum_tensor(pa, &ga);
                        }
                    }
                    TapeOp::Exp { a: Some(pa), out_val } => {
                        let ga: Vec<f32> = grad_out
                            .iter()
                            .zip(out_val.data.iter())
                            .map(|(&g, &y)| g * y)
                            .collect();
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::Log { a: Some(pa), a_val } => {
                        let ga: Vec<f32> = grad_out
                            .iter()
                            .zip(a_val.data.iter())
                            .map(|(&g, &x)| g / x)
                            .collect();
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::Sigmoid { a: Some(pa), out_val } => {
                        let ga: Vec<f32> = grad_out
                            .iter()
                            .zip(out_val.data.iter())
                            .map(|(&g, &y)| g * y * (1.0 - y))
                            .collect();
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::Silu { a: Some(pa), a_val } => {
                        let ga: Vec<f32> = grad_out
                            .iter()
                            .zip(a_val.data.iter())
                            .map(|(&g, &x)| {
                                let sig = if x >= 0.0 {
                                    1.0 / (1.0 + (-x).exp())
                                } else {
                                    let e = x.exp();
                                    e / (1.0 + e)
                                };
                                g * sig * (1.0 + x * (1.0 - sig))
                            })
                            .collect();
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::Tanh { a: Some(pa), out_val } => {
                        let ga: Vec<f32> = grad_out
                            .iter()
                            .zip(out_val.data.iter())
                            .map(|(&g, &y)| g * (1.0 - y * y))
                            .collect();
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::Softmax { a: Some(pa), out_val } => {
                        let cols = *out_shape.last().unwrap_or(&0);
                        let rows = out_val.data.len().checked_div(cols).unwrap_or(0);
                        let mut ga = vec![0.0f32; out_val.data.len()];
                        for r in 0..rows {
                            let off = r * cols;
                            let mut dot = 0.0f32;
                            for c in 0..cols {
                                dot += grad_out[off + c] * out_val.data[off + c];
                            }
                            for c in 0..cols {
                                ga[off + c] = out_val.data[off + c] * (grad_out[off + c] - dot);
                            }
                        }
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::L2NormRows {
                        a: Some(pa),
                        a_val,
                        out_val,
                    } => {
                        let rows = out_val.data.len();
                        let cols = a_val.data.len().checked_div(rows).unwrap_or(0);
                        let mut ga = vec![0.0f32; a_val.data.len()];
                        for (r, &g_row) in grad_out.iter().enumerate().take(rows) {
                            let norm = out_val.data[r];
                            if norm > 1e-12 {
                                let scale = g_row / norm;
                                let off = r * cols;
                                for c in 0..cols {
                                    ga[off + c] = a_val.data[off + c] * scale;
                                }
                            }
                        }
                        self.accum_tensor(pa, &ga);
                    }
                    TapeOp::RmsNorm {
                        x,
                        w,
                        x_val,
                        w_val,
                        eps,
                    } => {
                        let cols = w_val.data.len();
                        let rows = x_val.data.len().checked_div(cols).unwrap_or(0);
                        let mut gx = if x.is_some() {
                            vec![0.0f32; x_val.data.len()]
                        } else {
                            Vec::new()
                        };
                        let mut gw = if w.is_some() {
                            vec![0.0f32; cols]
                        } else {
                            Vec::new()
                        };
                        for r in 0..rows {
                            let off = r * cols;
                            let x_row = &x_val.data[off..off + cols];
                            let dy_row = &grad_out[off..off + cols];
                            let sq_sum: f32 = x_row.iter().map(|&v| v * v).sum();
                            let inv = 1.0f32 / (sq_sum / (cols as f32) + eps).sqrt();
                            let mut mean_mx = 0.0f32;
                            for c in 0..cols {
                                let x_hat = x_row[c] * inv;
                                if w.is_some() {
                                    gw[c] += dy_row[c] * x_hat;
                                }
                                mean_mx += dy_row[c] * w_val.data[c] * x_hat;
                            }
                            mean_mx /= cols as f32;
                            if x.is_some() {
                                for c in 0..cols {
                                    let x_hat = x_row[c] * inv;
                                    gx[off + c] = inv * (dy_row[c] * w_val.data[c] - x_hat * mean_mx);
                                }
                            }
                        }
                        if let Some(px) = x {
                            self.accum_tensor(px, &gx);
                        }
                        if let Some(pw) = w {
                            self.accum_tensor(pw, &gw);
                        }
                    }
                    TapeOp::Embed {
                        tbl: Some(pt),
                        vocab,
                        dim,
                        id,
                    } => {
                        if id < vocab {
                            let mut gt = vec![0.0f32; vocab * dim];
                            let off = id * dim;
                            let n = dim.min(grad_out.len());
                            gt[off..off + n].copy_from_slice(&grad_out[..n]);
                            self.accum_tensor(pt, &gt);
                        }
                    }
                    TapeOp::CausalAttention {
                        q,
                        k,
                        v,
                        q_val,
                        k_val,
                        v_val,
                    } => {
                        let [seq, dim] = *q_val.shape.as_slice() else {
                            continue;
                        };
                        let scale = 1.0f32 / (dim as f32).sqrt();
                        let mut dq = if q.is_some() {
                            vec![0.0f32; seq * dim]
                        } else {
                            Vec::new()
                        };
                        let mut dk = if k.is_some() {
                            vec![0.0f32; seq * dim]
                        } else {
                            Vec::new()
                        };
                        let mut dv = if v.is_some() {
                            vec![0.0f32; seq * dim]
                        } else {
                            Vec::new()
                        };
                        let mut probs = vec![0.0f32; seq];
                        let mut dp = vec![0.0f32; seq];
                        for i in 0..seq {
                            let q_row = &q_val.data[i * dim..(i + 1) * dim];
                            let do_row = &grad_out[i * dim..(i + 1) * dim];
                            let mut max_s = f32::NEG_INFINITY;
                            for (j, prob_slot) in probs.iter_mut().enumerate().take(i + 1) {
                                let k_row = &k_val.data[j * dim..(j + 1) * dim];
                                let dot: f32 =
                                    q_row.iter().zip(k_row.iter()).map(|(&a, &b)| a * b).sum();
                                let sc = dot * scale;
                                *prob_slot = sc;
                                if sc > max_s {
                                    max_s = sc;
                                }
                            }
                            let mut sum_e = 0.0f32;
                            for p in &mut probs[..=i] {
                                let e = (*p - max_s).exp();
                                *p = e;
                                sum_e += e;
                            }
                            let inv = 1.0f32 / sum_e;
                            let mut dot_p = 0.0f32;
                            for j in 0..=i {
                                let pij = probs[j] * inv;
                                probs[j] = pij;
                                let v_row = &v_val.data[j * dim..(j + 1) * dim];
                                if v.is_some() {
                                    let dv_row = &mut dv[j * dim..(j + 1) * dim];
                                    for c in 0..dim {
                                        dv_row[c] += pij * do_row[c];
                                    }
                                }
                                let dpj: f32 =
                                    do_row.iter().zip(v_row.iter()).map(|(&a, &b)| a * b).sum();
                                dp[j] = dpj;
                                dot_p += pij * dpj;
                            }
                            if q.is_some() || k.is_some() {
                                for j in 0..=i {
                                    let ds = probs[j] * (dp[j] - dot_p) * scale;
                                    let k_row = &k_val.data[j * dim..(j + 1) * dim];
                                    if q.is_some() {
                                        let dq_row = &mut dq[i * dim..(i + 1) * dim];
                                        for c in 0..dim {
                                            dq_row[c] += ds * k_row[c];
                                        }
                                    }
                                    if k.is_some() {
                                        let dk_row = &mut dk[j * dim..(j + 1) * dim];
                                        for c in 0..dim {
                                            dk_row[c] += ds * q_row[c];
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(pq) = q {
                            self.accum_tensor(pq, &dq);
                        }
                        if let Some(pk) = k {
                            self.accum_tensor(pk, &dk);
                        }
                        if let Some(pv) = v {
                            self.accum_tensor(pv, &dv);
                        }
                    }
                    TapeOp::Concat {
                        a,
                        b,
                        a_shape,
                        b_shape,
                        axis,
                    } => {
                        let outer: usize = out_shape[..axis].iter().product();
                        let inner: usize = out_shape[axis + 1..].iter().product();
                        let a_dim = a_shape[axis];
                        let b_dim = b_shape[axis];
                        let out_dim = a_dim + b_dim;
                        let mut ga = if a.is_some() {
                            Vec::with_capacity(a_shape.iter().product())
                        } else {
                            Vec::new()
                        };
                        let mut gb = if b.is_some() {
                            Vec::with_capacity(b_shape.iter().product())
                        } else {
                            Vec::new()
                        };
                        for o in 0..outer {
                            let base = o * out_dim * inner;
                            let mid = base + a_dim * inner;
                            let end = mid + b_dim * inner;
                            if a.is_some() {
                                ga.extend_from_slice(&grad_out[base..mid]);
                            }
                            if b.is_some() {
                                gb.extend_from_slice(&grad_out[mid..end]);
                            }
                        }
                        if let Some(pa) = a {
                            self.accum_tensor(pa, &ga);
                        }
                        if let Some(pb) = b {
                            self.accum_tensor(pb, &gb);
                        }
                    }
                    TapeOp::Reshape { a: Some(pa) } => {
                        self.accum_tensor(pa, &grad_out);
                    }
                    _ => {}
                }
            }
        }

        Ok(())
    }

    pub fn get_tensor_grad(&self, t: &Tensor) -> Result<Tensor, RuntimeError> {
        let Some(gref) = t.grad else {
            return Err(RuntimeError::new(
                "autograd",
                "tensor belum ditrack dengan autograd.track(...); tidak memiliki gradien",
            ));
        };
        let nid = self.validate_gen(gref)?;
        let node = &self.nodes[nid];
        let Some(expected_shape) = &node.shape else {
            return Err(RuntimeError::new(
                "autograd",
                "node autograd bukan tensor",
            ));
        };
        let data = match &node.grad_tensor {
            Some(buf) => buf.clone(),
            None => vec![0.0f32; expected_shape.iter().product()],
        };
        Tensor::from_vec(t.shape.clone(), data)
    }
}

pub fn unbroadcast_grad(grad: &[f32], out_shape: &[usize], orig_shape: &[usize]) -> Vec<f32> {
    let orig_len: usize = orig_shape.iter().product();
    let mut acc = vec![0.0f32; orig_len];
    if grad.is_empty() || orig_len == 0 {
        return acc;
    }
    let max_rank = out_shape.len();
    let orig_strides = broadcast_strides(orig_shape, max_rank);
    let mut coords = vec![0usize; max_rank];
    for &g in grad {
        let mut off = 0usize;
        for axis in 0..max_rank {
            off += coords[axis] * orig_strides[axis];
        }
        acc[off] += g;
        for axis in (0..max_rank).rev() {
            coords[axis] += 1;
            if coords[axis] < out_shape[axis] {
                break;
            }
            coords[axis] = 0;
        }
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tensor::MatmulOut;

    #[allow(clippy::too_many_arguments)]
    fn eval_forward(
        tape: &mut AutogradTape,
        x: &Tensor,
        w1: &Tensor,
        b1: &Tensor,
        w2: &Tensor,
        v: &Tensor,
        target: &Tensor,
        scale_val: f32,
        track: bool,
    ) -> (Vec<Tensor>, f32, Option<GradRef>) {
        let (tx, tw1, tb1, tw2, tv) = if track {
            (
                tape.track_tensor(x),
                tape.track_tensor(w1),
                tape.track_tensor(b1),
                tape.track_tensor(w2),
                tape.track_tensor(v),
            )
        } else {
            (
                x.detached(),
                w1.detached(),
                b1.detached(),
                w2.detached(),
                v.detached(),
            )
        };

        // 2-layer MLP + scalar ops + transpose + exp/log + softmax + mse_loss + cross_entropy
        let h1_mm = match tx.matmul(&tw1).unwrap() {
            MatmulOut::Tensor(t) => t,
            _ => unreachable!(),
        };
        let mut h1 = h1_mm;
        if track {
            let gref = tape.record_tensor(
                h1.shape.clone(),
                TapeOp::MatMul {
                    a: tape.active_node(tx.grad),
                    b: tape.active_node(tw1.grad),
                    a_val: tx.clone(),
                    b_val: tw1.clone(),
                },
            );
            h1.grad = Some(gref);
        }

        let mut h1b = h1.broadcast_op(&tb1, ElementwiseOp::Add).unwrap();
        if track {
            let gref = tape.record_tensor(
                h1b.shape.clone(),
                TapeOp::ElemBin {
                    op: ElementwiseOp::Add,
                    a: tape.active_node(h1.grad),
                    b: tape.active_node(tb1.grad),
                    a_val: h1.clone(),
                    b_val: tb1.clone(),
                },
            );
            h1b.grad = Some(gref);
        }

        let mut h_tanh = h1b.tanh();
        if track {
            let gref = tape.record_tensor(
                h_tanh.shape.clone(),
                TapeOp::Tanh {
                    a: tape.active_node(h1b.grad),
                    out_val: h_tanh.clone(),
                },
            );
            h_tanh.grad = Some(gref);
        }

        let mut h_relu = h_tanh.relu();
        if track {
            let gref = tape.record_tensor(
                h_relu.shape.clone(),
                TapeOp::Relu {
                    a: tape.active_node(h_tanh.grad),
                    a_val: h_tanh.clone(),
                },
            );
            h_relu.grad = Some(gref);
        }

        let mut tw2_t = tw2.transpose().unwrap();
        if track {
            let gref = tape.record_tensor(
                tw2_t.shape.clone(),
                TapeOp::Transpose {
                    a: tape.active_node(tw2.grad),
                },
            );
            tw2_t.grad = Some(gref);
        }

        let MatmulOut::Tensor(mut logits) = h_relu.matmul(&tw2_t).unwrap() else {
            unreachable!();
        };
        if track {
            let gref = tape.record_tensor(
                logits.shape.clone(),
                TapeOp::MatMul {
                    a: tape.active_node(h_relu.grad),
                    b: tape.active_node(tw2_t.grad),
                    a_val: h_relu.clone(),
                    b_val: tw2_t.clone(),
                },
            );
            logits.grad = Some(gref);
        }

        let mut sig = logits.sigmoid();
        if track {
            let gref = tape.record_tensor(
                sig.shape.clone(),
                TapeOp::Sigmoid {
                    a: tape.active_node(logits.grad),
                    out_val: sig.clone(),
                },
            );
            sig.grad = Some(gref);
        }

        let mut scaled = sig.scalar_op(scale_val, false, ElementwiseOp::Mul);
        if track {
            let gref = tape.record_tensor(
                scaled.shape.clone(),
                TapeOp::ScalarBin {
                    op: ElementwiseOp::Mul,
                    t: tape.active_node(sig.grad),
                    s: None,
                    t_val: sig.clone(),
                    s_val: scale_val,
                    scalar_left: false,
                },
            );
            scaled.grad = Some(gref);
        }

        let mse = scaled.mse_loss(target).unwrap();
        let mse_ref = if track {
            Some(tape.record_scalar(TapeOp::MseLoss {
                pred: tape.active_node(scaled.grad),
                target: None,
                pred_val: scaled.clone(),
                target_val: target.clone(),
            }))
        } else {
            None
        };

        let (ce, probs, log_probs) = logits.cross_entropy_with_cache(target).unwrap();
        let ce_ref = if track {
            Some(tape.record_scalar(TapeOp::CrossEntropy {
                logits: tape.active_node(logits.grad),
                targets: None,
                probs,
                log_probs,
                targets_val: target.clone(),
            }))
        } else {
            None
        };

        let mut sm = logits.softmax().unwrap();
        if track {
            let gref = tape.record_tensor(
                sm.shape.clone(),
                TapeOp::Softmax {
                    a: tape.active_node(logits.grad),
                    out_val: sm.clone(),
                },
            );
            sm.grad = Some(gref);
        }

        let mut sm_silu = sm.silu();
        if track {
            let gref = tape.record_tensor(
                sm_silu.shape.clone(),
                TapeOp::Silu {
                    a: tape.active_node(sm.grad),
                    a_val: sm.clone(),
                },
            );
            sm_silu.grad = Some(gref);
        }

        let mut sm_plus = sm_silu.scalar_op(0.1, false, ElementwiseOp::Add);
        if track {
            let gref = tape.record_tensor(
                sm_plus.shape.clone(),
                TapeOp::ScalarBin {
                    op: ElementwiseOp::Add,
                    t: tape.active_node(sm_silu.grad),
                    s: None,
                    t_val: sm_silu.clone(),
                    s_val: 0.1,
                    scalar_left: false,
                },
            );
            sm_plus.grad = Some(gref);
        }

        let mut sm_log = sm_plus.log().unwrap();
        if track {
            let gref = tape.record_tensor(
                sm_log.shape.clone(),
                TapeOp::Log {
                    a: tape.active_node(sm_plus.grad),
                    a_val: sm_plus.clone(),
                },
            );
            sm_log.grad = Some(gref);
        }

        let mut sm_exp = sm_log.exp();
        if track {
            let gref = tape.record_tensor(
                sm_exp.shape.clone(),
                TapeOp::Exp {
                    a: tape.active_node(sm_log.grad),
                    out_val: sm_exp.clone(),
                },
            );
            sm_exp.grad = Some(gref);
        }

        let mean_reg = sm_exp.mean().unwrap();
        let mean_ref = if track {
            Some(tape.record_scalar(TapeOp::Mean {
                a: tape.active_node(sm_exp.grad),
                a_shape: sm_exp.shape.clone(),
            }))
        } else {
            None
        };

        let mut tw1_sq = tw1.broadcast_op(&tw1, ElementwiseOp::Mul).unwrap();
        if track {
            let gref = tape.record_tensor(
                tw1_sq.shape.clone(),
                TapeOp::ElemBin {
                    op: ElementwiseOp::Mul,
                    a: tape.active_node(tw1.grad),
                    b: tape.active_node(tw1.grad),
                    a_val: tw1.clone(),
                    b_val: tw1.clone(),
                },
            );
            tw1_sq.grad = Some(gref);
        }
        let w1_reg = 0.05 * tw1_sq.sum();
        let sum_ref = if track {
            let sref = tape.record_scalar(TapeOp::Sum {
                a: tape.active_node(tw1_sq.grad),
                a_shape: tw1_sq.shape.clone(),
            });
            Some(tape.record_scalar(TapeOp::ScalarScalarBin {
                op: ElementwiseOp::Mul,
                a: Some(sref.node_id),
                b: None,
                a_val: tw1_sq.sum(),
                b_val: 0.05,
            }))
        } else {
            None
        };

        let MatmulOut::Scalar(vdot) = tv.matmul(&tv).unwrap() else {
            unreachable!();
        };
        let vdot_ref = if track {
            Some(tape.record_scalar(TapeOp::MatMul {
                a: tape.active_node(tv.grad),
                b: tape.active_node(tv.grad),
                a_val: tv.clone(),
                b_val: tv.clone(),
            }))
        } else {
            None
        };

        let loss_0 = mse + ce;
        let ref_0 = if track {
            Some(tape.record_scalar(TapeOp::ScalarScalarBin {
                op: ElementwiseOp::Add,
                a: mse_ref.map(|r| r.node_id),
                b: ce_ref.map(|r| r.node_id),
                a_val: mse,
                b_val: ce,
            }))
        } else {
            None
        };
        let loss_1 = loss_0 + 0.2 * mean_reg;
        let ref_1 = if track {
            let m2 = tape.record_scalar(TapeOp::ScalarScalarBin {
                op: ElementwiseOp::Mul,
                a: mean_ref.map(|r| r.node_id),
                b: None,
                a_val: mean_reg,
                b_val: 0.2,
            });
            Some(tape.record_scalar(TapeOp::ScalarScalarBin {
                op: ElementwiseOp::Add,
                a: ref_0.map(|r| r.node_id),
                b: Some(m2.node_id),
                a_val: loss_0,
                b_val: 0.2 * mean_reg,
            }))
        } else {
            None
        };
        let loss_2 = loss_1 + w1_reg + 0.1 * vdot;
        let ref_2 = if track {
            let r_tmp = tape.record_scalar(TapeOp::ScalarScalarBin {
                op: ElementwiseOp::Add,
                a: ref_1.map(|r| r.node_id),
                b: sum_ref.map(|r| r.node_id),
                a_val: loss_1,
                b_val: w1_reg,
            });
            let v_scaled = tape.record_scalar(TapeOp::ScalarScalarBin {
                op: ElementwiseOp::Mul,
                a: vdot_ref.map(|r| r.node_id),
                b: None,
                a_val: vdot,
                b_val: 0.1,
            });
            Some(tape.record_scalar(TapeOp::ScalarScalarBin {
                op: ElementwiseOp::Add,
                a: Some(r_tmp.node_id),
                b: Some(v_scaled.node_id),
                a_val: loss_1 + w1_reg,
                b_val: 0.1 * vdot,
            }))
        } else {
            None
        };

        (vec![tx, tw1, tb1, tw2, tv], loss_2, ref_2)
    }

    #[test]
    fn autograd_numerical_gradient_check_mlp_and_losses() {
        let x = Tensor::from_vec(vec![2, 3], vec![0.4, -0.7, 0.2, 0.9, 0.3, -0.5]).unwrap();
        let w1 =
            Tensor::from_vec(vec![3, 2], vec![0.6, -0.3, 0.5, 0.8, -0.2, 0.4]).unwrap();
        let b1 = Tensor::from_vec(vec![2], vec![0.25, -0.25]).unwrap();
        let w2 = Tensor::from_vec(vec![2, 2], vec![0.7, -0.4, 0.3, 0.9]).unwrap();
        let v = Tensor::from_vec(vec![3], vec![0.5, -0.6, 0.8]).unwrap();
        let target = Tensor::from_vec(vec![2, 2], vec![1.0, 0.0, 0.0, 1.0]).unwrap();

        let mut tape = AutogradTape::new();
        let (tracked, _loss, loss_ref) =
            eval_forward(&mut tape, &x, &w1, &b1, &w2, &v, &target, 1.2, true);
        tape.backward_scalar(loss_ref.unwrap()).unwrap();

        let grads: Vec<Tensor> = tracked
            .iter()
            .map(|t| tape.get_tensor_grad(t).unwrap())
            .collect();

        let eps = 5e-4f32;
        let orig_params = [x, w1, b1, w2, v];
        for p_idx in 0..orig_params.len() {
            for i in 0..orig_params[p_idx].data.len() {
                let mut plus = orig_params.clone();
                plus[p_idx].data[i] += eps;
                let l_plus = eval_forward(
                    &mut tape,
                    &plus[0],
                    &plus[1],
                    &plus[2],
                    &plus[3],
                    &plus[4],
                    &target,
                    1.2,
                    false,
                )
                .1;

                let mut minus = orig_params.clone();
                minus[p_idx].data[i] -= eps;
                let l_minus = eval_forward(
                    &mut tape,
                    &minus[0],
                    &minus[1],
                    &minus[2],
                    &minus[3],
                    &minus[4],
                    &target,
                    1.2,
                    false,
                )
                .1;

                let num_g = (l_plus - l_minus) / (2.0 * eps);
                let ana_g = grads[p_idx].data[i];
                assert!(
                    (num_g - ana_g).abs() < 5e-3,
                    "param {} idx {}: analytical {} vs numerical {}",
                    p_idx,
                    i,
                    ana_g,
                    num_g
                );
            }
        }
    }
}
