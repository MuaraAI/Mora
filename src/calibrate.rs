// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Probability calibration, RLCD (Reinforcement Learning from Contrastive
//! Distillation), ordinal regression heads, and temperature scaling primitives.

/// Numerically stable softmax with temperature scaling (`T > 0`).
pub fn softmax(logits: &[f64], temperature: f64) -> Result<Vec<f64>, String> {
    if logits.is_empty() {
        return Err("softmax membutuhkan minimal 1 logit".to_string());
    }
    if !temperature.is_finite() || temperature <= 0.0 {
        return Err(format!(
            "temperature harus finite dan > 0, ditemukan {}",
            temperature
        ));
    }
    let mut scaled = Vec::with_capacity(logits.len());
    let mut max_v = f64::NEG_INFINITY;
    for &l in logits {
        if !l.is_finite() {
            return Err("logit harus finite".to_string());
        }
        let s = l / temperature;
        if s > max_v {
            max_v = s;
        }
        scaled.push(s);
    }
    let mut sum = 0.0_f64;
    let mut exps = Vec::with_capacity(scaled.len());
    for s in scaled {
        let e = (s - max_v).exp();
        sum += e;
        exps.push(e);
    }
    if sum <= 0.0 || !sum.is_finite() {
        let u = 1.0 / (logits.len() as f64);
        return Ok(vec![u; logits.len()]);
    }
    Ok(exps.into_iter().map(|e| e / sum).collect())
}

/// Shannon entropy `-sum(p * ln(p))` in nats.
pub fn shannon_entropy(probs: &[f64]) -> f64 {
    let mut h = 0.0_f64;
    for &p in probs {
        if p > 1e-15 && p.is_finite() {
            h -= p * p.ln();
        }
    }
    h.max(0.0)
}

/// Fit scalar temperature `T > 0` minimizing Negative Log-Likelihood (NLL)
/// over `(logits, label)` pairs using gradient descent on `u = ln(T)`.
pub fn fit_temperature(
    logits_batch: &[Vec<f64>],
    labels: &[usize],
    lr: f64,
    steps: usize,
) -> Result<f64, String> {
    if logits_batch.is_empty() {
        return Err("temperature_scale membutuhkan minimal 1 sampel".to_string());
    }
    if logits_batch.len() != labels.len() {
        return Err(format!(
            "jumlah sampel logits ({}) tidak sama dengan labels ({})",
            logits_batch.len(),
            labels.len()
        ));
    }
    if !lr.is_finite() || lr <= 0.0 {
        return Err("learning rate harus finite dan > 0".to_string());
    }
    let n = logits_batch.len() as f64;
    for (i, (row, &lbl)) in logits_batch.iter().zip(labels.iter()).enumerate() {
        if row.is_empty() {
            return Err(format!("baris logits ke-{} kosong", i));
        }
        if lbl >= row.len() {
            return Err(format!(
                "label {} di luar rentang kelas (0..{}) pada sampel ke-{}",
                lbl,
                row.len(),
                i
            ));
        }
    }

    let mut log_t = 0.0_f64; // T = exp(0) = 1.0
    let num_steps = steps.max(1);
    for _ in 0..num_steps {
        let t = log_t.exp().clamp(1e-3, 1e3);
        let mut grad_log_t = 0.0_f64;
        for (row, &lbl) in logits_batch.iter().zip(labels.iter()) {
            let probs = softmax(row, t)?;
            // d(NLL_i)/d(log_t) = (z_y - sum_c p_c z_c) / T
            let expected_z: f64 = probs.iter().zip(row.iter()).map(|(p, z)| p * z).sum();
            grad_log_t += (row[lbl] - expected_z) / t;
        }
        grad_log_t /= n;
        // Clamp gradient for numerical stability
        let step_delta = (lr * grad_log_t).clamp(-0.5, 0.5);
        log_t = (log_t - step_delta).clamp(-5.0, 5.0);
    }
    Ok(log_t.exp())
}

/// Expected Calibration Error (ECE) across `num_bins` equal-width confidence bins.
pub fn expected_calibration_error(
    probs_batch: &[Vec<f64>],
    labels: &[usize],
    num_bins: usize,
) -> Result<f64, String> {
    if probs_batch.is_empty() {
        return Err("ece membutuhkan minimal 1 sampel".to_string());
    }
    if probs_batch.len() != labels.len() {
        return Err(format!(
            "jumlah sampel probs ({}) tidak sama dengan labels ({})",
            probs_batch.len(),
            labels.len()
        ));
    }
    let bins = num_bins.max(1);
    let mut bin_count = vec![0usize; bins];
    let mut bin_conf = vec![0.0_f64; bins];
    let mut bin_acc = vec![0.0_f64; bins];

    for (i, (row, &lbl)) in probs_batch.iter().zip(labels.iter()).enumerate() {
        if row.is_empty() {
            return Err(format!("baris probs ke-{} kosong", i));
        }
        if lbl >= row.len() {
            return Err(format!(
                "label {} di luar rentang kelas (0..{}) pada sampel ke-{}",
                lbl,
                row.len(),
                i
            ));
        }
        let mut best_idx = 0usize;
        let mut best_p = f64::NEG_INFINITY;
        for (idx, &p) in row.iter().enumerate() {
            if p > best_p {
                best_p = p;
                best_idx = idx;
            }
        }
        let conf = best_p.clamp(0.0, 1.0);
        let acc = if best_idx == lbl { 1.0 } else { 0.0 };
        let mut b = (conf * (bins as f64)).floor() as usize;
        if b >= bins {
            b = bins - 1;
        }
        bin_count[b] += 1;
        bin_conf[b] += conf;
        bin_acc[b] += acc;
    }

    let n = probs_batch.len() as f64;
    let mut ece = 0.0_f64;
    for b in 0..bins {
        if bin_count[b] > 0 {
            let cnt = bin_count[b] as f64;
            let avg_conf = bin_conf[b] / cnt;
            let avg_acc = bin_acc[b] / cnt;
            ece += (cnt / n) * (avg_acc - avg_conf).abs();
        }
    }
    Ok(ece)
}

/// Multi-class Brier score: mean over samples of `sum_c (p_c - 1_{c == y})^2`.
pub fn brier_score(probs_batch: &[Vec<f64>], labels: &[usize]) -> Result<f64, String> {
    if probs_batch.is_empty() {
        return Err("brier membutuhkan minimal 1 sampel".to_string());
    }
    if probs_batch.len() != labels.len() {
        return Err(format!(
            "jumlah sampel probs ({}) tidak sama dengan labels ({})",
            probs_batch.len(),
            labels.len()
        ));
    }
    let mut total = 0.0_f64;
    for (i, (row, &lbl)) in probs_batch.iter().zip(labels.iter()).enumerate() {
        if lbl >= row.len() {
            return Err(format!(
                "label {} di luar rentang kelas (0..{}) pada sampel ke-{}",
                lbl,
                row.len(),
                i
            ));
        }
        let mut sample_sq = 0.0_f64;
        for (c, &p) in row.iter().enumerate() {
            let target = if c == lbl { 1.0 } else { 0.0 };
            let diff = p - target;
            sample_sq += diff * diff;
        }
        total += sample_sq;
    }
    Ok(total / (probs_batch.len() as f64))
}

/// Mean Negative Log-Likelihood (cross-entropy) over `(probs, label)` pairs.
pub fn nll_loss(probs_batch: &[Vec<f64>], labels: &[usize]) -> Result<f64, String> {
    if probs_batch.is_empty() {
        return Err("nll membutuhkan minimal 1 sampel".to_string());
    }
    if probs_batch.len() != labels.len() {
        return Err(format!(
            "jumlah sampel probs ({}) tidak sama dengan labels ({})",
            probs_batch.len(),
            labels.len()
        ));
    }
    let mut total = 0.0_f64;
    for (i, (row, &lbl)) in probs_batch.iter().zip(labels.iter()).enumerate() {
        if lbl >= row.len() {
            return Err(format!(
                "label {} di luar rentang kelas (0..{}) pada sampel ke-{}",
                lbl,
                row.len(),
                i
            ));
        }
        let p = row[lbl].clamp(1e-15, 1.0);
        total -= p.ln();
    }
    Ok(total / (probs_batch.len() as f64))
}

/// Cumulative-link ordinal regression head.
/// Given `K - 1` ordered threshold logits `t_0 <= ... <= t_{K-2}` (or unsorted logits
/// that are enforced monotonic via cumulative positive increments), computes `K` class
/// probabilities `P(y = k)` summing to `1.0`.
pub fn ordinal_probs(threshold_logits: &[f64]) -> Result<Vec<f64>, String> {
    if threshold_logits.is_empty() {
        return Err("ordinal_probs membutuhkan minimal 1 threshold logit".to_string());
    }
    for &v in threshold_logits {
        if !v.is_finite() {
            return Err("threshold logit harus finite".to_string());
        }
    }
    let sigmoid = |x: f64| -> f64 {
        if x >= 0.0 {
            1.0 / (1.0 + (-x).exp())
        } else {
            let e = x.exp();
            e / (1.0 + e)
        }
    };
    let mut cdfs = Vec::with_capacity(threshold_logits.len());
    let mut prev = 0.0_f64;
    for &t in threshold_logits {
        let p = sigmoid(t).clamp(prev, 1.0);
        cdfs.push(p);
        prev = p;
    }
    let mut probs = Vec::with_capacity(threshold_logits.len() + 1);
    let mut last_cdf = 0.0_f64;
    for cdf in cdfs {
        probs.push((cdf - last_cdf).max(0.0));
        last_cdf = cdf;
    }
    probs.push((1.0 - last_cdf).max(0.0));
    Ok(probs)
}

/// RLCD contrastive decoding: `softmax((pos_logits - alpha * neg_logits) / temperature)`.
pub fn rlcd_contrast(
    pos_logits: &[f64],
    neg_logits: &[f64],
    alpha: f64,
    temperature: f64,
) -> Result<Vec<f64>, String> {
    if pos_logits.is_empty() {
        return Err("rlcd_contrast membutuhkan minimal 1 logit".to_string());
    }
    if pos_logits.len() != neg_logits.len() {
        return Err(format!(
            "panjang pos_logits ({}) != neg_logits ({})",
            pos_logits.len(),
            neg_logits.len()
        ));
    }
    if !alpha.is_finite() {
        return Err("alpha harus finite".to_string());
    }
    let combined: Vec<f64> = pos_logits
        .iter()
        .zip(neg_logits.iter())
        .map(|(p, n)| p - alpha * n)
        .collect();
    softmax(&combined, temperature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn softmax_and_entropy_basic() {
        let p = softmax(&[2.0, 1.0, 0.0], 1.0).unwrap();
        let sum: f64 = p.iter().sum();
        assert!((sum - 1.0).abs() < 1e-12);
        assert!(p[0] > p[1] && p[1] > p[2]);
        let h = shannon_entropy(&p);
        assert!(h > 0.0 && h < (3.0_f64).ln());
    }

    #[test]
    fn temperature_scaling_reduces_nll_on_overconfident_logits() {
        // Overconfident logits (scale 10x) where ~20% of labels are noisy
        let logits = vec![
            vec![10.0, 0.0],
            vec![10.0, 0.0],
            vec![10.0, 0.0],
            vec![10.0, 0.0],
            vec![10.0, 0.0], // noisy label 1
        ];
        let labels = vec![0, 0, 0, 0, 1];
        let before_probs: Vec<Vec<f64>> = logits.iter().map(|r| softmax(r, 1.0).unwrap()).collect();
        let before_nll = nll_loss(&before_probs, &labels).unwrap();

        let t = fit_temperature(&logits, &labels, 0.5, 80).unwrap();
        assert!(t > 1.5, "expected T > 1.5 for overconfident logits, got {}", t);

        let after_probs: Vec<Vec<f64>> = logits.iter().map(|r| softmax(r, t).unwrap()).collect();
        let after_nll = nll_loss(&after_probs, &labels).unwrap();
        assert!(after_nll < before_nll);
    }

    #[test]
    fn ece_brier_ordinal_and_rlcd() {
        let probs = vec![vec![0.9, 0.1], vec![0.2, 0.8]];
        let labels = vec![0, 1];
        let ece = expected_calibration_error(&probs, &labels, 5).unwrap();
        assert!((ece - 0.15).abs() < 1e-6);

        let brier = brier_score(&probs, &labels).unwrap();
        assert!(brier > 0.0 && brier < 0.1);

        let ord = ordinal_probs(&[-1.0, 1.0]).unwrap();
        assert_eq!(ord.len(), 3);
        let ord_sum: f64 = ord.iter().sum();
        assert!((ord_sum - 1.0).abs() < 1e-12);

        let rlcd = rlcd_contrast(&[2.0, 1.0], &[1.5, -1.0], 0.5, 1.0).unwrap();
        assert_eq!(rlcd.len(), 2);
        assert!(rlcd[1] > rlcd[0]); // 1.0 - 0.5*(-1.0) = 1.5 > 2.0 - 0.5*1.5 = 1.25
    }
}
