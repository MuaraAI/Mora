// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Pure-Rust key derivation functions:
//! - RFC 5869 HKDF-SHA256
//! - RFC 6070 / RFC 8018 PBKDF2-HMAC-SHA256
//! - RFC 7914 scrypt

pub fn sha256_raw(data: &[u8]) -> [u8; 32] {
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

const BLAKE2B_IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

const BLAKE2B_SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];

fn blake2b_g(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64) {
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

fn blake2b_compress(h: &mut [u64; 8], block: &[u8; 128], t: u128, last: bool) {
    let mut m = [0u64; 16];
    for (i, w) in m.iter_mut().enumerate() {
        *w = u64::from_le_bytes(block[i * 8..(i + 1) * 8].try_into().unwrap());
    }
    let mut v = [0u64; 16];
    v[..8].copy_from_slice(h);
    v[8..16].copy_from_slice(&BLAKE2B_IV);
    v[12] ^= t as u64;
    v[13] ^= (t >> 64) as u64;
    if last {
        v[14] = !v[14];
    }
    for r in 0..12 {
        let s = &BLAKE2B_SIGMA[r % 10];
        blake2b_g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
        blake2b_g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
        blake2b_g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
        blake2b_g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
        blake2b_g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
        blake2b_g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
        blake2b_g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
        blake2b_g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
    }
    for i in 0..8 {
        h[i] ^= v[i] ^ v[i + 8];
    }
}

fn blake2b_run(data: &[u8], mut h: [u64; 8], out_len: usize) -> Vec<u8> {
    let mut offset = 0usize;
    let mut t: u128 = 0;
    while data.len().saturating_sub(offset) > 128 {
        let mut blk = [0u8; 128];
        blk.copy_from_slice(&data[offset..offset + 128]);
        offset += 128;
        t += 128;
        blake2b_compress(&mut h, &blk, t, false);
    }
    let rem = data.len() - offset;
    let mut last_blk = [0u8; 128];
    if rem > 0 {
        last_blk[..rem].copy_from_slice(&data[offset..]);
    }
    t += rem as u128;
    blake2b_compress(&mut h, &last_blk, t, true);

    let mut out = Vec::with_capacity(64);
    for w in h {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out.truncate(out_len);
    out
}

pub fn blake2b(data: &[u8], out_len: usize) -> Vec<u8> {
    let mut h = BLAKE2B_IV;
    h[0] ^= 0x0101_0000 ^ (out_len as u64);
    blake2b_run(data, h, out_len)
}

/// BLAKE2b with optional key (<= 64 bytes) and personalization (<= 16 bytes, zero padded),
/// matching Python `hashlib.blake2b(data, digest_size=, key=, person=)`.
pub fn blake2b_keyed(data: &[u8], key: &[u8], person: &[u8], out_len: usize) -> Result<Vec<u8>, String> {
    if !(1..=64).contains(&out_len) {
        return Err(format!("digest_size 'crypto.blake2b' harus 1..=64, ditemukan {}", out_len));
    }
    if key.len() > 64 {
        return Err(format!("key 'crypto.blake2b' maksimal 64 byte, ditemukan {}", key.len()));
    }
    if person.len() > 16 {
        return Err(format!("person 'crypto.blake2b' maksimal 16 byte, ditemukan {}", person.len()));
    }
    let mut h = BLAKE2B_IV;
    h[0] ^= 0x0101_0000 ^ ((key.len() as u64) << 8) ^ (out_len as u64);
    let mut p = [0u8; 16];
    p[..person.len()].copy_from_slice(person);
    h[6] ^= u64::from_le_bytes(p[..8].try_into().unwrap());
    h[7] ^= u64::from_le_bytes(p[8..].try_into().unwrap());
    if key.is_empty() {
        return Ok(blake2b_run(data, h, out_len));
    }
    let mut msg = vec![0u8; 128];
    msg[..key.len()].copy_from_slice(key);
    msg.extend_from_slice(data);
    Ok(blake2b_run(&msg, h, out_len))
}

fn argon2_h_prime(input: &[u8], out_len: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + input.len());
    buf.extend_from_slice(&(out_len as u32).to_le_bytes());
    buf.extend_from_slice(input);
    if out_len <= 64 {
        return blake2b(&buf, out_len);
    }
    let r = out_len.div_ceil(32) - 2;
    let mut out = Vec::with_capacity(out_len);
    let mut vi = blake2b(&buf, 64);
    out.extend_from_slice(&vi[..32]);
    for _ in 2..=r {
        vi = blake2b(&vi, 64);
        out.extend_from_slice(&vi[..32]);
    }
    let tail_len = out_len - 32 * r;
    let v_last = blake2b(&vi, tail_len);
    out.extend_from_slice(&v_last);
    out
}

#[inline]
fn argon2_gb(v: &mut [u64], a: usize, b: usize, c: usize, d: usize) {
    let f = |x: u64, y: u64| -> u64 {
        x.wrapping_add(y)
            .wrapping_add(2u64.wrapping_mul((x & 0xffff_ffff).wrapping_mul(y & 0xffff_ffff)))
    };
    v[a] = f(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = f(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = f(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = f(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

fn argon2_p(v: &mut [u64; 16]) {
    argon2_gb(v, 0, 4, 8, 12);
    argon2_gb(v, 1, 5, 9, 13);
    argon2_gb(v, 2, 6, 10, 14);
    argon2_gb(v, 3, 7, 11, 15);
    argon2_gb(v, 0, 5, 10, 15);
    argon2_gb(v, 1, 6, 11, 12);
    argon2_gb(v, 2, 7, 8, 13);
    argon2_gb(v, 3, 4, 9, 14);
}

fn argon2_g(x: &[u64; 128], y: &[u64; 128]) -> [u64; 128] {
    let mut r = [0u64; 128];
    for i in 0..128 {
        r[i] = x[i] ^ y[i];
    }
    let mut z = r;
    for row in 0..8 {
        let base = row * 16;
        let mut tmp = [0u64; 16];
        tmp.copy_from_slice(&z[base..base + 16]);
        argon2_p(&mut tmp);
        z[base..base + 16].copy_from_slice(&tmp);
    }
    for col in 0..8 {
        let mut tmp = [0u64; 16];
        for row in 0..8 {
            tmp[row * 2] = z[row * 16 + col * 2];
            tmp[row * 2 + 1] = z[row * 16 + col * 2 + 1];
        }
        argon2_p(&mut tmp);
        for row in 0..8 {
            z[row * 16 + col * 2] = tmp[row * 2];
            z[row * 16 + col * 2 + 1] = tmp[row * 2 + 1];
        }
    }
    for i in 0..128 {
        z[i] ^= r[i];
    }
    z
}

fn bytes_to_argon2_block(b: &[u8]) -> [u64; 128] {
    let mut out = [0u64; 128];
    for (i, w) in out.iter_mut().enumerate() {
        *w = u64::from_le_bytes(b[i * 8..(i + 1) * 8].try_into().unwrap());
    }
    out
}

/// RFC 9106 Argon2id with optional secret and associated data.
#[allow(clippy::too_many_arguments)]
pub fn argon2id_raw(
    password: &[u8],
    salt: &[u8],
    secret: &[u8],
    ad: &[u8],
    mem_kib: usize,
    iterations: usize,
    parallelism: usize,
    out_len: usize,
) -> Result<Vec<u8>, String> {
    if parallelism == 0 || iterations == 0 {
        return Err("parameter iterations dan parallelism 'crypto.argon2id' harus >= 1".to_string());
    }
    if mem_kib < 8 * parallelism {
        return Err(format!(
            "mem_kib 'crypto.argon2id' harus >= 8 * parallelism ({}), ditemukan {}",
            8 * parallelism,
            mem_kib
        ));
    }
    if mem_kib > 262_144 {
        return Err("mem_kib 'crypto.argon2id' melebihi batas 256 MiB (262144 KiB)".to_string());
    }
    if !(4..=1024).contains(&out_len) {
        return Err("out_len 'crypto.argon2id' harus antara 4 dan 1024".to_string());
    }

    let m_prime = 4 * parallelism * (mem_kib / (4 * parallelism));
    let q = m_prime / parallelism;
    let seg_len = q / 4;

    let mut h0_in = Vec::with_capacity(40 + password.len() + salt.len() + secret.len() + ad.len());
    h0_in.extend_from_slice(&(parallelism as u32).to_le_bytes());
    h0_in.extend_from_slice(&(out_len as u32).to_le_bytes());
    h0_in.extend_from_slice(&(mem_kib as u32).to_le_bytes());
    h0_in.extend_from_slice(&(iterations as u32).to_le_bytes());
    h0_in.extend_from_slice(&0x13u32.to_le_bytes());
    h0_in.extend_from_slice(&2u32.to_le_bytes());
    for slice in [password, salt, secret, ad] {
        h0_in.extend_from_slice(&(slice.len() as u32).to_le_bytes());
        h0_in.extend_from_slice(slice);
    }
    let h0 = blake2b(&h0_in, 64);

    let mut blocks = vec![[0u64; 128]; m_prime];
    for lane in 0..parallelism {
        for idx in 0..2u32 {
            let mut seed = Vec::with_capacity(72);
            seed.extend_from_slice(&h0);
            seed.extend_from_slice(&idx.to_le_bytes());
            seed.extend_from_slice(&(lane as u32).to_le_bytes());
            let b_bytes = argon2_h_prime(&seed, 1024);
            blocks[lane * q + idx as usize] = bytes_to_argon2_block(&b_bytes);
        }
    }

    let zero_block = [0u64; 128];
    for pass in 0..iterations {
        for slice in 0..4 {
            let data_indep = pass == 0 && slice < 2;
            for lane in 0..parallelism {
                let mut addr_counter = 0u64;
                let mut addr_block = [0u64; 128];
                let start_idx = if pass == 0 && slice == 0 { 2 } else { 0 };
                for index in start_idx..seg_len {
                    let cur_col = slice * seg_len + index;
                    let prev_col = if cur_col == 0 { q - 1 } else { cur_col - 1 };

                    let (j1, j2) = if data_indep {
                        let slot = index % 128;
                        if slot == 0 || (pass == 0 && slice == 0 && index == 2) {
                            addr_counter += 1;
                            let mut inp = [0u64; 128];
                            inp[0] = pass as u64;
                            inp[1] = lane as u64;
                            inp[2] = slice as u64;
                            inp[3] = m_prime as u64;
                            inp[4] = iterations as u64;
                            inp[5] = 2u64;
                            inp[6] = addr_counter;
                            let t1 = argon2_g(&zero_block, &inp);
                            addr_block = argon2_g(&zero_block, &t1);
                        }
                        let w = addr_block[slot];
                        (w & 0xffff_ffff, w >> 32)
                    } else {
                        let w = blocks[lane * q + prev_col][0];
                        (w & 0xffff_ffff, w >> 32)
                    };

                    let ref_lane = if pass == 0 && slice == 0 {
                        lane
                    } else {
                        (j2 as usize) % parallelism
                    };

                    let w_area = if pass == 0 {
                        if slice == 0 {
                            index - 1
                        } else if ref_lane == lane {
                            slice * seg_len + index - 1
                        } else {
                            slice * seg_len - usize::from(index == 0)
                        }
                    } else if ref_lane == lane {
                        q - seg_len + index - 1
                    } else {
                        q - seg_len - usize::from(index == 0)
                    };

                    let x = (j1 * j1) >> 32;
                    let y = ((w_area as u64) * x) >> 32;
                    let zz = w_area - 1 - (y as usize);
                    let start_pos = if pass == 0 || slice == 3 {
                        0
                    } else {
                        (slice + 1) * seg_len
                    };
                    let ref_col = (start_pos + zz) % q;

                    let next_blk = argon2_g(
                        &blocks[lane * q + prev_col],
                        &blocks[ref_lane * q + ref_col],
                    );
                    if pass == 0 {
                        blocks[lane * q + cur_col] = next_blk;
                    } else {
                        for k in 0..128 {
                            blocks[lane * q + cur_col][k] ^= next_blk[k];
                        }
                    }
                }
            }
        }
    }

    let mut acc = blocks[q - 1];
    for lane in 1..parallelism {
        let last = &blocks[lane * q + (q - 1)];
        for k in 0..128 {
            acc[k] ^= last[k];
        }
    }
    let mut final_bytes = Vec::with_capacity(1024);
    for w in acc {
        final_bytes.extend_from_slice(&w.to_le_bytes());
    }
    Ok(argon2_h_prime(&final_bytes, out_len))
}

/// RFC 9106 Argon2id key derivation.
pub fn argon2id(
    password: &[u8],
    salt: &[u8],
    mem_kib: usize,
    iterations: usize,
    parallelism: usize,
    out_len: usize,
) -> Result<Vec<u8>, String> {
    argon2id_raw(password, salt, &[], &[], mem_kib, iterations, parallelism, out_len)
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

    #[test]
    fn rfc_9106_argon2id_vector() {
        let pw = [0x01u8; 32];
        let salt = [0x02u8; 16];
        let secret = [0x03u8; 8];
        let ad = [0x04u8; 12];
        let tag = argon2id_raw(&pw, &salt, &secret, &ad, 32, 3, 4, 32).unwrap();
        assert_eq!(
            to_hex(&tag),
            "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659"
        );
        let simple = argon2id(b"password", b"somesalt", 32, 2, 1, 32).unwrap();
        assert_eq!(simple.len(), 32);
    }
}
