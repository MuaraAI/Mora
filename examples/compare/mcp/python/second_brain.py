#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI

import json
import math
import os
import sqlite3
import struct
import sys
import time


def db_path() -> str:
    return os.environ.get("MORA_BRAIN_DB", "").strip() or "./second_brain.db"


def bit(lower: str, word: str) -> float:
    return 1.0 if word in lower else 0.0


def embed_local(text: str) -> list[float]:
    lo = text.lower()
    return [
        bit(lo, "mora") + bit(lo, "rust") + bit(lo, "compiler"),
        bit(lo, "sqlite") + bit(lo, "database") + bit(lo, "db") + bit(lo, "vector"),
        bit(lo, "mcp") + bit(lo, "server") + bit(lo, "stdio") + bit(lo, "http"),
        bit(lo, "agent") + bit(lo, "llm") + bit(lo, "rag"),
        bit(lo, "tensor") + bit(lo, "simd") + bit(lo, "matmul"),
        bit(lo, "deploy") + bit(lo, "linux") + bit(lo, "binary"),
        bit(lo, "note") + bit(lo, "brain") + bit(lo, "memory") + bit(lo, "search"),
        0.05,
    ]


def cosine(a: tuple[float, ...], b: list[float]) -> float:
    dot = sum(x * y for x, y in zip(a, b))
    na = math.sqrt(sum(x * x for x in a))
    nb = math.sqrt(sum(y * y for y in b))
    denom = na * nb
    return 0.0 if denom == 0.0 else dot / denom


def save_note(conn: sqlite3.Connection, inp: dict) -> dict:
    now_ms = int(time.time() * 1000)
    conn.execute(
        "INSERT OR REPLACE INTO notes (id, title, body, tags, created_ms) VALUES (?, ?, ?, ?, ?)",
        (inp["id"], inp["title"], inp["body"], inp["tags"], now_ms),
    )
    vec = embed_local(f"{inp['title']} {inp['body']} {inp['tags']}")
    blob = struct.pack(f"<{len(vec)}f", *vec)
    conn.execute(
        "INSERT OR REPLACE INTO note_vecs (key, dim, vec) VALUES (?, ?, ?)",
        (inp["id"], len(vec), blob),
    )
    conn.commit()
    total = conn.execute("SELECT COUNT(*) FROM note_vecs").fetchone()[0]
    return {"saved_id": inp["id"], "total_notes": total}


def search_notes(conn: sqlite3.Connection, inp: dict) -> dict:
    rows = conn.execute("SELECT key, vec FROM note_vecs ORDER BY rowid ASC").fetchall()
    k = int(inp["k"])
    if not rows or k <= 0:
        return {"hits": [], "top_title": ""}
    q = embed_local(inp["query"])
    scored = []
    for idx, (key, blob) in enumerate(rows):
        vec = struct.unpack(f"<{len(blob) // 4}f", blob)
        scored.append((cosine(vec, q), -idx, key))
    scored.sort(reverse=True)
    hits = []
    for score, _neg_idx, key in scored[:k]:
        row = conn.execute("SELECT id, title, tags FROM notes WHERE id = ?", (key,)).fetchone()
        if row:
            hits.append({"id": row[0], "title": row[1], "tags": row[2], "score": score})
    top_title = hits[0]["title"] if hits else ""
    return {"hits": hits, "top_title": top_title}


def main() -> int:
    conn = sqlite3.connect(db_path())
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA synchronous=NORMAL")
    conn.execute(
        "CREATE TABLE IF NOT EXISTS notes (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, tags TEXT NOT NULL, created_ms INTEGER NOT NULL)"
    )
    conn.execute(
        "CREATE TABLE IF NOT EXISTS note_vecs (key TEXT PRIMARY KEY, dim INTEGER NOT NULL, vec BLOB NOT NULL)"
    )
    conn.commit()

    tools = [
        {
            "name": "save_note",
            "description": "Save or update a note and its vector embedding in SQLite",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "title": {"type": "string"},
                    "body": {"type": "string"},
                    "tags": {"type": "string"},
                },
                "required": ["id", "title", "body", "tags"],
                "additionalProperties": False,
            },
        },
        {
            "name": "search_notes",
            "description": "Rank stored notes using cosine similarity and Top-K retrieval",
            "inputSchema": {
                "type": "object",
                "properties": {"query": {"type": "string"}, "k": {"type": "integer"}},
                "required": ["query", "k"],
                "additionalProperties": False,
            },
        },
    ]

    for raw in sys.stdin:
        line = raw.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError as e:
            sys.stdout.write(
                json.dumps({"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": str(e)}}) + "\n"
            )
            sys.stdout.flush()
            continue

        method = msg.get("method", "")
        if "id" not in msg or (msg["id"] is None and method.startswith("notifications/")):
            continue
        id_val = msg["id"]
        if method == "initialize":
            resp = {
                "jsonrpc": "2.0",
                "id": id_val,
                "result": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {"tools": {"listChanged": False}},
                    "serverInfo": {"name": "mora-second-brain", "version": "0.1.0"},
                },
            }
        elif method == "ping":
            resp = {"jsonrpc": "2.0", "id": id_val, "result": {}}
        elif method == "tools/list":
            resp = {"jsonrpc": "2.0", "id": id_val, "result": {"tools": tools}}
        elif method == "tools/call":
            params = msg.get("params") or {}
            name = params.get("name", "")
            args = params.get("arguments") or {}
            if name == "save_note":
                res = save_note(conn, args)
                resp = {
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "content": [{"type": "text", "text": json.dumps(res)}],
                        "structuredContent": res,
                        "isError": False,
                    },
                }
            elif name == "search_notes":
                res = search_notes(conn, args)
                resp = {
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "content": [{"type": "text", "text": json.dumps(res)}],
                        "structuredContent": res,
                        "isError": False,
                    },
                }
            else:
                resp = {"jsonrpc": "2.0", "id": id_val, "error": {"code": -32602, "message": f"Unknown tool '{name}'"}}
        else:
            resp = {"jsonrpc": "2.0", "id": id_val, "error": {"code": -32601, "message": f"Method not found: {method}"}}

        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
    conn.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
