import { Database } from "bun:sqlite";
import * as readline from "node:readline";

interface SaveNoteInput {
  id: string;
  title: string;
  body: string;
  tags: string;
}

interface SearchInput {
  query: string;
  k: number;
}

function dbPath(): string {
  const v = (process.env.MORA_BRAIN_DB ?? "").trim();
  return v.length > 0 ? v : "./second_brain.db";
}

function bit(lower: string, word: string): number {
  return lower.includes(word) ? 1.0 : 0.0;
}

function embedLocal(text: string): Float32Array {
  const lo = text.toLowerCase();
  const out = new Float32Array(8);
  out[0] = bit(lo, "mora") + bit(lo, "rust") + bit(lo, "compiler");
  out[1] = bit(lo, "sqlite") + bit(lo, "database") + bit(lo, "db") + bit(lo, "vector");
  out[2] = bit(lo, "mcp") + bit(lo, "server") + bit(lo, "stdio") + bit(lo, "http");
  out[3] = bit(lo, "agent") + bit(lo, "llm") + bit(lo, "rag");
  out[4] = bit(lo, "tensor") + bit(lo, "simd") + bit(lo, "matmul");
  out[5] = bit(lo, "deploy") + bit(lo, "linux") + bit(lo, "binary");
  out[6] = bit(lo, "note") + bit(lo, "brain") + bit(lo, "memory") + bit(lo, "search");
  out[7] = 0.05;
  return out;
}

function encodeVec(vec: Float32Array): Uint8Array {
  const buf = new ArrayBuffer(vec.length * 4);
  const view = new DataView(buf);
  for (let i = 0; i < vec.length; i++) {
    view.setFloat32(i * 4, vec[i], true);
  }
  return new Uint8Array(buf);
}

function cosineFromBlob(blob: Uint8Array, q: Float32Array): number {
  const view = new DataView(blob.buffer, blob.byteOffset, blob.byteLength);
  const n = Math.min(q.length, Math.floor(blob.byteLength / 4));
  let dot = 0.0;
  let na = 0.0;
  let nb = 0.0;
  for (let i = 0; i < n; i++) {
    const a = view.getFloat32(i * 4, true);
    const b = q[i];
    dot += a * b;
    na += a * a;
    nb += b * b;
  }
  const denom = Math.sqrt(na) * Math.sqrt(nb);
  return denom === 0.0 ? 0.0 : dot / denom;
}

const db = new Database(dbPath(), { create: true });
db.exec(`
  PRAGMA journal_mode=WAL;
  PRAGMA synchronous=NORMAL;
  CREATE TABLE IF NOT EXISTS notes (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, tags TEXT NOT NULL, created_ms INTEGER NOT NULL);
  CREATE TABLE IF NOT EXISTS note_vecs (key TEXT PRIMARY KEY, dim INTEGER NOT NULL, vec BLOB NOT NULL);
`);

const stmtInsertNote = db.prepare(
  "INSERT OR REPLACE INTO notes (id, title, body, tags, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)"
);
const stmtInsertVec = db.prepare(
  "INSERT OR REPLACE INTO note_vecs (key, dim, vec) VALUES (?1, ?2, ?3)"
);
const stmtCountVecs = db.prepare("SELECT COUNT(*) AS cnt FROM note_vecs");
const stmtAllVecs = db.prepare("SELECT key, vec FROM note_vecs ORDER BY rowid ASC");
const stmtGetNote = db.prepare("SELECT id, title, tags FROM notes WHERE id = ?1");

function handleSaveNote(inp: SaveNoteInput) {
  stmtInsertNote.run(inp.id, inp.title, inp.body, inp.tags, Date.now());
  const vec = embedLocal(`${inp.title} ${inp.body} ${inp.tags}`);
  stmtInsertVec.run(inp.id, 8, encodeVec(vec));
  const row = stmtCountVecs.get() as { cnt: number };
  return { saved_id: inp.id, total_notes: Number(row.cnt) };
}

function handleSearchNotes(inp: SearchInput) {
  const rows = stmtAllVecs.all() as { key: string; vec: Uint8Array }[];
  if (rows.length === 0 || inp.k <= 0) {
    return { hits: [], top_title: "" };
  }
  const q = embedLocal(inp.query);
  const scored = rows.map((r, idx) => ({
    idx,
    key: r.key,
    score: cosineFromBlob(r.vec, q),
  }));
  scored.sort((a, b) => (b.score !== a.score ? b.score - a.score : a.idx - b.idx));
  const hits: { id: string; title: string; tags: string; score: number }[] = [];
  for (const item of scored.slice(0, inp.k)) {
    const note = stmtGetNote.get(item.key) as { id: string; title: string; tags: string } | null;
    if (note) {
      hits.push({ id: note.id, title: note.title, tags: note.tags, score: item.score });
    }
  }
  return { hits, top_title: hits.length > 0 ? hits[0].title : "" };
}

async function main() {
  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
  for await (const rawLine of rl) {
    const trimmed = rawLine.trim();
    if (!trimmed) continue;
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(trimmed);
    } catch (e) {
      process.stdout.write(
        JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: -32700, message: String(e) } }) + "\n"
      );
      continue;
    }
    const method = typeof msg.method === "string" ? msg.method : "";
    if (!("id" in msg) || (msg.id === null && method.startsWith("notifications/"))) {
      continue;
    }
    const idVal = msg.id;
    let resp: unknown;
    if (method === "initialize") {
      resp = {
        jsonrpc: "2.0",
        id: idVal,
        result: {
          protocolVersion: "2025-03-26",
          capabilities: { tools: { listChanged: false } },
          serverInfo: { name: "mora-second-brain", version: "0.1.0" },
        },
      };
    } else if (method === "ping") {
      resp = { jsonrpc: "2.0", id: idVal, result: {} };
    } else if (method === "tools/list") {
      resp = {
        jsonrpc: "2.0",
        id: idVal,
        result: {
          tools: [
            {
              name: "save_note",
              description: "Save or update a note and its vector embedding in SQLite",
              inputSchema: {
                type: "object",
                properties: {
                  id: { type: "string" },
                  title: { type: "string" },
                  body: { type: "string" },
                  tags: { type: "string" },
                },
                required: ["id", "title", "body", "tags"],
                additionalProperties: false,
              },
            },
            {
              name: "search_notes",
              description: "Rank stored notes using cosine similarity and Top-K retrieval",
              inputSchema: {
                type: "object",
                properties: {
                  query: { type: "string" },
                  k: { type: "integer" },
                },
                required: ["query", "k"],
                additionalProperties: false,
              },
            },
          ],
        },
      };
    } else if (method === "tools/call") {
      const params = (msg.params ?? {}) as { name?: string; arguments?: unknown };
      if (params.name === "save_note") {
        const res = handleSaveNote(params.arguments as SaveNoteInput);
        resp = {
          jsonrpc: "2.0",
          id: idVal,
          result: {
            content: [{ type: "text", text: JSON.stringify(res) }],
            structuredContent: res,
            isError: false,
          },
        };
      } else if (params.name === "search_notes") {
        const res = handleSearchNotes(params.arguments as SearchInput);
        resp = {
          jsonrpc: "2.0",
          id: idVal,
          result: {
            content: [{ type: "text", text: JSON.stringify(res) }],
            structuredContent: res,
            isError: false,
          },
        };
      } else {
        resp = {
          jsonrpc: "2.0",
          id: idVal,
          error: { code: -32602, message: `Unknown tool '${params.name ?? ""}'` },
        };
      }
    } else {
      resp = {
        jsonrpc: "2.0",
        id: idVal,
        error: { code: -32601, message: `Method not found: ${method}` },
      };
    }
    process.stdout.write(JSON.stringify(resp) + "\n");
  }
}

await main();
