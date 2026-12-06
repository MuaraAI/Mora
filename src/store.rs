// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
//
// Forge-inspired content-addressed build store (~/.mora/store).
// Zero external dependencies (pure Rust std) so both `mora` and `mora-fast` share it.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static STORE_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);
const STORE_FORMAT_VERSION: &str = "mora-store-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreHit {
    UpToDate,
    Restored,
}

#[derive(Debug, Clone, Default)]
pub struct StoreStats {
    pub root: PathBuf,
    pub bin_count: usize,
    pub bin_bytes: u64,
    pub obj_count: usize,
    pub obj_bytes: u64,
    pub idx_count: usize,
    pub idx_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct StoreVerifyReport {
    pub root: PathBuf,
    pub bins_ok: usize,
    pub idx_ok: usize,
    pub objs_found: usize,
    pub corrupt: Vec<String>,
}

/// Minimal pure-std SHA-256 hasher (FIPS 180-4) for cryptographic content addressing.
pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64).wrapping_mul(8));
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn update_len_prefixed(&mut self, data: &[u8]) {
        self.update(&(data.len() as u64).to_le_bytes());
        self.update(data);
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, slot) in w.iter_mut().enumerate().take(16) {
            let j = i * 4;
            *slot = u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (i, &wi) in w.iter().enumerate() {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    pub fn finalize_bytes(mut self) -> [u8; 32] {
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&self.total_bits.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    pub fn finalize_hex(self) -> String {
        let bytes = self.finalize_bytes();
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in bytes {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize_hex()
}

pub fn cache_disabled_by_env() -> bool {
    std::env::var("MORA_NO_CACHE")
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false)
}

pub fn resolve_store_dir() -> PathBuf {
    let mut candidates = Vec::new();
    if let Ok(explicit) = std::env::var("MORA_STORE_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            candidates.push(Path::new(trimmed).join(".mora").join("store"));
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            candidates.push(Path::new(trimmed).join(".mora").join("store"));
        }
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app.trim();
        if !trimmed.is_empty() {
            candidates.push(Path::new(trimmed).join("mora").join("store"));
        }
    }
    candidates.push(std::env::temp_dir().join("mora-store"));

    for dir in &candidates {
        if ensure_store_subdirs(dir) {
            return dir.clone();
        }
    }
    let fallback = std::env::temp_dir().join("mora-store");
    let _ = ensure_store_subdirs(&fallback);
    fallback
}

fn ensure_store_subdirs(root: &Path) -> bool {
    fs::create_dir_all(root.join("obj")).is_ok()
        && fs::create_dir_all(root.join("bin")).is_ok()
        && fs::create_dir_all(root.join("idx")).is_ok()
}

pub fn store_obj_dir(root: &Path) -> PathBuf {
    root.join("obj")
}

/// Recursively hash a C source file and any local `#include "..."` headers it references.
pub fn hash_c_file_with_local_headers(
    c_path: &Path,
    include_dirs: &[PathBuf],
    hasher: &mut Sha256,
) -> Result<(), String> {
    let mut visited = HashSet::new();
    hash_c_file_rec(c_path, include_dirs, &mut visited, hasher)
}

fn hash_c_file_rec(
    file_path: &Path,
    include_dirs: &[PathBuf],
    visited: &mut HashSet<PathBuf>,
    hasher: &mut Sha256,
) -> Result<(), String> {
    let key_path = fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    if !visited.insert(key_path.clone()) {
        return Ok(());
    }
    let bytes = fs::read(file_path).map_err(|e| {
        format!(
            "gagal membaca file C/header '{}' untuk cache key: {}",
            file_path.display(),
            e
        )
    })?;
    hasher.update_len_prefixed(key_path.to_string_lossy().as_bytes());
    hasher.update_len_prefixed(&bytes);

    let parent = file_path.parent().unwrap_or_else(|| Path::new("."));
    if let Ok(text) = std::str::from_utf8(&bytes) {
        for raw_line in text.lines() {
            let trimmed = raw_line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("#include") {
                let rest = rest.trim_start();
                if let Some(after_q) = rest.strip_prefix('"') {
                    if let Some(end_q) = after_q.find('"') {
                        let inc_rel = &after_q[..end_q];
                        let direct = parent.join(inc_rel);
                        if direct.is_file() {
                            hash_c_file_rec(&direct, include_dirs, visited, hasher)?;
                        } else {
                            for inc_dir in include_dirs {
                                let cand = inc_dir.join(inc_rel);
                                if cand.is_file() {
                                    hash_c_file_rec(&cand, include_dirs, visited, hasher)?;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Compute a deterministic content key for a full native build from its source bytes,
/// compiler identity, flags, and linked files/flags.
#[allow(clippy::too_many_arguments)]
pub fn compute_build_input_key(
    merged_source: &str,
    cc_bin: &str,
    shared: bool,
    portable: bool,
    fast: bool,
    runtime_fingerprint: &str,
    links: &[String],
) -> Result<String, String> {
    let mut h = Sha256::new();
    h.update_len_prefixed(STORE_FORMAT_VERSION.as_bytes());
    h.update_len_prefixed(env!("CARGO_PKG_VERSION").as_bytes());
    h.update_len_prefixed(std::env::consts::OS.as_bytes());
    h.update_len_prefixed(std::env::consts::ARCH.as_bytes());
    h.update_len_prefixed(cc_bin.as_bytes());
    h.update(&[u8::from(shared), u8::from(portable), u8::from(fast)]);
    h.update_len_prefixed(runtime_fingerprint.as_bytes());
    h.update_len_prefixed(merged_source.as_bytes());

    // Collect explicit include dirs from links so C headers are hashed accurately
    let mut inc_dirs = Vec::new();
    for link in links {
        if let Some(rest) = link.strip_prefix("-I").or_else(|| link.strip_prefix("/I")) {
            if !rest.is_empty() {
                inc_dirs.push(PathBuf::from(rest));
            }
        }
    }

    for link in links {
        h.update_len_prefixed(link.as_bytes());
        let p = Path::new(link);
        if link.ends_with(".c") && p.is_file() {
            hash_c_file_with_local_headers(p, &inc_dirs, &mut h)?;
        } else if (link.ends_with(".o")
            || link.ends_with(".obj")
            || link.ends_with(".a")
            || link.ends_with(".lib"))
            && p.is_file()
        {
            let bytes = fs::read(p)
                .map_err(|e| format!("gagal membaca '{}' untuk cache key: {}", p.display(), e))?;
            h.update_len_prefixed(&bytes);
        }
    }

    Ok(h.finalize_hex())
}

use std::time::UNIX_EPOCH;

fn stat_fingerprint(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap_or((0, 0));
    Some(format!(
        "{}\t{}\t{}:{}",
        path.to_string_lossy(),
        meta.len(),
        mtime.0,
        mtime.1
    ))
}

#[cfg(unix)]
fn ensure_executable_bit(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        let mode = perms.mode();
        if (mode & 0o111) == 0 {
            perms.set_mode(mode | 0o755);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

#[cfg(not(unix))]
fn ensure_executable_bit(_path: &Path) {}

#[cfg(target_os = "linux")]
fn copy_file_cow(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::unix::io::AsRawFd;
    const FICLONE: std::ffi::c_ulong = 0x4004_9409;
    unsafe extern "C" {
        fn ioctl(fd: std::ffi::c_int, request: std::ffi::c_ulong, ...) -> std::ffi::c_int;
    }
    if let (Ok(sf), Ok(df)) = (fs::File::open(src), fs::File::create(dst)) {
        // SAFETY: Both file descriptors are valid open files; FICLONE either clones extents CoW or fails cleanly with errno.
        let rc = unsafe { ioctl(df.as_raw_fd(), FICLONE, sf.as_raw_fd()) };
        if rc == 0 {
            return Ok(());
        }
        drop(df);
        let _ = fs::remove_file(dst);
    }
    fs::copy(src, dst).map(|_| ())
}

#[cfg(target_os = "macos")]
fn copy_file_cow(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn clonefile(
            src: *const std::ffi::c_char,
            dst: *const std::ffi::c_char,
            flags: u32,
        ) -> std::ffi::c_int;
    }
    if let (Ok(cs), Ok(cd)) = (
        CString::new(src.as_os_str().as_bytes()),
        CString::new(dst.as_os_str().as_bytes()),
    ) {
        // SAFETY: Both CStrings are valid NUL-terminated paths and flags == 0.
        if unsafe { clonefile(cs.as_ptr(), cd.as_ptr(), 0) } == 0 {
            return Ok(());
        }
        let _ = fs::remove_file(dst);
    }
    fs::copy(src, dst).map(|_| ())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn copy_file_cow(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::copy(src, dst).map(|_| ())
}

/// Look up an `input_key` in the store and materialize the cached binary to `output_path`.
pub fn try_materialize_from_store(
    root: &Path,
    input_key: &str,
    output_path: &Path,
) -> Option<StoreHit> {
    let idx_path = root.join("idx").join(format!("{}.idx", input_key));
    let bin_hash = fs::read_to_string(&idx_path).ok()?;
    let bin_hash = bin_hash.trim();
    if bin_hash.len() != 64 {
        return None;
    }
    let stored_bin = root.join("bin").join(format!("{}.bin", bin_hash));
    let stored_meta = fs::metadata(&stored_bin).ok()?;
    if !stored_meta.is_file() {
        return None;
    }

    // Ultra-fast O(1) stat check (avoids re-reading & re-hashing the output binary on no-op builds)
    let stat_path = root.join("idx").join(format!("{}.stat", input_key));
    if let Some(cur_fp) = stat_fingerprint(output_path) {
        if let Ok(saved_fp) = fs::read_to_string(&stat_path) {
            if saved_fp.trim() == cur_fp {
                ensure_executable_bit(output_path);
                return Some(StoreHit::UpToDate);
            }
        }
    }

    // Fallback exact byte-hash check if output was materialized elsewhere
    if let Ok(out_meta) = fs::metadata(output_path) {
        if out_meta.is_file() && out_meta.len() == stored_meta.len() {
            if let Ok(existing) = fs::read(output_path) {
                if sha256_hex(&existing) == bin_hash {
                    ensure_executable_bit(output_path);
                    if let Some(fp) = stat_fingerprint(output_path) {
                        let _ = fs::write(&stat_path, fp);
                    }
                    return Some(StoreHit::UpToDate);
                }
            }
        }
    }

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let seq = STORE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_out = output_path.with_extension(format!("mora_tmp_{}_{}", std::process::id(), seq));
    if copy_file_cow(&stored_bin, &tmp_out).is_err() {
        let _ = fs::remove_file(&tmp_out);
        return None;
    }
    ensure_executable_bit(&tmp_out);
    if fs::rename(&tmp_out, output_path).is_err() {
        // On Windows, rename fails if target exists in some filesystems; replace cleanly.
        let _ = fs::remove_file(output_path);
        if fs::rename(&tmp_out, output_path).is_err() {
            let _ = fs::remove_file(&tmp_out);
            return None;
        }
    }
    ensure_executable_bit(output_path);
    if let Some(fp) = stat_fingerprint(output_path) {
        let _ = fs::write(&stat_path, fp);
    }
    Some(StoreHit::Restored)
}

/// Store a freshly compiled native binary into `~/.mora/store/bin/<sha256>.bin`
/// and bind `input_key -> <sha256>` in `~/.mora/store/idx/`.
pub fn record_artifact_in_store(root: &Path, input_key: &str, output_path: &Path) -> Result<String, String> {
    let bytes = fs::read(output_path)
        .map_err(|e| format!("gagal membaca hasil build '{}': {}", output_path.display(), e))?;
    let bin_hash = sha256_hex(&bytes);
    let bin_path = root.join("bin").join(format!("{}.bin", bin_hash));
    if !bin_path.is_file() {
        let seq = STORE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_bin = root
            .join("bin")
            .join(format!("tmp_{}_{}.bin", std::process::id(), seq));
        fs::write(&tmp_bin, &bytes)
            .map_err(|e| format!("gagal menulis store bin '{}': {}", tmp_bin.display(), e))?;
        ensure_executable_bit(&tmp_bin);
        if fs::rename(&tmp_bin, &bin_path).is_err() {
            let _ = fs::remove_file(&tmp_bin);
        }
    }

    let idx_path = root.join("idx").join(format!("{}.idx", input_key));
    let seq = STORE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_idx = root
        .join("idx")
        .join(format!("tmp_{}_{}.idx", std::process::id(), seq));
    fs::write(&tmp_idx, format!("{}\n", bin_hash))
        .map_err(|e| format!("gagal menulis store idx '{}': {}", tmp_idx.display(), e))?;
    if fs::rename(&tmp_idx, &idx_path).is_err() {
        let _ = fs::remove_file(&idx_path);
        let _ = fs::rename(&tmp_idx, &idx_path);
        let _ = fs::remove_file(&tmp_idx);
    }
    if let Some(fp) = stat_fingerprint(output_path) {
        let stat_path = root.join("idx").join(format!("{}.stat", input_key));
        let _ = fs::write(&stat_path, fp);
    }
    Ok(bin_hash)
}

pub fn store_status(root: &Path) -> StoreStats {
    let mut stats = StoreStats {
        root: root.to_path_buf(),
        ..StoreStats::default()
    };
    let count_dir = |sub: &str| -> (usize, u64) {
        let mut n = 0usize;
        let mut bytes = 0u64;
        if let Ok(entries) = fs::read_dir(root.join(sub)) {
            for e in entries.flatten() {
                if let Ok(meta) = e.metadata() {
                    if meta.is_file() {
                        n += 1;
                        bytes += meta.len();
                    }
                }
            }
        }
        (n, bytes)
    };
    let (bc, bb) = count_dir("bin");
    let (oc, ob) = count_dir("obj");
    let (ic, ib) = count_dir("idx");
    stats.bin_count = bc;
    stats.bin_bytes = bb;
    stats.obj_count = oc;
    stats.obj_bytes = ob;
    stats.idx_count = ic;
    stats.idx_bytes = ib;
    stats
}

pub fn store_verify(root: &Path) -> StoreVerifyReport {
    let mut rep = StoreVerifyReport {
        root: root.to_path_buf(),
        ..StoreVerifyReport::default()
    };
    let mut valid_bins = HashSet::new();
    if let Ok(entries) = fs::read_dir(root.join("bin")) {
        for e in entries.flatten() {
            let path = e.path();
            if !path.is_file() {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if path.extension().and_then(|s| s.to_str()) != Some("bin") {
                continue;
            }
            match fs::read(&path) {
                Ok(bytes) => {
                    let actual = sha256_hex(&bytes);
                    if actual == stem {
                        rep.bins_ok += 1;
                        valid_bins.insert(stem.to_string());
                    } else {
                        rep.corrupt.push(format!(
                            "bin/{}.bin: hash mismatch (actual {})",
                            stem, actual
                        ));
                    }
                }
                Err(err) => rep.corrupt.push(format!("bin/{}.bin: {}", stem, err)),
            }
        }
    }
    if let Ok(entries) = fs::read_dir(root.join("idx")) {
        for e in entries.flatten() {
            let path = e.path();
            if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("idx") {
                continue;
            }
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            match fs::read_to_string(&path) {
                Ok(target) => {
                    let h = target.trim();
                    if valid_bins.contains(h) {
                        rep.idx_ok += 1;
                    } else {
                        rep.corrupt.push(format!("idx/{}: dangling target {}", name, h));
                    }
                }
                Err(err) => rep.corrupt.push(format!("idx/{}: {}", name, err)),
            }
        }
    }
    if let Ok(entries) = fs::read_dir(root.join("obj")) {
        rep.objs_found = entries.flatten().filter(|e| e.path().is_file()).count();
    }
    rep
}

pub fn store_gc(root: &Path, clear_all: bool) -> (usize, u64) {
    let mut removed = 0usize;
    let mut freed = 0u64;
    if clear_all {
        for sub in ["bin", "obj", "idx"] {
            if let Ok(entries) = fs::read_dir(root.join(sub)) {
                for e in entries.flatten() {
                    let p = e.path();
                    if let Ok(meta) = e.metadata() {
                        if meta.is_file() && fs::remove_file(&p).is_ok() {
                            removed += 1;
                            freed += meta.len();
                        }
                    }
                }
            }
        }
        return (removed, freed);
    }

    // Prune only corrupt binaries and dangling index pointers
    let mut valid_bins = HashSet::new();
    if let Ok(entries) = fs::read_dir(root.join("bin")) {
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            let ok = p.extension().and_then(|s| s.to_str()) == Some("bin")
                && fs::read(&p).map(|b| sha256_hex(&b) == stem).unwrap_or(false);
            if ok {
                valid_bins.insert(stem.to_string());
            } else if fs::remove_file(&p).is_ok() {
                removed += 1;
                freed += len;
            }
        }
    }
    if let Ok(entries) = fs::read_dir(root.join("idx")) {
        let mut idx_files = Vec::new();
        let mut stat_files = Vec::new();
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            if p.extension().and_then(|s| s.to_str()) == Some("stat") {
                stat_files.push(p);
            } else {
                idx_files.push(p);
            }
        }
        for p in idx_files {
            let len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let ok = fs::read_to_string(&p)
                .map(|t| valid_bins.contains(t.trim()))
                .unwrap_or(false);
            if !ok && fs::remove_file(&p).is_ok() {
                removed += 1;
                freed += len;
            }
        }
        for p in stat_files {
            if !p.with_extension("idx").is_file() {
                let len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                if fs::remove_file(&p).is_ok() {
                    freed += len;
                }
            }
        }
    }
    (removed, freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn store_roundtrip_materialize_verify_and_gc() {
        let seq = STORE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("mora_store_test_{}_{}", std::process::id(), seq));
        let root = base.join("store");
        let _ = fs::remove_dir_all(&base);
        assert!(ensure_store_subdirs(&root));

        let out1 = base.join("out1.bin");
        let out2 = base.join("worktree2").join("out2.bin");
        fs::write(&out1, b"fake native binary payload").unwrap();

        let key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let bin_hash = record_artifact_in_store(&root, key, &out1).unwrap();
        assert_eq!(bin_hash.len(), 64);

        // Same output path -> instant UpToDate no-op
        assert_eq!(try_materialize_from_store(&root, key, &out1), Some(StoreHit::UpToDate));
        // Second worktree path -> Restored from store
        assert_eq!(try_materialize_from_store(&root, key, &out2), Some(StoreHit::Restored));
        assert_eq!(fs::read(&out2).unwrap(), b"fake native binary payload");

        let rep = store_verify(&root);
        assert_eq!(rep.bins_ok, 1);
        assert_eq!(rep.idx_ok, 1);
        assert!(rep.corrupt.is_empty());

        // Corrupt a stored binary and confirm verify + gc catch it
        fs::write(root.join("bin").join(format!("{}.bin", bin_hash)), b"corrupted").unwrap();
        let bad = store_verify(&root);
        assert!(!bad.corrupt.is_empty());
        let (removed, _) = store_gc(&root, false);
        assert_eq!(removed, 2); // corrupt bin + dangling idx

        let _ = fs::remove_dir_all(&base);
    }
}
