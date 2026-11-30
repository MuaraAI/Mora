# Mora MVP AI Agent Evaluation Tasks

> Language: **English** | [Bahasa Indonesia](tasks_ID.md)

Write valid Mora (`.mr`) programs for the 5 tasks below using ONLY [`SKILL.md`](../SKILL.md) as reference.

## Task 1: Two-Layer MLP Forward Pass (Compile-Time Shape Check)
Write a program defining `fn mlp(x: f32[Batch, 128], w1: f32[128, 64], b1: f32[64], w2: f32[64, 10], b2: f32[10]) -> f32[Batch, 10]` that computes `relu(x @ w1 + b1) @ w2 + b2`. In `main()`, allocate `x = zeros(3, 128)`, `w1 = rand(128, 64)`, `b1 = zeros(64)`, `w2 = rand(64, 10)`, `b2 = zeros(10)`, call `mlp`, and print the resulting `.shape`.

## Task 2: Runtime Tensor Boundary & `?N` Consistency Check
Write a program that parses two JSON matrices using `json.parse`:
- Matrix `a` from `[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]` annotated as `f32[?Rows, 3]`
- Matrix `b` from `[[1.0, 1.0, 1.0], [2.0, 2.0, 2.0]]` annotated as `f32[?Rows, 3]`
Compute `let c = a + b` and print `c.shape` and `sum(c)`. Then inside a `try { ... } catch e { ... }`, parse `[[9.0, 9.0, 9.0]]` as `f32[?Rows, 3]` and print `e.kind`.

## Task 3: Structured LLM Classification with Retry-Safe `try/catch`
Define a `schema Ticket { category: str, priority: i64 }`. Write `fn triage(msg: str) -> Ticket` that calls `llm.ask("Triage support ticket: " + msg, Ticket)`. In `main()`, call `triage("Cannot log in")` inside `try { ... } catch e { ... }`, printing `ticket.category` on success or `"fallback:" + e.kind` on failure.

## Task 4: Mini-RAG Helper with Symbolic Shapes
Define `schema Reply { answer: str }`. Write `fn best_match(docs: list[str], embs: f32[N, D], query: f32[D]) -> str` that computes `embs @ query` and returns `docs[argmax(scores)]`. In `main()`, create a 2-item `docs` list, embed `docs` with `llm.embed` (`f32[?N, 4]`), embed `"hello"` with `llm.embed_one` (`f32[4]`), find `best_match`, call `llm.ask("Context: " + ctx, Reply)`, and print `reply.answer`.

## Task 5: Concurrent Fan-Out with `spawn` and `join`
Define `schema Summary { id: i64, text: str }`. Write `fn fetch_summary(id: i64) -> Summary` that calls `llm.ask("Summarize #" + str(id), Summary)`. In `main()`, spawn 5 calls (`0..5`) into a mutable `list[Task[Summary]]`, join all tasks inside a loop (catching errors per task with `try/catch`), and print the count of succeeded tasks.
