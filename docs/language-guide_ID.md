# Panduan Bahasa Mora

> Bahasa: [English](language-guide.md) | **Bahasa Indonesia**

Mora (`.mr`) menggabungkan sintaks kurung kurawal yang ringkas, semantik nilai *Copy-on-Write* (CoW), keamanan tipe & dimensi tensor statis, `schema` terstruktur, modul multi-file, serta unit testing bawaan.

---

## 1. Struktur Leksikal & Tata Letak Program

- **Blok `{ }` tanpa titik koma:** Blok memakai `{ ... }` dan statement tidak menggunakan `;`.
- **Komentar:** Komentar baris `// ...` dan komentar blok `/* ... */` (dipertahankan otomatis oleh `mora fmt`).
- **Item top-level:** File `.mr` hanya boleh berisi item top-level berikut:
  - `import "./rel/path.mr"` atau `import "pkg"`
  - `schema Nama { ... }`
  - `enum Nama { Varian, Payload(T1, T2) }`
  - `impl Nama { fn ... }`
  - `fn nama(...) -> Tipe { ... }` (tanpa `-> Tipe` berarti `void`)
  - `extern fn nama(...) -> Tipe`
  - `test "deskripsi" { ... }`
- **Entry point:** `fn main()` wajib untuk `mora run` dan `mora build`. File yang hanya berisi blok `test "nama" { ... }` atau modul helper untuk di-`import` tidak memerlukan `fn main()`.

---

## 2. Modul Multi-File & Paket (`import` & `mora.toml`)

Pisahkan layer Transformer, helper, dan `schema` ke beberapa file lewat import path relatif atau import paket bernama berbasis `mora.toml`:

```text
import "./layers.mr"
import "math_pkg"
import "math_pkg/extra"
```

- **Import relatif** (`./...`, `../...`, `/...`) diselesaikan relatif terhadap file pengimpor (`module_loader.rs`).
- **Import paket** (`import "math_pkg"` atau `import "math_pkg/sub"`) membaca daftar `[dependencies]` di file `mora.toml` terdekat ke atas direktori proyek (`manifest.rs`).
- **Scaffolding proyek, registry & lockfile:** Gunakan `mora init [dir]`, `mora pkg add <nama> --path <dir>` (atau `--git <url>` / `--version <ver> [--registry <url>]`), `mora pkg check`, `mora pkg lock` (menulis SHA-256 deterministik ke `mora.lock`), serta `mora publish` / `mora pkg publish`.
- **Diamond import** (beberapa file mengimpor satu modul bersama yang sama) otomatis dide-duplikasi secara DFS post-order.
- **Diagnostik dengan source map:** Error parsing, tipe, shape, maupun runtime pada file yang diimpor tetap menunjuk ke `file:baris:kolom` aslinya.
- Path hilang, paket tak terdaftar, atau siklus import ditolak saat compile dengan **`E0204`**.

---

## 3. Tipe Primitif & Tipe Majemuk

### Tipe Primitif

| Tipe | Keterangan | Catatan |
| --- | --- | --- |
| `i64` | Integer bertanda 64-bit | Jumlah, indeks, token ID, status HTTP (mendukung literal desimal, oktal `0o`, dan heksadesimal `0x`; bukan `int`) |
| `f32` | Floating point 32-bit | Tipe skalar default dan seluruh elemen tensor (mendukung notasi ilmiah mis. `1e-5`) |
| `f64` | Floating point 64-bit | Presisi ganda IEEE-754 (`double` di C99 AOT, format `%.16g`; koersi literal pada operasi biner) |
| `bool` | Boolean (`true` / `false`) | Untuk percabangan dan `assert` |
| `str` | String UTF-8 | Digabung dengan `+`; `len(s)` / `.len()` mengembalikan panjang |
| `error` | Nilai error yang ditangkap di `catch e` | Memiliki field `.kind: str` dan `.message: str` |
| `Request` | Request HTTP masuk | Diterima fungsi handler pada `http.serve` (`.headers`, `.header(name)`) |
| `Response` | Response HTTP keluar / hasil request | Dibuat lewat `http.text`/`json`/`response` atau dikembalikan `http.request` |
| `ProcResult` | Output subproses sinkron | Dikembalikan oleh `proc.run` (`.status: i64`, `.stdout: str`, `.stderr: str`) |
| `ChildProc` | Handle subproses asinkron dua arah | Dikembalikan `proc.spawn` (`.pid()`, `.write_line()`, `.read_line()`, `.wait()`, `.kill()`, dll.) |
| `UnixListener` | Listener Unix domain socket | Dikembalikan `unix.listen(path, [mode])` (`.accept([timeout_ms])`, `.close()`, `.path()`) |
| `UnixStream` | Stream koneksi Unix socket | Dikembalikan `unix.connect(path)` / `.accept()` (`.read_line()`, `.write_line()`, `.close()`) |

Konversi dasar: `str(v)`, `int(v)`, `float(v)`.

### Tipe Majemuk & Sum Type Aljabar

| Tipe | Sintaks / Contoh | Catatan |
| --- | --- | --- |
| `schema` | `schema Answer { text: str, confidence: f32 }` | Struct + kontrak validasi JSON/TOML/LLM ketat (field `Option[T]` bersifat opsional/nullable) |
| `enum` | `enum Msg { Ready(str), Exit(i64) }` | Tagged union untuk `match` exhaustive (AST rekursif via `list[Self]`/`map[K, Self]` didukung) |
| `Option[T]` | `Some(val)` / `None` | Metode: `.is_some()`, `.is_none()`, `.unwrap_or(default)` |
| `Result[T, E]` | `Ok(val)` / `Err(err)` | Metode: `.is_ok()`, `.is_err()`, `.unwrap_or(default)`, `.ok()`, `.err()` |
| `list[T]` | `var xs: list[str] = []` | List dinamis homogen; list kosong wajib bertipe eksplisit `: list[T]` |
| `map[K, V]` | `var m: map[str, i64] = { "a": 1 }` | Map kunci-nilai terurut (`K` di `str`, `i64`, `bool`); `{}` wajib anotasi |
| `Task[T]` | `let t: Task[Answer] = spawn work()` | Handle task asinkron yang diambil nilainya lewat `join(t) -> T` |
| `chan[T]` | `let ch: chan[str] = chan(8)` | Kanal FIFO bertipe (`chan([cap])` / `chan.new(T, [cap])`) untuk `spawn` & `select` |
| `fn(T1, ...) -> R` | `let add = \|x: i64, y: i64\| -> i64 { return x + y }` | Fungsi kelas satu dan closure (`\|x\| expr`, `\|\| expr`) dengan tangkapan by-value |
| `f32[...]` | `f32[Batch, D * 4]`, `f32[?N, 1536]` | Tensor `f32` berdimensi N dengan aritmetika simbolik (`+ - * /`)/boundary |

**`match` exhaustive & postfix `?`:** Cocokkan nilai `enum`, `Option[T]`, `Result[T, E]`, `bool`, `i64`, atau `str` lewat `match expr { Pola => body }` (varian terlewat ditolak statis dengan `E0310`). Di dalam fungsi bertipe `Option[T]` atau `Result[T, E]`, postfix `expr?` langsung mengembalikan `None`/`Err` ke pemanggil tanpa tertangkap `try/catch`.

---

## 4. Binding & Semantik Nilai Copy-on-Write

Mora mewajibkan deklarasi mutabilitas eksplisit dengan semantik nilai (*Copy-on-Write*):

- **Binding immutable (`let`):**
  ```text
  let lr = 0.01
  let docs = ["alfa", "beta"]
  ```
  Mengubah nilai atau isi binding `let` gagal saat compile dengan **`E0308`**.
- **Binding mutable (`var`):**
  ```text
  var count = 0
  count = count + 1

  var items: list[str] = []
  items.push("pertama")
  items[0] = "diperbarui"

  var counts: map[str, i64] = {}
  counts["hits"] = 1
  counts.remove("hits")
  ```
  `append(xs, v)` mengembalikan list baru tanpa mengubah `xs`, sedangkan `xs.push(v)`, `m[k] = v`, dan `m.remove(k)` memutasi `var` langsung dengan semantik CoW (memicu `E0308` pada `let`). Metode baca `.get(k, default)`, `.has(k)`, `.keys()`, `.values()`, dan `.len()` / `len(m)` tersedia di `let` maupun `var`.
- **Parameter fungsi selalu immutable:** Untuk memodifikasi data dari parameter di dalam body, salin ke variabel `var` lokal atau kembalikan nilai baru dan tampung kembali di pemanggil:
  ```text
  var k_cache = zeros(16, 32)
  k_cache = cache_write(k_cache, pos, k)
  ```
- **Struct literal:**
  ```text
  let res = Answer { text: "ok", confidence: 0.95 }
  ```
  Bila dideklarasikan dengan `var`, field-nya dapat diubah lewat `res.text = "selesai"`.

---

## 5. Fungsi, Ekspresi & Method `impl`

- Fungsi yang mengembalikan nilai **wajib** mencantumkan `-> ReturnType`; tanpa `->` berarti `void`.
- Cabang eksekusi yang tidak mengembalikan nilai pada fungsi non-`void` ditolak saat check (`E0310`).
- Operator: aritmetika `+`, `-`, `*`, `/` (skalar & tensor broadcasting elementwise), perkalian matriks `@`, perbandingan `==`, `!=`, `<`, `<=`, `>`, `>=`, serta logika `&&`, `||`, `!`.

### Blok `impl` & Method (`schema` dan `enum`)

Tambahkan konstruktor asosiasi dan method langsung pada `schema` atau `enum` dengan `impl Nama { ... }`:

```text
schema Counter {
    value: i64
}

impl Counter {
    fn new(start: i64) -> Self {
        return Counter { value: start }
    }

    fn get(self) -> i64 {
        return self.value
    }

    fn add(var self, delta: i64) -> i64 {
        self.value = self.value + delta
        return self.value
    }
}
```

- **Fungsi asosiasi (`Type::fn(...)`):** Fungsi di dalam `impl` tanpa parameter `self` dipanggil sebagai `Counter::new(10)`. `Self` merujuk ke tipe `schema` atau `enum` target pada anotasi tipe, struct literal, maupun path varian (`Self::Variant`).
- **Method immutabel (`self`):** Dapat dipanggil pada nilai `let` maupun `var` (`c.get()`), menerima salinan CoW baca-saja dari `self`. Nama method pengguna mendahului built-in tanpa bentrok.
- **Method mutasi (`var self`):** Wajib dipanggil pada receiver `var` (`var c = Counter::new(0); c.add(5)`, atau field/elemen list bersarang yang mutable) dan ditolak statis dengan `E0308` pada `let`. Perubahan ditulis balik (copy-in/copy-out) termasuk saat `return` awal dan propagasi `?`.
- **Method tensor simbolik:** Signature method mendukung dimensi tensor simbolik (mis. `fn forward(self, x: f32[B, 4]) -> f32[B, 2]`), diselesaikan per call site, serta berjalan identik di Interpreter, `--vm`, `--native`, dan `morac`.

### Fungsi Kelas Satu & Closure

Mora mendukung nilai fungsi kelas satu (`fn(T1, ...) -> R`) dan ekspresi lambda/closure (`|x| expr`, `|x: i64| -> i64 { ... }`, `|| expr`) dengan semantik tangkapan *by-value* di Interpreter, Register VM, Native C99 AOT (`MoraClosure`), maupun Bundler:

```text
let offset = 10
let apply = |f: fn(i64) -> i64, v: i64| -> i64 { return f(v) }
let res = apply(|x: i64| x + offset, 5) // 15
```

---

## 6. Kontrol Alur & Penanganan Error

### Percabangan & Perulangan

```text
if score > 0.8 {
    print("tinggi")
} else if score > 0.4 {
    print("sedang")
} else {
    print("rendah")
}

var i = 0
while i < 10 {
    i = i + 1
}

for item in ["a", "b", "c"] {
    print(item)
}

for step in 0..5 {
    if step == 2 {
        continue
    }
    if step == 4 {
        break
    }
    print(step)
}
```

Rentang `0..5` bersifat half-open (`0, 1, 2, 3, 4`).

### `try { ... } catch e { ... }`

Tangkap error runtime yang dapat dipulihkan tanpa tanda kurung pada `e`:

```text
try {
    let ans = llm.ask("Ringkas insiden #42", Summary)
    print(ans.text)
} catch e {
    print(e.kind + ": " + e.message)
}
```

Nilai `e.kind` yang valid:
- `"runtime"` (`E0401`): error runtime umum, filesystem (`fs.*`), atau env var hilang
- `"shape"` (`E0402`): mismatch dimensi runtime `?N` atau bentuk/axis tensor tidak valid
- `"json"` (`E0403`): payload JSON rusak atau tidak cocok dengan skema di `json.parse`
- `"toml"`: sintaks TOML tidak valid atau tidak cocok dengan skema di `toml.parse`
- `"http"` (`E0404`): kegagalan jaringan, DNS, TLS, atau HTTP di `http.*`
- `"llm"` (`E0405`): `MORA_LLM_API_KEY` tidak diset, API gagal, atau batas retry habis
- `"python"` (`E0406`): kegagalan worker Python atau validasi skema `py.*`
- `"autograd"` (`E0407`): state tape autograd tidak valid, grad tidak terlacak, atau loss non-skalar
- `"assertion"` (`E0408`): kegagalan `assert`, `assert_eq`, atau `assert_near`
- `"db"` (`E0409`): error SQLite atau vektor BLOB pada `db.*`
- `"mcp"` (`E0410`): error transport JSON-RPC MCP stdio/HTTP pada `mcp.*`
- `"proc"`: gagal menjalankan subproses, timeout, atau pipe stdio pada `proc.*`
- `"chan"`: timeout atau operasi kanal tidak valid pada `chan[T]`
- `"os"`: kegagalan kontrol OS pada `os.chmod` / `os.signal_chan` (`os.exit(code)` melewati `try/catch` untuk langsung exit)
- `"unix"`: error Unix domain socket pada `unix.*` (`UnixListener` / `UnixStream`)

*(Lihat [Native AOT, VM & C FFI](native-aot-and-vm_ID.md) untuk perilaku `try/catch` di `--vm`/`--native`.)*

---

## 7. Unit Testing Bawaan (`mora test`) & Formatting (`mora fmt`)

### Menulis Unit Test

Gunakan blok top-level `test "nama" { ... }` dengan `assert`, `assert_eq`, dan `assert_near`:

```text
import "./tiny_llm/layers.mr"

test "rms_block menjaga skala satuan" {
    let x = ones(8)
    let w = ones(8)
    let y = rms_block(x, w)
    assert(len(y.shape) == 1, "harus vektor 1D")
    assert_eq(y.shape[0], 8)
    assert_near(mean(y), 1.0, 0.001)
}
```

Jalankan test dengan state terisolasi per blok test:

```bash
mora test examples/tests_demo.mr
mora test examples/ --filter rms_block
mora test examples/tests_demo.mr --json
```

Bila assertion gagal, ia memunculkan `E0408` (`e.kind == "assertion"`), mencetak nama test beserta lokasi kegagalan, lalu tetap menjalankan test lain sebelum keluar dengan exit code non-zero.

### Formatter Kanonik

```bash
mora fmt file_sumber.mr              # rapikan file langsung di tempat (komentar tetap terjaga)
mora fmt --stdout file_sumber.mr     # cetak hasil format ke stdout (1 file)
mora fmt --check examples/*.mr       # exit 1 bila format berbeda (cocok untuk CI)
```

---

## 8. Kesalahan Paling Sering

- Jangan menulis titik koma (`;`), kata kunci `async`/`await`, atau tanda kurung di `catch (e)` (yang benar: `catch e { ... }`).
- Gunakan `i64` untuk tipe bilangan bulat (bukan `int`).
- Selalu beri tipe eksplisit pada list kosong: `var xs: list[i64] = []`.
- Jangan pernah menaruh `?N` di parameter/return `fn`; pakai simbol biasa (`f32[Batch, D]`) pada signature dan `?N` hanya di anotasi lokal `let`/`var` untuk batas runtime (lihat [Tensor, Transformer & Autograd](tensors-and-autograd_ID.md)).
- Mutasi hanya boleh dilakukan pada `var`, bukan `let` atau parameter fungsi.
