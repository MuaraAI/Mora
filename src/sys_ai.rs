// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Hardware telemetry (`sys.hardware`), `safetensors.*` I/O, and BPE tokenization (`tok.*`).

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom, Write};

pub fn hardware_info() -> BTreeMap<String, String> {
    let mut info = BTreeMap::new();
    info.insert("os".to_string(), std::env::consts::OS.to_string());
    info.insert("arch".to_string(), std::env::consts::ARCH.to_string());
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    info.insert("cpu_cores".to_string(), cores.to_string());

    #[allow(unused_mut)]
    let mut ram_mb = 0u64;
    #[cfg(target_os = "linux")]
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                if let Some(kb_str) = rest.split_whitespace().next() {
                    if let Ok(kb) = kb_str.parse::<u64>() {
                        ram_mb = kb / 1024;
                    }
                }
                break;
            }
        }
    }
    info.insert("ram_mb".to_string(), ram_mb.to_string());

    let has_vulkan = [
        "/usr/lib/x86_64-linux-gnu/libvulkan.so.1",
        "/usr/lib/aarch64-linux-gnu/libvulkan.so.1",
        "/usr/lib/libvulkan.so.1",
        "/usr/lib64/libvulkan.so.1",
    ]
    .iter()
    .any(|p| std::path::Path::new(p).exists());
    info.insert("vulkan".to_string(), has_vulkan.to_string());

    let has_cuda = std::path::Path::new("/dev/nvidiactl").exists()
        || std::path::Path::new("/usr/lib/x86_64-linux-gnu/libcuda.so.1").exists()
        || std::path::Path::new("/usr/lib64/libcuda.so.1").exists();
    info.insert("cuda".to_string(), has_cuda.to_string());

    let has_metal = cfg!(target_os = "macos");
    info.insert("metal".to_string(), has_metal.to_string());
    info
}

pub fn safetensors_read_header(path: &str) -> Result<String, String> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| format!("gagal membuka safetensors '{}': {}", path, e))?;
    let mut len_buf = [0u8; 8];
    f.read_exact(&mut len_buf)
        .map_err(|e| format!("gagal membaca panjang header safetensors '{}': {}", path, e))?;
    let hlen = u64::from_le_bytes(len_buf);
    if hlen == 0 || hlen > 100_000_000 {
        return Err(format!("ukuran header safetensors tidak valid: {}", hlen));
    }
    let mut hbuf = vec![0u8; hlen as usize];
    f.read_exact(&mut hbuf)
        .map_err(|e| format!("gagal membaca header safetensors '{}': {}", path, e))?;
    String::from_utf8(hbuf)
        .map_err(|_| "header safetensors bukan UTF-8 yang valid".to_string())
}

pub fn safetensors_load_bytes(path: &str, name: &str) -> Result<Vec<u8>, String> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| format!("gagal membuka safetensors '{}': {}", path, e))?;
    let mut len_buf = [0u8; 8];
    f.read_exact(&mut len_buf)
        .map_err(|e| format!("gagal membaca panjang header safetensors '{}': {}", path, e))?;
    let hlen = u64::from_le_bytes(len_buf);
    if hlen == 0 || hlen > 100_000_000 {
        return Err(format!("ukuran header safetensors tidak valid: {}", hlen));
    }
    let mut hbuf = vec![0u8; hlen as usize];
    f.read_exact(&mut hbuf)
        .map_err(|e| format!("gagal membaca header safetensors '{}': {}", path, e))?;
    let hdr_str = std::str::from_utf8(&hbuf)
        .map_err(|_| "header safetensors bukan UTF-8 yang valid".to_string())?;
    let val: serde_json::Value = serde_json::from_str(hdr_str)
        .map_err(|e| format!("header JSON safetensors tidak valid: {}", e))?;
    let entry = val
        .get(name)
        .ok_or_else(|| format!("tensor '{}' tidak ditemukan di '{}'", name, path))?;
    let offsets = entry
        .get("data_offsets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("data_offsets '{}' tidak valid", name))?;
    if offsets.len() != 2 {
        return Err(format!("data_offsets '{}' harus 2 elemen", name));
    }
    let start = offsets[0]
        .as_u64()
        .ok_or_else(|| format!("offset start '{}' tidak valid", name))?;
    let end = offsets[1]
        .as_u64()
        .ok_or_else(|| format!("offset end '{}' tidak valid", name))?;
    if end < start {
        return Err(format!("data_offsets '{}' terbalik ({}..{})", name, start, end));
    }
    let byte_len = (end - start) as usize;
    f.seek(SeekFrom::Start(8 + hlen + start))
        .map_err(|e| format!("gagal seek safetensors '{}': {}", path, e))?;
    let mut data = vec![0u8; byte_len];
    f.read_exact(&mut data)
        .map_err(|e| format!("gagal membaca data tensor '{}': {}", name, e))?;
    Ok(data)
}

pub fn safetensors_save(
    path: &str,
    dtypes: &BTreeMap<String, String>,
    shapes: &BTreeMap<String, Vec<i64>>,
    tensors: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    let mut header_obj = serde_json::Map::new();
    let mut offset = 0u64;
    for (name, data) in tensors {
        let dtype = dtypes
            .get(name)
            .ok_or_else(|| format!("dtype untuk tensor '{}' tidak ditemukan", name))?;
        let shape = shapes
            .get(name)
            .ok_or_else(|| format!("shape untuk tensor '{}' tidak ditemukan", name))?;
        let end = offset + data.len() as u64;
        let mut entry = serde_json::Map::new();
        entry.insert("dtype".to_string(), serde_json::Value::String(dtype.clone()));
        entry.insert(
            "shape".to_string(),
            serde_json::Value::Array(shape.iter().map(|&d| serde_json::Value::from(d)).collect()),
        );
        entry.insert(
            "data_offsets".to_string(),
            serde_json::Value::Array(vec![
                serde_json::Value::from(offset),
                serde_json::Value::from(end),
            ]),
        );
        header_obj.insert(name.clone(), serde_json::Value::Object(entry));
        offset = end;
    }
    let hdr_bytes = serde_json::to_vec(&serde_json::Value::Object(header_obj))
        .map_err(|e| format!("gagal serialize header safetensors: {}", e))?;
    let mut f = std::fs::File::create(path)
        .map_err(|e| format!("gagal membuat safetensors '{}': {}", path, e))?;
    f.write_all(&(hdr_bytes.len() as u64).to_le_bytes())
        .map_err(|e| format!("gagal menulis panjang header '{}': {}", path, e))?;
    f.write_all(&hdr_bytes)
        .map_err(|e| format!("gagal menulis header '{}': {}", path, e))?;
    for data in tensors.values() {
        f.write_all(data)
            .map_err(|e| format!("gagal menulis tensor data '{}': {}", path, e))?;
    }
    Ok(())
}

pub fn tok_encode(text: &str, vocab: &BTreeMap<String, i64>, merges: &[String]) -> Vec<i64> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut ranks: HashMap<(&str, &str), usize> = HashMap::with_capacity(merges.len());
    for (idx, m) in merges.iter().enumerate() {
        if let Some((a, b)) = m.split_once(' ') {
            ranks.entry((a, b)).or_insert(idx);
        }
    }
    let mut tokens: Vec<String> = text.chars().map(|c| c.to_string()).collect();
    while tokens.len() >= 2 {
        let mut best_rank = usize::MAX;
        let mut best_pair: Option<(String, String)> = None;
        for i in 0..tokens.len() - 1 {
            if let Some(&r) = ranks.get(&(tokens[i].as_str(), tokens[i + 1].as_str())) {
                if r < best_rank {
                    best_rank = r;
                    best_pair = Some((tokens[i].clone(), tokens[i + 1].clone()));
                }
            }
        }
        let Some((pa, pb)) = best_pair else {
            break;
        };
        let mut next = Vec::with_capacity(tokens.len());
        let mut i = 0;
        while i < tokens.len() {
            if i + 1 < tokens.len() && tokens[i] == pa && tokens[i + 1] == pb {
                let mut merged = String::with_capacity(pa.len() + pb.len());
                merged.push_str(&pa);
                merged.push_str(&pb);
                next.push(merged);
                i += 2;
            } else {
                next.push(tokens[i].clone());
                i += 1;
            }
        }
        tokens = next;
    }
    tokens
        .iter()
        .map(|t| *vocab.get(t).unwrap_or(&-1))
        .collect()
}

pub fn tok_decode(ids: &[i64], vocab: &BTreeMap<String, i64>) -> String {
    let mut inv: HashMap<i64, &str> = HashMap::with_capacity(vocab.len());
    for (k, &v) in vocab {
        inv.insert(v, k.as_str());
    }
    let mut out = String::new();
    for id in ids {
        if let Some(tok) = inv.get(id) {
            out.push_str(tok);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_safetensors_and_bpe_roundtrip() {
        let hw = hardware_info();
        assert!(!hw["os"].is_empty());
        assert!(hw["cpu_cores"].parse::<usize>().unwrap() >= 1);

        let p = std::env::temp_dir().join(format!("mora_st_{}.safetensors", std::process::id()));
        let mut dtypes = BTreeMap::new();
        dtypes.insert("w".to_string(), "U8".to_string());
        let mut shapes = BTreeMap::new();
        shapes.insert("w".to_string(), vec![4]);
        let mut tensors = BTreeMap::new();
        tensors.insert("w".to_string(), vec![10, 20, 30, 40]);

        safetensors_save(p.to_str().unwrap(), &dtypes, &shapes, &tensors).unwrap();
        let hdr = safetensors_read_header(p.to_str().unwrap()).unwrap();
        assert!(hdr.contains("\"w\""));
        let loaded = safetensors_load_bytes(p.to_str().unwrap(), "w").unwrap();
        assert_eq!(loaded, vec![10, 20, 30, 40]);
        let _ = std::fs::remove_file(&p);

        let mut vocab = BTreeMap::new();
        for (i, tok) in ["h", "e", "l", "o", "he", "hel", "lo", "hello"].iter().enumerate() {
            vocab.insert((*tok).to_string(), i as i64);
        }
        let merges = vec![
            "h e".to_string(),
            "he l".to_string(),
            "l o".to_string(),
            "hel lo".to_string(),
        ];
        let ids = tok_encode("hello", &vocab, &merges);
        assert_eq!(ids, vec![7]);
        assert_eq!(tok_decode(&ids, &vocab), "hello");
    }
}
