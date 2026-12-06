// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Pure-Rust key derivation functions:
//! - RFC 5869 HKDF-SHA256
//! - RFC 6070 / RFC 8018 PBKDF2-HMAC-SHA256
//! - RFC 7914 scrypt

fn sha256_raw(data: &[u8]) -> [u8; 32] {
    let hex = crate::manifest::sha256_hex(data);
    let b = hex.as_bytes();
    let mut out = [0u8; 32];
    for (i, chunk) in b.as_chunks::<2>().0.iter().enumerate().take(32) {
        let hi = (chunk[0] as char).to_digit(16).unwrap_or(0) as u8;
        let lo = (chunk[1] as char).to_digit(16).unwrap_or(0) as u8;
        out[i] = (hi << 4) | lo;
    }
    out
}

pub fn hmac_sha256_raw(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k0 = [0u8; 64];
    if key.len() > 64 {
        let kh = sha256_raw(key);
        k0[..32].copy_from_slice(&kh);
    } else {
        k0[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    for &b in &k0 {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(msg);
    let ihash = sha256_raw(&inner);

    let mut outer = [0u8; 96];
    for i in 0..64 {
        outer[i] = k0[i] ^ 0x5c;
    }
    outer[64..96].copy_from_slice(&ihash);
    sha256_raw(&outer)
}

/// RFC 5869 HKDF-SHA256 (`Extract` + `Expand`).
pub fn hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8], out_len: usize) -> Result<Vec<u8>, String> {
    if out_len > 255 * 32 {
        return Err(format!(
            "panjang output 'crypto.hkdf_sha256' maksimal 8160 byte, ditemukan {}",
            out_len
        ));
    }
    let eff_salt: &[u8] = if salt.is_empty() { &[0u8; 32] } else { salt };
    let prk = hmac_sha256_raw(eff_salt, ikm);
    if out_len == 0 {
        return Ok(Vec::new());
    }
    let mut okm = Vec::with_capacity(out_len);
    let mut t = Vec::new();
    let mut counter: u8 = 1;
    while okm.len() < out_len {
        let mut msg = Vec::with_capacity(t.len() + info.len() + 1);
        msg.extend_from_slice(&t);
        msg.extend_from_slice(info);
        msg.push(counter);
        let block = hmac_sha256_raw(&prk, &msg);
        let take = (out_len - okm.len()).min(32);
        okm.extend_from_slice(&block[..take]);
        t.clear();
        t.extend_from_slice(&block);
        counter = counter.wrapping_add(1);
    }
    Ok(okm)
}

/// RFC 8018 PBKDF2-HMAC-SHA256.
pub fn pbkdf2_sha256(
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    out_len: usize,
) -> Result<Vec<u8>, String> {
    if iterations == 0 {
        return Err("iterations 'crypto.pbkdf2_sha256' harus >= 1".to_string());
    }
    if out_len == 0 {
        return Ok(Vec::new());
    }
    let mut dk = Vec::with_capacity(out_len);
    let blocks = out_len.div_ceil(32);
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    for blk in 1..=blocks {
        salt_block.clear();
        salt_block.extend_from_slice(salt);
        salt_block.extend_from_slice(&(blk as u32).to_be_bytes());
        let mut u = hmac_sha256_raw(password, &salt_block);
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_sha256_raw(password, &u);
            for (ti, &ui) in t.iter_mut().zip(u.iter()) {
                *ti ^= ui;
            }
        }
        let take = (out_len - dk.len()).min(32);
        dk.extend_from_slice(&t[..take]);
    }
    Ok(dk)
}

#[inline]
fn salsa20_8_core(b: &mut [u32; 16]) {
    let mut x = *b;
    for _ in 0..4 {
        macro_rules! qr {
            ($a:expr, $b:expr, $c:expr, $d:expr) => {
                x[$b] ^= x[$a].wrapping_add(x[$d]).rotate_left(7);
                x[$c] ^= x[$b].wrapping_add(x[$a]).rotate_left(9);
                x[$d] ^= x[$c].wrapping_add(x[$b]).rotate_left(13);
                x[$a] ^= x[$d].wrapping_add(x[$c]).rotate_left(18);
            };
        }
        qr!(0, 4, 8, 12);
        qr!(5, 9, 13, 1);
        qr!(10, 14, 2, 6);
        qr!(15, 3, 7, 11);
        qr!(0, 1, 2, 3);
        qr!(5, 6, 7, 4);
        qr!(10, 11, 8, 9);
        qr!(15, 12, 13, 14);
    }
    for (bi, xi) in b.iter_mut().zip(x.iter()) {
        *bi = bi.wrapping_add(*xi);
    }
}

fn scrypt_block_mix(b: &[u32], y: &mut [u32], r: usize) {
    let mut x = [0u32; 16];
    let last_start = (2 * r - 1) * 16;
    x.copy_from_slice(&b[last_start..last_start + 16]);
    for i in 0..(2 * r) {
        let src = &b[i * 16..(i + 1) * 16];
        for (xi, &si) in x.iter_mut().zip(src.iter()) {
            *xi ^= si;
        }
        salsa20_8_core(&mut x);
        let dst_idx = if i % 2 == 0 { (i / 2) * 16 } else { (r + i / 2) * 16 };
        y[dst_idx..dst_idx + 16].copy_from_slice(&x);
    }
}

fn scrypt_ro_mix(b: &mut [u32], n: usize, r: usize) {
    let words = 32 * r;
    let mut v = vec![0u32; n * words];
    let mut x = b.to_vec();
    let mut y = vec![0u32; words];

    for i in 0..n {
        v[i * words..(i + 1) * words].copy_from_slice(&x);
        scrypt_block_mix(&x, &mut y, r);
        x.copy_from_slice(&y);
    }
    let mask = n - 1;
    let integerify_word = (2 * r - 1) * 16;
    for _ in 0..n {
        let j = (x[integerify_word] as usize) & mask;
        let vj = &v[j * words..(j + 1) * words];
        for (xi, &vi) in x.iter_mut().zip(vj.iter()) {
            *xi ^= vi;
        }
        scrypt_block_mix(&x, &mut y, r);
        x.copy_from_slice(&y);
    }
    b.copy_from_slice(&x);
}

/// RFC 7914 scrypt key derivation.
pub fn scrypt(
    password: &[u8],
    salt: &[u8],
    n: usize,
    r: usize,
    p: usize,
    out_len: usize,
) -> Result<Vec<u8>, String> {
    if n < 2 || !n.is_power_of_two() {
        return Err(format!("parameter N 'crypto.scrypt' harus pangkat 2 >= 2, ditemukan {}", n));
    }
    if r == 0 || p == 0 {
        return Err("parameter r dan p 'crypto.scrypt' harus >= 1".to_string());
    }
    let mem_bytes = 128u128
        .saturating_mul(r as u128)
        .saturating_mul(n as u128);
    if mem_bytes > 256 * 1024 * 1024 {
        return Err("kebutuhan memori 'crypto.scrypt' melebihi batas 256 MiB".to_string());
    }
    let b_len = p
        .checked_mul(128 * r)
        .ok_or_else(|| "ukuran buffer 'crypto.scrypt' overflow".to_string())?;
    let raw_b = pbkdf2_sha256(password, salt, 1, b_len)?;
    let mut words: Vec<u32> = raw_b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let block_words = 32 * r;
    for i in 0..p {
        scrypt_ro_mix(&mut words[i * block_words..(i + 1) * block_words], n, r);
    }
    let mut final_salt = Vec::with_capacity(words.len() * 4);
    for w in &words {
        final_salt.extend_from_slice(&w.to_le_bytes());
    }
    pbkdf2_sha256(password, &final_salt, 1, out_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{:02x}", b)).collect()
    }

    #[test]
    fn rfc_5869_hkdf_sha256_vector() {
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0x00u8..=0x0cu8).collect();
        let info: Vec<u8> = (0xf0u8..=0xf9u8).collect();
        let okm = hkdf_sha256(&ikm, &salt, &info, 42).unwrap();
        assert_eq!(
            to_hex(&okm),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        );
    }

    #[test]
    fn pbkdf2_hmac_sha256_vectors() {
        let dk1 = pbkdf2_sha256(b"password", b"salt", 1, 32).unwrap();
        assert_eq!(
            to_hex(&dk1),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        let dk2 = pbkdf2_sha256(b"password", b"salt", 2, 32).unwrap();
        assert_eq!(
            to_hex(&dk2),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );
    }

    #[test]
    fn rfc_7914_scrypt_vectors() {
        let s1 = scrypt(b"", b"", 16, 1, 1, 64).unwrap();
        assert_eq!(
            to_hex(&s1),
            "77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906"
        );
        let s2 = scrypt(b"password", b"NaCl", 1024, 8, 16, 64).unwrap();
        assert_eq!(
            to_hex(&s2),
            "fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b3731622eaf30d92e22a3886ff109279d9830dac727afb94a83ee6d8360cbdfa2cc0640"
        );
    }
}
