import { Database } from "bun:sqlite";

const dbPath = process.env.DB_PATH || "/tmp/bun_crud.db";
const port = Number(process.env.PORT || "18080");

const db = new Database(dbPath);
db.exec("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000;");
db.exec("CREATE TABLE IF NOT EXISTS items (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, value INTEGER NOT NULL);");

const stmtInsert = db.prepare("INSERT INTO items (name, value) VALUES (?, ?)");
const stmtList = db.prepare("SELECT id, name, value FROM items ORDER BY id DESC LIMIT 20");
const stmtCount = db.prepare("SELECT COUNT(*) AS cnt FROM items");

Bun.serve({
  hostname: "127.0.0.1",
  port,
  async fetch(req) {
    const url = new URL(req.url);
    if (req.method === "GET" && url.pathname === "/health") {
      return Response.json({ ok: true });
    }
    if (req.method === "POST" && url.pathname === "/items") {
      const body = (await req.json()) as { name: string; value: number };
      stmtInsert.run(body.name, body.value);
      return Response.json({ ok: true }, { status: 201 });
    }
    if (req.method === "GET" && url.pathname === "/items") {
      const items = stmtList.all();
      return Response.json({ items });
    }
    if (req.method === "GET" && url.pathname === "/items/count") {
      const row = stmtCount.get() as { cnt: number };
      return Response.json({ cnt: row?.cnt ?? 0 });
    }
    return new Response("not found", { status: 404 });
  },
});
