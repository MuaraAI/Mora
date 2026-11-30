#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
"""Reproducible native/tensor compute benchmark: Mora (--native / --vm) vs C99 vs NumPy vs PyTorch."""

import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile

COMPUTE_DIR = Path(__file__).resolve().parent
COMPARE_DIR = COMPUTE_DIR.parent
REPO_ROOT = COMPARE_DIR.parent.parent

MORA_BIN = REPO_ROOT / "target" / "release" / "mora"
MORA_SRC = COMPUTE_DIR / "mora" / "mlp_compute.mr"
MORA_SHAPE_BUG = COMPUTE_DIR / "mora" / "shape_bug.mr"
C_SRC = COMPUTE_DIR / "c" / "mlp_compute.c"
MOJO_SRC = COMPUTE_DIR / "mojo" / "mlp_compute.mojo"
JULIA_SRC = COMPUTE_DIR / "julia" / "mlp_compute.jl"
NUMPY_SRC = COMPUTE_DIR / "python" / "mlp_numpy.py"
TORCH_SRC = COMPUTE_DIR / "python" / "mlp_torch.py"

BUILD_DIR = Path("/tmp/mora_compare_build")
MORA_NATIVE_BIN = BUILD_DIR / "mora_mlp_native"
C_BIN = BUILD_DIR / "c_mlp"
MOJO_BIN_OUT = BUILD_DIR / "mojo_mlp"
JULIA_EXE = shutil.which("julia") or "/home/curzy/.juliaup/bin/julia"
MOJO_EXE = shutil.which("mojo") or "/home/curzy/.local/share/mojo-venv/bin/mojo"
RSS_PROBE_C = BUILD_DIR / "rss_probe.c"
RSS_PROBE_BIN = BUILD_DIR / "rss_probe"

sys.path.insert(0, str(COMPARE_DIR))
import bench as agent_bench  # noqa: E402


def parse_checksum(res: dict, name: str) -> float:
    if res["exit_code"] != 0:
        raise RuntimeError(f"{name} exited {res['exit_code']}: {res['stderr']}\n{res['stdout']}")
    steps_ok = False
    checksum = None
    for line in res["stdout"].splitlines():
        s = line.strip()
        if s == "steps=80":
            steps_ok = True
        elif s.startswith("checksum="):
            checksum = float(s.split("=", 1)[1])
    if not steps_ok or checksum is None:
        raise RuntimeError(f"{name} unexpected output:\n{res['stdout']}")
    return checksum


def prepare() -> dict:
    if not MORA_BIN.is_file():
        raise RuntimeError(f"Release Mora binary not found at {MORA_BIN}")
    if not agent_bench.ensure_rss_probe():
        raise RuntimeError("Failed to compile rss_probe")

    BUILD_DIR.mkdir(parents=True, exist_ok=True)
    mora_check = agent_bench.run_measured([str(MORA_BIN), "check", str(MORA_SRC)], cwd=REPO_ROOT)
    if mora_check["exit_code"] != 0:
        raise RuntimeError(f"mora check failed: {mora_check['stderr']}")

    mora_build = agent_bench.run_measured(
        [str(MORA_BIN), "build", str(MORA_SRC), "-o", str(MORA_NATIVE_BIN), "--native"],
        cwd=REPO_ROOT,
    )
    if mora_build["exit_code"] != 0:
        raise RuntimeError(f"mora build --native failed: {mora_build['stderr']}")

    c_build = agent_bench.run_measured(
        ["gcc", "-O3", "-march=native", str(C_SRC), "-o", str(C_BIN), "-lm"],
        cwd=REPO_ROOT,
    )
    if c_build["exit_code"] != 0:
        raise RuntimeError(f"gcc C99 build failed: {c_build['stderr']}")

    if not Path(MOJO_EXE).is_file():
        raise RuntimeError(f"Mojo compiler not found at {MOJO_EXE}")
    if not Path(JULIA_EXE).is_file():
        raise RuntimeError(f"Julia binary not found at {JULIA_EXE}")

    mojo_build = agent_bench.run_measured(
        [MOJO_EXE, "build", str(MOJO_SRC), "-o", str(MOJO_BIN_OUT)],
        cwd=REPO_ROOT,
    )
    if mojo_build["exit_code"] != 0:
        raise RuntimeError(f"mojo build failed: {mojo_build['stderr']}")

    mora_bug = agent_bench.run_measured([str(MORA_BIN), "check", str(MORA_SHAPE_BUG)], cwd=REPO_ROOT)

    mora_tot, mora_code = agent_bench.count_loc(MORA_SRC, "mora")
    c_tot, c_code = agent_bench.count_loc(C_SRC, "rust")
    mojo_tot, mojo_code = agent_bench.count_loc(MOJO_SRC, "python")
    julia_tot, julia_code = agent_bench.count_loc(JULIA_SRC, "python")
    np_tot, np_code = agent_bench.count_loc(NUMPY_SRC, "python")
    pt_tot, pt_code = agent_bench.count_loc(TORCH_SRC, "python")

    return {
        "static_metrics": {
            "workload": "2-layer MLP (64x512 -> 512x512 silu -> 512x256 relu, 80 steps, ~4.03 GFLOPs)",
            "mora": {
                "total_lines": mora_tot,
                "code_lines": mora_code,
                "check_ms": round(mora_check["wall_ms"], 2),
                "native_build_ms": round(mora_build["wall_ms"], 2),
                "native_bytes": MORA_NATIVE_BIN.stat().st_size,
                "shape_bug_caught_at_check": mora_bug["exit_code"] != 0 and "E0301" in mora_bug["stderr"],
            },
            "mojo": {
                "total_lines": mojo_tot,
                "code_lines": mojo_code,
                "mojo_build_ms": round(mojo_build["wall_ms"], 2),
                "binary_bytes": MOJO_BIN_OUT.stat().st_size,
            },
            "c99": {
                "total_lines": c_tot,
                "code_lines": c_code,
                "gcc_build_ms": round(c_build["wall_ms"], 2),
                "binary_bytes": C_BIN.stat().st_size,
            },
            "julia": {
                "total_lines": julia_tot,
                "code_lines": julia_code,
            },
            "numpy": {
                "total_lines": np_tot,
                "code_lines": np_code,
            },
            "pytorch_cpu": {
                "total_lines": pt_tot,
                "code_lines": pt_code,
            },
        }
    }


def run_benchmark(runs: int) -> dict:
    report = prepare()
    base_env = os.environ.copy()
    env_1t = base_env.copy()
    env_1t["MORA_NUM_THREADS"] = "1"

    targets = [
        ("mora_native", [str(MORA_NATIVE_BIN)], base_env, runs),
        ("mora_native_1t", [str(MORA_NATIVE_BIN)], env_1t, runs),
        ("mojo_native", [str(MOJO_BIN_OUT)], base_env, runs),
        ("c99_o3", [str(C_BIN)], base_env, runs),
        ("numpy", [sys.executable, str(NUMPY_SRC)], base_env, runs),
        ("julia", [JULIA_EXE, "--startup-file=no", str(JULIA_SRC)], base_env, min(runs, 3)),
        ("pytorch_cpu", [sys.executable, str(TORCH_SRC)], base_env, runs),
        ("mora_vm", [str(MORA_BIN), "run", str(MORA_SRC), "--vm"], base_env, min(runs, 3)),
    ]

    ref_checksum = None
    bench = {}
    for name, cmd, env, target_runs in targets:
        warm = agent_bench.run_measured(cmd, env=env, cwd=REPO_ROOT)
        chk = parse_checksum(warm, name)
        if ref_checksum is None:
            ref_checksum = chk
        elif abs(chk - ref_checksum) >= 1e-2:
            raise RuntimeError(
                f"checksum parity mismatch on {name}: got {chk}, ref {ref_checksum}"
            )

        effective_runs = target_runs
        if name == "mora_vm" and warm["wall_ms"] > 2000.0:
            effective_runs = 1
        elif name == "julia" and warm["wall_ms"] > 5000.0:
            effective_runs = 1

        samples = []
        for _ in range(effective_runs):
            res = agent_bench.run_measured(cmd, env=env, cwd=REPO_ROOT)
            chk_i = parse_checksum(res, name)
            if abs(chk_i - ref_checksum) >= 1e-2:
                raise RuntimeError(f"checksum parity mismatch on {name}: {chk_i} vs {ref_checksum}")
            samples.append(res)

        summary = agent_bench.summarize(samples)
        summary["checksum"] = round(chk, 6)
        bench[name] = summary

    report["compute_benchmark"] = {
        "reference_checksum": round(ref_checksum, 6),
        "targets": bench,
    }
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description="Mora Native C99 Auto-SIMD Compute Benchmark")
    parser.add_argument("--runs", type=int, default=5, help="Measured runs per target")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args()

    report = run_benchmark(args.runs)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
