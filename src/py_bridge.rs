// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value as JsonValue};

use crate::diagnostic::RuntimeError;

const PY_WORKER_SCRIPT: &str = r#"
import contextlib
import importlib
import json
import math
import sys

if "" not in sys.path:
    sys.path.insert(0, "")

_NS = {"math": math}

def _to_jsonable(v):
    if v is None or isinstance(v, (bool, int, float, str)):
        return v
    if hasattr(v, "tolist"):
        return _to_jsonable(v.tolist())
    if isinstance(v, (list, tuple)):
        return [_to_jsonable(x) for x in v]
    if isinstance(v, dict):
        return {str(k): _to_jsonable(val) for k, val in v.items()}
    raise TypeError(f"tipe kembalian Python '{type(v).__name__}' tidak dapat dikonversi ke JSON/Mora")

for _raw in sys.stdin:
    _line = _raw.strip()
    if not _line:
        continue
    try:
        _req = json.loads(_line)
        _op = _req.get("op")
        with contextlib.redirect_stdout(sys.stderr):
            if _op == "eval":
                _res = eval(_req["expr"], _NS)
            elif _op == "call":
                _mod = importlib.import_module(_req["module"])
                _fn = _mod
                for _attr in _req["func"].split("."):
                    _fn = getattr(_fn, _attr)
                if _req.get("has_arg"):
                    _res = _fn(_req["arg"])
                else:
                    _res = _fn()
            else:
                raise ValueError(f"operasi bridge tidak dikenal: {_op}")
        _payload = json.dumps({"ok": True, "value": _to_jsonable(_res)}, allow_nan=False)
    except Exception as _exc:
        _payload = json.dumps({"ok": False, "error": f"{type(_exc).__name__}: {_exc}"})
    sys.stdout.write(_payload + "\n")
    sys.stdout.flush()
"#;

pub struct PythonBridge {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl PythonBridge {
    pub fn spawn() -> Result<Self, RuntimeError> {
        let py_bin = std::env::var("MORA_PYTHON_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "python3".to_string());

        let mut child = Command::new(&py_bin)
            .args(["-u", "-c", PY_WORKER_SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                RuntimeError::new(
                    "python",
                    format!("gagal menjalankan worker Python ('{}'): {}", py_bin, e),
                )
                .with_help("pastikan python3 terpasang atau atur MORA_PYTHON_BIN")
            })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            RuntimeError::new("python", "gagal membuka stdin worker Python")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            RuntimeError::new("python", "gagal membuka stdout worker Python")
        })?;

        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        })
    }

    fn send_request(&mut self, req: &JsonValue) -> Result<JsonValue, RuntimeError> {
        let line = serde_json::to_string(req).map_err(|e| {
            RuntimeError::new("python", format!("gagal serialisasi request Python: {}", e))
        })?;

        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| RuntimeError::new("python", "stdin worker Python sudah ditutup"))?;
        writeln!(stdin, "{}", line).map_err(|e| {
            RuntimeError::new("python", format!("gagal mengirim ke worker Python: {}", e))
        })?;
        stdin.flush().map_err(|e| {
            RuntimeError::new("python", format!("gagal flush stdin worker Python: {}", e))
        })?;

        let mut resp_line = String::new();
        let n = self.stdout.read_line(&mut resp_line).map_err(|e| {
            RuntimeError::new("python", format!("gagal membaca respons worker Python: {}", e))
        })?;
        if n == 0 {
            return Err(RuntimeError::new(
                "python",
                "proses worker Python berhenti sebelum mengirim respons",
            ));
        }

        let parsed: JsonValue = serde_json::from_str(resp_line.trim()).map_err(|e| {
            RuntimeError::new(
                "python",
                format!("respons worker Python bukan JSON valid: {} ({})", e, resp_line.trim()),
            )
        })?;

        let ok = parsed.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        if ok {
            Ok(parsed.get("value").cloned().unwrap_or(JsonValue::Null))
        } else {
            let err_msg = parsed
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("error tidak diketahui di worker Python");
            Err(RuntimeError::new(
                "python",
                format!("Python error: {}", err_msg),
            ))
        }
    }

    pub fn eval_json(&mut self, expr: &str) -> Result<JsonValue, RuntimeError> {
        self.send_request(&json!({
            "op": "eval",
            "expr": expr,
        }))
    }

    pub fn call_json(
        &mut self,
        module: &str,
        func: &str,
        arg: Option<&JsonValue>,
    ) -> Result<JsonValue, RuntimeError> {
        let req = match arg {
            Some(v) => json!({
                "op": "call",
                "module": module,
                "func": func,
                "has_arg": true,
                "arg": v,
            }),
            None => json!({
                "op": "call",
                "module": module,
                "func": func,
                "has_arg": false,
            }),
        };
        self.send_request(&req)
    }
}

impl Drop for PythonBridge {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_bridge_eval_and_call_math_and_error() {
        let mut bridge = PythonBridge::spawn().expect("spawn python3");

        let sq = bridge
            .call_json("math", "sqrt", Some(&json!(144.0)))
            .expect("math.sqrt");
        assert!((sq.as_f64().unwrap() - 12.0).abs() < 1e-6);

        let obj = bridge
            .eval_json("{'label': 'mora', 'vec': [[1.0, 2.0], [3.0, 4.0]]}")
            .expect("eval dict");
        assert_eq!(obj["label"], "mora");
        assert_eq!(obj["vec"][1][1], 4.0);

        let err = bridge.eval_json("1 / 0").unwrap_err();
        assert_eq!(err.kind, "python");
        assert!(err.message.contains("ZeroDivisionError"));
    }
}
