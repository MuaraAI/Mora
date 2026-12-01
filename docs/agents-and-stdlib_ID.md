# AI Agent, Konkurensi, HTTP & Stdlib

> Bahasa: [English](agents-and-stdlib.md) | **Bahasa Indonesia**

Interpreter dan bundler mandiri Mora (`mora run` / `mora build`) menyediakan primitif bawaan untuk inferensi LLM terstruktur, embedding, orkestrasi task konkurensi, server dan client HTTP, parsing JSON, sistem file, konfigurasi env, serta bridge Python terisolasi tanpa dependensi eksternal.

*(Catatan: primitif agent dan I/O pada halaman ini berjalan di Interpreter dan Bundler; memakainya dengan `--vm` atau `--native` akan ditolak saat compile dengan `E0501`.)*

---

## 1. Konfigurasi Environment & Keamanan Secret

Jangan pernah menulis API token atau kredensial di dalam kode `.mr`. Atur endpoint dan key lewat environment variable:

| Environment Variable | Default | Fungsi |
| --- | --- | --- |
| `MORA_LLM_API_KEY` | *(wajib untuk `llm.*`)* | Bearer token ke API OpenAI-compatible |
| `MORA_LLM_BASE_URL` | `https://api.openai.com/v1` | Base URL chat completions & embeddings |
| `MORA_LLM_MODEL` | `gpt-4o-mini` | Identifier model chat untuk `llm.ask` |
| `MORA_EMBED_MODEL` | `text-embedding-3-small` | Identifier model embedding untuk `llm.embed*` |
| `MORA_LLM_MAX_RETRIES` | `2` (maks `5`) | Jumlah retry otomatis saat validasi `Schema` gagal |
| `MORA_HTTP_WORKERS` | `1` (maks `32`) | Jumlah worker OS default untuk `http.serve` / `mcp.serve_http` bila argumen worker tidak diisi |
| `MORA_PYTHON_BIN` | `python3` | Path interpreter Python untuk `py.eval` / `py.call` |

- **Auto-load `.env`:** `mora run` dan `mora test` otomatis memuat `<file_dir>/.env` lalu `./.env` tanpa menimpa variable yang sudah diekspor di shell.
- **Tracing aman (`--trace`):** Opsi `--trace` mencetak traffic HTTP/LLM ke `stderr` dengan menyensor `MORA_LLM_API_KEY` menjadi `***` (termasuk pesan error `fast_http_request` via `RuntimeClient::redact_secret`).

---

## 2. LLM Terstruktur & Embedding (`llm.*`)

### `llm.ask`

- **Teks bebas:** `llm.ask(prompt: str) -> str`
- **Tervalidasi Skema:** `llm.ask(prompt: str, SchemaName) -> SchemaName`
  - Mengirim kontrak `schema` ke model, mem-parse output JSON, memeriksa seluruh nama & tipe field secara ketat, dan mencoba ulang hingga `MORA_LLM_MAX_RETRIES` kali sebelum melempar `E0405` (`e.kind == "llm"`).

### `llm.stream` (SSE Token Streaming)

- **Streaming langsung ke `stdout`:** `llm.stream(prompt: str) -> str`
- **Callback per token:** `llm.stream(prompt: str, on_chunk_fn) -> str` (`on_chunk_fn` bertanda tangan `fn on_chunk(chunk: str)`)
- Mengirim `POST {base_url}/chat/completions` dengan `"stream": true`, mem-parse event SSE format OpenAI/Anthropic secara inkremental (termasuk chunked transfer encoding di jalur HTTP cepat maupun `reqwest::Response::chunk` untuk HTTPS), dan mengembalikan seluruh teks gabungan. Mendukung `try/catch` serta `spawn`/`join`.

### `llm.embed` & `llm.embed_one`

- `llm.embed(texts: list[str])` mengembalikan tensor 2D berjumlah baris `len(texts)` sesuai dimensi embedding model (`?N, 1536` atau `?N, ?D`).
- `llm.embed_one(text: str)` mengembalikan vektor 1D.
- Keduanya **wajib** ditampung ke `let`/`var` dengan anotasi shape eksplisit (`E0304`), dan array embedding dideserialisasi langsung menjadi `Vec<f32>` pada fast path.

```text
schema Answer {
    text: str
    confidence: f32
}

fn top_doc(docs: list[str], vecs: f32[N, D], q: f32[D]) -> str {
    return docs[argmax(vecs @ q)]
}

fn main() {
    let docs = ["Buka 08:00-17:00", "Garansi retur 7 hari"]
    let vecs: f32[?N, ?D] = llm.embed(docs)
    let q: f32[?D] = llm.embed_one("retur?")
    let ctx = top_doc(docs, vecs, q)
    let ans: Answer = llm.ask("Jawab hanya dari konteks: " + ctx, Answer)
    print(ans.text)
}
```

*(Perhatikan `?D` di `vecs` mengikat dimensi embedding secara dinamis, lalu `?D` kedua di `q` memverifikasi saat runtime bahwa dimensi query sama persis dengan dimensi dokumen!)*

---

## 3. Konkurensi Kooperatif (`spawn` / `join`)

Mora berjalan di atas Tokio `LocalSet` single-thread sehingga panggilan I/O `llm.*`, `http.*`, dan fungsi user berjalan konkurensi tanpa kata kunci `async`/`await`:

- `let handle = spawn worker(arg)` segera memulai task `Task[T]`.
- `let result = join(handle)` menunggu selesai dan mengembalikan `T`.
- Error dari dalam task muncul saat `join(handle)` dan dapat diisolasi per task lewat `try { ... } catch e { ... }`:

```text
var tasks: list[Task[Tag]] = []
for item in inputs {
    tasks.push(spawn classify(item))
}

for t in tasks {
    try {
        let tag = join(t)
        print(tag.label)
    } catch e {
        print(e.kind + ": " + e.message)
    }
}
```

---

## 4. Client & Server HTTP serta Arsitektur Performa Runtime

### Server HTTP (`http.serve`)

`http.serve(addr, handler, [workers])` mengikat TCP listener pada `addr` (misal `"127.0.0.1:8080"`) dan meneruskan setiap request ke `handler(req: Request) -> Response` dengan koneksi persistent HTTP/1.1 keep-alive (`timeout=30, max=1000` request/koneksi; lihat [`examples/agent_api.mr`](../examples/agent_api.mr) dan [`examples/streaming_agent.mr`](../examples/streaming_agent.mr)). Argumen opsional `workers: i64` (`1..=32`, atau `MORA_HTTP_WORKERS`) membagi koneksi secara round-robin ke `N` OS thread worker yang masing-masing menjalankan Tokio `LocalSet` & `DbPool` terpisah.

- **Properti/metode `Request`:** `.method: str`, `.path: str`, `.query: str`, `.body: str`, `.header(name: str) -> str`
- **Konstruktor & field `Response`:**
  - `http.text(status: i64, body: str) -> Response`
  - `http.json(status: i64, val: SchemaOrPrimitive) -> Response`
  - `http.response(status: i64, content_type: str, body: str) -> Response`
  - Field: `.status: i64`, `.body: str`, `.content_type: str`

### Client HTTP (`http.*`)

- `http.get(url: str) -> str`
- `http.post(url: str, body_str: str) -> str`
- `http.get_json(url: str, TargetType) -> TargetType`

Kegagalan jaringan, DNS, TLS, atau status HTTP melempar `E0404` (`e.kind == "http"`).

### Mengapa Agent Mora Ber-Startup & Berjalan Cepat (`src/runtime.rs` & `src/cli.rs`)

Mora menghindari beban inisialisasi stack HTTP yang tidak perlu:
1. **Inisialisasi TLS / `reqwest` secara lazy:** `RuntimeClient` menyimpan `http: RefCell<Option<reqwest::Client>>` dan menempatkan `reqwest_client`, `reqwest_send_boxed`, serta `reqwest_sse_stream` sebagai `#[cold] #[inline(never)]`. Eksekusi offline maupun endpoint `http://` polos tidak membayar biaya pembangunan TLS client.
2. **Pool HTTP/1.1 keep-alive langsung (`fast_http_request` / `fast_http_sse_stream`):** Request `http://` memakai ulang hingga `8` soket idle per `(host, port)` (`TTL 30s`, otomatis retry 1x jika soket basi), memakai `set_nodelay(true)`, menulis request dalam satu `write_all`, lalu membaca *chunked* / `Content-Length` serta frame SSE token dengan zero-copy `read_buf`.
3. **Response server terkoalesensi:** `http.serve` menulis status line, header, dan body dalam satu buffer tulisan dengan koneksi persistent keep-alive.
4. **Dispatch argumen bundle terpadu (`src/bundler.rs` & `src/cli.rs`):** `split_bundled_runtime_args` mem-parse flag awal `--trace` / `--json` lalu meneruskan seluruh argumen sisanya ke `os.args()`, sedangkan `try_parse_fast_run_args` mempercepat pemanggilan umum `mora run <file.mr>` tanpa tabel argumen `clap`.

---

## 5. Server MCP (`mcp.*`), SQLite Tersemat (`db.*`), JSON, Proses/OS, String, Filesystem & Python Bridge

| Namespace | Fungsi | Perilaku & Error |
| --- | --- | --- |
| **`mcp`** | `mcp.tool(name, desc, handler_fn)`, `mcp.serve_stdio(name, ver)`, `mcp.serve_http(addr, name, ver, [workers])` | Server *Model Context Protocol* kelas satu (`JSON-RPC 2.0` stdio NDJSON/`Content-Length` serta Streamable HTTP `GET /health` + `POST /mcp` dengan keep-alive & opsi multi-worker). Otomatis menyusun `inputSchema` dari parameter `schema` Mora; error memicu `E0410` (`e.kind == "mcp"`). |
| **`db`** | `db.exec`, `db.exec_params`, `db.query(p, sql, RowSchema)`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` | SQLite WAL `rusqlite` bawaan + penyimpanan vektor BLOB `f32` (`db.get_vec` & `db.load_vecs` wajib anotasi `E0304`). Error DB memicu `E0409` (`e.kind == "db"`). |
| **`str`** | `str.split`, `str.contains`, `str.starts_with`, `str.ends_with`, `str.lower`, `str.upper`, `str.trim`, `str.replace`, `str.slice`, `str.join`, `str.byte_at(s, idx) -> i64`, `str.from_byte(b: 0..=127) -> str` | Helper manipulasi, pemotongan teks, serta pembacaan/penulisan byte ASCII di Interpreter dan `--native` (`str(val)` tersedia untuk konversi ke string). |
| **`os` & `proc`** | `os.args() -> list[str]`, `os.exit(code: i64)`, `proc.run(cmd, args, [env: map[str, str]]) -> ProcResult` | Pembacaan argumen CLI/bundle/native, terminasi proses tanpa tertangkap `try/catch` (`os.exit`), serta eksekusi subproses sinkron mengembalikan `.status: i64`, `.stdout: str`, `.stderr: str` (`e.kind == "proc"` di Interpreter; `E0401` di `--native`). |
| **`fs`** | `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`, `fs.is_dir` | I/O file & direktori di Interpreter dan `--native`; error OS melempar `E0401`. |
| **`time` & `io`** | `time.now_ms() -> i64`, `time.sleep_ms(ms: i64)`, `io.eprint(val)`, `io.read_line() -> str` | Timestamp & sleep async (`time.*` khusus Interpreter), log `stderr` & baca baris stdin (`io.*` di Interpreter dan `--native`). |
| **`json`** | `json.parse(raw: str, TargetType) -> TargetType`, `json.stringify(val) -> str` | `TargetType` mendukung `Schema`, `list[Schema]`, `map[str, V]`, `f32[?N, D]`, `i64`, `f32`, `bool`, `str`. JSON tidak valid atau gagal skema memicu `E0403` (`e.kind == "json"`). |
| **`env`** | `env.get(key) -> str`, `env(key) -> str`, `env.get_or(key, default) -> str` | `env.get` / `env` melempar `E0401` bila kosong. Juga didukung `--vm` & `--native`. |
| **`py`** | `py.eval(expr: str, TargetType) -> TargetType`, `py.call(mod: str, func: str, arg_or_list, TargetType) -> TargetType` | Dijalankan lewat worker `MORA_PYTHON_BIN` (`python3`) dan divalidasi ketat (`E0406` / `e.kind == "python"`). |

> [!WARNING]
> **Peringatan Keamanan (`py.eval`):** Bridge Python mengeksekusi `eval()` di proses worker `python3` (namespace `_NS` hanya membatasi globals ke `math`, **bukan** sandbox keamanan sejati). JANGAN pernah memasukkan string dari pengguna eksternal, jaringan, atau output LLM ke `py.eval(...)` (risiko RCE). Gunakan `py.call(module, func, arg, TargetType)` dengan nama modul/fungsi tetap.

Lihat [`examples/second_brain_mcp.mr`](../examples/second_brain_mcp.mr) untuk contoh lengkap server `mcp.*` + SQLite + cosine Top-K, [`examples/streaming_agent.mr`](../examples/streaming_agent.mr) untuk SSE streaming + multi-worker HTTP, [`examples/interop_python.mr`](../examples/interop_python.mr) untuk Python bridge, dan [`examples/agent_api.mr`](../examples/agent_api.mr) untuk `/health` + `/ask` + `/batch`.
