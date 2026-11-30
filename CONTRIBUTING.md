# Kontribusi ke Mora

Mora dilisensikan di bawah Apache License 2.0 (lihat `LICENSE`). Siapa pun boleh memakai, mempelajari, dan mem-fork kode ini sesuai lisensi tersebut.

## Siapa yang menulis kode

Kode di repositori ini hanya ditulis oleh **anggota resmi organisasi GitHub MuaraAI** (Core Team).

- **Pihak luar boleh:** membuka *issue* (bug, saran fitur), ikut diskusi, dan memakai Mora.
- **Pull request dari non-anggota** ditutup tanpa review. Ini bukan penolakan terhadap ide Anda; silakan tuangkan sebagai issue, dan tim yang mengimplementasikannya.
- Fork dipersilakan. Kode di fork Anda adalah tanggung jawab Anda, dan tunduk pada `TRADEMARK.md` untuk soal nama.

## Untuk anggota Core Team

1. **Hak cipta.** Sebelum commit pertama, tiap anggota menandatangani perjanjian pengalihan hak cipta (atau lisensi tertulis) ke MuaraAI. Tanpa itu, secara default penulis kode tetap memegang hak ciptanya. *(Template menunggu review hukum, lihat design doc §10.)*
2. **Header file.** Tiap file sumber diawali:
   `// SPDX-License-Identifier: Apache-2.0`
   `// Copyright 2026 MuaraAI`
3. **Cargo.toml:** `license = "Apache-2.0"`.
4. **Dependensi.** Hanya pustaka berlisensi permisif (MIT/Apache-2.0/BSD). Jangan menyalin kode GPL/AGPL.
5. **Rahasia.** API key tidak pernah masuk kode, contoh, atau commit; hanya lewat env var.
6. **Klaim.** Angka performa/RAM hanya boleh masuk docs jika sudah diukur dan metodenya dicatat.
