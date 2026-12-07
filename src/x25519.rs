//! Pure-Rust RFC 7748 X25519 (Curve25519 ECDH) for Mora.
//!
//! Uses a constant-time 16-limb Montgomery ladder over `GF(2^255 - 19)`.

type Fe = [i64; 16];

fn fe_zero() -> Fe {
    [0; 16]
}

fn fe_one() -> Fe {
    let mut r = [0i64; 16];
    r[0] = 1;
    r
}

fn fe_from_bytes(x: &[u8; 32]) -> Fe {
    let mut o = [0i64; 16];
    for i in 0..16 {
        o[i] = (x[2 * i] as i64) + ((x[2 * i + 1] as i64) << 8);
    }
    o[15] &= 0x7fff;
    o
}

fn fe_carry(o: &mut Fe) {
    for i in 0..16 {
        o[i] += 1i64 << 16;
        let c = o[i] >> 16;
        if i < 15 {
            o[i + 1] += c - 1;
        } else {
            o[0] += 38 * (c - 1);
        }
        o[i] -= c << 16;
    }
}

fn fe_cswap(p: &mut Fe, q: &mut Fe, b: i64) {
    let c = !(b - 1);
    for i in 0..16 {
        let t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

fn fe_to_bytes(n: &Fe) -> [u8; 32] {
    let mut t = *n;
    fe_carry(&mut t);
    fe_carry(&mut t);
    fe_carry(&mut t);
    let mut m = [0i64; 16];
    for _ in 0..2 {
        m[0] = t[0] - 0xffed;
        for i in 1..15 {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        let b = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        fe_cswap(&mut t, &mut m, 1 - b);
    }
    let mut out = [0u8; 32];
    for i in 0..16 {
        out[2 * i] = (t[i] & 0xff) as u8;
        out[2 * i + 1] = ((t[i] >> 8) & 0xff) as u8;
    }
    out
}

fn fe_add(a: &Fe, b: &Fe) -> Fe {
    let mut o = [0i64; 16];
    for i in 0..16 {
        o[i] = a[i] + b[i];
    }
    o
}

fn fe_sub(a: &Fe, b: &Fe) -> Fe {
    let mut o = [0i64; 16];
    for i in 0..16 {
        o[i] = a[i] - b[i];
    }
    o
}

fn fe_mul(a: &Fe, b: &Fe) -> Fe {
    let mut t = [0i64; 31];
    for i in 0..16 {
        for j in 0..16 {
            t[i + j] += a[i] * b[j];
        }
    }
    for i in 0..15 {
        t[i] += 38 * t[i + 16];
    }
    let mut o = [0i64; 16];
    o.copy_from_slice(&t[..16]);
    fe_carry(&mut o);
    fe_carry(&mut o);
    o
}

fn fe_sq(a: &Fe) -> Fe {
    fe_mul(a, a)
}

fn fe_inv(i: &Fe) -> Fe {
    let mut c = *i;
    for a in (0..=253).rev() {
        c = fe_sq(&c);
        if a != 2 && a != 4 {
            c = fe_mul(&c, i);
        }
    }
    c
}

/// RFC 7748 scalar multiplication `X25519(k, u)`.
pub fn x25519(k_in: [u8; 32], u_in: [u8; 32]) -> [u8; 32] {
    let mut z = k_in;
    z[0] &= 248;
    z[31] &= 127;
    z[31] |= 64;

    let x = fe_from_bytes(&u_in);
    let mut a = fe_one();
    let mut b = x;
    let mut c = fe_zero();
    let mut d = fe_one();
    let mut f = fe_zero();
    f[0] = 0xdb41;
    f[1] = 1;

    for i in (0..=254).rev() {
        let r = ((z[i >> 3] >> (i & 7)) & 1) as i64;
        fe_cswap(&mut a, &mut b, r);
        fe_cswap(&mut c, &mut d, r);
        let e = fe_add(&a, &c);
        a = fe_sub(&a, &c);
        c = fe_add(&b, &d);
        b = fe_sub(&b, &d);
        d = fe_sq(&e);
        let t = fe_sq(&a);
        a = fe_mul(&c, &a);
        c = fe_mul(&b, &e);
        let e2 = fe_add(&a, &c);
        a = fe_sub(&a, &c);
        b = fe_sq(&a);
        c = fe_sub(&d, &t);
        a = fe_mul(&c, &f);
        a = fe_add(&a, &d);
        c = fe_mul(&c, &a);
        a = fe_mul(&d, &t);
        d = fe_mul(&b, &x);
        b = fe_sq(&e2);
        fe_cswap(&mut a, &mut b, r);
        fe_cswap(&mut c, &mut d, r);
    }
    let inv_c = fe_inv(&c);
    fe_to_bytes(&fe_mul(&a, &inv_c))
}

/// Compute public key `X25519(k, 9)`.
pub fn x25519_base(scalar: [u8; 32]) -> [u8; 32] {
    let mut u = [0u8; 32];
    u[0] = 9;
    x25519(scalar, u)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn decode_hex_32(hex: &str, label: &str) -> Result<[u8; 32], String> {
    let s = hex.trim();
    if s.len() != 64 {
        return Err(format!("{} harus 64 karakter hex (32 byte), ditemukan {}", label, s.len()));
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (bytes[i * 2] as char).to_digit(16);
        let lo = (bytes[i * 2 + 1] as char).to_digit(16);
        match (hi, lo) {
            (Some(h), Some(l)) => out[i] = ((h << 4) | l) as u8,
            _ => return Err(format!("{} mengandung karakter non-hex", label)),
        }
    }
    Ok(out)
}

/// Generate a fresh `(priv_hex, pub_hex)` X25519 keypair.
pub fn x25519_keypair() -> Result<(String, String), String> {
    let mut priv_raw = [0u8; 32];
    getrandom::getrandom(&mut priv_raw).map_err(|e| format!("CSPRNG error: {}", e))?;
    priv_raw[0] &= 248;
    priv_raw[31] &= 127;
    priv_raw[31] |= 64;
    let pub_raw = x25519_base(priv_raw);
    Ok((encode_hex(&priv_raw), encode_hex(&pub_raw)))
}

/// Compute 32-byte X25519 shared secret; rejects all-zero low-order output (RFC 7748 Section 6.1).
pub fn x25519_dh(priv_hex: &str, peer_pub_hex: &str) -> Result<Vec<u8>, String> {
    let sk = decode_hex_32(priv_hex, "private key X25519")?;
    let pk = decode_hex_32(peer_pub_hex, "public key X25519")?;
    let shared = x25519(sk, pk);
    let mut acc = 0u8;
    for b in shared {
        acc |= b;
    }
    if acc == 0 {
        return Err("output X25519 nol (public key low-order tidak valid)".to_string());
    }
    Ok(shared.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_7748_section_6_1_test_vector() {
        let alice_priv = "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a";
        let alice_pub_expected = "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";
        let bob_priv = "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb";
        let bob_pub_expected = "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f";
        let shared_expected = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";

        let a_sk = decode_hex_32(alice_priv, "a").unwrap();
        let b_sk = decode_hex_32(bob_priv, "b").unwrap();
        assert_eq!(encode_hex(&x25519_base(a_sk)), alice_pub_expected);
        assert_eq!(encode_hex(&x25519_base(b_sk)), bob_pub_expected);

        let s_ab = x25519_dh(alice_priv, bob_pub_expected).unwrap();
        let s_ba = x25519_dh(bob_priv, alice_pub_expected).unwrap();
        assert_eq!(encode_hex(&s_ab), shared_expected);
        assert_eq!(s_ab, s_ba);
    }
}
