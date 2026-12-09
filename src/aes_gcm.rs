// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Zero-dependency FIPS 197 AES-128 / AES-256 + NIST SP 800-38D GCM.

#[rustfmt::skip]
const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const RCON: [u8; 11] = [
    0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36,
];

#[rustfmt::skip]
const INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

struct AesKey {
    round_keys: [u8; 240], // max 15 * 16 bytes for AES-256
    nr: usize,             // 10 for AES-128, 14 for AES-256
}

impl AesKey {
    fn new(key: &[u8]) -> Result<Self, String> {
        let (nk, nr) = match key.len() {
            16 => (4usize, 10usize),
            32 => (8usize, 14usize),
            other => {
                return Err(format!(
                    "crypto.aes_gcm membutuhkan key 16 byte (AES-128) atau 32 byte (AES-256), ditemukan {} byte",
                    other
                ));
            }
        };
        let mut w = [0u8; 240];
        w[..key.len()].copy_from_slice(key);
        let total_words = 4 * (nr + 1);
        for i in nk..total_words {
            let mut temp = [
                w[(i - 1) * 4],
                w[(i - 1) * 4 + 1],
                w[(i - 1) * 4 + 2],
                w[(i - 1) * 4 + 3],
            ];
            if i % nk == 0 {
                temp = [
                    SBOX[temp[1] as usize] ^ RCON[i / nk],
                    SBOX[temp[2] as usize],
                    SBOX[temp[3] as usize],
                    SBOX[temp[0] as usize],
                ];
            } else if nk > 6 && i % nk == 4 {
                temp = [
                    SBOX[temp[0] as usize],
                    SBOX[temp[1] as usize],
                    SBOX[temp[2] as usize],
                    SBOX[temp[3] as usize],
                ];
            }
            let prev = (i - nk) * 4;
            let cur = i * 4;
            for j in 0..4 {
                w[cur + j] = w[prev + j] ^ temp[j];
            }
        }
        Ok(Self { round_keys: w, nr })
    }

    #[inline]
    fn xtime(x: u8) -> u8 {
        let hi = (x >> 7) & 1;
        (x << 1) ^ (hi * 0x1b)
    }

    fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut s = *input;
        for (b, &rk) in s.iter_mut().zip(self.round_keys[..16].iter()) {
            *b ^= rk;
        }
        for round in 1..=self.nr {
            // SubBytes
            for b in &mut s {
                *b = SBOX[*b as usize];
            }
            // ShiftRows (column-major state)
            let t1 = s[1];
            s[1] = s[5];
            s[5] = s[9];
            s[9] = s[13];
            s[13] = t1;

            s.swap(2, 10);
            s.swap(6, 14);

            let t3 = s[15];
            s[15] = s[11];
            s[11] = s[7];
            s[7] = s[3];
            s[3] = t3;

            // MixColumns (skip in final round)
            if round < self.nr {
                for c in 0..4 {
                    let i = c * 4;
                    let a0 = s[i];
                    let a1 = s[i + 1];
                    let a2 = s[i + 2];
                    let a3 = s[i + 3];
                    let t = a0 ^ a1 ^ a2 ^ a3;
                    s[i] = a0 ^ t ^ Self::xtime(a0 ^ a1);
                    s[i + 1] = a1 ^ t ^ Self::xtime(a1 ^ a2);
                    s[i + 2] = a2 ^ t ^ Self::xtime(a2 ^ a3);
                    s[i + 3] = a3 ^ t ^ Self::xtime(a3 ^ a0);
                }
            }

            // AddRoundKey
            let rk_off = round * 16;
            for (b, &rk) in s.iter_mut().zip(self.round_keys[rk_off..rk_off + 16].iter()) {
                *b ^= rk;
            }
        }
        s
    }

    #[inline]
    fn gmul(mut a: u8, mut b: u8) -> u8 {
        let mut p = 0u8;
        for _ in 0..8 {
            if (b & 1) != 0 {
                p ^= a;
            }
            a = Self::xtime(a);
            b >>= 1;
        }
        p
    }

    fn decrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut s = *input;
        let last_off = self.nr * 16;
        for (b, &rk) in s.iter_mut().zip(self.round_keys[last_off..last_off + 16].iter()) {
            *b ^= rk;
        }
        for round in (0..self.nr).rev() {
            let t1 = s[13];
            s[13] = s[9];
            s[9] = s[5];
            s[5] = s[1];
            s[1] = t1;
            s.swap(2, 10);
            s.swap(6, 14);
            let t3 = s[3];
            s[3] = s[7];
            s[7] = s[11];
            s[11] = s[15];
            s[15] = t3;

            for b in &mut s {
                *b = INV_SBOX[*b as usize];
            }

            let rk_off = round * 16;
            for (b, &rk) in s.iter_mut().zip(self.round_keys[rk_off..rk_off + 16].iter()) {
                *b ^= rk;
            }

            if round > 0 {
                for c in 0..4 {
                    let i = c * 4;
                    let a0 = s[i];
                    let a1 = s[i + 1];
                    let a2 = s[i + 2];
                    let a3 = s[i + 3];
                    s[i] = Self::gmul(a0, 14) ^ Self::gmul(a1, 11) ^ Self::gmul(a2, 13) ^ Self::gmul(a3, 9);
                    s[i + 1] = Self::gmul(a0, 9) ^ Self::gmul(a1, 14) ^ Self::gmul(a2, 11) ^ Self::gmul(a3, 13);
                    s[i + 2] = Self::gmul(a0, 13) ^ Self::gmul(a1, 9) ^ Self::gmul(a2, 14) ^ Self::gmul(a3, 11);
                    s[i + 3] = Self::gmul(a0, 11) ^ Self::gmul(a1, 13) ^ Self::gmul(a2, 9) ^ Self::gmul(a3, 14);
                }
            }
        }
        s
    }
}

/// GF(2^128) multiplication for GHASH with bit-reflected reduction polynomial
/// R = 0xe1000000_00000000_00000000_00000000 (NIST SP 800-38D Algorithm 1).
fn gf128_mul(x: u128, y: u128) -> u128 {
    const R: u128 = 0xe100_0000_0000_0000_0000_0000_0000_0000;
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        if (x >> (127 - i)) & 1 == 1 {
            z ^= v;
        }
        let lsb = v & 1;
        v >>= 1;
        if lsb == 1 {
            v ^= R;
        }
    }
    z
}

fn ghash(h: u128, aad: &[u8], ct: &[u8]) -> [u8; 16] {
    let mut y = 0u128;
    for chunk in aad.chunks(16) {
        let mut blk = [0u8; 16];
        blk[..chunk.len()].copy_from_slice(chunk);
        y = gf128_mul(y ^ u128::from_be_bytes(blk), h);
    }
    for chunk in ct.chunks(16) {
        let mut blk = [0u8; 16];
        blk[..chunk.len()].copy_from_slice(chunk);
        y = gf128_mul(y ^ u128::from_be_bytes(blk), h);
    }
    let mut len_blk = [0u8; 16];
    let aad_bits = (aad.len() as u64).wrapping_mul(8);
    let ct_bits = (ct.len() as u64).wrapping_mul(8);
    len_blk[..8].copy_from_slice(&aad_bits.to_be_bytes());
    len_blk[8..].copy_from_slice(&ct_bits.to_be_bytes());
    y = gf128_mul(y ^ u128::from_be_bytes(len_blk), h);
    y.to_be_bytes()
}

#[inline]
fn inc32(counter: &mut [u8; 16]) {
    let n = u32::from_be_bytes([counter[12], counter[13], counter[14], counter[15]]);
    let next = n.wrapping_add(1).to_be_bytes();
    counter[12..16].copy_from_slice(&next);
}

fn gctr(aes: &AesKey, icb: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut cb = *icb;
    for chunk in data.chunks(16) {
        let keystream = aes.encrypt_block(&cb);
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ keystream[i]);
        }
        inc32(&mut cb);
    }
    out
}

pub fn encrypt(key: &[u8], nonce: &[u8], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    let aes = AesKey::new(key)?;
    if nonce.len() != 12 {
        return Err(format!(
            "crypto.aes_gcm membutuhkan nonce 12 byte (96-bit), ditemukan {} byte",
            nonce.len()
        ));
    }
    let h = u128::from_be_bytes(aes.encrypt_block(&[0u8; 16]));
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(nonce);
    j0[15] = 1;

    let mut ctr0 = j0;
    inc32(&mut ctr0);
    let mut out = gctr(&aes, &ctr0, plaintext);

    let s = ghash(h, aad, &out);
    let e_j0 = aes.encrypt_block(&j0);
    for i in 0..16 {
        out.push(s[i] ^ e_j0[i]);
    }
    Ok(out)
}

pub fn decrypt(
    key: &[u8],
    nonce: &[u8],
    ciphertext_and_tag: &[u8],
    aad: &[u8],
) -> Option<Vec<u8>> {
    let aes = AesKey::new(key).ok()?;
    if nonce.len() != 12 || ciphertext_and_tag.len() < 16 {
        return None;
    }
    let ct_len = ciphertext_and_tag.len() - 16;
    let ct = &ciphertext_and_tag[..ct_len];
    let tag = &ciphertext_and_tag[ct_len..];

    let h = u128::from_be_bytes(aes.encrypt_block(&[0u8; 16]));
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(nonce);
    j0[15] = 1;

    let s = ghash(h, aad, ct);
    let e_j0 = aes.encrypt_block(&j0);
    let mut diff = 0u8;
    for i in 0..16 {
        diff |= (s[i] ^ e_j0[i]) ^ tag[i];
    }
    if diff != 0 {
        return None;
    }

    let mut ctr0 = j0;
    inc32(&mut ctr0);
    Some(gctr(&aes, &ctr0, ct))
}

pub fn cbc_encrypt(key: &[u8], iv: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let aes = AesKey::new(key)?;
    if iv.len() != 16 {
        return Err(format!(
            "crypto.aes_cbc_encrypt membutuhkan iv 16 byte, ditemukan {} byte",
            iv.len()
        ));
    }
    let pad = 16 - (plaintext.len() % 16);
    let mut padded = Vec::with_capacity(plaintext.len() + pad);
    padded.extend_from_slice(plaintext);
    padded.resize(plaintext.len() + pad, pad as u8);

    let mut out = Vec::with_capacity(padded.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    for blk in padded.as_chunks::<16>().0 {
        let mut x = [0u8; 16];
        for i in 0..16 {
            x[i] = blk[i] ^ prev[i];
        }
        let c = aes.encrypt_block(&x);
        out.extend_from_slice(&c);
        prev = c;
    }
    Ok(out)
}

pub fn cbc_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Option<Vec<u8>> {
    let aes = AesKey::new(key).ok()?;
    if iv.len() != 16 || ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return None;
    }
    let mut out = Vec::with_capacity(ciphertext.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    for blk in ciphertext.as_chunks::<16>().0 {
        let dec = aes.decrypt_block(blk);
        for i in 0..16 {
            out.push(dec[i] ^ prev[i]);
        }
        prev = *blk;
    }
    let pad = *out.last()? as usize;
    if pad == 0 || pad > 16 || pad > out.len() {
        return None;
    }
    let start = out.len() - pad;
    if out[start..].iter().any(|&b| b as usize != pad) {
        return None;
    }
    out.truncate(start);
    Some(out)
}

/// AES-CFB8 encrypt (NIST SP 800-38A CFB with segment size 8, no padding):
/// register starts as IV; per byte, `ks = E(register)[0]`, `c = p ^ ks`,
/// then register shifts left by 1 byte and appends `c`.
pub fn cfb8_encrypt(key: &[u8], iv: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let aes = AesKey::new(key).map_err(|_| {
        "crypto.aes_cfb8_encrypt membutuhkan key 16 byte (AES-128) atau 32 byte (AES-256)".to_string()
    })?;
    if iv.len() != 16 {
        return Err(format!(
            "crypto.aes_cfb8_encrypt membutuhkan iv 16 byte, ditemukan {} byte",
            iv.len()
        ));
    }
    let mut reg = [0u8; 16];
    reg.copy_from_slice(iv);
    let mut out = Vec::with_capacity(plaintext.len());
    for &pb in plaintext {
        let ks = aes.encrypt_block(&reg)[0];
        let cb = pb ^ ks;
        out.push(cb);
        reg.rotate_left(1);
        reg[15] = cb;
    }
    Ok(out)
}

/// AES-CFB8 decrypt: same register evolution, feeding ciphertext bytes.
pub fn cfb8_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    let aes = AesKey::new(key).map_err(|_| {
        "crypto.aes_cfb8_decrypt membutuhkan key 16 byte (AES-128) atau 32 byte (AES-256)".to_string()
    })?;
    if iv.len() != 16 {
        return Err(format!(
            "crypto.aes_cfb8_decrypt membutuhkan iv 16 byte, ditemukan {} byte",
            iv.len()
        ));
    }
    let mut reg = [0u8; 16];
    reg.copy_from_slice(iv);
    let mut out = Vec::with_capacity(ciphertext.len());
    for &cb in ciphertext {
        let ks = aes.encrypt_block(&reg)[0];
        out.push(cb ^ ks);
        reg.rotate_left(1);
        reg[15] = cb;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{:02x}", b)).collect()
    }

    #[test]
    fn nist_aes128_and_aes256_gcm_vectors_and_tamper() {
        // NIST SP 800-38D Test Case 1: AES-128-GCM, empty pt & aad, all-zero key & nonce
        let k128 = [0u8; 16];
        let nonce = [0u8; 12];
        let c1 = encrypt(&k128, &nonce, &[], &[]).unwrap();
        assert_eq!(to_hex(&c1), "58e2fccefa7e3061367f1d57a4e7455a");
        assert_eq!(decrypt(&k128, &nonce, &c1, &[]), Some(Vec::new()));

        // NIST SP 800-38D Test Case 14: AES-256-GCM, 16 zero bytes pt, empty aad, all-zero key & nonce
        let k256 = [0u8; 32];
        let pt16 = [0u8; 16];
        let c14 = encrypt(&k256, &nonce, &pt16, &[]).unwrap();
        assert_eq!(
            to_hex(&c14),
            "cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919"
        );
        assert_eq!(decrypt(&k256, &nonce, &c14, &[]), Some(pt16.to_vec()));

        // Round-trip with non-empty AAD + tamper checks
        let key = *b"0123456789abcdef0123456789abcdef";
        let iv = *b"unique-iv-12";
        let msg = b"Hello Mora AES-256-GCM!";
        let aad = b"header:v1";
        let sealed = encrypt(&key, &iv, msg, aad).unwrap();
        assert_eq!(decrypt(&key, &iv, &sealed, aad), Some(msg.to_vec()));

        let mut bad_ct = sealed.clone();
        bad_ct[0] ^= 0x01;
        assert_eq!(decrypt(&key, &iv, &bad_ct, aad), None);

        let mut bad_tag = sealed.clone();
        let last = bad_tag.len() - 1;
        bad_tag[last] ^= 0x80;
        assert_eq!(decrypt(&key, &iv, &bad_tag, aad), None);

        assert_eq!(decrypt(&key, &iv, &sealed, b"wrong-aad"), None);
    }

    #[test]
    fn aes_cbc_pkcs7_roundtrip_and_invalid_padding() {
        let key128 = [0x2bu8; 16];
        let iv = [0x11u8; 16];
        let pt = b"hello aes-cbc pkcs7!";
        let ct = cbc_encrypt(&key128, &iv, pt).unwrap();
        assert_eq!(ct.len(), 32);
        assert_eq!(cbc_decrypt(&key128, &iv, &ct).unwrap(), pt);

        let mut bad = ct.clone();
        bad[31] ^= 0x01;
        assert_eq!(cbc_decrypt(&key128, &iv, &bad), None);
    }

    #[test]
    fn aes_cfb8_known_vector_and_roundtrip() {
        // OpenSSL `enc -aes-128-cfb8`: key 2b7e...f3c, iv 0001...0f, pt "hello".
        let key = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
            0x4f, 0x3c,
        ];
        let iv = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
            0x0e, 0x0f,
        ];
        let ct = cfb8_encrypt(&key, &iv, b"hello").unwrap();
        assert_eq!(to_hex(&ct), "384f1f37e7");
        assert_eq!(cfb8_decrypt(&key, &iv, &ct).unwrap(), b"hello");

        // Empty plaintext and long round-trip.
        assert!(cfb8_encrypt(&key, &iv, b"").unwrap().is_empty());
        let long_pt: Vec<u8> = (0..100u32).map(|i| i as u8).collect();
        let sealed = cfb8_encrypt(&key, &iv, &long_pt).unwrap();
        assert_eq!(sealed.len(), 100);
        assert_eq!(cfb8_decrypt(&key, &iv, &sealed).unwrap(), long_pt);
        assert!(cfb8_encrypt(&[0u8; 3], &iv, b"x").is_err());
        assert!(cfb8_encrypt(&key, &[0u8; 8], b"x").is_err());
    }
}
