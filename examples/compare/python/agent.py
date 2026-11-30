import asyncio
import json
import os
from pathlib import Path

import httpx
import numpy as np
from pydantic import BaseModel, ConfigDict, ValidationError


class TriageAnswer(BaseModel):
    model_config = ConfigDict(extra="forbid")
    category: str
    urgent: bool
    reply: str


DOCS = [
    "API rate limit is 600 requests per minute; HTTP 429 retries use exponential backoff.",
    "Refunds are approved within 14 days of purchase via billing portal ticket.",
    "Production database backups run daily at 02:00 UTC with 30-day point-in-time recovery.",
    "Mora compiler checks tensor dimensions at compile time with error codes E0301 to E0305.",
]

QUERIES = [
    "Our client hit HTTP 429 on burst traffic, what is the rate limit?",
    "Customer asked for a refund 10 days after buying.",
    "How does Mora catch matrix multiplication dimension errors?",
]


def load_dotenv_fallback() -> None:
    here = Path(__file__).resolve()
    candidates = [
        here.parents[2] / ".env",
        Path.cwd() / "examples" / ".env",
        Path.cwd() / ".env",
    ]
    for path in candidates:
        if not path.is_file():
            continue
        for raw in path.read_text(encoding="utf-8").splitlines():
            line = raw.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            if line.startswith("export "):
                line = line[7:].lstrip()
            key, val = line.split("=", 1)
            key = key.strip()
            val = val.strip()
            if (len(val) >= 2 and val[0] == val[-1] and val[0] in ("'", '"')):
                val = val[1:-1]
            elif " #" in val:
                val = val.split(" #", 1)[0].strip()
            if key and val and key not in os.environ:
                os.environ[key] = val


def strip_json_fence(raw: str) -> str:
    text = raw.strip()
    if text.startswith("```"):
        lines = text.splitlines()
        if lines and lines[0].startswith("```"):
            lines = lines[1:]
        if lines and lines[-1].strip() == "```":
            lines = lines[:-1]
        text = "\n".join(lines).strip()
    return text


def top_doc(docs: list[str], vecs: np.ndarray, q: np.ndarray) -> str:
    scores = vecs @ q
    return docs[int(np.argmax(scores))]


async def embed_texts(
    client: httpx.AsyncClient,
    base_url: str,
    api_key: str,
    model: str,
    inputs: list[str],
) -> np.ndarray:
    resp = await client.post(
        f"{base_url}/embeddings",
        headers={"Authorization": f"Bearer {api_key}"},
        json={"model": model, "input": inputs},
    )
    resp.raise_for_status()
    items = sorted(resp.json()["data"], key=lambda d: d["index"])
    return np.asarray([it["embedding"] for it in items], dtype=np.float32)


async def answer_query(
    client: httpx.AsyncClient,
    base_url: str,
    api_key: str,
    model: str,
    max_retries: int,
    ctx: str,
    question: str,
) -> TriageAnswer:
    schema = {
        "type": "object",
        "properties": {
            "category": {"type": "string"},
            "urgent": {"type": "boolean"},
            "reply": {"type": "string"},
        },
        "required": ["category", "urgent", "reply"],
        "additionalProperties": False,
    }
    prompt = (
        f"Context: {ctx}\nQuestion: {question}\n"
        "Reply in strict JSON with category, urgent (bool), and one concise sentence reply."
    )
    messages: list[dict[str, str]] = [{"role": "user", "content": prompt}]
    last_err: Exception | None = None

    for _ in range(max_retries + 1):
        resp = await client.post(
            f"{base_url}/chat/completions",
            headers={"Authorization": f"Bearer {api_key}"},
            json={
                "model": model,
                "messages": messages,
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": "TriageAnswer",
                        "strict": True,
                        "schema": schema,
                    },
                },
            },
        )
        resp.raise_for_status()
        content = resp.json()["choices"][0]["message"]["content"]
        try:
            payload = json.loads(strip_json_fence(content))
            return TriageAnswer.model_validate(payload)
        except (json.JSONDecodeError, ValidationError) as err:
            last_err = err
            messages.append({"role": "assistant", "content": content})
            messages.append({
                "role": "user",
                "content": f"Output did not match schema TriageAnswer ({err}). Reply with valid JSON only.",
            })
    raise RuntimeError(f"LLM schema validation failed after retries: {last_err}")


async def run() -> None:
    load_dotenv_fallback()
    api_key = os.environ["MORA_LLM_API_KEY"]
    base_url = os.environ.get("MORA_LLM_BASE_URL", "https://api.openai.com/v1").rstrip("/")
    model = os.environ.get("MORA_LLM_MODEL", "gpt-4o-mini")
    embed_model = os.environ.get("MORA_EMBED_MODEL", "text-embedding-3-small")
    max_retries = min(int(os.environ.get("MORA_LLM_MAX_RETRIES", "2")), 5)

    async with httpx.AsyncClient(timeout=60.0) as client:
        vecs = await embed_texts(client, base_url, api_key, embed_model, DOCS)
        contexts = []
        for q in QUERIES:
            qv = await embed_texts(client, base_url, api_key, embed_model, [q])
            contexts.append(top_doc(DOCS, vecs, qv[0]))

        results = await asyncio.gather(
            *(
                answer_query(
                    client, base_url, api_key, model, max_retries, contexts[i], QUERIES[i]
                )
                for i in range(len(QUERIES))
            ),
            return_exceptions=True,
        )
        for idx, res in enumerate(results):
            if isinstance(res, Exception):
                print(f"[{idx}] error: {res}")
            else:
                print(f"[{idx}] {res.category} | urgent={str(res.urgent).lower()} | {res.reply}")


if __name__ == "__main__":
    asyncio.run(run())
