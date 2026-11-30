# Tugas Evaluasi AI Agent MVP Mora

> Bahasa: [English](tasks.md) | **Bahasa Indonesia**

Tulis program Mora (`.mr`) yang valid untuk 5 tugas di bawah HANYA bermodalkan [`SKILL.md`](../SKILL.md) sebagai referensi.

## Tugas 1: Forward Pass MLP Dua-Layer (Pengecekan Shape Compile-Time)
Tulis program yang mendefinisikan `fn mlp(x: f32[Batch, 128], w1: f32[128, 64], b1: f32[64], w2: f32[64, 10], b2: f32[10]) -> f32[Batch, 10]` untuk menghitung `relu(x @ w1 + b1) @ w2 + b2`. Di dalam `main()`, alokasikan `x = zeros(3, 128)`, `w1 = rand(128, 64)`, `b1 = zeros(64)`, `w2 = rand(64, 10)`, `b2 = zeros(10)`, panggil `mlp`, dan cetak `.shape` hasilnya.

## Tugas 2: Batas Tensor Runtime & Pengecekan Konsistensi `?N`
Tulis program yang mem-parse dua matriks JSON memakai `json.parse`:
- Matriks `a` dari `[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]` dengan anotasi `f32[?Rows, 3]`
- Matriks `b` dari `[[1.0, 1.0, 1.0], [2.0, 2.0, 2.0]]` dengan anotasi `f32[?Rows, 3]`
Hitung `let c = a + b` dan cetak `c.shape` serta `sum(c)`. Lalu di dalam blok `try { ... } catch e { ... }`, parse `[[9.0, 9.0, 9.0]]` sebagai `f32[?Rows, 3]` dan cetak `e.kind`.

## Tugas 3: Klasifikasi LLM Terstruktur dengan `try/catch` Aman-Retry
Definisikan `schema Ticket { category: str, priority: i64 }`. Tulis `fn triage(msg: str) -> Ticket` yang memanggil `llm.ask("Triage support ticket: " + msg, Ticket)`. Di `main()`, panggil `triage("Cannot log in")` di dalam `try { ... } catch e { ... }`, lalu cetak `ticket.category` jika berhasil atau `"fallback:" + e.kind` jika gagal.

## Tugas 4: Helper Mini-RAG dengan Shape Simbolik
Definisikan `schema Reply { answer: str }`. Tulis `fn best_match(docs: list[str], embs: f32[N, D], query: f32[D]) -> str` yang menghitung `embs @ query` dan mengembalikan `docs[argmax(scores)]`. Di `main()`, buat list `docs` berisi 2 item, embed `docs` dengan `llm.embed` (`f32[?N, 4]`), embed `"hello"` dengan `llm.embed_one` (`f32[4]`), cari `best_match`, panggil `llm.ask("Context: " + ctx, Reply)`, dan cetak `reply.answer`.

## Tugas 5: Fan-Out Konkurensi dengan `spawn` dan `join`
Definisikan `schema Summary { id: i64, text: str }`. Tulis `fn fetch_summary(id: i64) -> Summary` yang memanggil `llm.ask("Summarize #" + str(id), Summary)`. Di `main()`, jalankan 5 panggilan dengan `spawn` (`0..5`) ke dalam `list[Task[Summary]]` yang mutable, tunggu semua task via `join` di dalam loop (menangkap error per task dengan `try/catch`), dan cetak jumlah task yang berhasil.
