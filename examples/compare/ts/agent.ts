// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

import fs from "node:fs";
import path from "node:path";

interface TriageAnswer {
  category: string;
  urgent: boolean;
  reply: string;
}

interface EmbeddingItem {
  index?: number;
  embedding: number[];
}

const DOCS: readonly string[] = [
  "API rate limit is 600 requests per minute; HTTP 429 retries use exponential backoff.",
  "Refunds are approved within 14 days of purchase via billing portal ticket.",
  "Production database backups run daily at 02:00 UTC with 30-day point-in-time recovery.",
  "Mora compiler checks tensor dimensions at compile time with error codes E0301 to E0305.",
];

const QUERIES: readonly string[] = [
  "Our client hit HTTP 429 on burst traffic, what is the rate limit?",
  "Customer asked for a refund 10 days after buying.",
  "How does Mora catch matrix multiplication dimension errors?",
];

function loadDotenvFallback(): void {
  const scriptDir = import.meta.dirname ?? ".";
  const candidates = [
    path.join(scriptDir, ".env"),
    path.join("examples", ".env"),
    ".env",
  ];
  for (const p of candidates) {
    let raw: string;
    try {
      raw = fs.readFileSync(p, "utf8");
    } catch {
      continue;
    }
    for (const line of raw.split(/\r?\n/)) {
      let s = line.trim();
      if (!s || s.startsWith("#")) continue;
      if (s.startsWith("export ")) s = s.slice(7).trimStart();
      const eq = s.indexOf("=");
      if (eq < 0) continue;
      const key = s.slice(0, eq).trim();
      let val = s.slice(eq + 1).trim();
      if (
        val.length >= 2 &&
        ((val.startsWith('"') && val.endsWith('"')) ||
          (val.startsWith("'") && val.endsWith("'")))
      ) {
        val = val.slice(1, -1);
      } else {
        const hashIdx = val.indexOf(" #");
        if (hashIdx >= 0) val = val.slice(0, hashIdx).trim();
      }
      if (key && val && process.env[key] === undefined) {
        process.env[key] = val;
      }
    }
  }
}

function stripJsonFence(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed.startsWith("```")) return trimmed;
  const lines = trimmed.split(/\r?\n/);
  if (lines.length > 0 && lines[0].startsWith("```")) lines.shift();
  if (lines.length > 0 && lines[lines.length - 1].trim() === "```") lines.pop();
  return lines.join("\n").trim();
}

function topDoc(docList: readonly string[], vecs: number[][], q: number[]): string {
  if (vecs.length === 0 || vecs.length !== docList.length) {
    throw new Error("embedding document count mismatch");
  }
  let bestIdx = 0;
  let bestScore = -Infinity;
  for (let i = 0; i < vecs.length; i++) {
    const row = vecs[i];
    if (row.length !== q.length) {
      throw new Error(`embedding dimension mismatch: ${row.length} vs ${q.length}`);
    }
    let dot = 0;
    for (let j = 0; j < row.length; j++) {
      dot += row[j] * q[j];
    }
    if (dot > bestScore) {
      bestScore = dot;
      bestIdx = i;
    }
  }
  return docList[bestIdx];
}

function validateTriageAnswer(obj: unknown): TriageAnswer {
  if (typeof obj !== "object" || obj === null || Array.isArray(obj)) {
    throw new Error("expected JSON object");
  }
  const rec = obj as Record<string, unknown>;
  const keys = Object.keys(rec);
  const allowed = new Set(["category", "urgent", "reply"]);
  for (const k of keys) {
    if (!allowed.has(k)) throw new Error(`unknown field '${k}'`);
  }
  if (
    typeof rec.category !== "string" ||
    typeof rec.urgent !== "boolean" ||
    typeof rec.reply !== "string"
  ) {
    throw new Error("missing or mistyped required TriageAnswer field");
  }
  return { category: rec.category, urgent: rec.urgent, reply: rec.reply };
}

async function embedTexts(
  baseUrl: string,
  apiKey: string,
  model: string,
  inputs: readonly string[],
): Promise<number[][]> {
  const resp = await fetch(`${baseUrl}/embeddings`, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${apiKey}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({ model, input: inputs }),
  });
  const body = await resp.text();
  if (!resp.ok) throw new Error(`embeddings status ${resp.status}: ${body}`);
  const parsed = JSON.parse(body) as { data: EmbeddingItem[] };
  const items = [...parsed.data].sort((a, b) => (a.index ?? 0) - (b.index ?? 0));
  return items.map((d) => d.embedding);
}

async function answerQuery(
  baseUrl: string,
  apiKey: string,
  model: string,
  maxRetries: number,
  ctx: string,
  question: string,
): Promise<TriageAnswer> {
  const schema = {
    type: "object",
    properties: {
      category: { type: "string" },
      urgent: { type: "boolean" },
      reply: { type: "string" },
    },
    required: ["category", "urgent", "reply"],
    additionalProperties: false,
  };
  const prompt = `Context: ${ctx}\nQuestion: ${question}\nReply in strict JSON with category, urgent (bool), and one concise sentence reply.`;
  const messages: Array<{ role: string; content: string }> = [
    { role: "user", content: prompt },
  ];
  let lastErr = "";

  for (let attempt = 0; attempt <= maxRetries; attempt++) {
    const resp = await fetch(`${baseUrl}/chat/completions`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${apiKey}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        model,
        messages,
        response_format: {
          type: "json_schema",
          json_schema: { name: "TriageAnswer", strict: true, schema },
        },
      }),
    });
    const body = await resp.text();
    if (!resp.ok) throw new Error(`chat status ${resp.status}: ${body}`);
    const parsed = JSON.parse(body) as {
      choices?: Array<{ message?: { content?: string } }>;
    };
    const content = parsed.choices?.[0]?.message?.content;
    if (typeof content !== "string") throw new Error("missing message content");
    try {
      return validateTriageAnswer(JSON.parse(stripJsonFence(content)));
    } catch (err) {
      lastErr = err instanceof Error ? err.message : String(err);
      messages.push({ role: "assistant", content });
      messages.push({
        role: "user",
        content: `Output did not match schema TriageAnswer (${lastErr}). Reply with valid JSON only.`,
      });
    }
  }
  throw new Error(`LLM schema validation failed after retries: ${lastErr}`);
}

async function main(): Promise<void> {
  loadDotenvFallback();
  const apiKey = process.env.MORA_LLM_API_KEY ?? "";
  if (!apiKey) {
    console.error("error: MORA_LLM_API_KEY is not set");
    process.exit(1);
  }
  const baseUrl = (process.env.MORA_LLM_BASE_URL || "https://api.openai.com/v1").replace(
    /\/+$/,
    "",
  );
  const model = process.env.MORA_LLM_MODEL || "gpt-4o-mini";
  const embedModel = process.env.MORA_EMBED_MODEL || "text-embedding-3-small";
  const parsedRetries = Number.parseInt(process.env.MORA_LLM_MAX_RETRIES ?? "2", 10);
  const maxRetries = Number.isFinite(parsedRetries)
    ? Math.max(0, Math.min(5, parsedRetries))
    : 2;

  const vecs = await embedTexts(baseUrl, apiKey, embedModel, DOCS);
  const contexts: string[] = [];
  for (const qText of QUERIES) {
    const qv = await embedTexts(baseUrl, apiKey, embedModel, [qText]);
    contexts.push(topDoc(DOCS, vecs, qv[0]));
  }

  const results = await Promise.all(
    QUERIES.map(async (qText, idx) => {
      try {
        const ans = await answerQuery(baseUrl, apiKey, model, maxRetries, contexts[idx], qText);
        return `[${idx}] ${ans.category} | urgent=${String(ans.urgent)} | ${ans.reply}`;
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        return `[${idx}] error: ${msg}`;
      }
    }),
  );
  for (const line of results) console.log(line);
}

main().catch((err) => {
  console.error(`error: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
});
