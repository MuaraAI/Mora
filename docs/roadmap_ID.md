# Roadmap Mora — 0.6.5 sampai 0.7.0

> Bahasa: [English](roadmap.md) | **Bahasa Indonesia**

Dokumen ini adalah rencana rilis kanonis dari tree **0.6.5** saat ini menuju milestone penyelesaian **0.7.0**. Bagian ini menyaring roadmap historis menjadi pekerjaan seukuran rilis. Bagian 1–2 di bawah menjelaskan produk saat ini secara jujur; Bagian 3 dipertahankan sebagai arsip fase historis. Jika arsip dan peta ini berbeda, peta ini yang berlaku.

## Rencana rilis
### Cara membaca rencana

- **Sudah tersedia:** ada di `main` atau dalam paket resmi, lengkap dengan tes atau contoh yang berjalan.
- **Sebagian:** fondasinya ada, tetapi satu atau beberapa backend, target platform, atau contoh end-to-end masih hilang.
- **Direncanakan:** ditugaskan ke rilis di bawah ini; teks fase lama adalah sumber desain, bukan bukti selesai.
- **Batas paket/FFI:** sengaja diimplementasikan melalui paket atau library native, bukan dengan memperluas inti compiler.

`0.6.5` rilis pada 2026-12-13. `0.6.4` tidak pernah ditag; gate training AI dan GPU residency-nya masih terbuka dan dibawa ke `0.6.9`. Dari `0.6.5`, langkah yang direncanakan adalah `0.6.6` (desktop), `0.6.7` (web), `0.6.8` (iOS), `0.6.9`, dan `0.7.0`, tanpa janji tanggal. Urutan eksekusi diputuskan ulang pada 2026-12-13: UI desktop native dalam `.mr` mendahului SDK web dan iOS.

### Peta rilis kanonis

| Rilis | Tema | Cakupan yang ditugaskan ke rilis | Bukti selesai |
|---|---|---|---|
| **0.6.4** | Prioritas training AI dan penutupan fondasi (tidak ditag; gate GPU residency masih terbuka, dibawa ke 0.6.9) | Training Transformer lokal di Mora, pembacaan dataset dengan batas memori, checkpoint yang bisa dilanjutkan, format tensor buatan pengguna, dan pengukuran retensi buffer pada satu backend GPU. Fondasi browser/CDP, PTY, plugin/scheduler, `fs.watch` dan utilitas desktop, inspeksi jaringan, hook frame deterministik, helper Windows, dan game server tetap dalam cakupan setelah jalur AI. | Latih model dari teks lokal, simpan checkpoint, lanjutkan training, dan evaluasi. Ekspor model, muat ulang di proses Mora baru, lalu hasilkan teks tanpa Python atau PyTorch. Format model buatan pengguna dapat dibaca dan ditulis tanpa mengubah compiler. Hasil pengukuran memori, throughput, dan kualitas bisa diulang. Tiap klaim rilis tetap perlu contoh atau tes regresi, dengan cakupan Interpreter/VM/native atau batas `E0501` yang eksplisit. |
| **0.6.5** | Bukti target Android — rilis 2026-12-13 | `--target aarch64-linux-android`/`x86_64-linux-android` melalui Android NDK (selesai); batas library JNI bersama; jembatan lifecycle aplikasi Android minimal; dasar logging, aset, clipboard, permission runtime, dan lifecycle/inset (selesai); packaging APK bertanda tangan rilis untuk distribusi langsung (selesai, AAB ditunda); satu fitur `.mr` yang terlihat yang dipanggil dari shell Android | Sudah rilis: APK yang dapat dipasang berjalan di emulator (API 34 x86_64, CI) dan perangkat arm64 fisik (Android 11), memanggil kode Mora, serta menghasilkan output yang teramati. CI mencatat versi NDK, SDK, dan emulator yang dipakai. Upgrade bertanda tangan v7→v8 mempertahankan data privat app di perangkat. |
| **0.6.6** | Runtime UI desktop, browser, dan game | UI desktop native dalam `.mr` (window, widget, input teks, fokus keyboard, dan lifecycle melalui `packages/platform/ui` resmi; dimulai 2026-12-13 di Linux X11/XWayland); memperluas `browser-engine` melampaui inline style: stylesheet `<style>`, cascade class/selector, text wrapping, event, dan mutasi DOM; menyelesaikan binding `packages/wgpu`, `packages/imgui`, text shaping, dan Tree-sitter; contoh editor/viewer native; mengintegrasikan rendering game, scene/aset, audio, dan physics melalui paket seperti Raylib/wgpu; format media/gambar yang lebih luas | Contoh editor/viewer native dalam `.mr` berjalan di desktop dengan window, input, dan lifecycle nyata (tanpa WebView). Sampel HTML yang lebih kaya ter-render secara interaktif dari pipeline, dan sampel game desktop yang dapat dimainkan memakai paket game dengan renderer dan loop input nyata. |
| **0.6.7** | SDK frontend web | Memperkuat jalur `--wasm` untuk browser melampaui eksekusi WASI saja; interop JS/DOM untuk elemen, event, dan lifecycle; embedding dan bundling aset; debugging/source map frontend; contoh routing/formulir/komponen kecil | Contoh interaktif yang ditulis dalam `.mr` berjalan di Chromium, Firefox, dan WebKit terkini tanpa lapisan aplikasi JavaScript tulisan tangan. |
| **0.6.8** | Bukti iOS dan backend langsung | `--target aarch64-apple-ios` yang menghasilkan library statis dan header C untuk shell Swift/Objective-C; alur signing/provisioning; jembatan lifecycle iOS minimal; emisi langsung Linux ELF (`x86-64`/`AArch64`), macOS Mach-O (`arm64`), dan objek Wasm bila bukti menunjukkan kebutuhan; `mora test --fast` paralel terisolasi; persiapan `mora dist` | Contoh iOS terpasang dan berjalan di simulator serta perangkat fisik. Artefak backend langsung berjalan di platformnya, atau catatan rilis secara eksplisit mempertahankan fitur terkait pada jalur C99. |
| **0.6.9** | Paritas, ekosistem, dan hardening rilis | Menurunkan perbedaan terdokumentasi Interpreter/VM/native, termasuk cleanup `defer` saat runtime error di native C99; menutup gap paritas `morac` yang tersisa; menyelesaikan pekerjaan training GPU presisi rendah dan kernel terfusi dari jalur ML; membuktikan publish, autentikasi, unduh, dan instalasi registry end-to-end pada domain publik; memperluas template, tutorial, dan contoh; memperbarui benchmark | Matriks dukungan backend yang dipublikasikan sesuai dengan perilaku teramati, round trip registry berfungsi di luar mock lokal, dan release candidate lolos gerbang verifikasi penuh pada platform yang didukung. |
| **0.7.0** | Milestone penyelesaian platform | Target freestanding/bare-metal dan dukungan linker; MMIO kernel, atomics, memory barrier, serta jembatan interrupt/asm; jalur packaging Android/iOS yang siap produksi; fondasi parsing ELF/PE/Mach-O/DEX/APK yang dapat dipakai ulang; fondasi personality multi-OS; fondasi paket 3D/CAD (`wgpu`, `imgui`, `gltf`, format gambar/HDR) | Matriks rilis mencakup contoh Linux, Windows, macOS, Android, dan iOS yang dapat dijalankan. Keterbatasan yang tersisa didokumentasikan sebagai batas produk, bukan item roadmap yang tersembunyi. |

### Prioritas 0.6.4: training AI lokal

1. **Buktikan alur training native.** Buat alur Transformer decoder-only lokal pada satu perangkat dalam `.mr`: latih dari nol, evaluasi pada data terpisah, simpan, lalu lanjutkan training. Taruh loop, pembacaan dataset dengan batas memori, dan kebijakan checkpoint di `packages/train`. Pakai AdamW dari `packages/ai/optim`. Mulai dari FP32 dan akumulasi microbatch yang dinormalisasi berdasarkan jumlah token target. Checkpoint resume memuat bobot, state optimizer, step, state RNG, dan posisi dataset. Ekspor bobot saja menghasilkan artefak terpisah.
2. **Buka pembuatan format model di Mora.** Sediakan kontrak reader/writer di tingkat paket untuk tensor bernama, shape, dtype, dan metadata berversi, dengan batas baca dan tulis. Buktikan aplikasi bisa memasang formatnya sendiri dari `.mr` tanpa mengubah compiler. Pertahankan GGUF dan SafeTensors untuk bertukar tensor yang didukung. File format kustom berisi data; kode model dan dukungan arsitektur tetap disediakan runtime.
3. **Ukur memori sebelum memilih optimasi berikutnya.** Bandingkan puncak RAM, puncak VRAM saat memakai GPU, token/detik, dan validation loss pada beban yang sama. Cek paritas loss dan gradien, lalu pilih bottleneck dari data waktu dan alokasi: loss berbasis ID token, penghitungan ulang aktivasi, atau state optimizer. Pada satu backend GPU yang berjalan di perangkat nyata, catat transfer lintas step dan sebutkan buffer training yang tetap berada di device. Jalur CPU cadangan dan emisi kode belum membuktikan retensi itu.
4. **Buktikan alur dari teks mentah.** Tokenisasi teks lokal, latih model, lanjutkan dari checkpoint, ekspor, lalu muat ulang di proses Mora baru dan hasilkan teks. Jalankan [uji penerimaan rilis ini](ai-training-benchmark-spike.md#064-release-acceptance-raw-text-to-fresh-process-inference) terpisah dari benchmark performa sintetis.
5. **Tutup celah paritas permukaan training di morac.** Kompiler self-hosting `morac` harus bisa membangun dan menjalankan program training yang sama dengan binary Rust `mora`: subset skalar `math` yang dipakai `packages/ai/optim`, pembacaan file streaming (`fs.mmap`, `fs.file_size`), anotasi `json.parse` non-literal dan skalar plus `json.stringify`, `gguf.save`/`gguf.set_meta`, `crypto.keccak256`, namespace `time` yang belum ada, client `http`, dan sisa permukaan `bytes` (varint, base64, concat). Terbitkan matriks dukungan backend berbasis probe untuk sisa stdlib di milestone yang sama; paritas yang lebih luas (sintaks konkurensi, `net`/`db`/server HTTP, interpreter/VM/LSP di morac) tetap di 0.6.9. Rencana, celah terukur, dan gate: [rencana paritas morac](morac-parity-plan.md).

Target 0.6.4: pengguna bisa melatih dan melanjutkan training Transformer yang didukung tanpa memasang Python atau PyTorch. PyTorch boleh jadi pembanding independen saat benchmark. Paritas seluruh framework, training terdistribusi, dan klaim kecepatan atau memori di luar beban yang sudah diukur berada di luar target rilis ini. Training presisi rendah, kernel terfusi lanjutan, dan eksperimen model besar dilanjutkan di jalur ML 0.6.9.

Pekerjaan dimulai dari [spike benchmark training AI](ai-training-benchmark-spike.md).

### Platform native self-hosted

Mulai dari [preview native Linux x86_64](../packaging/README_ID.md#coba-preview-native-morac) setelah stack Tier A 0.6.4 masuk `main`. Selama preview, `mora build --native` tetap jadi jalur default. Urutan kerja di bawah ini tidak mengubah nomor rilis di atas dan tidak menunggu bukti GPU residency.

| Gate | Kapan mulai dan apa buktinya |
|---|---|
| **P0: `morac` jadi jalur utama build native** | Mulai dari arsip opt-in. Sebelum mengganti default pada suatu target, verifikasi seed yang dipin dan fixed point, jalankan [korpus kompatibilitas](../compiler/corpus/README.md) serta fixture training lewat compiler hasil self-build, lalu buktikan seed lama bisa membangun compiler yang dapat mengompilasi fitur baru khusus `.mr`. Publikasikan [matriks dukungan](morac-support-matrix.md) serta [default dan rollback per target](native-compiler-defaults.md). Mode legacy tetap eksplisit, tanpa fallback diam-diam. Compiler C dan linker host tetap dipakai. |
| **P1: Layanan AI native** | Mulai setelah preview masuk `main`, sambil menguji kompatibilitas P0. Bangun satu endpoint inferensi CPU yang mengalirkan hasil. Buktikan putusnya klien menghentikan inferensi dan membebaskan slot worker, antrean dan memori tetap terbatas, serta shutdown menuntaskan atau membatalkan pekerjaan aktif dalam batas waktu. Tambah SQLite atau router kedua saat ada pemakai yang membutuhkannya. |
| **P2: Host Android (0.6.5)** | **Status: spike ABI terbukti.** APK debug memanggil kode `.mr` di emulator API 34 dan perangkat fisik RMX2195 (Android 11, arm64); pembatalan, tidak ada update UI setelah dispose, deadline/status ABI v1, logging/aset/permission host, dan pemakai `.mr` kedua yang independen sudah terverifikasi ([bukti](android-abi-spike.md)). 0.6.5 rilis pada 2026-12-13, termasuk packaging APK bertanda tangan rilis untuk distribusi langsung; packaging AAB/Google Play tetap ditunda. Arah fondasi mobile adalah NativeActivity/native_app_glue tanpa Java/Kotlin aplikasi ([desain](mobile-foundation.md)); Activity Java hanya harness ABI. |
| **P3: Host desktop dan iOS (0.6.6 desktop, 0.6.8 iOS)** | Desktop dulu: satu app desktop `.mr` yang sudah dipaketkan dengan window, input, dan lifecycle nyata (dimulai dengan `packages/platform/ui` di Linux). Pakai ulang hanya kontrak host Android yang terbukti cocok lintas target untuk iOS, dan uji app iOS di simulator serta perangkat saat Mac tersedia. |
| **P4: SDK browser (0.6.7)** | Pakai adapter host khusus browser. Buktikan event form dan fetch dari `.mr`, dengan source map, di browser yang ditetapkan. Pekerjaan ini bisa berjalan tanpa menunggu iOS dan desktop. WASI dan backend web native punya kontrak terpisah. |

### Backlog AI setelah spike training

Urutan di bawah ini untuk spike lanjutan di luar syarat rilis 0.6.4. Mulai dari satu model atau provider sungguhan per jalur. Catat runtime yang dipakai.

| Urutan | Gap | Bukti pertama |
|---|---|---|
| 1 | System One / Jev | Uji satu tugas routing bertipe lewat endpoint khusus Jev. Catat asal skor secara terpisah dari jalur chat completions. Biarkan skor yang tidak tersedia tetap tidak diketahui. Ukur macro-F1, Brier score, tingkat kesalahan pada cakupan yang diukur, dan latensi p95 pada input Indonesia berlabel. |
| 1 | Embedding dan retrieval lokal | Muat dan jalankan satu encoder multibahasa lewat runtime lokal sungguhan. `llm.embed` saat ini memakai HTTP. Kunci versi model, preprocessing query/dokumen, pooling, dan normalisasi. Ukur Recall@k, nDCG@k, dan puncak RAM pada pencarian top-k eksak untuk kueri Indonesia sebelum menambah indeks aproksimasi. |
| 2 | STT | Transkripsikan WAV secara offline lewat backend speech sungguhan. Ukur word error rate pada audio Indonesia berlabel, rasio waktu proses terhadap durasi audio, dan puncak RAM. Uji event parsial dan final saat masuk ke streaming. |
| 2 | TTS | Hasilkan WAV yang bisa diputar dari teks Indonesia, termasuk angka, secara offline. Periksa izin distribusi model suara terpisah dari lisensi engine dan ukur waktu hingga audio pertama. |
| 3 | Voice realtime | Rangkai mikrofon, deteksi aktivitas suara, STT, respons agent, TTS, dan playback. Ukur latensi p95 dari awal hingga akhir dan pastikan playback berhenti saat pengguna menyela. |
| 3 | ML klasik dan IoT Linux | Latih classifier sensor kecil di Mora, ekspor, dan jalankan secara offline di Linux ARM64. Fit preprocessing hanya pada data training. Ukur macro-F1 pada data uji, latensi inferensi p95, dan RAM di perangkat. |
| 4 | TinyML / mikrokontroler | Setelah target bare-metal terbukti jalan, uji satu model terkuantisasi di papan yang disebutkan. Catat operator, ukuran arena tetap, total RAM/flash, dan latensi. Kompilasi object freestanding saja belum cukup. |

### Primitif bahasa untuk beban kerja gambar/OCR

Pekerjaan lanjutan terurut dari analisis gap OpenCV/ddddocr 2026-12-11, diukur terhadap repo ini. Ini tidak menambah gate rilis 0.6.4. Target konsolidasi yang dinilai adalah satu binary kecil — decode gambar, preprocess, inferensi ONNX, decode CTC — bukan porting OpenCV: stack OCR referensi hanya menyentuh ~22 simbol `cv2`, dan jalur teks default-nya butuh resize, grayscale, normalisasi, plus satu runtime inferensi.

| Urutan | Primitif atau paket | Bukti pertama |
|---|---|---|
| P0 | `ffi.callptr` — memanggil function pointer hasil `ffi.dlsym` dari checker + codegen | Binding `.mr` murni memanggil entri vtable ORT dan mengembalikan nilai (hari ini: `E0307`) |
| P0 | Tensor integer (elemen `i64`/`i8`/`u8`) | Tensor indeks ONNX `Shape`/`Gather`/`Reshape` menyimpan nilai eksak tanpa simulasi `list[i64]` |
| P1 | Varian f64 `math.*` (tipenya sudah ada; builtin-nya f32-only) | Kernel geometri cocok dengan referensi f64 dalam toleransi |
| P1 | `inflate`/`deflate` mentah (hari ini hanya container gzip) | Stream IDAT PNG ter-inflate menjadi byte referensi |
| P1 | Perluas `packages/net/protobuf` untuk mem-parsing graf, atribut, dan initializer ONNX | Model kelas `common.onnx` termuat dengan node bernama sesuai urutan teramati |
| P2 | `packages/media` tumbuh dengan decode PNG/JPEG plus subset OpenCV terukur (resize, grayscale, threshold, morphology, Canny, contour, template match) | Golden test: tensor preprocess Mora cocok dengan referensi Python pada 20 gambar captcha |
| P2 | Inferensi ONNX nyata untuk set operator terbatas (~20 op), menggantikan scaffold `packages/ai/onnxruntime` | Teks OCR end-to-end cocok dengan stack referensi pada gambar yang sama; footprint terukur, bukan estimasi |

Sampai P2 landed, `packages/ai/onnxruntime` adalah scaffold khusus schema tanpa binding `extern fn`; perlakukan sebagai belum terimplementasi dan gunakan C shim kecil lewat `--link` untuk kebutuhan inferensi produksi apa pun.

### Backlog kategori

| Kategori | Status di 0.6.5 | Target | Bukti yang masih diperlukan |
|---|---|---|---|
| Bahasa inti, checker, `morac`, VM, dan backend native desktop/server | Sudah tersedia | Hardening 0.6.9 | Lulus paritas penuh dan cleanup runtime error native |
| Runtime backend, daemon, HTTP, SQLite, MCP, dan AI agent | Sudah tersedia | Penutupan 0.6.9 | Item otomasi/control plane yang tersisa dan contohnya |
| Tensor, autograd, format model, serta inferensi/training | Sebagian | 0.6.9 | Training dari teks, resume, evaluasi, dan generasi setelah muat ulang hanya dengan Mora; format buatan pengguna lolos baca-tulis; benchmark dengan batas memori; retensi buffer pada satu backend GPU terverifikasi (gate 0.6.4, masih terbuka) |
| Backend web dan SSR | Sudah tersedia | Frontend di 0.6.7 | Contoh frontend `.mr` yang berjalan di browser |
| Browser engine/viewer | Fondasi | 0.6.6 | Stylesheet, selector, tata letak teks, event, dan mutasi DOM |
| UI desktop dan editor native | Fondasi melalui `webview`, `raylib`, `ui-layout`, dan `packages/platform/ui` native `.mr` (window/tombol/text field Linux X11) | 0.6.6 | Contoh editor/viewer native lengkap dan packaging rilis |
| Fondasi game | Starter plus binding Raylib | 0.6.6 | Game yang dapat dimainkan dengan renderer, aset, audio, input, dan physics terintegrasi |
| Android | Selesai: APK debug dan bertanda tangan rilis terbukti di CI emulator dan arm64 fisik | 0.6.5 (rilis) | Sisa: packaging AAB |
| iOS | Target direncanakan | 0.6.8 | Bukti integrasi `.a`/header di simulator dan perangkat fisik |
| Freestanding/kernel dan fondasi multi-OS | Direncanakan | 0.7.0 | Contoh bare-metal dan personality yang boot atau berjalan di host terdokumentasi |
| Paket, registry, dan ekosistem developer | Sebagian | 0.6.9 | Round trip registry publik, template, dan contoh yang dapat dipakai eksternal |

Heading historis Fase 8 menulis `v0.7 - v1.0`. Untuk perencanaan, deliverablenya kini ditugaskan ke milestone penyelesaian `0.7.0` di atas. Batas inti yang eksplisit tidak berubah: jangan memfork Chromium/Gecko, jangan membangun ulang stack UI GPU lengkap di dalam inti compiler, dan jangan menjanjikan dukungan firmware MCU bare-metal `no_std` tanpa alokator OS.

---

## 1. Skenario Terbaik untuk Mora v0.4.0 Saat Ini

1. **AI Agent CLI Cepat, MCP Server, Ekstraktor JSON Ketat & Gateway Edge:**
   - Binary bundle tunggal (`mora build`) kini berukuran **`~3.74 MiB`** dengan `mora-rt` penuh (`3,917,344 B`) atau **`~1.20 MiB`** (stub `1,258,424 B` / bundle `1,258,853 B`, **`72.9%` lebih kecil** dari CLI penuh `4,645,408 B`) lewat `--slim` / `--no-default-features`, disertai cold-start MCP IDE `6.03 ms` dan Peak RSS `~6.4 MiB` (`6.94 ms` di baseline Suite 1), jauh mengungguli `bun --compile` (`109.2 MB`), Node (`~79–104 MiB` RSS), serta Python (`~14–60 MiB` RSS).
   - Validasi JSON schema ketat + retry otomatis (`llm.ask(prompt, Schema)`), SSE token streaming (`llm.stream`), konkurensi tanpa `async`/`await` (`spawn`/`join`), pool koneksi HTTP/1.1 keep-alive, `http.serve` multi-worker, SQLite WAL + store vektor `f32` tersemat (`db.*`), serta MCP server `mcp.*` memangkas drastis boilerplate (`44–92 LOC` vs `166–366 LOC`) tanpa dependensi eksternal.
2. **Binary Inferensi Tensor, Autograd & GGUF Offline (`--native`, `--gpu`):**
   - `mora build --native` mengkompilasi MLP, Transformer, alur method `impl`, loop training autograd, serta loader `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K` (`Q4_K_M`)/`Q6_K` GGUF menjadi ELF mandiri **`~49.2–74 KiB`** yang hanya menautkan `libc`/`libm`/`libpthread` sistem (atau executable Win32 `_beginthreadex` native di Windows melalui `cl`/`clang`/`gcc`/`MORA_CC`).
   - Menambahkan `--gpu` (`auto` / `vulkan`) menurunkan subgraf terfusi `MatMul + Bias + Aktivasi` (`GPU_MATMUL_FUSED`) dan operasi tensor ke shader compute SPIR-V Vulkan 1.0 secara live (`~63.2 KiB` ELF, nol dependensi `<vulkan/vulkan.h>` lewat dynamic loading `libvulkan.so.1`, dengan fallback otomatis CPU AVX2/NEON saat `MORA_GPU=0` atau tanpa GPU), sementara `--gpu=cuda` / `--gpu=metal` / `--emit-gpu` menghasilkan kernel dan runtime CUDA C++ serta Metal.
   - Berkat GEMM *cache-blocked* multi-core `pthread` + AVX2/FMA (atau ARM NEON) serta reset Arena O(1) per iterasi, `--native` mengungguli Mojo 1.2 SIMD 1-thread, NumPy OpenBLAS, Julia cold JIT, dan PyTorch CPU pada komputasi MLP dense sambil menjaga jaminan shape compile-time (`E0301`–`E0304`).
3. **Kernel Aman-Shape yang Diekspor ke C & Python (`--shared`):**
   - Tulis kernel matriks dan Transformer dengan pengecekan dimensi di `.mr`, lalu ekspor ke `.so` + `.h` (`--shared --emit-header`) untuk dipanggil langsung dari C, Rust, atau Python `ctypes`.
4. **Alur Kerja AI-Coding-Agent-First:**
   - Referensi ringkas (`SKILL.md`), diagnostik JSON mesin (`--json`, `E0101`–`E0501`), serta server LSP 3.17 (`mora lsp`) memungkinkan coding agent menangkap bug dimensi sejak tahap `mora check` (lulus 5/5 tugas evaluasi buta).

---

## 2. Keterbatasan Jujur v0.4

- **Cakupan Komputasi GPU:** Vulkan 1.0 Compute (`--gpu=vulkan` / `--gpu=auto`) mengeksekusi kernel GPU secara live untuk `GPU_MATMUL_FUSED`, `MatMul` 2D@2D, dan operasi elemen berbentuk sama; `--gpu=cuda` dan `--gpu=metal` memancarkan source runtime `.cu` / `.mm` serta kernel `--emit-gpu` (kompilasi host membutuhkan NVIDIA `nvcc` atau Metal SDK macOS). Training multi-GPU terdistribusi dan serving LLM skala besar tetap lebih tepat di PyTorch, JAX, atau engine inferensi khusus.
- **Pemisahan Interpreter vs Native (`E0501`):** `llm.*`, `http.sse`, `toml.parse`, `py.*`, `gguf.save`, `proc.spawn`/`ChildProc`, `os.signal_chan`, dan `try`/`catch` berjalan di Interpreter/Bundler (`E0501` di `--vm`/`--native`), sementara `str.*`, `list[T]`, `map[K, V]`, `for-in`, `schema` penuh, `enum` (termasuk AST rekursif via `list[Self]`/`map[K, Self]`), blok/method `impl` (`Type::fn`, `self`, `var self`), `Option[T]`, `Result[T, E]`, `match` exhaustive, operator postfix `?`, `fs.*`, `os.{args, exit, pid, chmod}`, `proc.run`/`ProcResult`, `io.{eprint, read_line}`, `time.*`, `crypto.*`, `json.*`, `db.*`, `l2_norm`/`cosine_sim`/`topk`, `mcp.*`, `http.{serve, get, post, get_json, request}`, `spawn`/`join`, `chan[T]`/`select`, `sync.mutex`/`Mutex[T]`, `unix.*`, dan FFI C-ABI (`extern fn`, `Ptr`, `ffi.*`, `[native]`) dikompilasi langsung ke C99 mandiri lewat `--native`.
- **Cakupan Orkestrasi Daemon & Sistem (Fase 4 Selesai):** Tahap 0.1 (`map[K, V]`, `proc.run`, `os.args`/`os.exit`, byte `str`), Tahap 0.2a (`--native` C99 untuk `str.*`, `list[T]`, `for-in`, dan `schema` penuh), Tahap 0.2b (`--native` C99 untuk `map[K, V]`, `fs.*`, `os.{args, exit}`, `proc.run`, dan `io.{eprint, read_line}`), Tahap 0.2c (`--native` C99 untuk `enum`, `Option[T]`, `Result[T, E]`, `match` exhaustive, dan postfix `?`), Tahap 1 (`compiler/`, kompiler *self-hosting* `morac` murni `.mr` dengan bootstrap *fixed-point* 3 tahap), Tahap 2a (pengecek shape tensor simbolik `E0301`-`E0305`, kernel NN/Transformer, autograd reverse-mode, dan reader GGUF `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K` di dalam `morac`), Tahap 2b (`morac fmt`, `morac test`, `morac run`, dan resolusi dependensi `path` + `git` `mora.toml`/`mora.lock` di 13 modul `.mr`), Tahap 2c (paritas `morac` untuk literal integer `0o`/`0x`, `os.pid()`/`os.chmod()`, dan resolusi dependensi registry jarak jauh `mora-pkg-v1` dengan verifikasi SHA-256 serta cache offline), Tahap 3a (`proc.spawn` / `ChildProc` pipe stdio baris demi baris non-blocking, timeout, dan `kill()` process-group), Tahap 3b (`chan[T]` kanal bertipe + `select` *cancel-safe* adil), Tahap 4a (`os.{chmod, pid, signal_chan}` & Unix domain socket `unix.*`), Tahap 4b (`http.request`, `http.sse`, header `Request`/`Response`), Tahap 4c (tool calling multi-turn `llm.chat`, `toml.parse`, dan dekode `Option[T]` JSON/TOML), serta Tahap 4d (`mora publish` / `mora pkg publish`, `mora pkg add --version [--registry]`, dan verifikasi cache/lockfile SHA-256 `mora-pkg-v1`) seluruhnya sudah selesai.

---

## 3. Status Roadmap & Peningkatan Berikutnya

### Fase 1: AI Second Brain, First-Class MCP Server & Stdlib Produksi Agent (Selesai)
- **Selesai: Primitif MCP Server Kelas Satu (`mcp.*` & `io.*`):** Server `mcp.tool`, `mcp.serve_stdio`, dan `mcp.serve_http` bawaan (`src/mcp.rs`) dengan generasi `inputSchema` JSON otomatis dari definisi `schema` Mora, ditambah `io.read_line` dan `io.eprint`.
- **Selesai: Retrieval Vektor Top-K & Cosine Similarity:** Builtin `topk(scores, k)`, `l2_norm`, dan `cosine_sim` (`src/tensor.rs`) serta indexing tensor 1D `scores[idx]`.
- **Selesai: SQLite Tersemat & Store Vektor BLOB (`db.*`):** Database WAL `rusqlite` tersemat beserta store vektor `f32` (`db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` di `src/db.rs`).
- **Selesai: Stdlib Teks, Direktori & Waktu Knowledge Vault:** `str.*` (`split`, `contains`, `starts_with`, `ends_with`, `lower`, `upper`, `trim`, `replace`, `slice`, `join`), `fs.{list_dir, mkdir, remove, is_dir}`, dan `time.{now_ms, sleep_ms}`.
- **Selesai: SSE Token Streaming, Keep-Alive Pool HTTP & Server Multi-Worker:** Streaming inkremental `llm.stream` (stdout + callback + `spawn`/`join` + fallback `https://`), pool soket HTTP/1.1 keep-alive klien (`MAX_IDLE_PER_HOST = 8`, `TTL 30s`), serta multi-worker `http.serve` & `mcp.serve_http` (`workers: i64` atau `MORA_HTTP_WORKERS`) dengan loop keep-alive persisten (`src/runtime.rs`, `src/interpreter.rs`).
- **Selesai: Benchmark Suite #3 (AI Second Brain + MCP Server):** Komparasi 5 bahasa / 8 target ([`examples/compare/mcp/README_ID.md`](../examples/compare/mcp/README_ID.md)) dengan cold-start `6.03 ms` dalam `92` baris kode dan paritas Top-K `100%`.

### Fase 2: GGUF K-Quant, Autograd Native & Backend GPU via Mora IR (Selesai)
- **Selesai (Sprint 1): Kernel K-Quant GGUF (`Q4_K` / `Q4_K_M` & `Q6_K`):** Dekuantisasi dan encoding *super-block* 256-elemen akurat di Rust (`src/gguf.rs`), Bytecode VM (`--vm`), dan C99 AOT kondisional (`src/codegen_native.rs`).
- **Selesai (Sprint 1): Autograd Terkompilasi (`--vm` & `--native`):** Menurunkan primitif `autograd.*` dan literal `json.parse("<lit>", f32[...])` ke Mora IR (`src/ir.rs`), Arena Planner (`src/arena_planner.rs`), Bytecode VM (`src/vm.rs`), dan `C99_AUTOGRAD_RUNTIME` kondisional (`src/codegen_native.rs`) dengan reset tape O(1) lintas epoch (`examples/train_xor.mr` konvergen identik di ketiga backend).
- **Selesai (Sprint 2): GPU Offloading (Vulkan Compute / CUDA / Metal) via Mora IR (`src/gpu.rs`):** Memfusikan subgraf `MatMul + Bias + Aktivasi` (`GpuMatmulFused`) di Mora IR, menyematkan shader compute SPIR-V 1.0 tervalidasi bersama runtime dinamis `libvulkan` tanpa header & buffer device persisten (`--gpu=vulkan` terverifikasi live di Intel HD Graphics 520 dengan paritas fallback CPU `MORA_GPU=0`), serta menghasilkan kernel & runtime CUDA (`.cu`) dan Metal (`.metal`/`.mm`) (`--gpu=cuda`, `--gpu=metal`, `--emit-gpu`).

### Fase 3: Pemisahan Runtime Ramping, Manifest Paket & LSP Lanjutan (Selesai)
- **Selesai (Sprint 1): Binary Bundle Terpisah `mora-rt` (`--slim`, `--runtime`):** Memisahkan `clap`, `lsp.rs`, `fmt.rs`, `codegen_native.rs`, `gpu.rs`, `ir.rs`, `arena_planner.rs`, dan `vm.rs` ke target opsional `src/bin/mora_rt.rs`, menghasilkan stub penuh `3,917,312 B` (~3.74 MiB, dengan TLS + SQLite) dan stub ultra-ramping `1,258,424 B` (~1.20 MiB, `73.5%` lebih kecil dari `mora` `4,751,424 B`) dengan `--no-default-features`.
- **Selesai (Sprint 1): Manajer Paket & Manifest Native (`mora.toml` / `mora.lock`):** Menambahkan `mora init`, `mora pkg {list, check, add, lock}` (parser TOML murni Rust + SHA-256 lockfile deterministik di `src/manifest.rs`), import paket bernama (`import "pkg"` / `import "pkg/sub"`) mendampingi `./path.mr`, serta resolusi entry default lewat `mora.toml`.
- **Selesai (Sprint 2): Fitur Lanjutan LSP 3.17 (`src/lsp.rs`):** Menambahkan `references`, `prepareRename`/`rename` lintas file (aman shadowing lokal + lintas workspace `fn`/`schema`), `workspace/symbol`, lompat definisi ke `import "pkg"`, *code action* quick-fix (`E0301`–`E0304`, `E0308`), dan `semanticTokens` penuh selaras [`DESIGN_ID.md`](../DESIGN_ID.md).

### Fase 4: Orkestrasi Sistem & Daemon (`v0.3` Selesai)
Memperluas Mora dari AI agent & server MCP menjadi *toolchain* bootstrap mandiri dan orkestrator daemon/subproses:
1. **Tahap 0.1 (Selesai di `main`): Bootstrap & Primitif Inti OS (`map[K, V]`, `proc.run`, `os.*`, Byte `str`):** Menambahkan `map[K, V]` CoW terurut (kunci `str`/`i64`/`bool`, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, `json.parse`/`stringify`), `ProcResult` & `proc.run(cmd, args, [env])` sinkron, `os.args()` / `os.exit(code)` (tak tertangkap `try/catch`), penerusan argumen terpadu di `mora run ... -- <args>` maupun bundle, serta `str.byte_at`/`str.from_byte`.
2. **Tahap 0.2a (Selesai): AOT Native C99 untuk `str.*`, `list[T]`, `for-in` & `schema` Penuh (`src/ir.rs`, `src/codegen_native.rs`, `src/arena_planner.rs`):** Menambahkan `C99_SYS_RUNTIME` kondisional (nol overhead saat tak dipakai) meliputi `list[T]` CoW, `for item in xs`, mutasi rantai `s.items[i].field = v`, kesetaraan struktural `==`/`!=`, format tampilan identik `Value::Display`, pengurutan struct topologis, serta seluruh 12 fungsi `str.*` pada executable `--native`.
3. **Tahap 0.2b (Selesai): AOT Native C99 untuk Subset OS/Proses/Map Kompiler (`src/ir.rs`, `src/codegen_native/`, `src/arena_planner.rs`, `src/vm.rs`, `src/diagnostic.rs`):** `MoraMap` CoW terurut (kunci `str`/`i64`/`bool`, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, mutasi CoW wadah bersarang & schema), `C99_OS_RUNTIME` kondisional (`fs.*`, `os.{args, exit}`, `io.{eprint, read_line}`, `proc.run` POSIX + `ProcResult` dengan pipe `poll()` simultan & `env` kustom), serta penjaga `E0501` bersih di `--vm`.
4. **Tahap 0.2c (Selesai): AOT Native C99 untuk `enum` / `Option[T]` / `Result[T, E]` / `match` Exhaustive & Operator Postfix `?` (`src/parser.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/ir.rs`, `src/codegen_native/`, `src/fmt.rs`, `src/lsp/`):** Menambahkan propagasi postfix `?` lintas backend (melewati `try/catch`) dan dukungan C99 native penuh untuk enum AST rekursif (`list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, `match` exhaustive, helper CoW struktural (`mora_mark_shared_*`/`mora_eq_*`/`mora_fmt_*`), promosi `Tensor` ke `g_mora_sys_arena`, serta penolakan siklus by-value langsung dan penjaga `--vm` dengan `E0501`.
5. **Tahap 1, Tahap 2a, Tahap 2b & Tahap 2c (Selesai): Kompiler Mora *Self-Hosting* `morac` (`compiler/`, `tests/integration.rs`):** Membangun kompiler Mora mandiri 13 modul (`token.mr`, `lexer.mr`, `ast.mr`, `parser.mr`, `manifest.mr`, `loader.mr`, `shapes.mr`, `checker.mr`, `runtime_c.mr`, `runtime_tensor_c.mr`, `codegen_c.mr`, `fmt.mr`, `main.mr`) yang dikompilasi lewat `mora build --native`, mereplikasi dirinya identik byte-per-byte (`stage2.c == stage3.c`) dalam bootstrap 3 tahap, mengkompilasi langsung tensor (`f32[...]` + aljabar simbolik `E0301`-`E0305`), kernel NN/Transformer, autograd reverse-mode (`examples/train_xor.mr`), dan GGUF terkuantisasi (`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K`, `examples/tiny_llm`) lewat `morac_stage2` (`p21_`), menyediakan `morac fmt`, `morac test` terisolasi, `morac run`, dan resolusi dependensi `mora.toml`/`mora.lock` `path` + `git` (`p22_`), serta mencapai paritas Tahap 2c untuk literal `0o`/`0x`, `os.pid()`/`os.chmod()`, dan resolusi dependensi registry `mora-pkg-v1` dengan verifikasi SHA-256 lockfile dan cache offline (`p30_`).
6. **Tahap 3a (Selesai): Manajemen Pipe Dua Arah Subproses (`proc.spawn` & `ChildProc`):** Menambahkan pipe `stdin`/`stdout`/`stderr` baris demi baris non-blocking (`pid`, `is_alive`, `write`, `write_line`, `close_stdin`, `read_line`, `read_stderr_line`, `try_read_line`, `wait`, `kill`), batas timeout, pembersihan `kill()` / `Drop` process-group tanpa `unsafe`, bundel V2, hover/completion LSP 3.17, dan penjagaan `E0501` pada `--vm`/`--native` (`p23_`).
7. **Tahap 3b (Selesai): Kanal Konkurensi Multi-Sumber (`chan[T]` & `select`):** Menambahkan kanal FIFO bertipe (`chan([cap])`, `chan.new(T, [cap])`, `.send`, `.try_send`, `.recv([timeout_ms])`, `.try_recv`, `.close`, `.is_closed`, `.len` / `len(ch)`) dengan *backpressure* `tokio::sync::Notify` *cancel-safe* serta `select` *round-robin* untuk kanal, pipe `stdout`/`stderr` `ChildProc`, `timeout(ms)`, dan `default`, plus tag codec bundel V2 (`19`/`15`/`18`), formatter, docs/completion LSP 3.17, serta penjagaan `E0501` (`p24_`).
8. **Tahap 4a (Selesai): Kontrol OS, Sinyal & Unix Domain Socket (`os.{chmod, pid, signal_chan}` & `unix.*`):** Menambahkan literal `0o`/`0x`, `os.pid()` / `os.chmod(path, mode)` pada Interpreter/Bundler/C99 `--native`, `os.signal_chan(signals)` bebas `unsafe` (`SIGINT`, `SIGTERM`, `SIGHUP`, `SIGUSR1`, `SIGUSR2`) lewat `tokio/signal`, dan `UnixListener`/`UnixStream` (`unix.listen`, `unix.connect`, `.accept([timeout_ms])`, `.read_line([timeout_ms])`, `.write`, `.write_line`, `.close`, `.path`, plus integrasi `select` *cancel-safe*), tag codec V2 (`20`/`21`/`16`/`17`/`5`), docs/completion LSP 3.17, serta penjagaan `E0501` (`p25_`).
9. **Tahap 4b (Selesai): Header Kustom HTTP & Klien SSE Generik (`http.request`, `http.sse`, `Response.headers`):** Menambahkan `HttpResponse.headers: BTreeMap<String, String>`, `http.request(method, url, [headers], [body], [timeout_ms]) -> Response` (validasi method/CRLF, sensor header sensitif, kembalikan status 3xx/4xx/5xx langsung, dukung `--slim`), `http.response(status, ct, body, [headers])`, `Request.headers` / `Response.headers` / `Response.header(name)`, dan `http.sse(url, [headers], [body], [method]) -> chan[map[str, str]]` berstandar WHATWG dengan penutup koneksi *cancel-safe* saat `events.close()`, docs/completion LSP 3.17, serta penjagaan `E0501` (`p26_`).
10. **Tahap 4c (Selesai): Tool Calling Multi-Turn & Stdlib TOML (`llm.chat`, `toml.parse`, `Option[T]` JSON/TOML):** Menambahkan parser TOML 1.0 murni Rust (`toml.parse(raw, TargetType)` di [`src/manifest.rs`](../src/manifest.rs)), dukungan field opsional `Option[T]` pada `schema_to_json_schema`/`json_value_to_mora_value`, `llm.chat(messages, [tools], [options]) -> map[str, str]` dengan tool calling berbasis schema/JSON, docs/completion LSP 3.17, serta penjagaan `E0501` (`p27_`).
11. **Tahap 4d (Selesai): Registry Paket Jarak Jauh (`mora publish`, `mora pkg add --version`):** Menambahkan bundler/unpacker paket `mora-pkg-v1` deterministik (`src/manifest.rs`) dengan perlindungan path-traversal/ukuran serta verifikasi SHA-256 kanonik bundel di `mora.lock`, cache lokal offline (`MORA_PKG_CACHE` / `~/.mora/pkg/registry`), transport HTTP (`MORA_REGISTRY_URL`, `MORA_REGISTRY_TOKEN`), dan `mora publish` / `mora pkg publish` (`--dry-run`, `--no-verify`, `--json`, `p28_`).

---

### Fase 5: Ekosistem, Pengalaman Developer & Ergonomi Bahasa (`v0.4` Selesai)
Melanjutkan kapabilitas inti Fase 1-4 untuk mempercepat pembuatan proyek nyata, kesiapan produksi registry, serta paritas Windows native:
1. **Prioritas 1 (Selesai): Preset `mora init --template` & Modernisasi CI Node 24 (`src/manifest.rs`, `src/cli.rs`, `.github/workflows/`, `tests/integration.rs`):** Menambahkan flag `--template <default|agent|mcp|daemon|tensor>` yang langsung menghasilkan proyek `mora.toml` + `src/main.mr` terformat kanonik (`mora fmt --check`) lengkap dengan blok `test` untuk AI agent, server MCP, daemon sistem (`select` + `chan[T]` + `os.signal_chan` + `toml.parse`), dan tensor native terverifikasi shape (`p31_`), serta menaikkan workflow GitHub Actions (`checkout@v5`, `setup-node@v5`, `upload-artifact@v6`, `download-artifact@v7`, `github-script@v8`) ke Node 24.
2. **Prioritas 2 (Selesai): Paket Produksi `mora-registry` (`registry/`):** Menambahkan `registry/Dockerfile`, unit `systemd` (`registry/deploy/mora-registry.service`), pembatas `max_body_bytes` (`413`) serta rate limit publish per 60 detik (`429` + `Retry-After`), dan halaman indeks HTML/JSON di `GET /` (`registry/src/web.mr`, `p29_`).
3. **Prioritas 3a (Selesai): Threading Win32 Native & Driver Compiler C Windows (`src/codegen_native/`):** Mengganti `<pthread.h>`/`<unistd.h>` tanpa syarat di [`preamble.c`](../src/codegen_native/runtime/preamble.c) dengan guard `_WIN32` (`_beginthreadex`, `InitOnceExecuteOnce`, `__declspec(dllexport)`) vs POSIX, serta memperbarui `driver.rs` untuk mendeteksi otomatis `cl` (MSVC), `clang`, `gcc`, atau `MORA_CC` dengan flag platform yang sesuai.
4. **Prioritas 3b (Selesai): Ergonomi Bahasa `v0.4.0` (`impl` & Method pada `schema` / `enum`):** Menambahkan blok `impl Target { ... }` yang mendukung fungsi asosiasi (`Type::fn(...)`), method immutabel (`fn m(self, ...)`), method mutasi (`fn m(var self, ...)` dengan write-back copy-in/copy-out pada field bersarang, elemen list terindeks, `return` awal, dan postfix `?`), resolusi `Self`, nama method bebas bentrok dengan built-in, serta unifikasi dimensi tensor simbolik (`f32[B, ...]`) di seluruh Lexer, Parser, Checker, Interpreter, Bundler V2, IR/Arena Planner/GPU/Bytecode VM, C99 AOT native, Formatter, LSP 3.17, dan `morac` *self-hosted* (`p32_`).
5. **Prioritas 4 (Homebrew Aktif / AUR Siap Publish): Kanal Distribusi Publik:** Menerbitkan [`MuaraAI/homebrew-tap`](https://github.com/MuaraAI/homebrew-tap) (`brew install muaraai/tap/mora` via [`packaging/homebrew/mora.rb`](../packaging/homebrew/mora.rb) `v0.4.0`) serta menghasilkan & memverifikasi [`packaging/arch/PKGBUILD`](../packaging/arch/PKGBUILD) + [`packaging/arch/.SRCINFO`](../packaging/arch/.SRCINFO) lewat `makepkg` untuk AUR `mora-bin` (siap push ke SSH AUR).
6. **Prioritas 5 (Selesai): Primitif Stdlib Server Produksi & Second-Brain (Persiapan `v0.5`):** Menambahkan `crypto.{sha256, ct_eq, random_hex, uuid4}` (SHA-256 + `getrandom` murni Rust), `time.now_iso()`, `http.query_param(query, key) -> Option[str]`, `mcp.dispatch_jsonrpc(body, name, ver) -> str` untuk server satu port REST + auth + MCP di `http.serve`, serta pemuatan vektor terseleksi `db.load_vecs_by_keys(path, table, keys)` (`f32[?N, ?D]`), lengkap dengan completion/hover LSP 3.17 dan paritas `E0304`/`E0501` (`p33_`).

---

### Fase 6: Bahasa AI + Sistem General-Purpose, CLI & Daemon (`v0.5` Selesai)
Menyatukan Mora menjadi bahasa AI-native sekaligus general-purpose systems yang cepat start-nya dan aman memorinya untuk membangun CLI tool, background daemon, terminal multiplexer, gateway, proxy, hingga orkestrator RAG/agent secara utuh:

1. **Prioritas 1 (Selesai - PR #41, #42, #43): Stdlib AOT Native, Adaptive Arena & Paritas Windows:** Menambahkan implementasi C99 AOT Native untuk `time.*`, `crypto.*`, `json.*`, `db.*`, `mcp.*`, dan `http.serve` multi-worker (`p34`-`p36`), memodularisasi modul inti kompiler dengan cache runtime object dan ukuran arena adaptif (`#41`, `#42`), serta menghadirkan paritas Windows Native AOT kelas satu + Cross-OS GitHub CI (`#43`).
2. **Prioritas 2 (Selesai - PR #44): C-ABI FFI Kelas Satu & Linking Manifest `[native]`:** Menambahkan tipe `Ptr`, marshaling `schema` C-ABI datar, `ffi.{null, is_null, to_int, from_int, callback}`, dan konfigurasi linking `[native]` di `mora.toml` (`p37`), membuka binding langsung ke `libghostty-vt`, `libtree-sitter`, `whisper.cpp`, `ffmpeg`, `onnxruntime`, dan `stable-diffusion.cpp`.
3. **Prioritas 3 (Selesai - PR #45): Konkurensi AOT Native, `Mutex[T]`, Unix Domain Socket & HTTP/HTTPS Client:** Menambahkan `spawn`/`join` berbasis thread OS (`pthread` / `_beginthreadex`), `sync.mutex(init)` / `Mutex[T]` reentrant, `chan[T]` bounded/unbounded, `select` round-robin atomik lintas channel dan FD IPC (`poll()` + wakeup pipe di POSIX, condvar + `select()` di Win32), `unix.listen` / `unix.connect` `AF_UNIX` lintas platform, HTTP/HTTPS client AOT Native (`http.{get, post, get_json, request}` via WinHTTP di Windows dan lazy `dlopen` OpenSSL di POSIX), `MoraArena` thread-safe, serta pemangkasan spare slab untuk daemon di `mora_arena_reset` (`p38`).
4. **Prioritas 3.5 (Selesai - PR #46): `mora-fast`, Build Store Content-Addressed & Backend Direct x64 PE64:** Menambahkan binary zero-dependency `mora-fast`, store content-addressed `~/.mora/store` (`bin/`, `obj/`, `idx/` + cek `.stat`) dengan reuse object `.c`, backend PE64 Windows x86-64 langsung (`--x64` untuk target scalar/struct tanpa GCC/MSVC/LLVM), serta optimasi hot-path frontend (`wyhash64`, compact lexer SoA 8-byte, `Parser::bump` tanpa clone, `ScopeStack`, `check_fast`, dan module scanning satu lintasan).
5. **Prioritas 4a (Selesai - Pillar 4a): Primitif Biner (`Bytes` + Bitwise) & `defer` Deterministik:** Menambahkan operator bitwise `i64` lengkap (`&`, `|`, `^`, `~`, `<<`, `>>` dengan cek batas `0..63`), buffer/slice byte `Bytes` zero-copy CoW, `fs.{read_bytes, write_bytes}`, codec `hex`/`base64`/`base64url`, serta `defer` LIFO terlingkup blok pada fallthrough, `return`, `break`, `continue`, dan `?` (`p39`, paritas penuh Interpreter/VM/AOT Native).
6. **Prioritas 4b (Selesai): DX Kompiler, Kanal Pre-Release, `fs.{file_size, rename}` & Hardening Store:**
   - **Quick Win CLI:** `mora build --gui` (Windows GUI subsystem `-mwindows` / `/SUBSYSTEM:WINDOWS` tanpa jendela konsol), `fs.{file_size, rename}` di Interpreter/VM/AOT Native, `mora doctor` (cek lingkungan 1 baris `pass/warn/FAIL`), `mora build --timings` (breakdown lex/parse/check/IR/arena/emit/cc + hit store), dan `mora size`/`bloat` (analisis section ELF64, PE, Mach-O 64, Wasm + delta baseline).
   - **Kanal Pre-Release & Self-Update:** Rilis `-dev`/`--nightly` otomatis sebagai GitHub Pre-release (lewat `release.yml`), `install.sh [--dev|--nightly]` + `mora self-update [--dev|--nightly|--check]` dengan verifikasi `SHA256SUMS.txt`.
   - **Hardening Store & Fallback Mulus:** `mora store verify` (rehash & karantina entri korup), clone reflink CoW (`FICLONE` Linux / `clonefile` macOS dengan fallback copy), dan fallback otomatis dari `--x64` ke C99 ter-cache dengan peringatan ringkas saat fitur belum didukung direct backend.
7. **Prioritas 5 (Selesai): Kripto Produksi, Regex, Format & `proc.spawn` / Sinyal AOT Native:**
   - **Kripto Produksi, Regex & Format Konfigurasi:** `crypto.{hmac_sha256, aes_gcm_encrypt, aes_gcm_decrypt, jwt_sign, jwt_verify, sha1}`, `regex.*` (`is_match`, `match`, `find`, `find_all`, `replace`, `captures`) di Interpreter & AOT Native, paritas `toml.parse` AOT Native, `yaml.parse`, serta utilitas arsip `gzip`/`zip`.
   - **Sinyal & Subproses Streaming AOT Native:** Paritas `os.signal_chan` AOT Native (`SIGWINCH`, `SIGINT`, `SIGTERM`, `SIGUSR1`, `SIGUSR2`, `SIGHUP`, `SIGCHLD`) dan paritas `proc.spawn` / `ChildProc` non-blocking AOT Native (baca stdout/stderr per baris, `select`, `.wait()`, dan `.kill()`).
8. **Prioritas 6 (Selesai - Batch 1–7, PR #47–#52+): Streaming HTTP, Kripto Lanjutan, Binary Stdio, Soket Mentah (`net.*`) & WebSocket (`ws.*`):**
   - **HTTP Streaming, Biner/Multipart & SSE Native:** `http.download` dengan HTTP `Range` pause/resume, `http.get_bytes` / `http.post_bytes`, `http.multipart_encode` / `http.multipart_parse`, dan paritas klien streaming `http.sse` AOT Native terintegrasi ke `select`.
   - **HTTP Stateful, Binary Stdio & Kripto Lanjutan:** `http.serve` streaming respons & SSE passthrough non-blocking (`http.sse_response`), `http.request_ex` (`follow_redirects`, proxy HTTP `CONNECT` & `socks5://`, `ca_bundle`, `timeout_ms`) + `http.parse_cookies` / `http.cookie_header`, `io.read_exact` / `io.write_bytes`, serta `crypto.{hkdf_sha256, pbkdf2_sha256, scrypt, argon2id, aes_cbc_encrypt, aes_cbc_decrypt, p256_keypair, p256_sign, p256_verify, p256_ecdh}`.
   - **Soket Mentah (`net.*`) & WebSocket Client/Server (`ws.*`):** Soket TCP/UDP mentah (`net.*`) serta WebSocket RFC 6455 client/server full-duplex (`ws.*`) terintegrasi penuh dengan `select`.
9. **Prioritas 7 (Selesai): Terminal, PTY & File Watcher OS Native:**
   - **Terminal & PTY:** `term.*` raw terminal mode (`termios`, alternate screen, ukuran terminal, event keyboard/mouse mentah) dan `pty.*` pseudo-terminal (`posix_openpt` terintegrasi ke `select` lewat `pty.output`, plus `pty.resize`, inspeksi `pty.child_pids`, `pty.wait`, dan `pty.kill`).
   - **File Watcher OS Native & Traversal Paralel:** `fs.watch` lintas platform, `mora watch` non-polling lewat `inotify` Linux (dengan backoff fallback di OS lain), dan `fs.walk_parallel` multi-thread.
10. **Prioritas 8 (Selesai): Generics & Interface/Trait, FFI C-ABI Lanjutan, Telemetri AI & Paket Ekosistem:**
    - **Generics & Interface/Trait:** Deklarasi `trait`, verifikasi kesesuaian `impl Trait for Type`, `schema`/`fn`/`impl` generik (`schema Box[T]`, `impl[T] Box[T]`, `fn id[T]`) dengan trait bound (`[T: Trait]`), serta monomorphization AST waktu-kompilasi dengan paritas penuh Interpreter dan AOT Native C99.
    - **FFI C-ABI Lanjutan & Ekspor Static Library:** `mora build --staticlib` (ekspor `.a` + `.h` untuk embedding Mora in-process ke host Rust/C), `ffi.dlopen` / `ffi.dlsym` / `ffi.dlclose`, dan marshaling pointer `Bytes` zero-copy (`ffi.bytes_ptr` / `ffi.bytes_from_ptr`).
    - **Jembatan AI/Sistem:** Telemetri `sys.hardware()` (CPU, RAM, VRAM, CUDA/Metal/Vulkan), `fs.mmap` + I/O checkpoint `safetensors` (`safetensors.{read_header, load_bytes, save}`), dan tokenizer BPE cepat (`tok.{encode, decode}`).
    - **Paket Starter C-FFI & Wire-Protocol Resmi:** Paket referensi di `examples/packages/` untuk `redis`, `postgres`, `treesitter` (`libtree-sitter`), `ghostty_vt` (`libghostty-vt`), `whisper` (`whisper.cpp`), dan `ffmpeg`.
11. **Hardening Keamanan (`v0.5.0` Pra-Rilis, Selesai):**
    - Pengecekan overflow aritmetika di C99 `mora_tensor_alloc` (`preamble.c`), `mora_gguf_load` (`gguf.c`), `mora_sb_reserve` (`sys.c`), dan decoder HTTP chunked (`http.c`).
    - Direktori privat `0700` per-invokasi dengan `O_CREAT|O_EXCL` dan verifikasi SHA-256 pada worker hybrid (`src/hybrid.rs`).
    - Batas kedalaman rekursi metadata GGUF Rust (`<= 8`) dan batas pre-alokasi (`src/gguf.rs`), serta batas output dekompresi 64 MiB untuk `gzip`/`zip` (`src/archive.rs`).
    - Upgrade SQLite bundled (`rusqlite 0.43.0` / `libsqlite3-sys 0.40.0`, menutup `RUSTSEC-2026-0459` / `CVE-2026-119375`), validasi CRLF `Content-Type`, penolakan `Transfer-Encoding` & duplikat `Content-Length` pada HTTP server, default bind aman `127.0.0.1:port` untuk `:port`, body error 500 generik, serta bearer auth opsional `MORA_MCP_TOKEN`.

---

### Fase 7 (`v0.6`): Inti Backend/Sistem Produksi, Cutover Self-Hosting, ML/GPU & Web/Desktop
Setelah fondasi sistem dan jaringan streaming v0.5 stabil, ekspansi berlanjut ke lima jalur (mengintegrasikan analisis gap Mira, BLA, REA, dan FastSD CPU):
- **Cutover Self-Hosting (`morac` Tahap 3 - Membangun Mora dengan Mora Murni):**
  - **Milestone 7.1 (Selesai - PR #57):** Bootstrap fixed-point deterministik 3 tahap (`scripts/bootstrap-morac.sh`: `morac_s2.c == morac_s3.c`) dan `morac Self-Hosting CI` zero-Rust (~55s memakai Stage 0 `v0.5.0`).
  - **Milestone 7.2 (Selesai - PR #58-#61):** Mode dev cepat `MORA_OPT=-O0`, operator bitwise, literal biner `0b`, `defer` LIFO, CoW `Bytes` + `fs.{read_bytes, write_bytes}`, FFI C-ABI (`extern fn`, `Ptr`, `ptr.*`, `Bytes.as_ptr()`, `--link`, `--shared`), serta Generics & Traits (`trait`, `impl Trait for Type`, `compiler/src/monomorph.mr`).
  - **Milestone 7.3 (Selesai - PR #63):** Driver C Cross-OS (`cl`/`lib`/`cc`/`ar`), emisi `--staticlib`, probe toolchain `morac doctor`, dan CI zero-Rust Linux + macOS (`morac Self-Hosting CI`).
  - **Milestone 7.4 (Selesai - PR #64):** Cutover resmi self-hosting Tahap 3 (`morac 0.6.0-dev`), `scripts/build-morac.sh` untuk rebuild lokal tanpa Rust, dan fast-path PR zero-Rust di `.github/workflows/ci.yml`.
- **Inti Backend Produksi, Biner & Tooling Agent (Jalur 1):**
  - **Binary I/O & Kelengkapan Kripto (PR #65-#66, Ed25519):** `bytes.{read_u8, read_u16_le/be, read_u32_le/be, read_u64_le/be, read_f32_le/be, read_leb128, write_u16/u32/u64_le/be, write_f32_le/be, patch}` dan pure-C99 `crypto.{sha256, sha512, blake2b, random_bytes, ed25519_keypair, ed25519_keypair_from_seed, ed25519_sign, ed25519_verify}`.
  - **Filesystem Aman, `path.*` & Kontrol Process Tree (PR #65-#67):** `path.{join, dirname, basename, extension, normalize, relative, canonicalize}`, `fs.{glob, stat, lstat, copy, temp_dir, atomic_write, atomic_write_bytes}`, dan `proc.{spawn_ex, pid, write_stdin, close_stdin, read_stdout, read_stderr, read_stdout_line, wait, kill_tree}`.
  - **Klien MCP & Kelengkapan Protokol (PR #68 - `packages/ai/mcp`):** Pure-`.mr` `McpStdioClient`, `McpHttpClient`, dan `McpServer` (`initialize`, `ping`, `tools/*`, `resources/*`, `prompts/*`, `notifications/progress`, `cancel`, `close`).
  - **Ergonomi Backend Produksi & Paket (PR #69, `redis`, `postgres`, `html`):** Pure-`.mr` `HttpRouter` + ekspor OpenAPI 3.1.0, `CookieJar` stateful, `RetryPolicy`, `CliApp` bertipe, `packages/net/redis`, `packages/net/postgres`, dan `packages/ui/html` (tokenizer/DOM HTML + selector CSS).
- **Paket Runtime Pure-`.mr` Modular 5 Pilar (`packages/*`):**
  - **Pilar 2 AI Runtime (`packages/ai/mcp` - PR #68, `packages/ai/onnxruntime`):** Parser/serializer JSON pure-`.mr` + server & klien stdio/HTTP protokol MCP, serta trait `InferenceBackend` + `OrtSession` marshaling tensor C-ABI.
  - **Pilar 3 Media Runtime (`packages/media`):** Codec audio WAV/PCM16 & DSP (`gain`, `slice`, `mix`), codec gambar BMP 24-bit RGB (`crop`, `resize_nearest`, `image_to_f32_list`), dan `MediaTimeline` non-destruktif.
  - **Pilar 4 Application Runtime (`packages/cli`, `packages/net/http` - PR #69):** Parser CLI, HTTP router/OpenAPI, `CookieJar`, dan `RetryPolicy`.
  - **Pilar 5 Workflow Runtime (`packages/ai/workflow` - PR #70):** `WorkflowEngine` persisten atomik dengan enqueue idempoten, DAG `depends_on`, retry exponential backoff, dead-letter queue, dan pemulihan crash.
- **Jalur Training ML/GPU & Inferensi:** Dtype presisi rendah & terkuantisasi (`f16`, `bf16`, `int8`, `int4`), kernel terfusi CUDA/Metal/Vulkan (GEMM, FlashAttention, RMSNorm, SwiGLU, RoPE, plus kernel Diffusion `Conv2D`, `ConvTranspose2D`, `GroupNorm`, `Upsample`/`Interpolate`, `Reshape`/`Permute`/`Concat`/`Split`), AdamW dengan cosine LR schedule, AMP, gradient clipping, serta paket adapter runtime inferensi C-FFI resmi (`stable-diffusion.cpp`, `openvino`, `onnxruntime`) di atas `ffi.*` + `trait`.
- **Jalur Backend Native Multi-Arsitektur & Packaging:** Memperluas backend langsung zero-GCC/zero-LLVM Mora (melanjutkan `codegen_x64` PE64) dengan pass optimizer SSA (`mora-opt`), emitter Linux ELF (`x86-64`/`AArch64`), macOS Mach-O (`arm64`), dan `Wasm`, plus `mora test --fast` (test runner paralel terisolasi), `mora dist`, dan generator multi-stage `mora docker`.
- **Jalur Web & Desktop:** Target kompilasi sekunder `Mora -> WASM` (ekstensi browser dan dashboard web interaktif), decode/encode gambar `PNG`/`JPEG`/`WebP` + resize/crop + konversi gambar <-> tensor `f32[...]`, ergonomi FFI Win32/COM (helper string `UTF-16` dan marshaling `out-ptr`), serta paket C-FFI resmi untuk WebView ringan, Audio I/O & DSP (PCM/WAV, mikrofon, speaker), dan otomasi screen capture/input OS.

#### Arsitektur Platform Modular 5 Pilar (`v0.6` -> `v1.0`, Apache-2.0)
Mora berkembang sebagai platform aplikasi general-purpose AI-first dengan inti kompiler yang ramping dan lima pilar runtime/paket modular (menghindari *function coloring* `async`/`await` dengan memanfaatkan konkurensi terstruktur `spawn`/`join`/`chan[T]`/`select` yang sudah ada):
1. **Mora Developer Platform:** Kompiler *self-hosting* `morac`, Bytecode VM, Native C99/direct AOT, C-ABI FFI, LSP 3.17, formatter, test runner, dan ekosistem paket `mora.toml`/`mora.lock`.
2. **Mora AI Runtime:** `llm.*`, `mcp.*`, `autograd.*`, `gguf`, `safetensors`, `bpe`, pengecekan shape tensor statis, serta adapter paket `.mr`/FFI untuk multimodal, speech/ASR, vision, dan engine inferensi.
3. **Mora Media Runtime:** Paket `.mr` modular di atas `Bytes` + streaming I/O + C-ABI FFI untuk audio, video, decode/encode gambar, codec, timeline non-destruktif, dan rendering tanpa membengkakkan inti kompiler.
4. **Mora Application Runtime:** `http.*`, `ws.*`, `net.*`, `db.*` SQLite/vektor, `crypto.*`, `regex.*`, `toml`/`yaml`, serta paket `.mr` modular untuk web router/middleware, storage, dan keamanan.
5. **Mora Workflow Runtime:** Dibangun di atas `spawn`/`join`/`chan[T]`/`select` + token pembatalan + streaming I/O, serta paket `.mr` modular untuk job persisten berbasis SQLite, worker, penjadwalan, retry, dan pemulihan crash.

#### Batas Cakupan Kompiler Inti
- Mora menyelesaikan integrasi ekosistem C/C++ melalui C-ABI FFI kelas satu (`[native]`, `extern fn`, `Ptr`, callback) dan target WASM/WebView daripada menanamkan engine pihak ketiga raksasa ke dalam kompiler inti.
- Tetap di luar cakupan kompiler inti: membuat fork/rewrite engine browser penuh (Chromium/Gecko), membangun ulang UI rendering GPU (scene graph Vulkan/Metal/Skia + text shaping) dari nol, atau menargetkan firmware MCU bare-metal `no_std` tanpa alokator OS.

---

### Fase 7.1 (`v0.6.1-dev`): FFI Win32/GUI, Paritas Kompiler, AI/PQC & Web/Benchmark

Build dev memakai tag prerelease berbasis waktu (`build-dev-YYYY-MM-DD-HH-MM` di `.github/workflows/release.yml`) tanpa menaikkan angka versi SemVer sebelum rilis milestone:

1. **Ergonomi FFI Win32 & GUI (Weave & Aplikasi Desktop):**
   - Helper string `UTF-16` (`str.to_utf16_bytes`, `str.from_utf16_bytes`) untuk API Win32 `*W` (`CreateWindowExW`, DirectWrite, dll).
   - Helper marshaling `out-ptr` / COM (`ffi.alloc`, `ffi.free`, `ffi.read_i64`, `ffi.write_i64`, `ffi.read_ptr`) untuk struct `MSG`, `RECT`, dan `HRESULT` tanpa glue C.
2. **Paritas Kompiler (`mora` <-> `morac`) & Direct Backend:**
   - Sinkronkan `bytes.read_u*`/`write_u*` dan `path.*` di kompiler Rust `mora` agar seluruh 13 paket `packages/*` (termasuk `packages/media`) lulus `mora test` di `mora` maupun `morac`.
   - Perluas direct backend zero-GCC `--x64` untuk menghasilkan binary Linux ELF `x86-64`.
3. **Pendalaman AI Runtime & PQC:**
   - Wrapper eksekusi end-to-end `ai_router.call_chat(...)` di `packages/ai/ai-router` yang menggabungkan `http.request_ex`, fallback sadar capability, backoff terbatas, dan circuit breaker.
   - Opsi `ML-KEM-768` pure-Mora di `packages/pqc` melengkapi binding C-ABI `liboqs`.
4. **Web, Media & Pembaruan Benchmark:**
   - Perluas helper interop JS/DOM pada target `--wasm` untuk frontend browser melengkapi stack backend web Mora (`http.*`, `ws.*`, `packages/net/http`, `packages/ui/html`).
   - Regenerate grafik `examples/compare/compute/compute_benchmark.svg` & `examples/compare/mcp/mcp_benchmark.svg` sesuai angka 6x16 AVX2/FMA dan `mora_native` MCP terbaru, serta tambah benchmark throughput HTTP + SQLite CRUD (`req/sec`, p99 latency).

---

### Fase 7.5 (`v0.6.4`): Web Scraping, Browser CDP, Control Plane Agent Interaktif & Pondasi Editor Native

Target gap yang teridentifikasi untuk membangun aplikasi kelas `agent-reach`, `t3code`/`orca`, `hermes-agent`, dan `FluxCode` di Mora:

1. **Web Scraping & Otomasi Browser (kelas `agent-reach`):**
   - Stdlib `regex.*` (`match`, `find_all`, `replace`, `captures`) di Checker, Interpreter, IR, dan Native C99 AOT.
   - `url.parse` / query-string builder + `packages/ui/html` (HTML5/XML DOM, ekstraksi CSS-selector, parser VTT/SRT/RSS).
   - `packages/browser` driver Chrome DevTools Protocol (CDP) tingkat tinggi di atas `proc` + `ws` + `json`, serta dukungan proxy HTTP/SOCKS5 pada `http.request_ex`.
2. **Control Plane Agent Interaktif (kelas `t3code` / `orca`):**
   - `proc.pty_spawn` (Unix `openpty` / Windows ConPTY) dengan resize & forwarding stream ANSI lewat `ws.*` untuk mengendalikan CLI coding interaktif (`claude`, `codex`, `opencode`).
   - Target mobile companion (`--target aarch64-linux-android`, `--target aarch64-apple-ios`).
3. **Autonomous Self-Improving Agents (kelas `hermes-agent`):**
   - `packages/plugin` loader skill/plugin `.so`/`.dll` hot-reloadable (di atas `ffi.dlopen` + `--shared`) serta memori semantik persisten (`db` SQLite FTS5 + indeks vektor cosine tensor).
   - `packages/scheduler` (runner cron/interval daemon) dan paket gateway chat (webhook & long-poll Telegram/Discord).
4. **Editor Native & Viewer Kelas GPUI (kelas `FluxCode`):**
   - `fs.watch` (inotify / ReadDirectoryChangesW / FSEvents), OS clipboard, dan native file dialog.
   - Binding FFI `packages/wgpu` / `packages/imgui` / text-shaping + `Tree-sitter` berpasangan dengan `packages/ui/ui-layout` untuk UI native GPU 120fps dan incremental syntax highlighting.
5. **Security Recon & Inspeksi Jaringan Terotorisasi (kelas `Claude-BugHunter`):**
   - Raw TLS stream `net.tls_connect` dengan inspeksi sertifikat X.509, SNI, dan ALPN untuk uji protokol kustom / HTTP smuggling.
   - Resolver DNS stdlib `net.dns_lookup` (`A`, `AAAA`, `CNAME`, `TXT`, `MX`, `NS`) untuk verifikasi subdomain/SPF/DMARC/SSRF.
   - Opsi `follow_redirects: false` serta proxy (`http`/`socks5`) pada `http.request_ex` untuk routing Burp/mitmproxy dan inspeksi header `301`/`302` mentah.
6. **Video Programatik & Rendering Frame Deterministik (kelas `hyperframes` / `remotion`):**
   - Shared-Memory IPC (`sys.shm` via `shm_open`/`mmap`/`CreateFileMapping`) dan zero-copy binary pipe untuk streaming bitmap frame uncompressed dan buffer audio ke FFmpeg.
   - Virtual clock deterministik / sinkronisasi compositor frame di `packages/browser` & `packages/ui/webview`, plus mixer audio PCM multi-track dan muxing akurat per-frame di `packages/media`.
7. **Tooling Desktop Windows & Embedded Scripting (kelas `LuaTools`):**
   - `packages/lua` (binding FFI `liblua`) untuk parsing, modifikasi, dan eksekusi konfigurasi plugin Lua berdampingan dengan `packages/native/quickjs`.
   - `os.registry` (baca/tulis Win32 `HKCU`/`HKLM`), inspeksi proses `proc.list` / `proc.find`, serta wrapper codec arsip `zlib`/`zstd`.
8. **Game Server Performa Tinggi & Ekosistem Plugin Ter-sandbox (kelas `Pumpkin-MC` / `Paper`):**
   - Primitif konkurensi multi-core (`sync.rwlock`/`RwLock[T]`, `sync.atomic_{i64,bool,f64}`/`AtomicI64`/`AtomicBool`/`AtomicF64` dengan `load`/`store`/`swap`/`compare_exchange`/`fetch_*` — **Selesai**, `p77_`; work-stealing thread pool tersisa) dan utilitas protokol biner (`bytes.{write,read}_varint|varlong` zigzag, `crypto.aes_cfb8_{encrypt,decrypt}` — **Selesai** di Interpreter, Bundler, dan AOT Native, `p77_`; codec chunk `lz4`/`zstd` tersisa).
   - Host plugin WebAssembly ter-sandbox (`packages/wasm` via FFI `wasmtime`/`wasmi`), ABI-stable plugin vtable/event bus (`packages/plugin`), dan bridge JNI `libjvm` opsional.
9. **Model System One & Keputusan Terkalibrasi Type-Safe (kelas `Jev` / `RLCD`) — Selesai:**
   - Primitif keputusan bertipe kelas satu (`llm.decide`, `llm.decide_many`, `Calibrated[T]` dengan field `value`/`confidence`/`probs`/`logits`/`temperature` dan method `.is_confident()`, `.entropy()`, `.with_temperature()`, `.top_k()`) yang memetakan `enum` unit-variant, `bool`, `f64`/`f32`/`i64`, dan target `schema` ke inferensi terkendala.
   - Modul kalibrasi probabilitas & RLCD (`calibrate.{softmax, temperature_scale, ece, brier, nll, ordinal_probs, rlcd_contrast}` di `src/calibrate.rs`, plus `packages/native/rlcd`) serta evaluasi banyak pertanyaan single-pass `llm.decide_many`; hanya Interpreter/Bundler (`E0501` di `--vm`/`--native`, `p76_`).
10. **Paritas Training Transformer (`autograd.*` + `gguf.save` Native + GPU Autograd):**
   - Operasi Transformer & embedding terdiferensialkan di Interpreter, Bundler, dan C99 Native AOT (`rmsnorm`, `embed` sparse row scatter-add, `causal_attention`, `concat`, `reshape`, `l2_norm`, `math.sqrt`) plus `gguf.save` (`f32`/`f16`/`bf16`/`q8_0`/`q4_0`) dan `gguf.set_meta` di Native AOT (`p78_`).
   - Forward & backward `autograd.*` terakselerasi GPU (`MatMul` forward/backward `dA`/`dB` dan operasi broadcast elementwise diarahkan ke `mora_gpu_matmul_tensor` / `mora_gpu_broadcast_op` pada `--gpu=vulkan|cuda|metal`, `p79_`). Tersisa: buffer GPU persisten antar-step tanpa round-trip CPU.

---

### Fase 8 (`v0.7` - `v1.0`): Kernel/OS Freestanding, Target Mobile (Android/iOS) & Pondasi Multi-OS Personality

Memperluas arsitektur Zero-GC O(1) Arena + C99 AOT Mora agar developer dapat membangun kernel bare-metal, OS, dan aplikasi native lintas 5 ekosistem OS (Linux, Windows, macOS, Android, iOS):

1. **8.1 Mode Bare-Metal / Freestanding C99 (`mora build --native --freestanding`):**
   - Emisi C99 tanpa ketergantungan `libc`, `malloc`, `stdio`, atau `pthread` (hanya memakai `<stdint.h>`, `<stddef.h>`, `<stdbool.h>`).
   - Hook alokator kernel kustom (`mora_kernel_alloc` / static bump arena) agar Arena Memory Planner O(1) Mora dapat berjalan langsung di atas page allocator fisik/virtual milik kernel.
   - Dukungan `--target x86_64-none-elf | aarch64-none-elf | riscv64-none-elf` dan `--linker-script kernel.ld`.
2. **8.2 Primitif Hardware & Kernel Low-Level:**
   - Akses MMIO volatile (`mmio.{read,write}_u8`, `u16`, `u32`, `u64`) untuk driver UART, APIC, PCIe, NVMe, dan framebuffer.
   - Atomics & memory barrier (`atomic.{load, store, cas, fetch_add, fence}`) untuk spinlock SMP dan scheduler kernel.
   - Jembatan inline assembly / interrupt tipis (`__asm__ volatile` untuk `inb`/`outb`, `msr`/`mrs`, `cr3`, `syscall`/`iretq`) serta atribut layout `@repr(C)` / `@repr(packed)` / `@align(N)` untuk Page Table, GDT/IDT, dan header binary.
3. **8.3 Cross-Compile ke 5 Target OS (Desktop + Mobile):**
   - Desktop: Linux, Windows (`--gui`, `--x64`), dan macOS (`--native`, `--shared`, `--staticlib`).
   - Mobile: Android (`--target aarch64-linux-android` via Android NDK `clang` + `--shared` JNI `.so`) dan iOS (`--target aarch64-apple-ios` via Xcode SDK + `--staticlib` `.a` + `--emit-header` `.h` untuk Swift/Obj-C).
4. **8.4 Pondasi Multi-OS Kernel Personality (`packages/*`):**
   - Parser & loader format executable untuk **ELF64** (Linux/Android), **PE32+** (Windows), **Mach-O** (macOS/iOS), dan **DEX/APK** (Android).
   - Tabel dispatch syscall per-proses (Linux ABI, subsistem Win32/NT, Darwin/Mach trap) serta bridge Hypervisor/VirtIO-GPU/Audio untuk mengisolasi aplikasi OS proprietary di dalam satu OS/kernel native terpadu.
5. **8.5 Pondasi Grafis 3D, CAD & DCC (Aplikasi Kelas Blender):**
   - Presisi ganda `f64` dan stdlib matematika lengkap `math.{sin, cos, tan, atan2, acos, sqrt, pow, floor, ceil, abs, clamp}` di Interpreter, VM, dan Native C99 AOT.
   - Buffer struct flat `@repr(C)` dan zero-copy slice untuk upload mesh VBO/IBO langsung ke GPU (`5-10M+` vertex).
   - Paket FFI C-ABI resmi untuk Graphics Pipeline (`packages/wgpu` / `packages/vulkan` swapchain + PBR/BVH), UI Docking/Node-Editor (`packages/imgui`), serta I/O Aset 3D/HDR (`packages/gltf`, `PNG/EXR/HDR`).

