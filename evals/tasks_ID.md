# Tugas Evaluasi AI Agent Mora v0.5

> Bahasa: [English](tasks.md) | **Bahasa Indonesia**

Tulis program Mora (`.mr`) yang valid untuk 12 tugas di bawah HANYA bermodalkan [`SKILL.md`](../SKILL.md) (atau skill modular yang dipasang via `npx skills add muaraai/mora` di [`skills/`](../skills/mora/SKILL.md)) sebagai referensi.
Verifikasi setiap solusi dengan `mora check <file.mr>`, `mora run <file.mr>`, dan (untuk tugas non-LLM/non-async-only) `mora build --native -o <bin> <file.mr>`.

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

## Tugas 6: Algebraic `enum`, `match` Exhaustive, Postfix `?` & Method `impl`
Definisikan `enum ParseErr { Empty, BadInput(str) }` dan `schema Counter { value: i64 }`. Implementasikan `impl Counter` dengan `fn new(v: i64) -> Self`, `fn inc(var self, d: i64)`, dan `fn get(self) -> i64`. Tulis `fn parse_nonempty(s: str) -> Result[str, ParseErr]` yang mengembalikan `Result::Err(ParseErr::Empty)` saat `s == ""` dan `Result::Ok(s)` selainnya, serta `fn process(s: str) -> Result[str, ParseErr]` memakai postfix `?`. Di `main()`, mutasi `var c = Counter::new(1)`, panggil `c.inc(4)`, match `process("ok")` dan `process("")`, lalu verifikasi di `mora run` dan `mora build --native`.

## Tugas 7: Generics Parametrik, `trait`, `impl` Kondisional & Trait Bounds
Definisikan `trait Printable { fn render(self) -> str }`, `schema User { name: str }` yang mengimplementasikan `Printable`, dan `schema Box[T] { value: T }` dengan `impl[T] Box[T]` (`new`, `get`) serta `impl[T: Printable] Printable for Box[T]`. Tulis fungsi generik `fn identity[T](x: T) -> T` dan `fn render_pair[T: Printable](a: T, b: T) -> str`. Di `main()`, instansiasi `Box[i64]` dan `Box[User]`, panggil `identity[i64]` dan `render_pair[User]`, lalu verifikasi paritas Interpreter vs `mora build --native`.

## Tugas 8: `Bytes` Biner, Bitwise, `defer` LIFO, Kripto Lanjutan, `regex`, `yaml` & `gzip`/`zip`
Tulis program yang:
- Memakai `defer` di dalam fungsi helper untuk mencatat urutan cleanup LIFO.
- Menghitung `(0xF0 & 0x3C) | (1 << 2)`, mengonversi `"mora-v05"` via `bytes.from_str`, mengenkripsi/dekripsi dengan `crypto.aes_gcm_encrypt` / `crypto.aes_gcm_decrypt`, hash dengan `crypto.argon2id`, dan sign/verify dengan `crypto.p256_keypair` / `crypto.p256_sign` / `crypto.p256_verify`.
- Mem-parse string YAML via `yaml.parse`, mencocokkan pola via `regex.captures`, dan round-trip byte via `gzip.compress` / `gzip.decompress`.
Verifikasi paritas Interpreter vs `mora build --native`.

## Tugas 9: `chan[T]`, `Mutex[T]`, `select` & Server SSE Non-Blocking (`http.sse_response`)
Tulis program dengan `Mutex[i64]` (`sync.mutex(0)`) yang diperbarui lintas worker `spawn`, `chan[str]` yang di-multiplex di `select` bersama `timeout(500)`, serta handler `http.serve` yang mengembalikan `http.sse_response(ch, 200)` pada `/events` dan dikonsumsi oleh `http.request_ex` (dengan `timeout_ms` / `follow_redirects`). Verifikasi paritas Interpreter vs `mora build --native`.

## Tugas 10: Soket TCP/UDP Mentah (`net.*`) & WebSocket Full-Duplex (`ws.*`) dengan `select`
Tulis program yang membuka listener TCP (`net.tcp_listen("127.0.0.1:0")`) atau server WebSocket (`ws.listen("127.0.0.1:0")`), menghubungkan klien (`net.tcp_connect` / `ws.connect`), bertukar pesan menggunakan `select` (`recv_msg()` / `accept()`), dan menutup koneksi dengan bersih. Verifikasi paritas Interpreter vs `mora build --native`.

## Tugas 11: Terminal, PTY POSIX & File Watcher OS Native (`term.*`, `pty.*`, `fs.watch`, `fs.walk_parallel`)
Tulis program yang membaca `term.size()`, menelusuri direktori sementara via `fs.walk_parallel(dir, 4)`, memantau direktori dengan `fs.watch(dir)` di dalam `select` sambil membuat file dari task `spawn`, dan (di POSIX) menjalankan `pty.spawn("sh", ["-c", "echo ready; exit 0"], 80, 24)` untuk membaca `pty.output(p)` lewat `select` serta menunggu dengan `pty.wait(p, 2000)`. Verifikasi paritas Interpreter vs `mora build --native`.

## Tugas 12: Jembatan AI/Sistem & FFI C-ABI Lanjutan (`sys.hardware`, `fs.mmap`, `safetensors`, `tok`, `ffi.dlopen`)
Tulis program yang memeriksa `sys.hardware()`, menyimpan dan memuat checkpoint tensor via `safetensors.save` / `safetensors.read_header` / `safetensors.load_bytes` (plus `fs.mmap`), encode/decode teks via `tok.encode` / `tok.decode`, serta menguji `ffi.bytes_ptr` / `ffi.bytes_from_ptr` bersama `ffi.dlopen` / `ffi.dlsym` / `ffi.dlclose`. Verifikasi paritas Interpreter vs `mora build --native` (dan opsional ekspor `.a` + `.h` via `mora build --staticlib`).
