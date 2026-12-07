#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
"""Benchmark Suite #3: AI Second Brain + MCP Server (5 Languages / 8 Targets)."""

import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile

REPO_ROOT = Path(__file__).resolve().parents[3]
MCP_COMPARE_DIR = Path(__file__).resolve().parent
MORA_BIN = REPO_ROOT / "target" / "release" / "mora"

MORA_MCP = MCP_COMPARE_DIR / "mora" / "second_brain.mr"
RUST_MANIFEST = MCP_COMPARE_DIR / "rust" / "Cargo.toml"
RUST_MAIN = MCP_COMPARE_DIR / "rust" / "src" / "main.rs"
RUST_TARGET_DIR = Path("/tmp/mora_compare_mcp_rust_target")
RUST_BIN = RUST_TARGET_DIR / "release" / "compare_mcp_brain"
GO_DIR = MCP_COMPARE_DIR / "go"
GO_MAIN = GO_DIR / "main.go"
GO_BIN = Path("/tmp/mora_compare_mcp_build/go_mcp")
GO_CACHE = Path("/tmp/mora_compare_mcp_go_cache")
TS_BUN = MCP_COMPARE_DIR / "ts" / "second_brain_bun.ts"
TS_NODE = MCP_COMPARE_DIR / "ts" / "second_brain_node.ts"
BUN_EXE = shutil.which("bun") or "/home/curzy/.bun/bin/bun"
BUN_COMPILED_BIN = Path("/tmp/mora_compare_mcp_build/bun_mcp")
MORA_BUNDLE_BIN = Path("/tmp/mora_compare_mcp_build/mora_mcp_bundle")
MORA_NATIVE_BIN = Path("/tmp/mora_compare_mcp_build/mora_mcp_native")
PY_MCP = MCP_COMPARE_DIR / "python" / "second_brain.py"

RSS_PROBE_C = Path("/tmp/mora_compare_mcp_build/rss_probe_mcp.c")
RSS_PROBE_BIN = Path("/tmp/mora_compare_mcp_build/rss_probe_mcp")
SVG_PATH = MCP_COMPARE_DIR / "mcp_benchmark.svg"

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
    if (argc < 5) return 2;
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    posix_spawn_file_actions_addopen(&fa, 0, argv[1], O_RDONLY, 0);
    posix_spawn_file_actions_addopen(&fa, 1, argv[2], O_WRONLY | O_CREAT | O_TRUNC, 0600);
    posix_spawn_file_actions_addopen(&fa, 2, argv[3], O_WRONLY | O_CREAT | O_TRUNC, 0600);

    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    pid_t pid = 0;
    int rc = posix_spawnp(&pid, argv[4], &fa, NULL, &argv[4], environ);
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

# 20 distinct engineering notes crafted so every one of the 10 queries has a unique top-1 match.
SAMPLE_NOTES = [
    ("n01", "Mora Compiler Pipeline", "Mora compiler parses .mr modules and runs static shape checks in Rust.", "mora,rust,compiler"),
    ("n02", "Embedded SQLite Vector Blob", "SQLite WAL stores records alongside raw f32 BLOB vector embeddings in one db.", "sqlite,database,db,vector"),
    ("n03", "MCP Stdio Transport Guide", "MCP stdio server speaks newline JSON-RPC messages and also supports HTTP health checks.", "mcp,server,stdio,http"),
    ("n04", "Parallel Agent Fan-Out", "Spawn and join orchestrate concurrent LLM agent tasks with retryable RAG schemas.", "agent,llm,rag"),
    ("n05", "AVX2 SIMD Matmul Kernel", "Tensor matrix multiplication lowers to C99 SIMD loops with O(1) arena resets.", "tensor,simd,matmul"),
    ("n06", "Single Binary Linux Deploy", "Deploy a compact standalone binary on headless Linux hosts with zero runtime deps.", "deploy,linux,binary"),
    ("n07", "Personal AI Second Brain Memory", "Search structured notes quickly from your persistent developer memory vault.", "note,brain,memory,search"),
    ("n08", "Rust Cargo Offline Build", "Mora compiler Rust workspace links bundled dependencies safely.", "mora,rust,compiler,deploy"),
    ("n09", "Hybrid Cosine Top-K Query", "Compute cosine similarity over vector embeddings in SQLite database rows.", "sqlite,vector,search,db"),
    ("n10", "Streamable HTTP MCP Gateway", "Deploy IDE tools over MCP HTTP server alongside CLI hooks.", "mcp,http,server,deploy"),
    ("n11", "Structured RAG Triage Agent", "LLM schema extraction pairs RAG context with cooperative agent concurrency.", "llm,rag,agent,search"),
    ("n12", "Arena-Planned Tensor Layer", "Dense linear and RoPE kernels fuse SIMD matmul inside loop arenas.", "tensor,simd,matmul,mora"),
    ("n13", "Debian Binary Packaging", "Linux package scripts bundle a portable binary for instant CLI deploy.", "deploy,linux,binary,mora"),
    ("n14", "Zettelkasten Note Vault", "Organize evergreen developer notes inside a local brain memory store.", "note,brain,memory,sqlite"),
    ("n15", "Deterministic Embedding Math", "Map vector tensor dimensions from SQLite db text columns cleanly.", "vector,tensor,sqlite,db"),
    ("n16", "Keep-Alive HTTP Pool", "Reuse HTTP sockets between local MCP and LLM requests.", "http,mcp,llm"),
    ("n17", "SSE Token Streaming Loop", "Stream real-time LLM deltas to stdout or per-token callbacks inside an agent.", "llm,agent,stdio"),
    ("n18", "GGUF Quantized Weights", "Load F16 and Q8_0 tensor checkpoints without Python dependencies in native C99.", "tensor,binary,linux"),
    ("n19", "Schema Validation Retries", "Ensure reliable structured JSON outputs for every MCP tool call.", "mcp,agent,llm"),
    ("n20", "Static Shape Safety E0301", "Mora catches broken matrix dimensions at check time before execution.", "mora,compiler,tensor"),
]

# 10 queries with deterministic unique top-1 winners verified across all 5 implementations.
SAMPLE_QUERIES = [
    ("sqlite database db vector", "Embedded SQLite Vector Blob"),
    ("mcp server stdio http", "MCP Stdio Transport Guide"),
    ("tensor simd matmul", "AVX2 SIMD Matmul Kernel"),
    ("note brain memory search", "Personal AI Second Brain Memory"),
    ("deploy linux binary", "Single Binary Linux Deploy"),
    ("mora rust compiler", "Mora Compiler Pipeline"),
    ("agent llm rag", "Parallel Agent Fan-Out"),
    ("sqlite vector search db", "Hybrid Cosine Top-K Query"),
    ("note brain memory sqlite", "Zettelkasten Note Vault"),
    ("mora compiler tensor", "Static Shape Safety E0301"),
]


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


def ensure_artifacts() -> dict:
    Path("/tmp/mora_compare_mcp_build").mkdir(parents=True, exist_ok=True)
    GO_CACHE.mkdir(parents=True, exist_ok=True)

    if not RSS_PROBE_BIN.is_file():
        RSS_PROBE_C.write_text(RSS_PROBE_SRC, encoding="utf-8")
        res = subprocess.run(["cc", "-O2", str(RSS_PROBE_C), "-o", str(RSS_PROBE_BIN)], capture_output=True, text=True)
        if res.returncode != 0:
            raise RuntimeError(f"cc rss_probe_mcp failed: {res.stderr}")

    if not MORA_BIN.is_file():
        raise RuntimeError(f"Missing release mora binary at {MORA_BIN}; run `cargo build --release --offline` first")

    # 1. Mora bundle
    res = subprocess.run([str(MORA_BIN), "build", str(MORA_MCP), "-o", str(MORA_BUNDLE_BIN)], capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(f"mora build failed: {res.stderr}")

    # 1b. Mora native
    res = subprocess.run([str(MORA_BIN), "build", str(MORA_MCP), "-o", str(MORA_NATIVE_BIN), "--native"], capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(f"mora build --native failed: {res.stderr}")

    # 2. Rust release binary (offline using crates in ~/.cargo)
    env_rust = dict(os.environ)
    env_rust["CARGO_TARGET_DIR"] = str(RUST_TARGET_DIR)
    res = subprocess.run(
        ["cargo", "build", "--release", "--offline", "--manifest-path", str(RUST_MANIFEST)],
        env=env_rust,
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        raise RuntimeError(f"rust build failed: {res.stderr}")

    # 3. Go CGo binary (-lsqlite3)
    env_go = dict(os.environ)
    env_go["GOCACHE"] = str(GO_CACHE)
    res = subprocess.run(
        ["go", "build", "-ldflags=-s -w", "-o", str(GO_BIN), "."],
        cwd=str(GO_DIR),
        env=env_go,
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        raise RuntimeError(f"go build failed: {res.stderr}")

    # 4. Bun compiled binary
    res = subprocess.run(
        [BUN_EXE, "build", "--compile", str(TS_BUN), "--outfile", str(BUN_COMPILED_BIN)],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        raise RuntimeError(f"bun build --compile failed: {res.stderr}")

    mora_tot, mora_code = count_loc(MORA_MCP, "mora")
    rust_tot, rust_code = count_loc(RUST_MAIN, "rust")
    go_tot, go_code = count_loc(GO_MAIN, "go")
    bun_tot, bun_code = count_loc(TS_BUN, "ts")
    node_tot, node_code = count_loc(TS_NODE, "ts")
    py_tot, py_code = count_loc(PY_MCP, "python")

    return {
        "mora": {"code_lines": mora_code, "total_lines": mora_tot, "external_pkgs": 0, "binary_bytes": MORA_BUNDLE_BIN.stat().st_size, "mora_native_bytes": MORA_NATIVE_BIN.stat().st_size},
        "rust": {"code_lines": rust_code, "total_lines": rust_tot, "external_pkgs": 3, "binary_bytes": RUST_BIN.stat().st_size},
        "go": {"code_lines": go_code, "total_lines": go_tot, "external_pkgs": 0, "binary_bytes": GO_BIN.stat().st_size},
        "bun": {"code_lines": bun_code, "total_lines": bun_tot, "external_pkgs": 0, "binary_bytes": BUN_COMPILED_BIN.stat().st_size},
        "node": {"code_lines": node_code, "total_lines": node_tot, "external_pkgs": 0, "binary_bytes": None},
        "python": {"code_lines": py_code, "total_lines": py_tot, "external_pkgs": 0, "binary_bytes": None},
    }


def make_cold_start_payload() -> str:
    msgs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "clientInfo": {"name": "bench", "version": "1.0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]
    return "\n".join(json.dumps(m) for m in msgs) + "\n"


def make_session_payload() -> str:
    msgs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "clientInfo": {"name": "bench", "version": "1.0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]
    req_id = 3
    for nid, title, body, tags in SAMPLE_NOTES:
        msgs.append({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "tools/call",
            "params": {"name": "save_note", "arguments": {"id": nid, "title": title, "body": body, "tags": tags}},
        })
        req_id += 1
    for query, _expected in SAMPLE_QUERIES:
        msgs.append({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "tools/call",
            "params": {"name": "search_notes", "arguments": {"query": query, "k": 3}},
        })
        req_id += 1
    return "\n".join(json.dumps(m) for m in msgs) + "\n"


def run_once(cmd: list[str], payload: str, expect_session: bool) -> dict:
    with tempfile.TemporaryDirectory(prefix="mora_mcp_run_") as td:
        in_path = os.path.join(td, "stdin.ndjson")
        out_path = os.path.join(td, "stdout.ndjson")
        err_path = os.path.join(td, "stderr.log")
        db_path = os.path.join(td, "brain.db")
        Path(in_path).write_text(payload, encoding="utf-8")

        env = dict(os.environ)
        env["MORA_BRAIN_DB"] = db_path
        res = subprocess.run(
            [str(RSS_PROBE_BIN), in_path, out_path, err_path, *cmd],
            env=env,
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
        )
        if res.returncode != 0:
            raise RuntimeError(f"rss_probe_mcp failed for {cmd}: {res.stderr}")
        code_s, ms_s, rss_s = res.stdout.strip().split()
        code = int(code_s)
        wall_ms = float(ms_s)
        rss_kib = int(rss_s)
        stdout = Path(out_path).read_text(encoding="utf-8", errors="replace")
        stderr = Path(err_path).read_text(encoding="utf-8", errors="replace")
        if code != 0:
            raise RuntimeError(f"target {cmd} exited {code}: stderr={stderr}\nstdout={stdout}")

        lines = [ln for ln in stdout.splitlines() if ln.strip()]
        expected_lines = 32 if expect_session else 2
        if len(lines) != expected_lines:
            raise RuntimeError(f"target {cmd} returned {len(lines)} JSON-RPC responses (expected {expected_lines}): {stdout}")

        parsed = [json.loads(ln) for ln in lines]
        assert parsed[0]["result"]["serverInfo"]["name"] == "mora-second-brain"
        tools = parsed[1]["result"]["tools"]
        assert len(tools) == 2 and tools[0]["name"] == "save_note" and tools[1]["name"] == "search_notes"

        if expect_session:
            last_save = parsed[21]["result"]["structuredContent"]
            assert last_save["total_notes"] == 20, f"expected 20 notes, got {last_save}"
            for q_idx, (_q, expected_title) in enumerate(SAMPLE_QUERIES):
                sc = parsed[22 + q_idx]["result"]["structuredContent"]
                assert len(sc["hits"]) == 3, f"expected 3 hits for q#{q_idx}, got {sc}"
                assert sc["top_title"] == expected_title, (
                    f"target {cmd} mismatch q#{q_idx} '{_q}': got '{sc['top_title']}', expected '{expected_title}'"
                )
        return {"wall_ms": wall_ms, "peak_rss_kib": rss_kib}


def summarize(samples: list[dict]) -> dict:
    ws = [s["wall_ms"] for s in samples]
    rs = [s["peak_rss_kib"] for s in samples]
    return {
        "wall_ms_avg": round(statistics.mean(ws), 2),
        "wall_ms_min": round(min(ws), 2),
        "wall_ms_max": round(max(ws), 2),
        "peak_rss_kib_avg": round(statistics.mean(rs)),
        "peak_rss_kib_max": max(rs),
    }


def write_svg(report: dict) -> None:
    st = report["static_metrics"]
    cold = report["scenario_a_cold_start"]
    sess = report["scenario_b_full_session"]

    order = [
        ("mora_bundle", "Mora bundle", "#E5481F", "#F2643D", st["mora"]["binary_bytes"]),
        ("mora_run", "Mora run", "#F2643D", "#F2643D", st["mora"]["binary_bytes"]),
        ("rust_release", "Rust (rusqlite)", "#E2B97F", "#E2B97F", st["rust"]["binary_bytes"]),
        ("go_release", "Go (libsqlite3)", "#38BDF8", "#38BDF8", st["go"]["binary_bytes"]),
        ("bun_compile", "Bun compile", "#EC4899", "#F472B6", st["bun"]["binary_bytes"]),
        ("bun_ts", "Bun TS", "#F472B6", "#F472B6", None),
        ("node_ts", "Node TS", "#A78BFA", "#A78BFA", None),
        ("python", "Python", "#64748B", "#A1A7B0", None),
    ]

    max_cold_ms = max(cold[k]["wall_ms_avg"] for k, *_ in order)
    max_sess_ms = max(sess[k]["wall_ms_avg"] for k, *_ in order)
    max_rss_kib = max(sess[k]["peak_rss_kib_max"] for k, *_ in order)

    ratio_cold_bun = cold["bun_compile"]["wall_ms_avg"] / cold["mora_bundle"]["wall_ms_avg"]
    ratio_cold_py = cold["python"]["wall_ms_avg"] / cold["mora_bundle"]["wall_ms_avg"]
    mora_bundle_mb = st["mora"]["binary_bytes"] / 1_000_000.0
    mora_sess_ms = sess["mora_bundle"]["wall_ms_avg"]
    mora_rss_mib = cold["mora_bundle"]["peak_rss_kib_max"] / 1024.0
    mora_loc = st["mora"]["code_lines"]

    parts = [
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1200 1000" width="1200" height="1000" fill="none">',
        '  <title>Mora vs Rust vs Go vs Bun vs Node vs Python AI Second Brain MCP Benchmark</title>',
        '  <rect width="1200" height="1000" rx="8" fill="#0E1012"/>',
        '  <rect x="0.5" y="0.5" width="1199" height="999" rx="7.5" stroke="#2A2F37" stroke-width="1"/>',
        '  <g transform="translate(40 30) scale(0.625)">',
        '    <path d="M 5.00 55.00 L 5.00 19.30 A 10.30 10.30 0 0 1 24.71 15.11 L 30.25 27.55 L 25.60 38.00 L 16.94 18.57 A 1.80 1.80 0 0 0 13.50 19.30 L 13.50 55.00 Z" fill="#F2F0EC"/>',
        '    <path d="M 59.00 55.00 L 59.00 19.30 A 10.30 10.30 0 0 0 39.29 15.11 L 27.35 41.93 L 32.00 52.38 L 47.06 18.57 A 1.80 1.80 0 0 1 50.50 19.30 L 50.50 55.00 Z" fill="#E5481F"/>',
        '  </g>',
        '  <text x="96" y="47" fill="#F2F0EC" font-family="\'Space Grotesk\', \'Inter\', \'DejaVu Sans\', sans-serif" font-size="22" font-weight="700" letter-spacing="-0.5">Suite 3: AI Second Brain + MCP Server</text>',
        '  <text x="96" y="72" fill="#A1A7B0" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="13.5">5 Languages / 8 Targets  ·  SQLite WAL + f32 Vector BLOBs + Cosine Top-K + JSON-RPC 2.0 stdio</text>',
        '  <line x1="40" y1="98" x2="1160" y2="98" stroke="#2A2F37" stroke-width="1"/>',
        '  <g transform="translate(40 116)">',
        f'    <rect width="265" height="80" rx="6" fill="#16191D" stroke="#2A2F37" stroke-width="1"/>',
        f'    <text x="18" y="34" fill="#F2643D" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="24" font-weight="700">{cold["mora_bundle"]["wall_ms_avg"]:.2f} ms</text>',
        '    <text x="18" y="54" fill="#F2F0EC" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="12.5" font-weight="600">IDE MCP Cold Start</text>',
        f'    <text x="18" y="70" fill="#A1A7B0" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11">{ratio_cold_bun:.1f}x faster vs Bun · {ratio_cold_py:.1f}x vs Python</text>',
        '  </g>',
        '  <g transform="translate(325 116)">',
        '    <rect width="265" height="80" rx="6" fill="#16191D" stroke="#2A2F37" stroke-width="1"/>',
        f'    <text x="18" y="34" fill="#F2F0EC" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="24" font-weight="700">{mora_sess_ms:.2f} ms</text>',
        '    <text x="18" y="54" fill="#F2F0EC" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="12.5" font-weight="600">33-Message Vector Session</text>',
        '    <text x="18" y="70" fill="#A1A7B0" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11">20 SQLite saves + 10 Top-K searches</text>',
        '  </g>',
        '  <g transform="translate(610 116)">',
        '    <rect width="265" height="80" rx="6" fill="#16191D" stroke="#2A2F37" stroke-width="1"/>',
        f'    <text x="18" y="34" fill="#F2F0EC" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="24" font-weight="700">{mora_rss_mib:.1f} MiB</text>',
        '    <text x="18" y="54" fill="#F2F0EC" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="12.5" font-weight="600">Cold Start Peak RSS</text>',
        f'    <text x="18" y="70" fill="#A1A7B0" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11">Bundle {mora_bundle_mb:.2f} MB (SQLite included)</text>',
        '  </g>',
        '  <g transform="translate(895 116)">',
        '    <rect width="265" height="80" rx="6" fill="#16191D" stroke="#2A2F37" stroke-width="1"/>',
        f'    <text x="18" y="34" fill="#F2F0EC" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="24" font-weight="700">{mora_loc} LOC</text>',
        '    <text x="18" y="54" fill="#F2F0EC" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="12.5" font-weight="600">Built-In MCP + SQLite + Vector</text>',
        '    <text x="18" y="70" fill="#A1A7B0" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11">0 external deps · Auto InputSchema</text>',
        '  </g>',
    ]

    # Panel 1: Scenario A Cold Start Latency (y=220..560)
    parts.append('  <rect x="40" y="220" width="545" height="350" rx="6" fill="#16191D" stroke="#2A2F37" stroke-width="1"/>')
    parts.append('  <text x="64" y="252" fill="#F2F0EC" font-family="\'Space Grotesk\', \'Inter\', \'DejaVu Sans\', sans-serif" font-size="15.5" font-weight="700">Scenario A: IDE MCP Cold-Start (initialize + tools/list)</text>')
    parts.append('  <text x="64" y="271" fill="#A1A7B0" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="11.5">Average ms across 5 runs (lower is better)</text>')

    bar_x = 185
    bar_max_w = 270
    for idx, (key, label, fill, txt_fill, _bs) in enumerate(order):
        y = 296 + idx * 32
        ms = cold[key]["wall_ms_avg"]
        w = max(8, int(round((ms / max_cold_ms) * bar_max_w)))
        parts.append(f'  <text x="64" y="{y + 14}" fill="#F2F0EC" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="12" font-weight="500">{label}</text>')
        parts.append(f'  <rect x="{bar_x}" y="{y + 2}" width="{w}" height="16" rx="3" fill="{fill}"/>')
        parts.append(f'  <text x="{bar_x + w + 10}" y="{y + 14}" fill="{txt_fill}" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11.5" font-weight="600">{ms:.2f} ms</text>')

    # Panel 2: Scenario B Full Session Latency (y=220..560 right)
    parts.append('  <rect x="615" y="220" width="545" height="350" rx="6" fill="#16191D" stroke="#2A2F37" stroke-width="1"/>')
    parts.append('  <text x="639" y="252" fill="#F2F0EC" font-family="\'Space Grotesk\', \'Inter\', \'DejaVu Sans\', sans-serif" font-size="15.5" font-weight="700">Scenario B: Full Session (20 Saves + 10 Cosine Top-K)</text>')
    parts.append('  <text x="639" y="271" fill="#A1A7B0" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="11.5">33 JSON-RPC messages · Average ms across 5 runs</text>')

    bar2_x = 760
    for idx, (key, label, fill, txt_fill, _bs) in enumerate(order):
        y = 296 + idx * 32
        ms = sess[key]["wall_ms_avg"]
        w = max(8, int(round((ms / max_sess_ms) * bar_max_w)))
        parts.append(f'  <text x="639" y="{y + 14}" fill="#F2F0EC" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="12" font-weight="500">{label}</text>')
        parts.append(f'  <rect x="{bar2_x}" y="{y + 2}" width="{w}" height="16" rx="3" fill="{fill}"/>')
        parts.append(f'  <text x="{bar2_x + w + 10}" y="{y + 14}" fill="{txt_fill}" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11.5" font-weight="600">{ms:.2f} ms</text>')

    # Panel 3: Peak Memory (RSS) + Static Footprint Table (y=594..950)
    parts.append('  <rect x="40" y="594" width="1120" height="360" rx="6" fill="#16191D" stroke="#2A2F37" stroke-width="1"/>')
    parts.append('  <text x="64" y="626" fill="#F2F0EC" font-family="\'Space Grotesk\', \'Inter\', \'DejaVu Sans\', sans-serif" font-size="15.5" font-weight="700">Peak Memory Footprint (ru_maxrss) &amp; Code/Binary Size</text>')
    parts.append('  <text x="64" y="645" fill="#A1A7B0" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="11.5">Measured cleanly in child process via posix_spawnp + wait4 (full 33-message SQLite + vector session)</text>')

    bar3_x = 200
    bar3_w = 500
    for idx, (key, label, fill, txt_fill, bin_bytes) in enumerate(order):
        y = 672 + idx * 33
        rss_kib = sess[key]["peak_rss_kib_max"]
        rss_mib = rss_kib / 1024.0
        w = max(8, int(round((rss_kib / max_rss_kib) * bar3_w)))
        loc_map = {
            "mora_bundle": st["mora"]["code_lines"],
            "mora_run": st["mora"]["code_lines"],
            "rust_release": st["rust"]["code_lines"],
            "go_release": st["go"]["code_lines"],
            "bun_compile": st["bun"]["code_lines"],
            "bun_ts": st["bun"]["code_lines"],
            "node_ts": st["node"]["code_lines"],
            "python": st["python"]["code_lines"],
        }
        bin_txt = f"{bin_bytes / 1_000_000.0:.2f} MB ELF" if bin_bytes else "Interpreter"
        parts.append(f'  <text x="64" y="{y + 14}" fill="#F2F0EC" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="12" font-weight="500">{label}</text>')
        parts.append(f'  <rect x="{bar3_x}" y="{y + 2}" width="{w}" height="16" rx="3" fill="{fill}"/>')
        parts.append(f'  <text x="{bar3_x + w + 10}" y="{y + 14}" fill="{txt_fill}" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11.5" font-weight="600">{rss_kib:,} KiB ({rss_mib:.1f} MiB)</text>')
        parts.append(f'  <text x="930" y="{y + 14}" fill="#A1A7B0" font-family="\'JetBrains Mono\', \'DejaVu Sans Mono\', monospace" font-size="11.5">{loc_map[key]} LOC  ·  {bin_txt}</text>')

    parts.append('  <text x="40" y="982" fill="#A1A7B0" font-family="\'Inter\', \'DejaVu Sans\', sans-serif" font-size="11">Reproduce: python3 examples/compare/mcp/bench_mcp.py --runs 5  ·  All targets verified 2/2 tools, 20/20 SQLite writes, 10/10 exact Top-K hits</text>')
    parts.append('</svg>')
    SVG_PATH.write_text("\n".join(parts) + "\n", encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description="Suite 3: AI Second Brain MCP Server Benchmark")
    parser.add_argument("--runs", type=int, default=5, help="Measured runs per scenario")
    parser.add_argument("--json", action="store_true", help="Emit JSON report")
    parser.add_argument("--write-svg", action="store_true", help="Generate mcp_benchmark.svg")
    args = parser.parse_args()

    static_metrics = ensure_artifacts()
    targets = [
        ("mora_native", [str(MORA_NATIVE_BIN)]),
        ("mora_bundle", [str(MORA_BUNDLE_BIN)]),
        ("mora_run", [str(MORA_BIN), "run", str(MORA_MCP)]),
        ("rust_release", [str(RUST_BIN)]),
        ("go_release", [str(GO_BIN)]),
        ("bun_compile", [str(BUN_COMPILED_BIN)]),
        ("bun_ts", [BUN_EXE, "run", str(TS_BUN)]),
        ("node_ts", ["node", "--no-warnings", str(TS_NODE)]),
        ("python", [sys.executable, str(PY_MCP)]),
    ]

    cold_payload = make_cold_start_payload()
    sess_payload = make_session_payload()

    # Warmup once per target
    for _name, cmd in targets:
        run_once(cmd, cold_payload, expect_session=False)
        run_once(cmd, sess_payload, expect_session=True)

    cold_results = {}
    sess_results = {}
    for name, cmd in targets:
        cold_samples = [run_once(cmd, cold_payload, expect_session=False) for _ in range(args.runs)]
        sess_samples = [run_once(cmd, sess_payload, expect_session=True) for _ in range(args.runs)]
        cold_results[name] = summarize(cold_samples)
        sess_results[name] = summarize(sess_samples)

    report = {
        "runs": args.runs,
        "static_metrics": static_metrics,
        "scenario_a_cold_start": cold_results,
        "scenario_b_full_session": sess_results,
    }
    if args.write_svg:
        write_svg(report)

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print("=== Static Metrics ===")
        for k, v in static_metrics.items():
            print(f"{k:8s}: {v['code_lines']} code LOC ({v['total_lines']} total), deps={v['external_pkgs']}, binary={v['binary_bytes']} B")
        print(f"\n=== Scenario A: IDE MCP Cold-Start ({args.runs} runs) ===")
        for name, m in cold_results.items():
            print(f"{name:13s} | avg {m['wall_ms_avg']:6.2f} ms (min {m['wall_ms_min']:6.2f} / max {m['wall_ms_max']:6.2f}) | peak RSS {m['peak_rss_kib_max']:6d} KiB")
        print(f"\n=== Scenario B: Full 33-msg SQLite + Vector Session ({args.runs} runs) ===")
        for name, m in sess_results.items():
            print(f"{name:13s} | avg {m['wall_ms_avg']:6.2f} ms (min {m['wall_ms_min']:6.2f} / max {m['wall_ms_max']:6.2f}) | peak RSS {m['peak_rss_kib_max']:6d} KiB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
