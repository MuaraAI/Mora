//! Pure-Rust Ethereum Keccak-256 (Keccak-f[1600], rate 136 bytes, 0x01 padding).

const KECCAK_RC: [u64; 24] = [
    0x0000000000000001, 0x0000000000008082, 0x800000000000808a, 0x8000000080008000,
    0x000000000000808b, 0x0000000080000001, 0x8000000080008081, 0x8000000000008009,
    0x000000000000008a, 0x0000000000000088, 0x0000000080008009, 0x000000008000000a,
    0x000000008000808b, 0x800000000000008b, 0x8000000000008089, 0x8000000000008003,
    0x8000000000008002, 0x8000000000000080, 0x000000000000800a, 0x800000008000000a,
    0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
];

const KECCAK_RHO: [u32; 25] = [
    0, 1, 62, 28, 27,
    36, 44, 6, 55, 20,
    3, 10, 43, 25, 39,
    41, 45, 15, 21, 8,
    18, 2, 61, 56, 14,
];

const KECCAK_PI: [usize; 25] = [
    0, 6, 12, 18, 24,
    3, 9, 10, 16, 22,
    1, 7, 13, 19, 20,
    4, 5, 11, 17, 23,
    2, 8, 14, 15, 21,
];

fn keccak_f1600(s: &mut [u64; 25]) {
    for &rc in &KECCAK_RC {
        let mut c = [0u64; 5];
        for x in 0..5 {
            c[x] = s[x] ^ s[x + 5] ^ s[x + 10] ^ s[x + 15] ^ s[x + 20];
        }
        let mut d = [0u64; 5];
        for x in 0..5 {
            d[x] = c[(x + 4) % 5] ^ c[(x + 1) % 5].rotate_left(1);
        }
        for i in 0..25 {
            s[i] ^= d[i % 5];
        }
        let mut b = [0u64; 25];
        for i in 0..25 {
            b[i] = s[KECCAK_PI[i]].rotate_left(KECCAK_RHO[KECCAK_PI[i]]);
        }
        for y in 0..5 {
            let off = y * 5;
            for x in 0..5 {
                s[off + x] = b[off + x] ^ ((!b[off + (x + 1) % 5]) & b[off + (x + 2) % 5]);
            }
        }
        s[0] ^= rc;
    }
}

/// Compute 32-byte Ethereum Keccak-256 digest (`0x01` domain separator).
pub fn keccak256_bytes(data: &[u8]) -> [u8; 32] {
    const RATE: usize = 136;
    let mut state = [0u64; 25];
    let mut off = 0usize;
    while off + RATE <= data.len() {
        for (i, st) in state.iter_mut().enumerate().take(RATE / 8) {
            let j = off + i * 8;
            let w = u64::from_le_bytes([
                data[j], data[j + 1], data[j + 2], data[j + 3],
                data[j + 4], data[j + 5], data[j + 6], data[j + 7],
            ]);
            *st ^= w;
        }
        keccak_f1600(&mut state);
        off += RATE;
    }
    let mut block = [0u8; RATE];
    let rem = data.len() - off;
    block[..rem].copy_from_slice(&data[off..]);
    block[rem] = 0x01;
    block[RATE - 1] |= 0x80;
    for (i, st) in state.iter_mut().enumerate().take(RATE / 8) {
        let j = i * 8;
        let w = u64::from_le_bytes([
            block[j], block[j + 1], block[j + 2], block[j + 3],
            block[j + 4], block[j + 5], block[j + 6], block[j + 7],
        ]);
        *st ^= w;
    }
    keccak_f1600(&mut state);

    let mut out = [0u8; 32];
    for i in 0..4 {
        out[i * 8..(i + 1) * 8].copy_from_slice(&state[i].to_le_bytes());
    }
    out
}

/// Compute 64-char lowercase hex Ethereum Keccak-256 digest.
pub fn keccak256_hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = keccak256_bytes(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ethereum_keccak256_vectors() {
        assert_eq!(
            keccak256_hex(b""),
            "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
        );
        let sel = keccak256_hex(b"transfer(address,uint256)");
        assert_eq!(&sel[..8], "a9059cbb");
    }
}
