// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Pure-Rust NIST P-256 (secp256r1) ECDSA (RFC 6979 + SHA-256) and ECDH.

use crate::kdf::{hmac_sha256_raw, sha256_raw};

type U256 = [u64; 4]; // little-endian limbs

const P256_P: U256 = [
    0xffff_ffff_ffff_ffff,
    0x0000_0000_ffff_ffff,
    0x0000_0000_0000_0000,
    0xffff_ffff_0000_0001,
];

const P256_N: U256 = [
    0xf3b9_cac2_fc63_2551,
    0xbce6_faad_a717_9e84,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_0000_0000,
];

const P256_B: U256 = [
    0x3bce_3c3e_27d2_604b,
    0x651d_06b0_cc53_b0f6,
    0xb3eb_bd55_7698_86bc,
    0x5ac6_35d8_aa3a_93e7,
];

const P256_GX: U256 = [
    0xf4a1_3945_d898_c296,
    0x7703_7d81_2deb_33a0,
    0xf8bc_e6e5_63a4_40f2,
    0x6b17_d1f2_e12c_4247,
];

const P256_GY: U256 = [
    0xcbb6_4068_37bf_51f5,
    0x2bce_3357_6b31_5ece,
    0x8ee7_eb4a_7c0f_9e16,
    0x4fe3_42e2_fe1a_7f9b,
];

const U256_ZERO: U256 = [0, 0, 0, 0];
const U256_ONE: U256 = [1, 0, 0, 0];
const U256_THREE: U256 = [3, 0, 0, 0];

#[inline]
fn u256_is_zero(a: &U256) -> bool {
    (a[0] | a[1] | a[2] | a[3]) == 0
}

#[inline]
fn u256_cmp(a: &U256, b: &U256) -> std::cmp::Ordering {
    for i in (0..4).rev() {
        if a[i] < b[i] {
            return std::cmp::Ordering::Less;
        }
        if a[i] > b[i] {
            return std::cmp::Ordering::Greater;
        }
    }
    std::cmp::Ordering::Equal
}

#[inline]
fn u256_bit(a: &U256, idx: usize) -> bool {
    ((a[idx / 64] >> (idx % 64)) & 1) == 1
}

fn u256_add_raw(a: &U256, b: &U256) -> (U256, bool) {
    let mut out = [0u64; 4];
    let mut carry = 0u128;
    for i in 0..4 {
        let sum = (a[i] as u128) + (b[i] as u128) + carry;
        out[i] = sum as u64;
        carry = sum >> 64;
    }
    (out, carry != 0)
}

fn u256_sub_raw(a: &U256, b: &U256) -> (U256, bool) {
    let mut out = [0u64; 4];
    let mut borrow = 0u128;
    for i in 0..4 {
        let ai = a[i] as u128;
        let bi = (b[i] as u128) + borrow;
        if ai >= bi {
            out[i] = (ai - bi) as u64;
            borrow = 0;
        } else {
            out[i] = ((1u128 << 64) + ai - bi) as u64;
            borrow = 1;
        }
    }
    (out, borrow != 0)
}

fn u256_add_mod(a: &U256, b: &U256, m: &U256) -> U256 {
    let (sum, carry) = u256_add_raw(a, b);
    if carry || u256_cmp(&sum, m) != std::cmp::Ordering::Less {
        u256_sub_raw(&sum, m).0
    } else {
        sum
    }
}

fn u256_sub_mod(a: &U256, b: &U256, m: &U256) -> U256 {
    if u256_cmp(a, b) != std::cmp::Ordering::Less {
        u256_sub_raw(a, b).0
    } else {
        let diff = u256_sub_raw(b, a).0;
        u256_sub_raw(m, &diff).0
    }
}

fn u256_mul_mod(a: &U256, b: &U256, m: &U256) -> U256 {
    let mut acc = U256_ZERO;
    for i in (0..256).rev() {
        acc = u256_add_mod(&acc, &acc, m);
        if u256_bit(b, i) {
            acc = u256_add_mod(&acc, a, m);
        }
    }
    acc
}

fn u256_pow_mod(base: &U256, exp: &U256, m: &U256) -> U256 {
    let mut acc = U256_ONE;
    for i in (0..256).rev() {
        acc = u256_mul_mod(&acc, &acc, m);
        if u256_bit(exp, i) {
            acc = u256_mul_mod(&acc, base, m);
        }
    }
    acc
}

fn u256_inv_mod(a: &U256, m: &U256) -> U256 {
    let two = [2u64, 0, 0, 0];
    let exp = u256_sub_raw(m, &two).0;
    u256_pow_mod(a, &exp, m)
}

fn u256_from_be_bytes(b: &[u8; 32]) -> U256 {
    let mut out = [0u64; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        let off = (3 - i) * 8;
        *slot = u64::from_be_bytes(b[off..off + 8].try_into().unwrap());
    }
    out
}

fn u256_to_be_bytes(a: &U256) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, limb) in a.iter().enumerate() {
        let off = (3 - i) * 8;
        out[off..off + 8].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

fn u256_reduce_mod_n(x: &U256) -> U256 {
    if u256_cmp(x, &P256_N) != std::cmp::Ordering::Less {
        u256_sub_raw(x, &P256_N).0
    } else {
        *x
    }
}

#[derive(Clone, Copy)]
struct JacPoint {
    x: U256,
    y: U256,
    z: U256,
}

const JAC_INF: JacPoint = JacPoint {
    x: U256_ONE,
    y: U256_ONE,
    z: U256_ZERO,
};

fn point_double(p: &JacPoint) -> JacPoint {
    if u256_is_zero(&p.z) || u256_is_zero(&p.y) {
        return JAC_INF;
    }
    let delta = u256_mul_mod(&p.z, &p.z, &P256_P);
    let gamma = u256_mul_mod(&p.y, &p.y, &P256_P);
    let beta = u256_mul_mod(&p.x, &gamma, &P256_P);

    let x_minus_delta = u256_sub_mod(&p.x, &delta, &P256_P);
    let x_plus_delta = u256_add_mod(&p.x, &delta, &P256_P);
    let prod = u256_mul_mod(&x_minus_delta, &x_plus_delta, &P256_P);
    let alpha = u256_mul_mod(&U256_THREE, &prod, &P256_P);

    let beta4 = u256_add_mod(&beta, &beta, &P256_P);
    let beta4 = u256_add_mod(&beta4, &beta4, &P256_P);
    let beta8 = u256_add_mod(&beta4, &beta4, &P256_P);

    let alpha2 = u256_mul_mod(&alpha, &alpha, &P256_P);
    let x3 = u256_sub_mod(&alpha2, &beta8, &P256_P);

    let y_plus_z = u256_add_mod(&p.y, &p.z, &P256_P);
    let yz2 = u256_mul_mod(&y_plus_z, &y_plus_z, &P256_P);
    let z3 = u256_sub_mod(&yz2, &gamma, &P256_P);
    let z3 = u256_sub_mod(&z3, &delta, &P256_P);

    let gamma2 = u256_mul_mod(&gamma, &gamma, &P256_P);
    let gamma8 = u256_add_mod(&gamma2, &gamma2, &P256_P);
    let gamma8 = u256_add_mod(&gamma8, &gamma8, &P256_P);
    let gamma8 = u256_add_mod(&gamma8, &gamma8, &P256_P);
    let beta4_minus_x3 = u256_sub_mod(&beta4, &x3, &P256_P);
    let y3 = u256_sub_mod(&u256_mul_mod(&alpha, &beta4_minus_x3, &P256_P), &gamma8, &P256_P);

    JacPoint { x: x3, y: y3, z: z3 }
}

fn point_add(p: &JacPoint, q: &JacPoint) -> JacPoint {
    if u256_is_zero(&p.z) {
        return *q;
    }
    if u256_is_zero(&q.z) {
        return *p;
    }
    let z1z1 = u256_mul_mod(&p.z, &p.z, &P256_P);
    let z2z2 = u256_mul_mod(&q.z, &q.z, &P256_P);
    let u1 = u256_mul_mod(&p.x, &z2z2, &P256_P);
    let u2 = u256_mul_mod(&q.x, &z1z1, &P256_P);
    let s1 = u256_mul_mod(&p.y, &u256_mul_mod(&q.z, &z2z2, &P256_P), &P256_P);
    let s2 = u256_mul_mod(&q.y, &u256_mul_mod(&p.z, &z1z1, &P256_P), &P256_P);

    let h = u256_sub_mod(&u2, &u1, &P256_P);
    let r = u256_sub_mod(&s2, &s1, &P256_P);
    if u256_is_zero(&h) {
        if u256_is_zero(&r) {
            return point_double(p);
        }
        return JAC_INF;
    }
    let hh = u256_mul_mod(&h, &h, &P256_P);
    let hhh = u256_mul_mod(&h, &hh, &P256_P);
    let v = u256_mul_mod(&u1, &hh, &P256_P);

    let v2 = u256_add_mod(&v, &v, &P256_P);
    let x3 = u256_sub_mod(&u256_mul_mod(&r, &r, &P256_P), &hhh, &P256_P);
    let x3 = u256_sub_mod(&x3, &v2, &P256_P);

    let v_minus_x3 = u256_sub_mod(&v, &x3, &P256_P);
    let y3 = u256_sub_mod(
        &u256_mul_mod(&r, &v_minus_x3, &P256_P),
        &u256_mul_mod(&s1, &hhh, &P256_P),
        &P256_P,
    );
    let z1z2 = u256_mul_mod(&p.z, &q.z, &P256_P);
    let z3 = u256_mul_mod(&z1z2, &h, &P256_P);

    JacPoint { x: x3, y: y3, z: z3 }
}

fn point_mul(k: &U256, base: &JacPoint) -> JacPoint {
    let mut r = JAC_INF;
    for i in (0..256).rev() {
        r = point_double(&r);
        if u256_bit(k, i) {
            r = point_add(&r, base);
        }
    }
    r
}

fn point_to_affine(p: &JacPoint) -> Option<(U256, U256)> {
    if u256_is_zero(&p.z) {
        return None;
    }
    let z_inv = u256_inv_mod(&p.z, &P256_P);
    let z2 = u256_mul_mod(&z_inv, &z_inv, &P256_P);
    let z3 = u256_mul_mod(&z2, &z_inv, &P256_P);
    let x = u256_mul_mod(&p.x, &z2, &P256_P);
    let y = u256_mul_mod(&p.y, &z3, &P256_P);
    Some((x, y))
}

fn generator_point() -> JacPoint {
    JacPoint {
        x: P256_GX,
        y: P256_GY,
        z: U256_ONE,
    }
}

fn decode_hex_bytes(hex: &str, expected_bytes: usize, label: &str) -> Result<Vec<u8>, String> {
    let clean = hex.trim();
    if clean.len() != expected_bytes * 2 {
        return Err(format!(
            "{} P-256 harus {} karakter hex, ditemukan {}",
            label,
            expected_bytes * 2,
            clean.len()
        ));
    }
    let mut out = Vec::with_capacity(expected_bytes);
    let bytes = clean.as_bytes();
    for i in 0..expected_bytes {
        let hi = (bytes[i * 2] as char)
            .to_digit(16)
            .ok_or_else(|| format!("karakter hex tidak valid pada {}", label))?;
        let lo = (bytes[i * 2 + 1] as char)
            .to_digit(16)
            .ok_or_else(|| format!("karakter hex tidak valid pada {}", label))?;
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn parse_priv_scalar(priv_hex: &str) -> Result<U256, String> {
    let raw = decode_hex_bytes(priv_hex, 32, "private key")?;
    let arr: [u8; 32] = raw.try_into().unwrap();
    let d = u256_from_be_bytes(&arr);
    if u256_is_zero(&d) || u256_cmp(&d, &P256_N) != std::cmp::Ordering::Less {
        return Err("private key P-256 di luar rentang [1, n-1]".to_string());
    }
    Ok(d)
}

fn parse_pub_point(pub_hex: &str) -> Result<JacPoint, String> {
    let raw = decode_hex_bytes(pub_hex, 65, "public key")?;
    if raw[0] != 0x04 {
        return Err("public key P-256 harus berawalan 0x04 (uncompressed SEC1)".to_string());
    }
    let x_arr: [u8; 32] = raw[1..33].try_into().unwrap();
    let y_arr: [u8; 32] = raw[33..65].try_into().unwrap();
    let x = u256_from_be_bytes(&x_arr);
    let y = u256_from_be_bytes(&y_arr);
    if u256_cmp(&x, &P256_P) != std::cmp::Ordering::Less
        || u256_cmp(&y, &P256_P) != std::cmp::Ordering::Less
    {
        return Err("koordinat public key P-256 >= p".to_string());
    }
    let lhs = u256_mul_mod(&y, &y, &P256_P);
    let x2 = u256_mul_mod(&x, &x, &P256_P);
    let x3 = u256_mul_mod(&x2, &x, &P256_P);
    let ax = u256_mul_mod(&U256_THREE, &x, &P256_P);
    let rhs = u256_add_mod(&u256_sub_mod(&x3, &ax, &P256_P), &P256_B, &P256_P);
    if lhs != rhs {
        return Err("public key P-256 tidak berada di kurva secp256r1".to_string());
    }
    Ok(JacPoint { x, y, z: U256_ONE })
}

/// Generate a random NIST P-256 keypair `(private_hex_64, public_hex_130)`.
pub fn p256_keypair() -> Result<(String, String), String> {
    let mut raw = [0u8; 32];
    let d = loop {
        getrandom::getrandom(&mut raw).map_err(|e| format!("CSPRNG error: {}", e))?;
        let cand = u256_from_be_bytes(&raw);
        if !u256_is_zero(&cand) && u256_cmp(&cand, &P256_N) == std::cmp::Ordering::Less {
            break cand;
        }
    };
    let pub_pt = point_mul(&d, &generator_point());
    let (px, py) = point_to_affine(&pub_pt).ok_or_else(|| "titik publik tak hingga".to_string())?;
    let mut pub_bytes = [0u8; 65];
    pub_bytes[0] = 0x04;
    pub_bytes[1..33].copy_from_slice(&u256_to_be_bytes(&px));
    pub_bytes[33..65].copy_from_slice(&u256_to_be_bytes(&py));
    Ok((encode_hex(&u256_to_be_bytes(&d)), encode_hex(&pub_bytes)))
}

fn rfc6979_generate_k<F>(d_bytes: &[u8; 32], h1_bytes: &[u8; 32], mut try_k: F) -> [u8; 64]
where
    F: FnMut(&U256) -> Option<[u8; 64]>,
{
    let h1_num = u256_reduce_mod_n(&u256_from_be_bytes(h1_bytes));
    let h1_mod = u256_to_be_bytes(&h1_num);

    let mut v = [0x01u8; 32];
    let mut k = [0x00u8; 32];

    let mut msg = Vec::with_capacity(97);
    msg.extend_from_slice(&v);
    msg.push(0x00);
    msg.extend_from_slice(d_bytes);
    msg.extend_from_slice(&h1_mod);
    k = hmac_sha256_raw(&k, &msg);
    v = hmac_sha256_raw(&k, &v);

    msg.clear();
    msg.extend_from_slice(&v);
    msg.push(0x01);
    msg.extend_from_slice(d_bytes);
    msg.extend_from_slice(&h1_mod);
    k = hmac_sha256_raw(&k, &msg);
    v = hmac_sha256_raw(&k, &v);

    loop {
        v = hmac_sha256_raw(&k, &v);
        let cand = u256_from_be_bytes(&v);
        if !u256_is_zero(&cand) && u256_cmp(&cand, &P256_N) == std::cmp::Ordering::Less {
            if let Some(sig) = try_k(&cand) {
                return sig;
            }
        }
        msg.clear();
        msg.extend_from_slice(&v);
        msg.push(0x00);
        k = hmac_sha256_raw(&k, &msg);
        v = hmac_sha256_raw(&k, &v);
    }
}

/// Deterministic ECDSA-SHA256 signature (RFC 6979) returning 64-byte `r || s`.
pub fn p256_sign(priv_hex: &str, msg: &[u8]) -> Result<Vec<u8>, String> {
    let d = parse_priv_scalar(priv_hex)?;
    let d_bytes = u256_to_be_bytes(&d);
    let h1 = sha256_raw(msg);
    let z = u256_reduce_mod_n(&u256_from_be_bytes(&h1));
    let g = generator_point();

    let sig = rfc6979_generate_k(&d_bytes, &h1, |k_scalar| {
        let r_pt = point_mul(k_scalar, &g);
        let (rx, _) = point_to_affine(&r_pt)?;
        let r = u256_reduce_mod_n(&rx);
        if u256_is_zero(&r) {
            return None;
        }
        let k_inv = u256_inv_mod(k_scalar, &P256_N);
        let rd = u256_mul_mod(&r, &d, &P256_N);
        let z_plus_rd = u256_add_mod(&z, &rd, &P256_N);
        let s = u256_mul_mod(&k_inv, &z_plus_rd, &P256_N);
        if u256_is_zero(&s) {
            return None;
        }
        let mut out = [0u8; 64];
        out[..32].copy_from_slice(&u256_to_be_bytes(&r));
        out[32..].copy_from_slice(&u256_to_be_bytes(&s));
        Some(out)
    });
    Ok(sig.to_vec())
}

/// Verify ECDSA-SHA256 signature (`r || s`, 64 bytes) against uncompressed SEC1 public key hex.
pub fn p256_verify(pub_hex: &str, msg: &[u8], sig: &[u8]) -> Result<bool, String> {
    if sig.len() != 64 {
        return Ok(false);
    }
    let q = parse_pub_point(pub_hex)?;
    let r_arr: [u8; 32] = sig[..32].try_into().unwrap();
    let s_arr: [u8; 32] = sig[32..].try_into().unwrap();
    let r = u256_from_be_bytes(&r_arr);
    let s = u256_from_be_bytes(&s_arr);
    if u256_is_zero(&r)
        || u256_cmp(&r, &P256_N) != std::cmp::Ordering::Less
        || u256_is_zero(&s)
        || u256_cmp(&s, &P256_N) != std::cmp::Ordering::Less
    {
        return Ok(false);
    }
    let h1 = sha256_raw(msg);
    let z = u256_reduce_mod_n(&u256_from_be_bytes(&h1));
    let w = u256_inv_mod(&s, &P256_N);
    let u1 = u256_mul_mod(&z, &w, &P256_N);
    let u2 = u256_mul_mod(&r, &w, &P256_N);

    let p1 = point_mul(&u1, &generator_point());
    let p2 = point_mul(&u2, &q);
    let sum = point_add(&p1, &p2);
    let Some((x, _)) = point_to_affine(&sum) else {
        return Ok(false);
    };
    let v = u256_reduce_mod_n(&x);
    Ok(v == r)
}

/// True when `pub_hex` is a well-formed uncompressed SEC1 point on the curve.
pub fn p256_pub_valid(pub_hex: &str) -> bool {
    parse_pub_point(pub_hex).is_ok()
}

/// Compute 32-byte ECDH shared secret (`x`-coordinate of `priv * peer_pub`).
pub fn p256_ecdh(priv_hex: &str, peer_pub_hex: &str) -> Result<Vec<u8>, String> {
    let d = parse_priv_scalar(priv_hex)?;
    let peer = parse_pub_point(peer_pub_hex)?;
    let shared = point_mul(&d, &peer);
    let (sx, _) = point_to_affine(&shared).ok_or_else(|| "titik ECDH tak hingga".to_string())?;
    Ok(u256_to_be_bytes(&sx).to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6979_p256_sha256_sample_vector() {
        let priv_hex = "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721";
        let pub_hex = "0460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299";
        let sig = p256_sign(priv_hex, b"sample").unwrap();
        assert_eq!(
            encode_hex(&sig),
            "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"
        );
        assert!(p256_verify(pub_hex, b"sample", &sig).unwrap());
        assert!(!p256_verify(pub_hex, b"tamper", &sig).unwrap());
    }

    #[test]
    fn p256_keypair_sign_verify_and_ecdh_symmetry() {
        let (priv_a, pub_a) = p256_keypair().unwrap();
        let (priv_b, pub_b) = p256_keypair().unwrap();
        let sig = p256_sign(&priv_a, b"mora-p256").unwrap();
        assert!(p256_verify(&pub_a, b"mora-p256", &sig).unwrap());
        assert!(!p256_verify(&pub_b, b"mora-p256", &sig).unwrap());

        let s_ab = p256_ecdh(&priv_a, &pub_b).unwrap();
        let s_ba = p256_ecdh(&priv_b, &pub_a).unwrap();
        assert_eq!(s_ab.len(), 32);
        assert_eq!(s_ab, s_ba);
    }
}
