# 📘 Dokumentasi Pengguna & Spesifikasi Teknis Modul B — Lontar CLI

**Proyek 2 – CRUD & Code Coverage (D4 Teknik Informatika ULBI)**  
**Kelompok 3 — Kelas D4 Teknik Informatika 2B**  
- **Ketua (Modul A):** Ahmad Zakky Nurfauzan (`714250028`)  
- **Anggota (Modul B):** Izat Ibrahimovic Irawan (`714250024`)  
- **Dosen Pembimbing:** Rolly Maulana Awangga, S.T., M.T., CAIP.

---

## 1. Ruang Lingkup Modul B

Modul B mencakup lima komponen utama Lontar CLI:
1. **Document Ingestion Pipeline (`.md`, `.txt`, `.pdf`):** Ekstraksi teks dokumen tebal menggunakan `lopdf` (dengan pelabelan `[Halaman N]` dan fallback stream parser), normalisasi karakter kontrol/anomali, serta validasi integritas menggunakan **SHA-256** (`sha2`).
2. **Chunking Engine & Grounding Context:** Pemotongan dokumen menjadi segmen bertumpuk (*overlapping chunks*, default 800 kata dengan *overlap* 100 kata), penyimpanan ke basis data lokal SQLite (`documents` & `document_chunks`), serta pengambilan konteks relevan (*grounded citations* `[Source #N: file | Chunk #M | Relevance Score: K]`).
3. **Generator Otomatis Artefak Lokal:** Subperintah CLI dan perintah inline TUI untuk menyintesis berkas fisik `STUDY_GUIDE.md`, `PRD.md`, dan `TASKLIST.md`, disertai sinkronisasi otomatis daftar tugas ke panel *Kiro Task Roadmap* (`Ctrl+T`).
4. **Antarmuka Terminal Interaktif OpenCode-Style (`Ratatui` & `Rustyline`):** Tampilan TUI modern dan mode REPL klasik dengan Status Box berlencana `(Free) · Rp0`, peralihan mode `Build` / `Plan` / `Study` (`Tab`), popup saran otomatis perintah `/` dan dokumen `@doc`, pemilih model instan (`/model` / `Ctrl+X m`), serta eksekusi pengujian `/test`.
5. **Safe File Tools & Human-in-the-Loop (HITL) Diff Preview:** Perkakas manipulasi berkas lokal (`read_file`, `write_file` *atomic write*, `edit_file`) yang dilengkapi pratinjau *unified diff* berwarna dan konfirmasi eksplisit `[Y/n]` (baik di terminal maupun modal interaktif Ratatui TUI) sebelum perubahan ditulis ke disk.

---

## 2. Spesifikasi Operasi CRUD Entitas `documents` (SQLite)

| Operasi | Perintah CLI / TUI | Input | Proses Logika | Output |
|---|---|---|---|---|
| **Create (C)** | `lontar context add <file>` / `/context add <file>` | Path berkas (`.pdf`, `.md`, `.txt`, kode) | Validasi berkas reguler, hitung hash SHA-256, ekstraksi & normalisasi teks, pelabelan halaman PDF, pemotongan *chunks* (800 kata, overlap 100), simpan ke tabel `documents` & `document_chunks`. | Rekaman dokumen & potongan teks tersimpan di SQLite. |
| **Read (R)** | `lontar context list` / `/context list` / `@nama_file` / `Ctrl+T` | `session_id`, kueri pengguna atau mention `@doc` | Membaca daftar dokumen sesi aktif atau mengambil potongan teks paling relevan dengan skor pencocokan kata kunci yang dinormalisasi. | Tabel daftar dokumen atau blok sitasi `GROUNDED CONTEXT` pada prompt LLM. |
| **Update (U)** | `lontar context add <file_ubahan>` | Path berkas yang sudah pernah di-ingest di sesi yang sama | Membandingkan hash SHA-256 baru dengan `file_hash` di SQLite. Jika identik, proses dilewati tanpa duplikasi; jika berubah, indeks & *chunks* lama dihapus lalu di-index ulang secara bersih. | Indeks dokumen dan *chunks* diperbarui sesuai isi terbaru berkas. |
| **Delete (D)** | `lontar context remove <target>` / `lontar context clear` | ID dokumen, path, atau nama berkas | Menghapus dokumen spesifik (`delete_document`) atau seluruh dokumen sesi (`clear_session_documents`), serta kaskade otomatis `ON DELETE CASCADE` saat sesi dihapus. | Baris pada `documents` dan `document_chunks` terhapus bersih. |

---

## 3. Panduan Penggunaan Fitur Modul B

### 3.1 Ingesti & Pengelolaan Dokumen Rujukan (NotebookLM-in-CLI)
```bash
# Menambahkan satu atau beberapa dokumen (.pdf, .md, .txt)
lontar context add materi_kuliah.pdf catatan_bab1.md

# Melihat daftar dokumen terindeks pada sesi aktif
lontar context list

# Menghapus satu dokumen tertentu dari sesi
lontar context remove materi_kuliah.pdf

# Menghapus seluruh dokumen konteks sesi aktif
lontar context clear
```

### 3.2 Menyertakan Dokumen dengan Sintaks `@doc`
Di dalam TUI maupun REPL klasik, ketik simbol `@` diikuti nama berkas:
- Ketik `@` di kotak input TUI untuk memunculkan **popup autocomplete `@doc`** (navigasi `↑`/`↓`, tekan `Tab` untuk melengkapi).
- Mendukung berkas PDF secara langsung (`@materi_kuliah.pdf`), berkas dengan spasi (`@"Modul Bab 2.pdf"`), maupun rujukan nama berkas yang sudah ter-ingest di SQLite sesi aktif.

### 3.3 Generator Otomatis Artefak Belajar & Rekayasa (`STUDY_GUIDE.md`, `PRD.md`, `TASKLIST.md`)
```bash
# 1. Menghasilkan Panduan Belajar (STUDY_GUIDE.md)
lontar study-guide "Arsitektur Sistem Terdistribusi" --file materi_kuliah.pdf --output STUDY_GUIDE.md

# 2. Menghasilkan Product Requirement Document (PRD.md)
lontar prd "Sistem Perutean Multi-LLM Gratis" --file catatan_bab1.md --output PRD.md

# 3. Menghasilkan Daftar Tugas Implementasi (TASKLIST.md)
lontar tasklist PRD.md --output TASKLIST.md
```
Di dalam sesi interaktif TUI/REPL, fitur yang sama dapat dipanggil langsung melalui `/study-guide <topik>`, `/prd <ide>`, dan `/tasklist [sumber]`. Checklist `- [ ]` / `- [x]` pada `TASKLIST.md` otomatis disinkronkan ke modal **Grounded Sources & Tasklist** (`Ctrl+T`).

### 3.4 Antarmuka OpenCode TUI & Mode Klasik
```bash
# Menjalankan antarmuka penuh Ratatui TUI (default)
lontar

# Menjalankan antarmuka REPL klasik berbasis Rustyline
lontar chat --classic
```
**Pintasan Utama TUI:**
- `Tab`: Beralih mode kerja (`Build` biru / `Plan` krem / `Study` hijau) atau melengkapi saran `/` dan `@doc`.
- `Ctrl+P`: Membuka Command Palette terpusat.
- `Ctrl+X` lalu `m` (atau `/model`): Membuka modal pemilihan model AI secara instan dengan indikator `(Free) · Rp0`.
- `Ctrl+T`: Membuka modal daftar dokumen ter-grounding & checklist roadmap tugas.
- `/test` (atau `lontar test --coverage` di CLI): Menjalankan rangkaian pengujian `cargo test` dan mencatat hasilnya ke tabel `test_logs` SQLite.

### 3.5 Keamanan Perkakas Berkas Lokal & HITL Diff Preview
Setiap kali agen AI mengusulkan modifikasi berkas melalui `write_file` atau `edit_file`:
1. `WriteFileTool` menggunakan mekanisme *atomic write* (menulis ke berkas sementara satu direktori lalu melakukan `rename` atomik) agar berkas asli tidak pernah rusak akibat penulisan parsial.
2. Sebelum perubahan diterapkan (kecuali flag `-y` diaktifkan), `DiffViewer` menampilkan pratinjau *unified diff* berwarna (`-` merah untuk baris dihapus, `+` hijau untuk baris ditambah):
   - Di **Ratatui TUI**: Muncul modal interaktif **HITL Safety** (`[Y / Enter]` Terapkan, `[N / Esc]` Batalkan).
   - Di **CLI / Classic REPL**: Muncul kotak `DIFF PREVIEW` berwarna dengan konfirmasi `[Y/n]`.

---

## 4. Matriks Skenario Pengujian Modul B (`TC-06` s/d `TC-10`)

Seluruh skenario uji Modul B diimplementasikan pada [`tests/test_modul_b_izat.rs`](../tests/test_modul_b_izat.rs):

| Kode Uji | Fungsi Pengujian | Cakupan Verifikasi | Status |
|---|---|---|---|
| **TC-06** | `tc06_document_extraction_sha256_and_crud_reindex` | Ekstraksi PDF multi-halaman (`lopdf` `[Halaman 1]` & `[Halaman 2]`), fallback raw PDF, dokumen `.txt` tebal (>1.600 kata -> multi-chunk), normalisasi karakter kontrol `.md`, hash SHA-256, *re-index* otomatis saat berkas berubah, dan hapus dokumen (`delete_document`). | **PASS** |
| **TC-07** | `tc07_chunking_engine_and_grounded_context_retrieval` | Pemotongan teks *overlapping*, pengaman *edge-case* (`chunk_words = 0`, `overlap >= chunk_words`, teks kosong), normalisasi tanda baca kueri, dan pemeringkatan relevansi sitasi multi-dokumen. | **PASS** |
| **TC-08** | `tc08_end_to_end_artifact_generators_and_tasklist_sync` | Alur *end-to-end* ingesti -> *retrieve context* -> sintesis `STUDY_GUIDE.md` (mode `Study`), `PRD.md` (mode `Plan`), dan `TASKLIST.md` dengan mock LLM + validasi penolakan konten kosong & parsing checklist. | **PASS** |
| **TC-09** | `tc09_opencode_tui_badges_at_doc_and_test_command` | Lencana `(Free) · Rp0` vs `(Paid) · BYOK`, siklus `AppMode`, ekstraksi inline `@handout.pdf`, fallback `@doc` dari SQLite saat berkas asli tidak di CWD, autocomplete `@doc` berspasi, serta pencocokan `/test` & `/context remove`. | **PASS** |
| **TC-10** | `tc10_safe_tools_and_hitl_diff_preview_approve_and_reject` | *Atomic write* & proteksi `overwrite: false` pada `WriteFileTool`, validasi batas `ReadFileTool` & `EditFileTool`, serta verifikasi HITL Diff Preview saat **ditolak** (berkas tetap utuh) maupun **disetujui** (perubahan diterapkan presisi). | **PASS** |
