#!/usr/bin/env python3
"""Suite 4 Benchmark: High-Concurrency HTTP + SQLite CRUD Server (Mora vs Go vs Rust vs Bun)."""

from __future__ import annotations

import concurrent.futures
import http.client
import json
import os
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REPO_ROOT = ROOT.parent.parent.parent
BUILD_DIR = ROOT / "bin"


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def read_rss_kib(pid: int) -> int:
    try:
        with open(f"/proc/{pid}/status", "r", encoding="utf-8") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1])
    except OSError:
        pass
    return 0


def run_cmd(cmd: list[str], cwd: Path) -> None:
    res = subprocess.run(cmd, cwd=str(cwd), capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(
            f"Command failed ({res.returncode}): {' '.join(cmd)}\nstdout:\n{res.stdout}\nstderr:\n{res.stderr}"
        )


def build_targets() -> dict[str, Path]:
    BUILD_DIR.mkdir(parents=True, exist_ok=True)
    mora_bin = REPO_ROOT / "target" / "release" / "mora"
    if not mora_bin.exists():
        print("[build] Building release mora CLI...")
        run_cmd(["cargo", "build", "--release", "--bin", "mora"], REPO_ROOT)

    targets: dict[str, Path] = {}

    print("[build] mora_native_lto...")
    mora_out = BUILD_DIR / "server_mora_lto"
    run_cmd(
        [
            str(mora_bin),
            "build",
            "--native",
            "--lto",
            "--no-cache",
            "-o",
            str(mora_out),
            str(ROOT / "mora" / "server.mr"),
        ],
        REPO_ROOT,
    )
    targets["mora_native_lto"] = mora_out

    print("[build] go_release...")
    go_out = BUILD_DIR / "server_go"
    run_cmd(["go", "build", "-ldflags=-s -w", "-o", str(go_out), "."], ROOT / "go")
    targets["go_release"] = go_out

    print("[build] rust_release...")
    rust_dir = ROOT / "rust"
    run_cmd(["cargo", "build", "--release", "--offline"], rust_dir)
    rust_out = rust_dir / "target" / "release" / "compare_http_crud"
    targets["rust_release"] = rust_out

    print("[build] bun_compile...")
    bun_out = BUILD_DIR / "server_bun"
    run_cmd(
        [
            "bun",
            "build",
            "--compile",
            "--minify",
            str(ROOT / "bun" / "server.ts"),
            "--outfile",
            str(bun_out),
        ],
        ROOT / "bun",
    )
    targets["bun_compile"] = bun_out

    return targets


def benchmark_server(name: str, bin_path: Path, workers: int = 16, reqs_per_worker: int = 200) -> dict:
    port = free_port()
    tmp_dir = Path(tempfile.mkdtemp(prefix=f"bench_{name}_"))
    db_path = tmp_dir / "crud.db"
    env = os.environ.copy()
    env["PORT"] = str(port)
    env["DB_PATH"] = str(db_path)

    proc = subprocess.Popen(
        [str(bin_path)],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )
    peak_rss_kib = 0
    stop_monitor = threading.Event()

    def monitor_rss() -> None:
        nonlocal peak_rss_kib
        while not stop_monitor.is_set():
            rss = read_rss_kib(proc.pid)
            if rss > peak_rss_kib:
                peak_rss_kib = rss
            time.sleep(0.01)

    try:
        t_start = time.perf_counter()
        ready = False
        while time.perf_counter() - t_start < 10.0:
            if proc.poll() is not None:
                stderr = proc.stderr.read().decode("utf-8", errors="replace") if proc.stderr else ""
                raise RuntimeError(f"{name} exited prematurely ({proc.returncode}): {stderr}")
            try:
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=1.0)
                conn.request("GET", "/health")
                resp = conn.getresponse()
                _ = resp.read()
                conn.close()
                if resp.status == 200:
                    ready = True
                    break
            except OSError:
                time.sleep(0.002)
        if not ready:
            raise RuntimeError(f"{name} timed out waiting for /health")
        cold_start_ms = (time.perf_counter() - t_start) * 1000.0
        idle_rss_kib = read_rss_kib(proc.pid)
        peak_rss_kib = idle_rss_kib

        mon = threading.Thread(target=monitor_rss, daemon=True)
        mon.start()

        # Warmup 20 requests
        wconn = http.client.HTTPConnection("127.0.0.1", port, timeout=5.0)
        for i in range(20):
            wconn.request("POST", "/items", body=f'{{"name":"warm_{i}","value":{i}}}', headers={"Content-Type": "application/json"})
            r = wconn.getresponse()
            _ = r.read()
        wconn.close()

        def worker_fn(tid: int) -> tuple[list[float], int]:
            lats: list[float] = []
            errs = 0
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5.0)
            for i in range(reqs_per_worker):
                op = i % 4
                t0 = time.perf_counter()
                try:
                    if op == 0:
                        conn.request("GET", "/health")
                        expected = 200
                    elif op == 1:
                        payload = f'{{"name":"item_{tid}_{i}","value":{tid * 1000 + i}}}'
                        conn.request("POST", "/items", body=payload, headers={"Content-Type": "application/json"})
                        expected = 201
                    elif op == 2:
                        conn.request("GET", "/items")
                        expected = 200
                    else:
                        conn.request("GET", "/items/count")
                        expected = 200
                    resp = conn.getresponse()
                    _ = resp.read()
                    if resp.status != expected:
                        errs += 1
                except Exception:
                    errs += 1
                    try:
                        conn.close()
                    except Exception:
                        pass
                    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5.0)
                lats.append((time.perf_counter() - t0) * 1000.0)
            conn.close()
            return lats, errs

        t_load_start = time.perf_counter()
        all_lats: list[float] = []
        total_errors = 0
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            futs = [pool.submit(worker_fn, t) for t in range(workers)]
            for fut in concurrent.futures.as_completed(futs):
                lats, errs = fut.result()
                all_lats.extend(lats)
                total_errors += errs
        load_sec = time.perf_counter() - t_load_start

        stop_monitor.set()
        mon.join(timeout=1.0)

        all_lats.sort()
        total_reqs = workers * reqs_per_worker
        p50_ms = statistics.median(all_lats)
        p99_idx = min(len(all_lats) - 1, int(len(all_lats) * 0.99))
        p99_ms = all_lats[p99_idx]

        return {
            "target": name,
            "binary_bytes": bin_path.stat().st_size,
            "cold_start_ms": round(cold_start_ms, 2),
            "idle_rss_kib": idle_rss_kib,
            "peak_rss_kib": peak_rss_kib,
            "total_requests": total_reqs,
            "workers": workers,
            "errors": total_errors,
            "req_per_sec": round(total_reqs / load_sec, 1),
            "p50_ms": round(p50_ms, 3),
            "p99_ms": round(p99_ms, 3),
        }
    finally:
        stop_monitor.set()
        proc.terminate()
        try:
            proc.wait(timeout=3.0)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        for f in tmp_dir.glob("*"):
            try:
                f.unlink()
            except OSError:
                pass
        try:
            tmp_dir.rmdir()
        except OSError:
            pass


def main() -> int:
    targets = build_targets()
    results = []
    for name, path in targets.items():
        print(f"[bench] Running {name} (16 workers x 200 reqs = 3,200 reqs)...")
        res = benchmark_server(name, path)
        results.append(res)

    out_json = ROOT / "results.json"
    out_json.write_text(json.dumps({"suite": "http_crud", "results": results}, indent=2), encoding="utf-8")

    print("\n| Target | Binary | Cold Start | Idle RSS | Peak RSS | Req/sec | p50 (ms) | p99 (ms) | Errors |")
    print("| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for r in results:
        size_mb = r["binary_bytes"] / (1024 * 1024)
        print(
            f"| {r['target']} | {size_mb:.2f} MiB ({r['binary_bytes']:,} B) | {r['cold_start_ms']:.2f} ms | "
            f"{r['idle_rss_kib']:,} KiB | {r['peak_rss_kib']:,} KiB | {r['req_per_sec']:,.1f} | "
            f"{r['p50_ms']:.3f} | {r['p99_ms']:.3f} | {r['errors']} |"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
