// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::diagnostic::RuntimeError;
use crate::tensor::Tensor;
use crate::value::Value;

pub const HYBRID_IPC_MAGIC: u32 = 0x4D52_4831; // "MRH1"
pub const HYBRID_CMD_SHUTDOWN: u32 = 0xFFFF_FFFF;
const MAX_IPC_RANK: usize = 8;
const MAX_IPC_TENSOR_ELEMS: usize = 1 << 26; // 64M f32 (~256 MiB)

static HYBRID_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HybridValKind {
    I64,
    F32,
    Bool,
    Tensor,
}

impl HybridValKind {
    pub fn to_tag(self) -> u8 {
        match self {
            HybridValKind::I64 => 0,
            HybridValKind::F32 => 1,
            HybridValKind::Bool => 2,
            HybridValKind::Tensor => 3,
        }
    }

    pub fn from_tag(tag: u8) -> Result<Self, String> {
        match tag {
            0 => Ok(HybridValKind::I64),
            1 => Ok(HybridValKind::F32),
            2 => Ok(HybridValKind::Bool),
            3 => Ok(HybridValKind::Tensor),
            other => Err(format!("tag nilai hybrid IPC tidak dikenal: {}", other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridExportDesc {
    pub id: u32,
    pub name: String,
    pub params: Vec<HybridValKind>,
    pub ret: HybridValKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridNativeArtifact {
    pub worker_bytes: Vec<u8>,
    pub exports: Vec<HybridExportDesc>,
}

struct HybridProcess {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

pub struct HybridWorkerClient {
    artifact: HybridNativeArtifact,
    exports_by_name: HashMap<String, HybridExportDesc>,
    enabled: bool,
    trace: bool,
    worker_path: Option<PathBuf>,
    process: Option<HybridProcess>,
}

fn io_err(ctx: &str, err: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::new("runtime", format!("kesalahan IPC native hybrid ({}): {}", ctx, err))
}

impl HybridWorkerClient {
    pub fn new(artifact: HybridNativeArtifact) -> Self {
        let mut exports_by_name = HashMap::with_capacity(artifact.exports.len());
        for desc in &artifact.exports {
            exports_by_name.insert(desc.name.clone(), desc.clone());
        }
        let enabled = std::env::var("MORA_HYBRID").ok().as_deref() != Some("0");
        let trace = std::env::var("MORA_HYBRID_TRACE").ok().as_deref() == Some("1");
        Self {
            artifact,
            exports_by_name,
            enabled,
            trace,
            worker_path: None,
            process: None,
        }
    }

    pub fn can_offload(&self, fn_name: &str, args: &[Value]) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(desc) = self.exports_by_name.get(fn_name) else {
            return false;
        };
        if args.len() != desc.params.len() {
            return false;
        }
        args.iter()
            .zip(desc.params.iter())
            .all(|(val, kind)| match (val, kind) {
                (Value::Int(_), HybridValKind::I64) | (Value::Bool(_), HybridValKind::Bool) => true,
                (Value::Float(_, grad), HybridValKind::F32) => grad.is_none(),
                (Value::Tensor(t), HybridValKind::Tensor) => {
                    t.grad.is_none() && t.shape.len() <= MAX_IPC_RANK
                }
                _ => false,
            })
    }

    fn materialize_worker(&mut self) -> Result<PathBuf, RuntimeError> {
        let expected_sha = crate::kdf::sha256_raw(&self.artifact.worker_bytes);
        if let Some(ref existing) = self.worker_path {
            if let Ok(bytes) = fs::read(existing) {
                if bytes.len() == self.artifact.worker_bytes.len()
                    && crate::kdf::sha256_raw(&bytes) == expected_sha
                {
                    return Ok(existing.clone());
                }
            }
        }

        let ext = if cfg!(windows) { ".exe" } else { "" };
        let pid = std::process::id();
        let mut private_dir = None;
        for _ in 0..16 {
            let seq = HYBRID_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = std::env::temp_dir().join(format!("mora-hybrid-dir-{}-{}", pid, seq));
            if fs::create_dir(&candidate).is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700));
                }
                private_dir = Some(candidate);
                break;
            }
        }
        let dir = private_dir.ok_or_else(|| {
            RuntimeError::new("runtime", "gagal membuat direktori privat worker hybrid")
        })?;
        let target = dir.join(format!("worker{}", ext));
        {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o700);
            }
            let mut f = opts
                .open(&target)
                .map_err(|e| io_err("buat worker sementara", e))?;
            f.write_all(&self.artifact.worker_bytes)
                .map_err(|e| io_err("tulis worker sementara", e))?;
            f.flush().map_err(|e| io_err("flush worker sementara", e))?;
        }
        let written = fs::read(&target).map_err(|e| io_err("verifikasi worker hybrid", e))?;
        if written.len() != self.artifact.worker_bytes.len()
            || crate::kdf::sha256_raw(&written) != expected_sha
        {
            return Err(RuntimeError::new(
                "runtime",
                "verifikasi SHA-256 worker hybrid gagal",
            ));
        }

        self.worker_path = Some(target.clone());
        Ok(target)
    }

    fn ensure_started(&mut self) -> Result<&mut HybridProcess, RuntimeError> {
        if self.process.is_none() {
            let path = self.materialize_worker()?;
            let mut child = Command::new(&path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .map_err(|e| io_err("spawn worker native hybrid", e))?;
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| io_err("ambil stdin worker", "piped stdin hilang"))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| io_err("ambil stdout worker", "piped stdout hilang"))?;
            self.process = Some(HybridProcess {
                child,
                stdin: BufWriter::new(stdin),
                stdout: BufReader::new(stdout),
            });
        }
        self.process
            .as_mut()
            .ok_or_else(|| io_err("akses worker hybrid", "proses belum aktif"))
    }

    pub fn call(&mut self, fn_name: &str, args: &[Value]) -> Result<Value, RuntimeError> {
        let desc = self
            .exports_by_name
            .get(fn_name)
            .cloned()
            .ok_or_else(|| io_err("lookup fungsi", fn_name))?;
        if args.len() != desc.params.len() {
            return Err(io_err(
                "jumlah argumen",
                format!("mengharapkan {}, ditemukan {}", desc.params.len(), args.len()),
            ));
        }

        let res = (|| -> Result<Value, RuntimeError> {
            let proc_handle = self.ensure_started()?;
            proc_handle
                .stdin
                .write_all(&HYBRID_IPC_MAGIC.to_le_bytes())
                .map_err(|e| io_err("kirim magic", e))?;
            proc_handle
                .stdin
                .write_all(&desc.id.to_le_bytes())
                .map_err(|e| io_err("kirim fn_id", e))?;

            for (arg, kind) in args.iter().zip(desc.params.iter()) {
                match (arg, kind) {
                    (Value::Int(v), HybridValKind::I64) => {
                        proc_handle
                            .stdin
                            .write_all(&v.to_le_bytes())
                            .map_err(|e| io_err("kirim i64", e))?;
                    }
                    (Value::Float(v, _), HybridValKind::F32) => {
                        proc_handle
                            .stdin
                            .write_all(&v.to_le_bytes())
                            .map_err(|e| io_err("kirim f32", e))?;
                    }
                    (Value::Bool(b), HybridValKind::Bool) => {
                        proc_handle
                            .stdin
                            .write_all(&[if *b { 1u8 } else { 0u8 }])
                            .map_err(|e| io_err("kirim bool", e))?;
                    }
                    (Value::Tensor(t), HybridValKind::Tensor) => {
                        let rank = u32::try_from(t.shape.len())
                            .map_err(|_| io_err("rank tensor", "melebihi u32"))?;
                        proc_handle
                            .stdin
                            .write_all(&rank.to_le_bytes())
                            .map_err(|e| io_err("kirim rank", e))?;
                        for &d in &t.shape {
                            proc_handle
                                .stdin
                                .write_all(&(d as u64).to_le_bytes())
                                .map_err(|e| io_err("kirim dim", e))?;
                        }
                        let mut buf = vec![0u8; t.data.len() * 4];
                        for (dst, &val) in buf.as_chunks_mut::<4>().0.iter_mut().zip(t.data.iter()) {
                            *dst = val.to_le_bytes();
                        }
                        proc_handle
                            .stdin
                            .write_all(&buf)
                            .map_err(|e| io_err("kirim tensor data", e))?;
                    }
                    _ => return Err(io_err("tipe argumen", fn_name)),
                }
            }
            proc_handle
                .stdin
                .flush()
                .map_err(|e| io_err("flush request", e))?;

            let mut status_buf = [0u8; 1];
            proc_handle
                .stdout
                .read_exact(&mut status_buf)
                .map_err(|e| io_err("baca status", e))?;
            if status_buf[0] != 0 {
                return Err(io_err(
                    "eksekusi kernel",
                    format!("worker mengembalikan status gagal {}", status_buf[0]),
                ));
            }

            match desc.ret {
                HybridValKind::I64 => {
                    let mut b = [0u8; 8];
                    proc_handle
                        .stdout
                        .read_exact(&mut b)
                        .map_err(|e| io_err("baca hasil i64", e))?;
                    Ok(Value::Int(i64::from_le_bytes(b)))
                }
                HybridValKind::F32 => {
                    let mut b = [0u8; 4];
                    proc_handle
                        .stdout
                        .read_exact(&mut b)
                        .map_err(|e| io_err("baca hasil f32", e))?;
                    Ok(Value::float(f32::from_le_bytes(b)))
                }
                HybridValKind::Bool => {
                    let mut b = [0u8; 1];
                    proc_handle
                        .stdout
                        .read_exact(&mut b)
                        .map_err(|e| io_err("baca hasil bool", e))?;
                    Ok(Value::Bool(b[0] != 0))
                }
                HybridValKind::Tensor => {
                    let mut rb = [0u8; 4];
                    proc_handle
                        .stdout
                        .read_exact(&mut rb)
                        .map_err(|e| io_err("baca rank hasil", e))?;
                    let rank = u32::from_le_bytes(rb) as usize;
                    if rank > MAX_IPC_RANK {
                        return Err(io_err("rank hasil", rank));
                    }
                    let mut shape = Vec::with_capacity(rank);
                    let mut total = 1usize;
                    for _ in 0..rank {
                        let mut db = [0u8; 8];
                        proc_handle
                            .stdout
                            .read_exact(&mut db)
                            .map_err(|e| io_err("baca dim hasil", e))?;
                        let d_u64 = u64::from_le_bytes(db);
                        let d = usize::try_from(d_u64)
                            .map_err(|_| io_err("ukuran dim hasil", d_u64))?;
                        total = total
                            .checked_mul(d)
                            .ok_or_else(|| io_err("overflow elemen hasil", d))?;
                        shape.push(d);
                    }
                    if total > MAX_IPC_TENSOR_ELEMS {
                        return Err(io_err("batas elemen tensor hasil", total));
                    }
                    let mut raw = vec![0u8; total * 4];
                    proc_handle
                        .stdout
                        .read_exact(&mut raw)
                        .map_err(|e| io_err("baca data tensor hasil", e))?;
                    let mut data = Vec::with_capacity(total);
                    for &ch in raw.as_chunks::<4>().0 {
                        data.push(f32::from_le_bytes(ch));
                    }
                    let tensor = Tensor::from_vec(shape, data)?;
                    Ok(Value::Tensor(Rc::new(tensor)))
                }
            }
        })();

        if res.is_err() {
            if let Some(mut old) = self.process.take() {
                drop(old.stdin);
                let _ = old.child.kill();
                let _ = old.child.wait();
            }
            return res;
        }

        if self.trace {
            eprintln!("[mora-hybrid] offload {} -> native", fn_name);
        }
        res
    }
}

impl Drop for HybridWorkerClient {
    fn drop(&mut self) {
        if let Some(mut proc_handle) = self.process.take() {
            let _ = proc_handle.stdin.write_all(&HYBRID_IPC_MAGIC.to_le_bytes());
            let _ = proc_handle.stdin.write_all(&HYBRID_CMD_SHUTDOWN.to_le_bytes());
            let _ = proc_handle.stdin.flush();
            drop(proc_handle.stdin);
            let _ = proc_handle.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_val_kind_tag_roundtrip_and_autograd_bypass() {
        for kind in [
            HybridValKind::I64,
            HybridValKind::F32,
            HybridValKind::Bool,
            HybridValKind::Tensor,
        ] {
            assert_eq!(HybridValKind::from_tag(kind.to_tag()), Ok(kind));
        }
        assert!(HybridValKind::from_tag(99).is_err());

        let artifact = HybridNativeArtifact {
            worker_bytes: vec![1, 2, 3, 4],
            exports: vec![HybridExportDesc {
                id: 0,
                name: "mlp".to_string(),
                params: vec![HybridValKind::Tensor, HybridValKind::F32],
                ret: HybridValKind::Tensor,
            }],
        };
        let client = HybridWorkerClient::new(artifact);

        let plain_t = Rc::new(Tensor::from_vec(vec![2, 2], vec![1.0; 4]).unwrap());
        let mut grad_t = Tensor::from_vec(vec![2, 2], vec![1.0; 4]).unwrap();
        grad_t.grad = Some(crate::autograd::GradRef {
            tape_gen: 1,
            node_id: 0,
        });
        let tracked_t = Rc::new(grad_t);

        if std::env::var("MORA_HYBRID").ok().as_deref() != Some("0") {
            assert!(client.can_offload("mlp", &[Value::Tensor(plain_t), Value::float(1.0)]));
            assert!(!client.can_offload("mlp", &[Value::Tensor(tracked_t), Value::float(1.0)]));
            assert!(!client.can_offload("unknown", &[Value::float(1.0)]));
        }
    }
}
