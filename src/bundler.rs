// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::diagnostic::{codes, Diagnostic, Severity};

const BUNDLE_MAGIC: &[u8; 16] = b"MORA_BUNDLE_V01!";
const TRAILER_LEN: usize = 8 + 16;
const MAX_BUNDLE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct BundlePayload {
    filename: String,
    source: String,
}

#[derive(Debug)]
pub enum BuildError {
    Diagnostics(Vec<Diagnostic>),
    Io(String),
}

pub fn find_bundle_start(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < TRAILER_LEN {
        return None;
    }
    let magic_start = bytes.len() - 16;
    if &bytes[magic_start..] != BUNDLE_MAGIC {
        return None;
    }
    let len_bytes: [u8; 8] = bytes[bytes.len() - TRAILER_LEN..magic_start]
        .try_into()
        .ok()?;
    let payload_len = u64::from_le_bytes(len_bytes) as usize;
    if payload_len == 0 || payload_len > MAX_BUNDLE_BYTES {
        return None;
    }
    let total = TRAILER_LEN.checked_add(payload_len)?;
    if bytes.len() < total {
        return None;
    }
    Some(bytes.len() - total)
}

pub fn encode_bundle(base_exe: &[u8], filename: &str, source: &str) -> Result<Vec<u8>, String> {
    let base_len = find_bundle_start(base_exe).unwrap_or(base_exe.len());
    let payload = BundlePayload {
        filename: filename.to_string(),
        source: source.to_string(),
    };
    let payload_bytes = serde_json::to_vec(&payload)
        .map_err(|e| format!("gagal encode payload bundle: {}", e))?;
    if payload_bytes.len() > MAX_BUNDLE_BYTES {
        return Err("ukuran source melebihi batas bundle 64 MiB".to_string());
    }

    let mut out = Vec::with_capacity(base_len + payload_bytes.len() + TRAILER_LEN);
    out.extend_from_slice(&base_exe[..base_len]);
    out.extend_from_slice(&payload_bytes);
    out.extend_from_slice(&(payload_bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(BUNDLE_MAGIC);
    Ok(out)
}

pub fn decode_bundle_from_bytes(bytes: &[u8]) -> Result<Option<(String, String)>, String> {
    let Some(payload_start) = find_bundle_start(bytes) else {
        return Ok(None);
    };
    let payload_end = bytes.len() - TRAILER_LEN;
    let payload: BundlePayload = serde_json::from_slice(&bytes[payload_start..payload_end])
        .map_err(|e| format!("payload bundle rusak: {}", e))?;
    Ok(Some((payload.filename, payload.source)))
}

pub fn read_embedded_bundle() -> Result<Option<(String, String)>, String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("gagal menemukan path executable: {}", e))?;
    let mut file = File::open(&exe_path)
        .map_err(|e| format!("gagal membuka executable {}: {}", exe_path.display(), e))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("gagal membaca metadata executable: {}", e))?
        .len();
    if file_len < TRAILER_LEN as u64 {
        return Ok(None);
    }

    file.seek(SeekFrom::End(-(TRAILER_LEN as i64)))
        .map_err(|e| format!("gagal seek trailer bundle: {}", e))?;
    let mut trailer = [0u8; TRAILER_LEN];
    file.read_exact(&mut trailer)
        .map_err(|e| format!("gagal membaca trailer bundle: {}", e))?;

    if &trailer[8..] != BUNDLE_MAGIC {
        return Ok(None);
    }
    let len_bytes: [u8; 8] = trailer[..8].try_into().unwrap();
    let payload_len = u64::from_le_bytes(len_bytes);
    if payload_len == 0
        || payload_len > MAX_BUNDLE_BYTES as u64
        || file_len < payload_len + TRAILER_LEN as u64
    {
        return Err("header panjang bundle tidak valid".to_string());
    }

    let payload_start = file_len - TRAILER_LEN as u64 - payload_len;
    file.seek(SeekFrom::Start(payload_start))
        .map_err(|e| format!("gagal seek payload bundle: {}", e))?;
    let mut payload_buf = vec![0u8; payload_len as usize];
    file.read_exact(&mut payload_buf)
        .map_err(|e| format!("gagal membaca payload bundle: {}", e))?;

    let payload: BundlePayload = serde_json::from_slice(&payload_buf)
        .map_err(|e| format!("payload bundle JSON tidak valid: {}", e))?;
    Ok(Some((payload.filename, payload.source)))
}

pub fn build_bundle(source_path: &Path, output_path: &Path) -> Result<(), BuildError> {
    let filename = source_path.to_string_lossy().into_owned();
    let (src_file, checked) = crate::check_file(source_path).map_err(BuildError::Diagnostics)?;

    if !checked.functions.contains_key("main") {
        return Err(BuildError::Diagnostics(vec![Diagnostic {
            code: codes::E0307_UNDEFINED_SYMBOL.to_string(),
            severity: Severity::Error,
            kind: "type".to_string(),
            message: "fungsi 'main()' wajib ada untuk `mora build`".to_string(),
            file: src_file.name,
            line: 1,
            col: 1,
            end_col: 1,
            snippet: String::new(),
            help: Some("tambahkan `fn main() { ... }` di file sumber".to_string()),
        }]));
    }

    let exe_path = std::env::current_exe()
        .map_err(|e| BuildError::Io(format!("gagal mendapatkan current_exe: {}", e)))?;
    let exe_bytes = fs::read(&exe_path)
        .map_err(|e| BuildError::Io(format!("gagal membaca runtime mora: {}", e)))?;

    let bundled_bytes =
        encode_bundle(&exe_bytes, &filename, &src_file.content).map_err(BuildError::Io)?;

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                BuildError::Io(format!(
                    "gagal membuat direktori '{}': {}",
                    parent.display(),
                    e
                ))
            })?;
        }
    }

    let mut out_file = File::create(output_path).map_err(|e| {
        BuildError::Io(format!(
            "gagal membuat file output '{}': {}",
            output_path.display(),
            e
        ))
    })?;
    out_file.write_all(&bundled_bytes).map_err(|e| {
        BuildError::Io(format!(
            "gagal menulis binary output '{}': {}",
            output_path.display(),
            e
        ))
    })?;
    out_file
        .flush()
        .map_err(|e| BuildError::Io(format!("gagal flush output: {}", e)))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(output_path, fs::Permissions::from_mode(0o755)).map_err(|e| {
            BuildError::Io(format!("gagal mengatur permission executable: {}", e))
        })?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_roundtrip_and_re_bundle_strip() {
        let fake_exe = b"ELF_FAKE_BINARY_CONTENT";
        let bundled1 = encode_bundle(fake_exe, "app.mr", "fn main() { print(1) }").unwrap();
        let (name1, src1) = decode_bundle_from_bytes(&bundled1).unwrap().unwrap();
        assert_eq!(name1, "app.mr");
        assert_eq!(src1, "fn main() { print(1) }");

        // Re-bundling from an already-bundled executable strips old trailer cleanly
        let bundled2 = encode_bundle(&bundled1, "app2.mr", "fn main() { print(2) }").unwrap();
        assert_eq!(find_bundle_start(&bundled2), Some(fake_exe.len()));
        let (name2, src2) = decode_bundle_from_bytes(&bundled2).unwrap().unwrap();
        assert_eq!(name2, "app2.mr");
        assert_eq!(src2, "fn main() { print(2) }");
    }
}
