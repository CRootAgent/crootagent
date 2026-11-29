# Design Doc: Refactor `tui.rs` & `main.rs` + Paket Lengkap Fitur Media (Gambar, Audio, Video)

**Tanggal:** 2026-11-26  
**Target Repo:** `crootagent-dev/crootagent` (`lontar` v0.2.0)

---

## 1. Intent & Latar Belakang

1. **Modularisasi Kode Monolitik:** `src/tui.rs` (7.534 baris) dan `src/main.rs` (941 baris) menyatukan terlalu banyak tanggung jawab dalam dua berkas besar. Memecahnya ke modul terstruktur mempermudah pemeliharaan, review diff, dan pengembangan fitur lanjutan tanpa mengubah perilaku atau API publik yang sudah diuji.
2. **Paket Lengkap Media dengan Video:** Lontar CLI saat ini baru menangani teks dan PDF (`DocumentEngine`, `ChatMessage.content: Option<String>`). Fitur media menambahkan dukungan end-to-end untuk **Gambar, Audio, dan Video**: lampiran & analisis multimodal di chat, preview thumbnail di TUI, pemrosesan lokal via `ffmpeg`/`ffprobe`, serta tool generasi media untuk agent.

---

## 2. Goals, Non-Goals, & Anti-Goals

### Goals
- Memecah `src/tui.rs` menjadi submodul di `src/tui/` dengan re-export lengkap di `src/tui/mod.rs` agar seluruh test dan pemanggil eksternal tetap kompatibel tanpa perubahan import.
- Meringkas `src/main.rs` menjadi entry point tipis yang memanggil handler di `src/commands/`.
- Menambahkan dukungan media terpadu (`src/media.rs`) untuk format **Image** (`png`, `jpg`, `jpeg`, `webp`, `gif`), **Audio** (`mp3`, `wav`, `ogg`, `m4a`, `flac`, `aac`), dan **Video** (`mp4`, `mov`, `mkv`, `webm`, `avi`).
- Mendukung lampiran media via `@<file>`, `/media attach <path>`, `/context add <media>`, serta subcommand CLI `lontar media ...`.
- Mengirim konten multimodal ke provider LLM sesuai kapabilitas masing-masing:
  - **Gemini:** native `inlineData` (≤ 15 MB) dan **Gemini Files API** upload + polling `ACTIVE` (> 15 MB untuk video/audio/gambar besar).
  - **OpenAI-compatible & Anthropic:** native vision (`image_url` / `image` base64); untuk lampiran **video** pada provider non-video, otomatis melakukan *keyframe sampling* via `ffmpeg` + metadata probe sebagai fallback.
- Menyediakan 3 tool agent (`media_inspect`, `media_process`, `media_generate`) yang terintegrasi dengan `ToolRegistry` dan `PermissionMode` (HITL diff/confirm modal).
- Menyediakan UI media di TUI: strip lampiran aktif di atas composer, preview thumbnail **half-block RGB** (`▀`) untuk gambar dan keyframe video di modal **Media Inspector** (`Ctrl+G` / `Ctrl+X v` / `/media preview`), serta persistensi di `Session` dan SQLite (`media_assets`).

### Non-Goals
- Tidak menggunakan binding FFI C `libav*` (`ffmpeg-next`).
- Tidak memutar video/audio secara real-time di dalam terminal (preview berupa metadata + thumbnail frame/filmstrip + opsi buka di media player OS).
- Tidak menyertakan model gambar/video/TTS (`imagen`, `veo`, `tts`, `whisper`) ke daftar model chat utama di modal Select Model (`is_likely_chat_model()` tetap menyaringnya).

### Anti-Goals
- Merusak kompatibilitas file `sessions/*.json` atau `config.toml` lama (field baru wajib memakai `#[serde(default)]`).
- Merusak tanda tangan simbol publik `lontar::tui::*` yang dipakai integration tests.
- Menjalankan perintah `ffmpeg`/`ffprobe` melalui shell string (`sh -c`); semua proses eksternal wajib memakai argumen array langsung agar aman dari shell injection.

---

## 3. Constraints

- **Toolchain & Cross-OS CI:** Rust 2021 edition; hanya menambah crate `image` (`default-features = false`, fitur `png`, `jpeg`, `webp`, `gif`) di `Cargo.toml` agar build tetap pure-Rust dan tidak mematahkan CI macOS/Linux/Windows.
- **Degradasi Anggun tanpa `ffmpeg`:** Jika `ffmpeg`/`ffprobe` tidak ada di `PATH`:
  - Operasi gambar (metadata + thumbnail TUI + kirim ke Gemini/OpenAI/Anthropic) tetap berjalan 100% via crate `image`.
  - Pengiriman video/audio langsung ke Gemini native tetap berjalan.
  - Operasi transcoding/trim/frame-sampling mengembalikan error informatif cara instalasi `ffmpeg`.
- **Batas Payload & Keamanan:** Batas inline base64 per file dibatasi (15 MB sebelum base64) agar tidak memicu OOM; path media diverifikasi eksistensinya sebagai file reguler sebelum dibaca/diproses.

---

## 4. Approaches Considered

1. **Pendekatan A — Hybrid Native Multimodal + `ffmpeg` Local Engine (Dipilih):**  
   Menggabungkan crate `image` (pure Rust) untuk gambar & rendering thumbnail terminal dengan pemanggilan `ffmpeg`/`ffprobe` CLI untuk video/audio serta Gemini Files API untuk video besar. Build cepat, portabel lintas OS, dan mencakup seluruh fitur paket lengkap dengan video.
2. **Pendekatan B — Embedded `ffmpeg-next` / Pure-Rust Codec (Ditolak):**  
   Menyematkan C FFI `libavcodec`/`libavformat` langsung ke biner Rust. Ditolak karena cross-compile CI sering gagal pada dependency sistem dan encoder video pure-Rust belum matang.

---

## 5. Rancangan Arsitektur

### 5.1 Struktur Refactor `src/tui/` & `src/commands/`

#### `src/tui/` (menggantikan `src/tui.rs`)
- `src/tui/mod.rs`: Theme palette constants (`BG_CANVAS`, `HIGHLIGHT_PEACH`, dll.), deklarasi submodul, `pub use` seluruh simbol publik (`TuiApp`, `AppMode`, `ChatMessageItem`, `QueuedPrompt`, `ModelChoice`, `MODEL_CHOICES`, `PaletteItem`, `PALETTE_ITEMS`, `SlashCommandDef`, `SLASH_COMMANDS`, `ClickAction`, `ClickTarget`, `RichSpan`, `SessionDeleteConfirm`, `PendingConfirmState`, `mode_color_by_name`, `mode_name_normalized`, `last_assistant_message_text`, `format_all_messages_for_copy`, `base64_encode`, `copy_to_clipboard`, `open_url_in_browser`, `get_scanner_state`, `calculate_scanner_index`, `render_scanner_spans`, `render_interrupt_status_spans`, `format_api_error`, `resolve_char_with_shift`, `get_provider_guide`, `run_tui`, `split_markdown_preserving_links`, `parse_inline_spans_with_actions`, `parse_inline_spans`, `render_assistant_markdown_rich`, `render_assistant_markdown`).
- `src/tui/state.rs`: `AppMode`, `TuiApp`, `ChatMessageItem`, `QueuedPrompt`, `PendingConfirmState`, `SessionDeleteConfirm`, manajemen sesi/scroll/clipboard/selection/pending media attachments.
- `src/tui/models.rs`: `ModelChoice`, `ModelChoiceItem`, `MODEL_CHOICES`, logic filter & sync model.
- `src/tui/commands.rs`: `PaletteItem`, `PALETTE_ITEMS`, `SlashCommandDef`, `SLASH_COMMANDS`, filter palette & slash autocomplete.
- `src/tui/clipboard.rs`: `base64_encode`, `copy_to_clipboard`, `open_url_in_browser`, helper format salin chat.
- `src/tui/tasks.rs`: `BgTaskOutput`, `spawn_agent_task`, `spawn_install_skill_task`, `spawn_fetch_models_task`, `spawn_media_preview_task`, `start_queued_task`.
- `src/tui/guide.rs`: `get_provider_guide`, `format_api_error`.
- `src/tui/markdown.rs`: `split_markdown_preserving_links`, `parse_inline_spans_with_actions`, `parse_inline_spans`, `render_table`, `render_assistant_markdown_rich`, `render_assistant_markdown`, wrapper teks.
- `src/tui/events.rs`: `run_tui` event loop, mouse handling, keybindings, modal input, dan eksekusi slash command.
- `src/tui/render/mod.rs`: `ui()`, `has_no_blocking_modal()`, `render_composer_status_bar()`, helper `PALM_OR_MODE()`.
- `src/tui/render/home.rs`: `render_home_view()`.
- `src/tui/render/active.rs`: `render_active_view()`, `render_chat_stream()`.
- `src/tui/render/composer.rs`: `render_input_card()`, `render_media_attachment_strip()`, `render_at_suggestions()`, `render_slash_suggestions()`.
- `src/tui/render/modals.rs`: `render_commands_modal()`, `render_models_modal()`, `render_sessions_modal()`, `render_sources_modal()`, `render_connect_modal()`, `render_confirm_modal()`, `render_permissions_modal()`, `render_usage_modal()`, `render_skills_modal()`.
- `src/tui/render/media.rs`: `render_media_modal()` (Media Inspector & half-block thumbnail preview + action shortcuts).

#### `src/commands/` (menggantikan logika handler di `src/main.rs`)
- `src/main.rs`: Entry point tipis (`Cli::parse()`, `Config::load()`, dispatch subcommand & fallback ke `lontar::tui::run_tui`).
- `src/commands/mod.rs`: Shared helpers (`get_or_create_session`, `print_lontar_banner`, `mask_key`, `print_supported_models`).
- `src/commands/auth.rs`: `handle_auth_command`.
- `src/commands/config.rs`: `handle_config_command`.
- `src/commands/session.rs`: `handle_session_command`.
- `src/commands/skill.rs`: `handle_skill_command`.
- `src/commands/context.rs`: `handle_context_command` (mendukung dokumen + media).
- `src/commands/synth.rs`: `handle_study_guide_command`, `handle_prd_command`, `handle_tasklist_command`.
- `src/commands/db.rs`: `handle_db_command`.
- `src/commands/media.rs`: `handle_media_command` (`inspect`, `extract-frames`, `extract-audio`, `convert`, `trim`, `generate`, `preview`).
- `src/commands/repl.rs`: `run_single_task`, `run_interactive_session`, `run_workspace_tests`, `print_help`.

---

### 5.2 Pipeline Media & Video (`src/media.rs`)

#### Model Data
- `MediaKind` (`Image`, `Audio`, `Video`): deteksi dari ekstensi file + mapping MIME type (`image/png`, `video/mp4`, `audio/mpeg`, dll.).
- `MediaMetadata`:
  - `kind: MediaKind`, `mime_type: String`, `file_name: String`, `file_path: String`, `size_bytes: u64`
  - `width: Option<u32>`, `height: Option<u32>`
  - `duration_secs: Option<f64>`, `codec: Option<String>`, `fps: Option<f64>`, `has_audio: Option<bool>`
- `MediaAttachment` (di `src/session.rs`, disimpan di `ChatMessage.attachments: Vec<MediaAttachment>` dengan `#[serde(default, skip_serializing_if = "Vec::is_empty")]`):
  - `path: String`, `mime_type: String`, `kind: MediaKind`, `metadata: Option<MediaMetadata>`, `caption: Option<String>`
  - Catatan penting: base64/bytes mentah **tidak** disimpan di `sessions/*.json` agar file sesi tetap kecil; bytes dibaca on-demand saat pengiriman ke provider.
- `MediaEngine`:
  - `probe(path) -> Result<MediaMetadata>`: gunakan `image::image_dimensions` untuk gambar, dan `ffprobe -v quiet -print_format json -show_format -show_streams` untuk audio/video (fallback ke metadata file dasar jika `ffprobe` tidak tersedia).
  - `render_halfblock_preview(path, max_w, max_h) -> Result<Vec<Line<'static>>>`: decode gambar langsung via `image`, atau ekstrak frame representatif ke temp PNG via `ffmpeg` lalu render pakai karakter Unicode `▀` dengan foreground (pixel atas) & background (pixel bawah) `Color::Rgb(r, g, b)`.
  - `extract_video_keyframes(path, count, out_dir) -> Result<Vec<PathBuf>>`: sampling merata berdasarkan durasi video untuk fallback model Vision non-video maupun inspeksi frame.
  - `extract_audio(path, out_path, format) -> Result<PathBuf>`
  - `trim_video(path, start, duration_or_end, out_path) -> Result<PathBuf>`
  - `convert_media(path, out_path, width_opt, fps_opt) -> Result<PathBuf>`
  - `encode_file_base64(path, max_bytes) -> Result<String>`

---

### 5.3 Integrasi Multimodal Provider & Agent

1. **`ChatMessage` (`src/session.rs`):**
   - Tambah field `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub attachments: Vec<MediaAttachment>`.
   - Konstruktor lama (`ChatMessage::user`, `system`, `assistant`, `tool_response`) tetap tidak berubah; tambah `ChatMessage::user_with_attachments(content, attachments)`.
2. **`Agent` (`src/agent.rs`):**
   - `process_inline_mentions_with_media(input: &str) -> (String, Vec<MediaAttachment>)`: selain mengekstrak teks dari file kode/PDF seperti sekarang, jika `@path` menunjuk ke file gambar/audio/video yang valid, file itu dimasukkan sebagai `MediaAttachment` dengan ringkasan metadata di teks prompt (`[Lampiran Media @demo.mp4: Video 1920x1080, 12.4s]`). `process_inline_mentions(input)` tetap ada sebagai wrapper kompatibel untuk pemanggil lama.
   - Tambah `step_with_attachments(...)` / teruskan `attachments` dari composer TUI & CLI.
3. **`GeminiProvider` (`src/provider/gemini.rs`):**
   - Jika lampiran ≤ 15 MB: kirim sebagai `{ "inlineData": { "mimeType": ..., "data": <base64> } }` di dalam `parts` (gambar, audio, dan video didukung native).
   - Jika lampiran > 15 MB: unggah ke Gemini Files API (`POST /upload/v1beta/files` resumable upload), tunggu state `ACTIVE` (polling dengan timeout), lalu kirim `{ "fileData": { "mimeType": ..., "fileUri": <uri> } }`.
4. **`OpenAiProvider` (`src/provider/openai.rs`):**
   - Jika `msg.attachments` kosong, format `"content": string` persis seperti sekarang (kompatibel 100% dengan Groq/DeepSeek/OpenRouter text-only).
   - Jika ada lampiran gambar: format `"content": [ { "type": "text", ... }, { "type": "image_url", "image_url": { "url": "data:<mime>;base64,<b64>" } } ]`.
   - Jika ada lampiran **video**: jika `ffmpeg` tersedia, otomatis ekstrak 4 keyframe PNG terkompresi + sertakan metadata video sebagai catatan teks + `image_url` frame agar provider vision (GPT-4o / OpenRouter vision / Ollama LLaVA / Qwen-VL) tetap dapat memahami isi video.
   - Jika ada lampiran **audio** pada non-Gemini: sertakan metadata audio terstruktur & saran penggunaan tool `media_process` (tidak melakukan implicit Whisper upload di dalam `chat()` agar tidak menimbulkan panggilan/biaya API tersembunyi).
5. **`AnthropicProvider` (`src/provider/anthropic.rs`):**
   - Gambar dikirim sebagai `{ "type": "image", "source": { "type": "base64", "media_type": ..., "data": ... } }`; video memakai fallback keyframe sampling yang sama; audio menyertakan metadata audio.

### 5.3B Keputusan Teknis (Disetujui Pengguna & Builder Calls)
- **Pemilihan Provider `media_generate`:** Jika provider chat aktif tidak mendukung generasi media yang diminta (atau user tidak menuliskan `provider` eksplisit), `media_generate` otomatis memilih provider bermedia yang memiliki API key di `Config::load()` (prioritas `gemini_api_key` untuk Imagen/Veo, `openai_api_key` untuk DALL-E/TTS). Polling Veo `predictLongRunning` berjalan sinkron di dalam `execute()` hingga selesai tanpa mengubah signature trait `Tool`.
- **Failover `LlmRouter` pada Prompt Bermedia:** Saat pesan mengandung `attachments`, `LlmRouter` memprioritaskan kandidat failover yang mendukung multimodal/vision terlebih dahulu (`gemini`, `openai`, `anthropic`, `openrouter` vision); jika seluruh endpoint multimodal tidak tersedia/gagal, payload lampiran didegradasi menjadi ringkasan metadata teks agar provider teks tetap dapat merespons.
- **Peran `/context add <media>` & Tabel `media_assets`:** `/context add <media>` menyimpan aset ke tabel `media_assets` sebagai katalog metadata sesi (ringkasannya disuntikkan ke konteks agar agent sadar aset tersedia & dapat memanggil `media_inspect`), sedangkan pengiriman biner/frame multimodal penuh bersifat per-prompt lewat `@file`, `/media attach`, atau `--media`.
- **Kompatibilitas Struct TUI Publik:** `ChatMessageItem` dan `QueuedPrompt` mempertahankan field publik yang ada agar `tests/test_tui_markdown.rs` dan `tests/test_tui_slash_and_scroll.rs` tetap kompilasi tanpa perubahan; lampiran media antrean dikelola lewat state terpisah di `TuiApp` (`pending_media` & `queued_media`).
- **Shortcut Media Inspector (`Ctrl+G` & `Ctrl+X v` + `/media preview`):** Karena `Ctrl+M` menghasilkan `\r` (Enter) pada terminal tanpa Kitty keyboard enhancement (seperti macOS Terminal.app / tmux default), Media Inspector memakai `Ctrl+G` dan chord `Ctrl+X v` (serta `/media preview`) agar tidak bentrok dengan submit prompt.
- **Integrasi `ToolRegistry` & Test:** `ToolRegistry::default()` mendaftarkan 3 tool media (`media_inspect` read-only, `media_process` dan `media_generate` destructive -> total 12 tool, 7 read-only), dan `tests/test_tools.rs` diperbarui mengikuti daftar tool baru tersebut.

---

### 5.4 Tools Agent, SQLite, CLI & TUI

1. **Agent Tools (`src/tools/media.rs`):**
   - `media_inspect` (`is_destructive() == false`): probe metadata gambar/audio/video + daftar stream/durasi/resolusi; aman di mode `Plan` & `Study`.
   - `media_process` (`is_destructive() == true`): jalankan aksi aman terstruktur (`extract_frames`, `extract_audio`, `trim`, `resize`, `convert`, `thumbnail`) via `ffmpeg` dengan HITL diff/confirmation preview.
   - `media_generate` (`is_destructive() == true`): generasi media via API provider yang terkonfigurasi:
     - **Image:** Gemini Imagen (`predict` / `generateImages`) atau OpenAI-compatible `/images/generations` (DALL-E / custom image endpoint).
     - **Video:** Gemini Veo (`predictLongRunning` + polling operasi) jika model/key Gemini mendukung, dengan status progres & penyimpanan ke path output.
     - **Audio (TTS):** OpenAI-compatible `/audio/speech` atau endpoint kustom.
2. **SQLite (`src/db.rs`):**
   - Tambah tabel `media_assets` (`id`, `session_id`, `file_path`, `media_kind`, `mime_type`, `file_size`, `duration_secs`, `width`, `height`, `created_at`) + CRUD (`insert_media_asset`, `list_media_assets`, `delete_media_asset`, `clear_session_media`).
3. **CLI (`src/cli.rs` & `src/commands/media.rs`):**
   - Tambah subcommand `lontar media <inspect|extract-frames|extract-audio|trim|convert|generate|preview|list>` + opsi `--media <PATH>` global/run/chat.
4. **TUI (`src/tui/`):**
   - State `pending_media: Vec<MediaAttachment>`, `show_media_modal: bool`, `selected_media_index: usize`, `media_preview_lines: Vec<Line<'static>>`, `media_preview_target: Option<String>`.
   - Drag-and-drop atau ketik `@file.{png,mp4,mp3,...}` atau `/media attach <path>`: otomatis masuk ke `pending_media` & tampil sebagai strip pill di atas composer.
   - `/media` commands: `/media attach <path>`, `/media list`, `/media preview [idx|path]`, `/media clear`, `/media frames <video> [n]`, `/media audio <video>`, `/media generate <image|video|tts> <prompt>`.
   - Modal **Media Inspector** (`Ctrl+G` / `Ctrl+X v` atau `/media preview`): daftar media di pesan/lampiran/sesi di panel kiri, metadata lengkap + **half-block RGB thumbnail** di panel kanan, tombol cepat `[Enter] Lampirkan`, `[O] Buka di OS`, `[F] Ekstrak Frame` (video), `[D] Hapus`.

---

## 6. Rencana Verifikasi

1. `cargo test` di `crootagent-dev/crootagent` — seluruh test lama (`test_config`, `test_db`, `test_document`, `test_router`, `test_session`, `test_tools`, `test_tui_markdown`, `test_tui_slash_and_scroll`) tetap lulus 100%.
2. Unit & integration tests baru (`tests/test_media.rs`):
   - Deteksi `MediaKind` & MIME type (image/audio/video).
   - Probe gambar valid (buat PNG via crate `image` di `TempDir`), half-block thumbnail generation.
   - Jika `ffprobe`/`ffmpeg` tersedia: generate test video sintetis singkat via `ffmpeg -f lavfi -i testsrc=...`, uji `probe`, `extract_video_keyframes`, `extract_audio`, `trim_video`.
   - Backward-compatibility deserialisasi `ChatMessage` lama tanpa field `attachments`, serta serialisasi multimodal `OpenAiProvider` & `GeminiProvider` JSON payload.
   - Database CRUD `media_assets`.
   - Registrasi tool `media_inspect`, `media_process`, `media_generate` dan `requires_approval` di `ToolRegistry`.
3. `cargo build --release` / `cargo clippy` atau `cargo check` tanpa warning unused/dead-code baru.
