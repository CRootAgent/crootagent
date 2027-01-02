# Changelog Lontar CLI

## v5.1.1

### Perbaikan
- **Auto-Compact Instan Tanpa Loop Penalaran (`compact_session_fast`):** Ringkasan konteks otomatis di tengah tugas panjang dan pemulihan overflow 32k kini memakai ringkasan deterministik lokal (`<1 ms`, 0 panggilan LLM) sehingga tidak lagi memicu loop penalaran model *thinking* saat meringkas.
- **Cooldown Auto-Compact & Reset TUI:** Menambahkan jeda minimal 4 iterasi antar auto-compact otomatis dan mengirim `StreamDelta::Reset` sebelum banner ringkasan muncul.
- **Detektor Loop Penalaran Diperketat:** Menambahkan deteksi spiral *near-duplicate* (8-kata intra-baris berulang $\ge 6\times$ pada 1.600 karakter terakhir) serta batas keras runaway `18.000` karakter per giliran pada stream penalaran.

## v5.1

### Fitur Baru & Peningkatan
- **Modal `/settings` Interaktif & `reasoning_effort: xhigh` (16k):** Menambahkan modal `/settings` di TUI (9 baris: Reasoning Effort `off`–`xhigh`, Temperature, Orchestrator Mode, Auto-Failover, Notifikasi Audio/OS, Max Iterations, Context Window, Permission Mode, Bahasa) yang tetap dapat dibuka saat generasi berlangsung, serta pemetaan `xhigh` (16.384 token) untuk Gemini 2.5/3.x, Claude 3.7+/4.x, OpenAI `gpt-5`/`codex`, OpenRouter, dan Groq.
- **Ketangguhan Naskah Panjang & Aturan Ketat:** Menambahkan `write_file(append: true)` dengan auto-newline, hitungan baris/kata kumulatif, dan pratinjau diff HITL; proteksi file aturan (`LONTAR.md`, `AGENTS.md`, `CLAUDE.md`, `RULES.md`, `.cursorrules`, dll.) dari pruning konteks hingga 16.000 karakter + pemuatan instruksi proyek hingga 24.000 karakter (head+tail); batas riwayat `read_file` 48.000 karakter; serta deteksi biner NUL-byte & decoding lossy non-UTF-8.
- **Inisiatif Proaktif & Kepemilikan Tugas:** Memperkuat system prompt (Aturan #8) dan Mode Orchestrator agar agen proaktif memeriksa berkas terkait, mengkritisi celah/bug secara jujur, dan menyarankan langkah lanjut konkret.
- **Pemutus Loop Penalaran Live & Deduplikasi Kumulatif:** Menambahkan `detect_reasoning_repetition_loop` dan `extract_non_cumulative_delta` pada stream OpenAI-compatible & Gemini, reset stream antar retry/failover di `LlmRouter`, serta pembatasan 6 baris tampilan hasil wrap di panel `Penalaran (live)`.
- **Perataan Tabel Markdown TUI Presisi:** Merombak `render_table` dengan `wrap_styled_spans` berbasis `Span::width()` (Unicode/emoji eksak), hard-break token panjang, alokasi kolom iteratif, dan parser sel aman `\|` / `` `a | b` ``.
- **Perbaikan Installer Windows (`install.ps1`) & Sinkronisasi `install.sh`:** Memulihkan `$ProgressPreference` di blok `finally`, pesan galat kunci file lebih jelas pada `Copy-Item`, dan menyinkronkan `install.sh` lintas repo.
- **Pengujian & Cakupan Kode:** Seluruh `127/127` tes Rust lulus dengan cakupan langsung `cargo llvm-cov` mencapai `65,51%` domain inti (`db.rs` `95,77%`, `tools/mod.rs` `95,08%`) dan `44,75%` total crate.

## v5.0

### Fitur Baru & Peningkatan Besar
- **Arsitektur Modular & SQLite v2 FTS5 BM25:** Memecah modul besar ke `src/agent/`, `src/document/`, `src/tools/document_search.rs`, dan `src/tui/notify.rs`; mengaktifkan SQLite `WAL` mode, indeks pencarian penuh `FTS5 BM25`, serta tabel pencatatan `token_usage_logs` dan `messages`.
- **Ekstraksi Multi-Format Lengkap & Aman:** Dukungan native `.pdf`, `.docx`, `.pptx` (beserta speaker notes), `.xlsx`, `.epub` (urutan `<spine>`), dan arsip `.zip` berproteksi batas ukuran/path traversal.
- **Ketangguhan Loop Agen & Deep Research:** Batas iterasi adaptif hingga 150 langkah dengan deteksi *doom-loop*/osilasi A-B, sintesis akhir bebas tool, pemangkasan proaktif untuk menjaga context window `32k`, serta paginasi `find_files`, `grep_search`, `repo_outline`, dan `read_file`.
- **Optimasi Performa CLI & KV-Cache:** Shared global `reqwest::Client` (`http2`, `gzip`, TCP keep-alive), stabilitas prefix KV-cache + `cache_control: ephemeral` Anthropic, skema tool kontekstual, peta root workspace otomatis di awal sesi, `edit_file` 3-tingkat toleran spasi/indentasi dengan petunjuk baris terdekat, `spawn_blocking` pada pencarian/baca file, profil rilis `LTO` + `strip`, serta simpan/list sesi JSON ringkas.
- **TUI Ringan & Notifikasi 3-Nada:** Loop redraw *dirty-flag* adaptif, cache render Markdown per pesan & *viewport-only draw*, cache `cwd`/`git_branch`/indeks `@file`, serta 3 suara & banner kustom berbeda untuk Selesai (`D5->A5->D6`), Failover (`E5->G5->E5`), dan Error/teks merah (`F4->C4`) beserta `/notify test [failover|error]`.
- **Failover Presisi & Smart `/retry`:** Klasifikasi HTTP status eksak tanpa *false positive* angka ID/token, percobaan ulang 1x berjeda `Retry-After`, *cooldown* berbasis 2 kegagalan beruntun, failover non-sticky + perintah `/failover [on|off]`, serta pelestarian progres tool saat error/interupsi sehingga `/retry` melanjutkan langsung dari titik terakhir.
- **Pengujian:** Seluruh `121/121` tes Rust lulus (unit & integrasi lintas 13 biner uji).

## v4.2

### Perbaikan
- **Bebas Error `403` pada `lontar update`:** Pemeriksaan pembaruan kini membaca redirect publik `github.com/CRootAgent/crootagent/releases/latest` terlebih dahulu (tanpa terkena batas kuota 60 request/jam GitHub REST API pada IP bersama/Wi-Fi kampus), lalu hanya memuat catatan rilis dari API secara opsional bila ada versi lebih baru.

## v4.1

### Peningkatan & Perbaikan
- **QR Code Jauh Lebih Ringkas (`lontar1z.` + `--active`):** Payload QR kini dikompresi raw-deflate sebelum enkripsi AES-256-GCM dan melepas field kosong/cache `/models`, sehingga ukuran QR terminal menyusut drastis dan langsung muat di jendela terminal normal tanpa perlu zoom-out. Tambahkan `--active` (atau `/qr <pin> active` di TUI) untuk QR paling kecil khusus provider utama.
- **Perintah `/qr` di TUI & Render Kontras Tinggi:** Menambahkan slash command `/qr` dan entri Command Palette khusus QR dengan blok render hitam-putih kontras tinggi.
- **Perbaikan Prompt PIN Terminal:** Memperbaiki perataan baris saat memasukkan ulang PIN pada mode raw terminal di `lontar config export`.

## v4.0

### Fitur Baru (Wave 3: Ekosistem & Power User)
- **QR Code ASCII di Terminal (`lontar config export --qr` & `/export-keys`):** Cetak QR code Unicode kontras tinggi langsung di terminal dari paket `lontar1.` agar bisa dipindai kamera Lontar Android dalam hitungan detik.
- **Tempel Screenshot Clipboard (`Ctrl+V` / `/paste-image`):** Ambil gambar PNG langsung dari clipboard OS (macOS via `pngpaste`/AppleScript native, Linux via `wl-paste`/`xclip`, Windows via PowerShell) untuk dilampirkan ke prompt multimodal TUI.
- **Paritas Manajemen Sesi (Pin, Rename & Export):** Menambahkan `lontar session pin <id>`, `lontar session rename <id> <judul>`, serta perintah TUI `/pin`, `/rename <judul>`, dan `/export [path.md]` dengan pengurutan sesi terpin di paling atas.
- **Diagnostik & Pembaruan (`lontar doctor` & `lontar update`):** Periksa kesehatan konfigurasi, provider aktif, SQLite RAG DB, `ffmpeg`/`ffprobe`, dan `LONTAR.md` dalam satu perintah, serta cek rilis terbaru GitHub lewat `lontar update [--check]`.
- **Konfigurasi System Prompt Kustom & Temperature:** Menambahkan dukungan `lontar config set system_prompt "..."` dan `lontar config set temperature 0.7` (rentang `0.0` sampai `2.0`).

## v3.3

### Fitur Baru (Wave 2: Kualitas Baca, Instruksi Proyek & Scripting)
- **Syntax highlighting kode & tombol `[Salin]` per blok di TUI:** Blok kode Markdown kini diwarnai otomatis sesuai bahasa (Rust, JS/TS, Python, Kotlin, SQL, JSON, Bash, Diff, dll.) dan memiliki tombol klik `[Salin]` langsung pada bingkai atas setiap blok kode.
- **Instruksi proyek otomatis (`LONTAR.md` / `AGENTS.md`) & `.lontarignore`:** Agen otomatis memuat panduan proyek dari `LONTAR.md` (atau `.lontar/LONTAR.md` / `AGENTS.md`) ke system prompt, dan pencarian file/grep kini menghormati aturan `.lontarignore` selain `.gitignore`.
- **Mode piping stdin & output skrip (`--json` / `--quiet`):** Mendukung pipa shell seperti `cat error.log | lontar "jelaskan error ini" --json` atau `echo "ringkas" | lontar -q` untuk otomasi CI dan skrip terminal.

## v3.2

### Fitur Baru & Peningkatan Kenyamanan
- **Riwayat prompt (`Up`/`Down`) & navigasi Readline TUI:** Mendukung `Ctrl+A` (awal baris), `Ctrl+E` (akhir baris), `Ctrl+W` (hapus kata sebelumnya), `Delete` (hapus karakter depan), dan `Alt+Left`/`Alt+Right` (lompat per kata) langsung di composer TUI.
- **Perintah `/retry`, `/regenerate`, & `/edit`:** Ulangi prompt terakhir ketika error atau buat ulang jawaban AI terakhir tanpa mengetik ulang, serta muat kembali prompt user terakhir ke kotak input untuk disunting.
- **Draft per sesi:** Ketikan yang belum terkirim otomatis tersimpan sementara saat berpindah antar sesi atau membuat sesi baru.

### Perbaikan Bug
- **Keamanan kursor UTF-8 penuh:** Memperbaiki ketidakcocokan indeks byte vs karakter pada `Backspace`, `Right`/`End`, multi-baris, modal API key, padding palet perintah, dan `mask_key` agar tidak panic saat memakai emoji atau aksara non-ASCII.
- **Kursor visual multi-baris:** Memperbaiki posisi kursor composer ketika teks mengandung baris baru (`Shift+Enter`).
- **Isolasi sesi & pembersihan state:** Pindah sesi sekarang mereset `session_usage` dan membersihkan checkpoint `/undo` sesi lama; membatalkan generasi (`Esc Esc`/`Ctrl+C`) membersihkan buffer streaming; `/clear` dan `Ctrl+L` turut membersihkan riwayat konteks sesi.
- **Perbaikan lain:** Kolom kosong pada tabel Markdown tidak lagi bergeser, tidak ada lagi duplikasi baris SQLite pada `/attach <media>`, timer loading aktif saat `/attach <dokumen> <prompt>`, antrean prompt tidak macet saat error, status error clipboard kini dilaporkan, direktori non-git tidak lagi memalsukan label `(main)`, dan daftar tugas statis bawaan dihapus.

## v3.1
- Menambahkan dukungan drag & drop berkas dari Finder/File Manager lewat bracketed paste (`Event::Paste`).
- Menambahkan perintah terpadu `/attach` beserta dropdown saran berkas workspace pada `@`, `/attach `, `/media attach `, dan `/context add `.
