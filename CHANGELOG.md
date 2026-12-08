# Changelog Lontar CLI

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
