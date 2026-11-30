#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
"""Reproducible benchmark and live comparison harness: Mora vs Python vs Rust."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

REPO_ROOT = Path(__file__).resolve().parents[2]
COMPARE_DIR = Path(__file__).resolve().parent
MORA_BIN = REPO_ROOT / "target" / "release" / "mora"
MORA_AGENT = COMPARE_DIR / "mora" / "agent.mr"
MORA_SHAPE_BUG = COMPARE_DIR / "mora" / "shape_bug.mr"
PY_AGENT = COMPARE_DIR / "python" / "agent.py"
PY_SHAPE_BUG = COMPARE_DIR / "python" / "shape_bug.py"
RUST_MANIFEST = COMPARE_DIR / "rust" / "Cargo.toml"
RUST_MAIN = COMPARE_DIR / "rust" / "src" / "main.rs"
RUST_TARGET_DIR = Path("/tmp/mora_compare_rust_target")
RUST_BIN = RUST_TARGET_DIR / "release" / "compare_agent"
GO_DIR = COMPARE_DIR / "go"
GO_MAIN = GO_DIR / "main.go"
GO_SHAPE_BUG = GO_DIR / "shape_bug.go"
GO_BIN = Path("/tmp/mora_compare_build/go_agent")
GO_SHAPE_BIN = Path("/tmp/mora_compare_build/go_shape_bug")
GO_CACHE_DIR = Path("/tmp/mora_compare_go_cache")
GO_PATH_DIR = Path("/tmp/mora_compare_go_path")
TS_AGENT = COMPARE_DIR / "ts" / "agent.ts"
TS_SHAPE_BUG = COMPARE_DIR / "ts" / "shape_bug.ts"
BUN_EXE = shutil.which("bun") or "/home/curzy/.bun/bin/bun"
BUN_COMPILED_BIN = Path("/tmp/mora_compare_build/bun_agent")
MORA_BUNDLE_BIN = Path("/tmp/mora_compare_build/mora_agent_bundle")
RSS_PROBE_C = Path("/tmp/mora_compare_build/rss_probe.c")
RSS_PROBE_BIN = Path("/tmp/mora_compare_build/rss_probe")
EXAMPLES_ENV = REPO_ROOT / "examples" / ".env"

RSS_PROBE_SRC = r"""
#define _POSIX_C_SOURCE 200809L
#define _DEFAULT_SOURCE
#include <fcntl.h>
#include <spawn.h>
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>

extern char **environ;

int main(int argc, char **argv) {
    if (argc < 4) return 2;
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    posix_spawn_file_actions_addopen(&fa, 1, argv[1], O_WRONLY | O_CREAT | O_TRUNC, 0600);
    posix_spawn_file_actions_addopen(&fa, 2, argv[2], O_WRONLY | O_CREAT | O_TRUNC, 0600);

    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    pid_t pid = 0;
    int rc = posix_spawnp(&pid, argv[3], &fa, NULL, &argv[3], environ);
    posix_spawn_file_actions_destroy(&fa);
    if (rc != 0) return 3;

    int status = 0;
    struct rusage ru;
    if (wait4(pid, &status, 0, &ru) < 0) return 4;
    clock_gettime(CLOCK_MONOTONIC, &t1);
    double ms = (t1.tv_sec - t0.tv_sec) * 1000.0 + (t1.tv_nsec - t0.tv_nsec) / 1e6;
    int code = WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
    printf("%d %.3f %ld\n", code, ms, ru.ru_maxrss);
    return 0;
}
"""


def ensure_rss_probe() -> bool:
    if RSS_PROBE_BIN.is_file():
        return True
    RSS_PROBE_BIN.parent.mkdir(parents=True, exist_ok=True)
    RSS_PROBE_C.write_text(RSS_PROBE_SRC, encoding="utf-8")
    res = subprocess.run(
        ["cc", "-O2", str(RSS_PROBE_C), "-o", str(RSS_PROBE_BIN)],
        capture_output=True,
        text=True,
    )
    return res.returncode == 0 and RSS_PROBE_BIN.is_file()


def run_measured(
    cmd: list[str],
    env: dict[str, str] | None = None,
    cwd: Path | None = None,
) -> dict:
    spawn_env = env if env is not None else dict(os.environ)
    with tempfile.TemporaryDirectory(prefix="mora_bench_") as td:
        out_path = os.path.join(td, "stdout")
        err_path = os.path.join(td, "stderr")
        if RSS_PROBE_BIN.is_file():
            res = subprocess.run(
                [str(RSS_PROBE_BIN), out_path, err_path, *cmd],
                env=spawn_env,
                cwd=str(cwd) if cwd else None,
                capture_output=True,
                text=True,
            )
            if res.returncode == 0:
                parts = res.stdout.strip().split()
                code = int(parts[0])
                wall_ms = float(parts[1])
                rss_kib = int(parts[2])
                stdout = Path(out_path).read_text(encoding="utf-8", errors="replace") if os.path.exists(out_path) else ""
                stderr = Path(err_path).read_text(encoding="utf-8", errors="replace") if os.path.exists(err_path) else ""
                return {
                    "exit_code": code,
                    "wall_ms": wall_ms,
                    "peak_rss_kib": rss_kib,
                    "stdout": stdout,
                    "stderr": stderr,
                }
        actions = [
            (os.POSIX_SPAWN_OPEN, 1, out_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600),
            (os.POSIX_SPAWN_OPEN, 2, err_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600),
        ]
        if cwd is not None and Path.cwd() != cwd:
            os.chdir(cwd)
        t0 = time.perf_counter()
        pid = os.posix_spawnp(cmd[0], cmd, spawn_env, file_actions=actions)
        _, status, ru = os.wait4(pid, 0)
        wall_ms = (time.perf_counter() - t0) * 1000.0
        stdout = Path(out_path).read_text(encoding="utf-8", errors="replace") if os.path.exists(out_path) else ""
        stderr = Path(err_path).read_text(encoding="utf-8", errors="replace") if os.path.exists(err_path) else ""
    return {
        "exit_code": os.waitstatus_to_exitcode(status),
        "wall_ms": wall_ms,
        "peak_rss_kib": ru.ru_maxrss,
        "stdout": stdout,
        "stderr": stderr,
    }


def count_loc(path: Path, lang: str) -> tuple[int, int]:
    lines = path.read_text(encoding="utf-8").splitlines()
    code = 0
    in_block = False
    for raw in lines:
        s = raw.strip()
        if not s:
            continue
        if lang in ("mora", "rust", "go", "ts"):
            if in_block:
                if "*/" in s:
                    in_block = False
                continue
            if s.startswith("/*"):
                if "*/" not in s:
                    in_block = True
                continue
            if s.startswith("//"):
                continue
        elif lang == "python":
            if s.startswith("#"):
                continue
        code += 1
    return len(lines), code


def parse_dotenv(path: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    if not path.is_file():
        return out
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        if line.startswith("export "):
            line = line[7:].lstrip()
        key, val = line.split("=", 1)
        key = key.strip()
        val = val.strip()
        if len(val) >= 2 and val[0] == val[-1] and val[0] in ("'", '"'):
            val = val[1:-1]
        elif " #" in val:
            val = val.split(" #", 1)[0].strip()
        if key and val:
            out[key] = val
    return out


def embed_text_16d(text: str) -> list[float]:
    low = text.lower()
    vec = [0.0] * 16
    topics = [
        ("rate limit", 0),
        ("429", 0),
        ("requests", 0),
        ("refund", 1),
        ("14 days", 1),
        ("buying", 1),
        ("backup", 2),
        ("utc", 2),
        ("mora", 3),
        ("dimension", 3),
        ("matrix", 3),
    ]
    for kw, slot in topics:
        if kw in low:
            vec[slot] += 1.0
    if sum(vec) == 0.0:
        vec[15] = 0.1
    return vec


def start_mock_server(delay_ms: int) -> tuple[ThreadingHTTPServer, str]:
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format: str, *args: object) -> None:
            return

        def do_POST(self) -> None:
            length = int(self.headers.get("Content-Length", "0"))
            raw = self.rfile.read(length).decode("utf-8")
            payload = json.loads(raw)

            if self.path.endswith("/embeddings"):
                inputs = payload.get("input", [])
                if isinstance(inputs, str):
                    inputs = [inputs]
                data = [
                    {"object": "embedding", "index": idx, "embedding": embed_text_16d(txt)}
                    for idx, txt in enumerate(inputs)
                ]
                resp_obj = {"object": "list", "data": data, "model": payload.get("model", "mock")}
            elif self.path.endswith("/chat/completions"):
                if delay_ms > 0:
                    time.sleep(delay_ms / 1000.0)
                content_msg = payload["messages"][-1]["content"]
                low = content_msg.lower()
                if "429" in low or "rate limit" in low:
                    ans = {
                        "category": "rate-limit",
                        "urgent": True,
                        "reply": "Limit is 600 requests per minute with exponential backoff.",
                    }
                elif "refund" in low:
                    ans = {
                        "category": "billing",
                        "urgent": False,
                        "reply": "Eligible for refund within 14 days via the billing portal.",
                    }
                else:
                    ans = {
                        "category": "compiler",
                        "urgent": False,
                        "reply": "Mora catches matmul shape mismatches at compile time with E0301.",
                    }
                resp_obj = {
                    "id": "mock-chat",
                    "object": "chat.completion",
                    "choices": [
                        {
                            "index": 0,
                            "message": {"role": "assistant", "content": json.dumps(ans)},
                            "finish_reason": "stop",
                        }
                    ],
                }
            else:
                self.send_response(404)
                self.end_headers()
                return

            body = json.dumps(resp_obj).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, f"http://127.0.0.1:{port}/v1"


def prepare_artifacts() -> dict:
    if not MORA_BIN.is_file():
        raise RuntimeError(f"Release Mora binary not found at {MORA_BIN}; run `cargo build --release --offline`")
    if not ensure_rss_probe():
        raise RuntimeError("Failed to compile tiny C posix_spawnp RSS probe (`cc`)")

    MORA_BUNDLE_BIN.parent.mkdir(parents=True, exist_ok=True)
    mora_check = run_measured([str(MORA_BIN), "check", str(MORA_AGENT)], cwd=REPO_ROOT)
    if mora_check["exit_code"] != 0:
        raise RuntimeError(f"mora check failed: {mora_check['stderr']}")

    mora_build = run_measured(
        [str(MORA_BIN), "build", str(MORA_AGENT), "-o", str(MORA_BUNDLE_BIN)],
        cwd=REPO_ROOT,
    )
    if mora_build["exit_code"] != 0:
        raise RuntimeError(f"mora build failed: {mora_build['stderr']}")

    py_check = run_measured(
        [sys.executable, "-m", "py_compile", str(PY_AGENT), str(PY_SHAPE_BUG)],
        cwd=REPO_ROOT,
    )
    if py_check["exit_code"] != 0:
        raise RuntimeError(f"py_compile failed: {py_check['stderr']}")

    rust_build = run_measured(
        [
            "cargo",
            "build",
            "--release",
            "--offline",
            "--manifest-path",
            str(RUST_MANIFEST),
            "--target-dir",
            str(RUST_TARGET_DIR),
        ],
        cwd=REPO_ROOT,
    )
    if rust_build["exit_code"] != 0:
        raise RuntimeError(f"rust build failed: {rust_build['stderr']}")

    GO_CACHE_DIR.mkdir(parents=True, exist_ok=True)
    GO_PATH_DIR.mkdir(parents=True, exist_ok=True)
    go_env = os.environ.copy()
    go_env["GOCACHE"] = str(GO_CACHE_DIR)
    go_env["GOPATH"] = str(GO_PATH_DIR)
    go_build = run_measured(
        ["go", "build", "-C", str(GO_DIR), "-ldflags=-s -w", "-o", str(GO_BIN), "."],
        env=go_env,
        cwd=REPO_ROOT,
    )
    if go_build["exit_code"] != 0:
        raise RuntimeError(f"go build failed: {go_build['stderr']}")

    ts_check_script = (
        "import fs from 'node:fs'; "
        "import { stripTypeScriptTypes } from 'node:module'; "
        "stripTypeScriptTypes(fs.readFileSync(process.argv[1], 'utf8'));"
    )
    ts_check = run_measured(
        ["node", "--no-warnings", "--input-type=module", "-e", ts_check_script, str(TS_AGENT)],
        cwd=REPO_ROOT,
    )
    if ts_check["exit_code"] != 0:
        raise RuntimeError(f"ts check failed: {ts_check['stderr']}")

    if not Path(BUN_EXE).is_file():
        raise RuntimeError(f"Bun binary not found at {BUN_EXE}")
    bun_build = run_measured(
        [BUN_EXE, "build", "--compile", str(TS_AGENT), "--outfile", str(BUN_COMPILED_BIN)],
        cwd=REPO_ROOT,
    )
    if bun_build["exit_code"] != 0:
        raise RuntimeError(f"bun build --compile failed: {bun_build['stderr']}")

    mora_bug = run_measured([str(MORA_BIN), "check", str(MORA_SHAPE_BUG)], cwd=REPO_ROOT)
    py_bug_compile = run_measured(
        [sys.executable, "-m", "py_compile", str(PY_SHAPE_BUG)], cwd=REPO_ROOT
    )
    py_bug_run = run_measured([sys.executable, str(PY_SHAPE_BUG)], cwd=REPO_ROOT)
    go_bug_build = run_measured(
        ["go", "build", "-o", str(GO_SHAPE_BIN), str(GO_SHAPE_BUG)],
        env=go_env,
        cwd=REPO_ROOT,
    )
    go_bug_run = run_measured([str(GO_SHAPE_BIN)], cwd=REPO_ROOT)
    ts_bug_check = run_measured(
        ["node", "--no-warnings", "--input-type=module", "-e", ts_check_script, str(TS_SHAPE_BUG)],
        cwd=REPO_ROOT,
    )
    ts_bug_run = run_measured(["node", "--no-warnings", str(TS_SHAPE_BUG)], cwd=REPO_ROOT)
    bun_bug_run = run_measured([BUN_EXE, "run", str(TS_SHAPE_BUG)], cwd=REPO_ROOT)

    mora_tot, mora_code = count_loc(MORA_AGENT, "mora")
    py_tot, py_code = count_loc(PY_AGENT, "python")
    rust_tot, rust_code = count_loc(RUST_MAIN, "rust")
    go_tot, go_code = count_loc(GO_MAIN, "go")
    ts_tot, ts_code = count_loc(TS_AGENT, "ts")

    return {
        "static_metrics": {
            "mora": {
                "total_lines": mora_tot,
                "code_lines": mora_code,
                "external_packages": 0,
                "check_ms": round(mora_check["wall_ms"], 2),
                "bundle_build_ms": round(mora_build["wall_ms"], 2),
                "bundle_bytes": MORA_BUNDLE_BIN.stat().st_size,
                "mora_cli_bytes": MORA_BIN.stat().st_size,
                "shape_bug_caught_at_check": mora_bug["exit_code"] != 0 and "E0301" in mora_bug["stderr"],
            },
            "go": {
                "total_lines": go_tot,
                "code_lines": go_code,
                "external_packages": 0,
                "release_build_ms": round(go_build["wall_ms"], 2),
                "binary_bytes": GO_BIN.stat().st_size,
                "shape_bug_caught_at_compile": go_bug_build["exit_code"] != 0,
                "shape_bug_runtime_exit": go_bug_run["exit_code"],
            },
            "ts": {
                "total_lines": ts_tot,
                "code_lines": ts_code,
                "external_packages": 0,
                "strip_check_ms": round(ts_check["wall_ms"], 2),
                "shape_bug_caught_at_compile": ts_bug_check["exit_code"] != 0,
                "shape_bug_runtime_exit": ts_bug_run["exit_code"],
            },
            "bun": {
                "total_lines": ts_tot,
                "code_lines": ts_code,
                "external_packages": 0,
                "compile_build_ms": round(bun_build["wall_ms"], 2),
                "compiled_bytes": BUN_COMPILED_BIN.stat().st_size,
                "shape_bug_caught_at_compile": False,
                "shape_bug_runtime_exit": bun_bug_run["exit_code"],
            },
            "python": {
                "total_lines": py_tot,
                "code_lines": py_code,
                "external_packages": 3,
                "py_compile_ms": round(py_check["wall_ms"], 2),
                "shape_bug_caught_at_compile": py_bug_compile["exit_code"] != 0,
                "shape_bug_runtime_exit": py_bug_run["exit_code"],
            },
            "rust": {
                "total_lines": rust_tot,
                "code_lines": rust_code,
                "direct_crates": 4,
                "release_build_ms": round(rust_build["wall_ms"], 2),
                "binary_bytes": RUST_BIN.stat().st_size,
                "shape_bug_caught_at_compile": False,
            },
        }
    }


def verify_agent_output(name: str, res: dict) -> None:
    if res["exit_code"] != 0:
        raise RuntimeError(f"{name} exited {res['exit_code']}: {res['stderr']}\n{res['stdout']}")
    for tag in ("[0]", "[1]", "[2]"):
        if tag not in res["stdout"]:
            raise RuntimeError(f"{name} missing {tag} in stdout:\n{res['stdout']}")
    if "error:" in res["stdout"].lower():
        raise RuntimeError(f"{name} reported task error:\n{res['stdout']}")


def summarize(samples: list[dict]) -> dict:
    walls = [s["wall_ms"] for s in samples]
    rss = [s["peak_rss_kib"] for s in samples]
    return {
        "runs": len(samples),
        "wall_ms_avg": round(statistics.mean(walls), 2),
        "wall_ms_min": round(min(walls), 2),
        "wall_ms_max": round(max(walls), 2),
        "peak_rss_kib_max": max(rss),
        "peak_rss_kib_avg": round(statistics.mean(rss), 1),
    }


def run_offline(runs: int, delay_ms: int) -> dict:
    report = prepare_artifacts()
    server, base_url = start_mock_server(delay_ms)
    try:
        env = os.environ.copy()
        env["MORA_LLM_API_KEY"] = "mock-key"
        env["MORA_LLM_BASE_URL"] = base_url
        env["MORA_LLM_MODEL"] = "mock-chat"
        env["MORA_EMBED_MODEL"] = "mock-embed"
        env["MORA_LLM_MAX_RETRIES"] = "1"

        targets = [
            ("mora_run", [str(MORA_BIN), "run", str(MORA_AGENT)]),
            ("mora_bundle", [str(MORA_BUNDLE_BIN)]),
            ("go_release", [str(GO_BIN)]),
            ("rust_release", [str(RUST_BIN)]),
            ("bun_compile", [str(BUN_COMPILED_BIN)]),
            ("bun_ts", [BUN_EXE, "run", str(TS_AGENT)]),
            ("node_ts", ["node", "--no-warnings", str(TS_AGENT)]),
            ("python", [sys.executable, str(PY_AGENT)]),
        ]

        # Warmup once per target so filesystem cache is uniform
        for name, cmd in targets:
            res = run_measured(cmd, env=env, cwd=REPO_ROOT)
            verify_agent_output(name, res)

        bench = {}
        for name, cmd in targets:
            samples = []
            for _ in range(runs):
                res = run_measured(cmd, env=env, cwd=REPO_ROOT)
                verify_agent_output(name, res)
                samples.append(res)
            bench[name] = summarize(samples)

        report["offline_benchmark"] = {
            "runs": runs,
            "mock_llm_delay_ms": delay_ms,
            "targets": bench,
        }
        return report
    finally:
        server.shutdown()
        server.server_close()


def run_live() -> dict:
    report = prepare_artifacts()
    env = os.environ.copy()
    dotenv_vals = parse_dotenv(EXAMPLES_ENV)
    for k, v in dotenv_vals.items():
        env.setdefault(k, v)

    if not env.get("MORA_LLM_API_KEY"):
        raise RuntimeError(f"MORA_LLM_API_KEY is missing in env and {EXAMPLES_ENV}")

    targets = [
        ("mora_run", [str(MORA_BIN), "run", str(MORA_AGENT)]),
        ("go_release", [str(GO_BIN)]),
        ("rust_release", [str(RUST_BIN)]),
        ("bun_ts", [BUN_EXE, "run", str(TS_AGENT)]),
        ("node_ts", ["node", "--no-warnings", str(TS_AGENT)]),
        ("python", [sys.executable, str(PY_AGENT)]),
    ]
    live_results = {}
    for name, cmd in targets:
        res = run_measured(cmd, env=env, cwd=REPO_ROOT)
        verify_agent_output(name, res)
        live_results[name] = {
            "wall_ms": round(res["wall_ms"], 2),
            "peak_rss_kib": res["peak_rss_kib"],
            "lines": [ln for ln in res["stdout"].splitlines() if ln.strip()],
        }

    report["live_benchmark"] = {
        "base_url": env.get("MORA_LLM_BASE_URL", ""),
        "model": env.get("MORA_LLM_MODEL", ""),
        "embed_model": env.get("MORA_EMBED_MODEL", ""),
        "targets": live_results,
    }
    return report


def print_human(report: dict) -> None:
    st = report["static_metrics"]
    print("=== Static & Compile-Time Safety ===")
    print(
        f"Mora:   {st['mora']['code_lines']} code lines ({st['mora']['total_lines']} total), "
        f"0 external pkgs, bundle={st['mora']['bundle_bytes']} B, "
        f"shape_bug caught at `mora check`: {st['mora']['shape_bug_caught_at_check']}"
    )
    print(
        f"Go:     {st['go']['code_lines']} code lines ({st['go']['total_lines']} total), "
        f"0 external pkgs, binary={st['go']['binary_bytes']} B, "
        f"shape_bug caught at build: {st['go']['shape_bug_caught_at_compile']} "
        f"(runtime exit {st['go']['shape_bug_runtime_exit']})"
    )
    print(
        f"TS:     {st['ts']['code_lines']} code lines ({st['ts']['total_lines']} total), "
        f"0 npm pkgs (Node strip), "
        f"shape_bug caught at check: {st['ts']['shape_bug_caught_at_compile']} "
        f"(runtime exit {st['ts']['shape_bug_runtime_exit']})"
    )
    print(
        f"Bun:    {st['bun']['code_lines']} code lines ({st['bun']['total_lines']} total), "
        f"0 npm pkgs, compiled={st['bun']['compiled_bytes']} B, "
        f"shape_bug caught at compile: {st['bun']['shape_bug_caught_at_compile']} "
        f"(runtime exit {st['bun']['shape_bug_runtime_exit']})"
    )
    print(
        f"Python: {st['python']['code_lines']} code lines ({st['python']['total_lines']} total), "
        f"{st['python']['external_packages']} PyPI pkgs, "
        f"py_compile caught shape_bug: {st['python']['shape_bug_caught_at_compile']} "
        f"(runtime exit {st['python']['shape_bug_runtime_exit']})"
    )
    print(
        f"Rust:   {st['rust']['code_lines']} code lines ({st['rust']['total_lines']} total), "
        f"{st['rust']['direct_crates']} Cargo crates, binary={st['rust']['binary_bytes']} B"
    )

    if "offline_benchmark" in report:
        ob = report["offline_benchmark"]
        print(
            f"\n=== Offline Mock Benchmark ({ob['runs']} runs, delay={ob['mock_llm_delay_ms']} ms/req, 3 concurrent LLM + embeddings) ==="
        )
        for name, m in ob["targets"].items():
            print(
                f"{name:14s} | avg {m['wall_ms_avg']:7.2f} ms "
                f"(min {m['wall_ms_min']:6.2f} / max {m['wall_ms_max']:6.2f}) "
                f"| peak RSS {m['peak_rss_kib_max']:6d} KiB"
            )

    if "live_benchmark" in report:
        lb = report["live_benchmark"]
        print(
            f"\n=== Live Run ({lb['base_url']} | chat={lb['model']} | embed={lb['embed_model']}) ==="
        )
        for name, m in lb["targets"].items():
            print(
                f"{name:14s} | {m['wall_ms']:7.2f} ms | peak RSS {m['peak_rss_kib']:6d} KiB"
            )
            for ln in m["lines"]:
                print(f"    {ln}")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Mora vs Go vs Rust vs TypeScript vs Python AI Agent Benchmark"
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--offline", action="store_true", help="Run against local mock OpenAI-compatible server (default)")
    mode.add_argument("--live", action="store_true", help="Run live against examples/.env endpoint")
    parser.add_argument("--runs", type=int, default=5, help="Measured runs per target in offline mode")
    parser.add_argument("--delay-ms", type=int, default=0, help="Artificial mock chat latency per request (ms)")
    parser.add_argument("--json", action="store_true", help="Emit JSON instead of human summary")
    args = parser.parse_args()

    report = run_live() if args.live else run_offline(args.runs, args.delay_ms)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print_human(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
