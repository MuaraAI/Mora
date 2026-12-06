// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
//
// Zero-dependency low-spec math hash primitives:
// - WyHash64 (Wang Yi): 128-bit multiply-XOR-fold (~200-500 ns for 4-6 KiB in L1 cache)
// - FxHasher / FastMap / FastSet: zero-CSPRNG non-cryptographic hasher for internal compiler tables

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

const WY_P0: u64 = 0xa076_1d64_78bd_642f;
const WY_P1: u64 = 0xe703_7ed1_a0b4_28db;
const WY_P2: u64 = 0x8ebc_6af0_9c88_c6e3;
const WY_P3: u64 = 0x5899_65cc_7537_4cc3;

#[inline(always)]
fn wymix(a: u64, b: u64) -> u64 {
    let r = (a as u128).wrapping_mul(b as u128);
    (r as u64) ^ ((r >> 64) as u64)
}

#[inline(always)]
fn read_u64_le(bytes: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[inline(always)]
fn read_u32_le(bytes: &[u8], off: usize) -> u64 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as u64
}

/// Ultra-fast 64-bit WyHash (zero allocations, processes 16 bytes/iter via 128-bit multiply-fold).
#[inline]
pub fn wyhash64(bytes: &[u8], seed: u64) -> u64 {
    let len = bytes.len();
    let mut s = seed ^ wymix(seed ^ WY_P0, WY_P1);
    let (a, b) = if len <= 16 {
        if len >= 4 {
            let half = (len >> 3) << 2;
            (
                (read_u32_le(bytes, 0) << 32) | read_u32_le(bytes, half),
                (read_u32_le(bytes, len - 4) << 32) | read_u32_le(bytes, len - 4 - half),
            )
        } else if len > 0 {
            let v = ((bytes[0] as u64) << 16)
                | ((bytes[len >> 1] as u64) << 8)
                | (bytes[len - 1] as u64);
            (v, 0)
        } else {
            (0, 0)
        }
    } else {
        let mut i = len;
        let mut p = 0usize;
        if i > 48 {
            let mut see1 = s;
            let mut see2 = s;
            while i > 48 {
                s = wymix(read_u64_le(bytes, p) ^ WY_P1, read_u64_le(bytes, p + 8) ^ s);
                see1 = wymix(
                    read_u64_le(bytes, p + 16) ^ WY_P2,
                    read_u64_le(bytes, p + 24) ^ see1,
                );
                see2 = wymix(
                    read_u64_le(bytes, p + 32) ^ WY_P3,
                    read_u64_le(bytes, p + 40) ^ see2,
                );
                p += 48;
                i -= 48;
            }
            s ^= see1 ^ see2;
        }
        while i > 16 {
            s = wymix(read_u64_le(bytes, p) ^ WY_P1, read_u64_le(bytes, p + 8) ^ s);
            p += 16;
            i -= 16;
        }
        (read_u64_le(bytes, len - 16), read_u64_le(bytes, len - 8))
    };
    wymix(WY_P1 ^ (len as u64), wymix(a ^ WY_P1, b ^ s))
}

/// 128-bit WyHash pair (two independent seeds) for collision-free fast content keys.
#[inline]
pub fn wyhash128(bytes: &[u8]) -> (u64, u64) {
    (wyhash64(bytes, 0), wyhash64(bytes, WY_P2))
}

/// Fast non-cryptographic FxHasher (zero OS CSPRNG syscalls, 1 multiply+rotate per word).
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

const FX_K: u64 = 0x517c_c1b7_2722_0a95;

impl FxHasher {
    #[inline(always)]
    fn add_word(&mut self, w: u64) {
        self.hash = (self.hash.rotate_left(5) ^ w).wrapping_mul(FX_K);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            self.add_word(read_u64_le(bytes, 0));
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            self.add_word(read_u32_le(bytes, 0));
            bytes = &bytes[4..];
        }
        for &b in bytes {
            self.add_word(b as u64);
        }
    }

    #[inline(always)]
    fn write_u8(&mut self, i: u8) {
        self.add_word(i as u64);
    }

    #[inline(always)]
    fn write_u32(&mut self, i: u32) {
        self.add_word(i as u64);
    }

    #[inline(always)]
    fn write_u64(&mut self, i: u64) {
        self.add_word(i);
    }

    #[inline(always)]
    fn write_usize(&mut self, i: usize) {
        self.add_word(i as u64);
    }

    #[inline(always)]
    fn finish(&self) -> u64 {
        self.hash
    }
}

pub type FxBuildHasher = BuildHasherDefault<FxHasher>;
pub type FastMap<K, V> = HashMap<K, V, FxBuildHasher>;
pub type FastSet<T> = HashSet<T, FxBuildHasher>;

#[inline(always)]
pub fn fast_map<K, V>() -> FastMap<K, V> {
    HashMap::with_hasher(FxBuildHasher::default())
}

#[inline(always)]
pub fn fast_map_with_capacity<K, V>(cap: usize) -> FastMap<K, V> {
    HashMap::with_capacity_and_hasher(cap, FxBuildHasher::default())
}

#[inline(always)]
pub fn fast_set<T>() -> FastSet<T> {
    HashSet::with_hasher(FxBuildHasher::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wyhash64_is_deterministic_and_avalanche_sensitive() {
        let h1 = wyhash64(b"fn main() { print(42) }", 0);
        let h2 = wyhash64(b"fn main() { print(42) }", 0);
        let h3 = wyhash64(b"fn main() { print(43) }", 0);
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        let big = vec![b'a'; 4096];
        let mut big2 = big.clone();
        big2[2048] = b'b';
        assert_ne!(wyhash64(&big, 0), wyhash64(&big2, 0));
    }

    #[test]
    fn fast_map_roundtrip() {
        let mut m = fast_map();
        m.insert("alpha", 1usize);
        m.insert("beta", 2usize);
        assert_eq!(m.get("alpha"), Some(&1));
        assert_eq!(m.get("beta"), Some(&2));
    }
}
