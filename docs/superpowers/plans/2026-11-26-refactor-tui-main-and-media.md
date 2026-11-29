# Refactor `tui.rs` & `main.rs` + Paket Lengkap Fitur Media (Video) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Memecah `src/tui.rs` (7.534 baris) dan `src/main.rs` (941 baris) menjadi modul yang bersih serta menambahkan paket lengkap fitur media (gambar, audio, video): lampiran multimodal, fallback `ffmpeg` keyframe, tools agent (`media_inspect`, `media_process`, `media_generate`), subcommand CLI `lontar media`, dan TUI Media Inspector dengan preview thumbnail half-block RGB.

**Architecture:** `src/tui.rs` dipecah menjadi submodul `src/tui/*` dengan re-export lengkap di `src/tui/mod.rs` agar seluruh test dan pemanggil lama tetap kompatibel, sementara handler CLI dipindahkan ke `src/commands/*`. Pipeline media (`src/media.rs`) memakai crate `image` (pure Rust) untuk gambar/preview half-block dan `ffmpeg`/`ffprobe` CLI untuk video/audio, terhubung ke `ChatMessage.attachments`, `GeminiProvider` (inline + Files API), `OpenAiProvider`/`AnthropicProvider` (vision + keyframe fallback), `LlmRouter` (failover sadar-modalitas), SQLite `media_assets`, dan `ToolRegistry`.

**Tech Stack:** Rust 2021, `ratatui` 0.29, `crossterm` 0.28, `tokio` 1.38, `reqwest` 0.12, `rusqlite` 0.31, `image` 0.25 (png/jpeg/webp/gif, no default features), `ffmpeg`/`ffprobe` CLI.

**Spec:** [2026-11-26-refactor-tui-main-and-media-design.md](../specs/2026-11-26-refactor-tui-main-and-media-design.md)

## Global Constraints
- Pertahankan seluruh simbol publik `lontar::tui::*` agar `tests/test_tui_markdown.rs` dan `tests/test_tui_slash_and_scroll.rs` kompilasi tanpa ubahan.
- Pertahankan kompatibilitas file `sessions/*.json` dan `config.toml` lama (gunakan `#[serde(default)]` pada field baru).
- Hanya tambah crate `image` (`default-features = false`, fitur `png`, `jpeg`, `webp`, `gif`) di `Cargo.toml`; tanpa binding C `libav*` (`ffmpeg-next`).
- Semua pemanggilan `ffmpeg`/`ffprobe` wajib memakai argumen array (`Command::new(...).args([...])`), dilarang memakai `sh -c`.
- Batas payload inline base64 maksimal 15 MB per file; file Gemini > 15 MB otomatis memakai Gemini Files API.
- `is_likely_chat_model()` tetap menyaring model non-chat (`imagen`, `veo`, `tts`, `whisper`, `dall-e`).

## Review Focus
- File sesi JSON lama tanpa field `attachments` tidak boleh gagal deserialize di `SessionStore::load`.
- `@email@domain.com` dan `@path_tidak_ada.mp4` tidak boleh memicu error atau salah terdeteksi sebagai lampiran media.
- Prompt bermedia yang melakukan failover ke provider teks-only tidak boleh mengirim payload `image_url` mentah hingga HTTP 400 tanpa fallback metadata teks.
- Mesin tanpa `ffmpeg`/`ffprobe` di `PATH` tetap bisa memproses gambar (probe + half-block + vision) dan menampilkan error informatif saat operasi video/audio lokal diminta.
- Penambahan `media_inspect`, `media_process`, `media_generate` ke `ToolRegistry::default()` tetap menjaga `PermissionMode` (`media_inspect` read-only; `media_process` & `media_generate` meminta konfirmasi HITL sesuai mode).

---

### Task 1: Refactor `src/main.rs` ke `src/commands/*`

**Files:**
- Create: `src/commands/mod.rs`, `src/commands/auth.rs`, `src/commands/config.rs`, `src/commands/session.rs`, `src/commands/skill.rs`, `src/commands/context.rs`, `src/commands/synth.rs`, `src/commands/db.rs`, `src/commands/repl.rs`
- Modify: `src/main.rs`
- Test: `cargo check --all-targets && cargo test`

**Interfaces:**
- Consumes: `lontar::cli::*`, `lontar::config::Config`, `lontar::session::*`, `lontar::db::*`, `lontar::document::DocumentEngine`, `lontar::router::*`, `lontar::skills`, `lontar::tui::run_tui`
- Produces: Entry point tipis di `src/main.rs` (~60–90 baris) dan fungsi handler publik `crate::commands::*`

- [ ] **Step 1: Verifikasi baseline test sebelum refactor**
  Run: `cd crootagent-dev/crootagent && cargo test`
  Expected: PASS seluruh 8 file test eksisting.

- [ ] **Step 2: Buat modul `src/commands/*` dan pindahkan handler dari `src/main.rs`**
  Pecah fungsi `handle_auth_command`, `handle_config_command`, `handle_session_command`, `handle_skill_command`, `handle_context_command`, `handle_study_guide_command`, `handle_prd_command`, `handle_tasklist_command`, `handle_db_command`, `run_single_task`, `run_interactive_session`, `run_workspace_tests`, `print_help`, `get_or_create_session`, `print_lontar_banner`, `print_supported_models`, `mask_key` ke file masing-masing di `src/commands/` tanpa mengubah perilaku CLI.

- [ ] **Step 3: Ringkas `src/main.rs` agar hanya berisi `mod commands;`, `main()`, dan match dispatch**

- [ ] **Step 4: Verifikasi kompilasi dan test**
  Run: `cd crootagent-dev/crootagent && cargo test`
  Expected: PASS tanpa error atau warning baru.

---

### Task 2: Refactor `src/tui.rs` ke `src/tui/*` dengan Re-export Utuh

**Files:**
- Delete/Replace: `src/tui.rs` -> `src/tui/mod.rs`
- Create: `src/tui/state.rs`, `src/tui/models.rs`, `src/tui/commands.rs`, `src/tui/clipboard.rs`, `src/tui/tasks.rs`, `src/tui/guide.rs`, `src/tui/markdown.rs`, `src/tui/events.rs`, `src/tui/render/mod.rs`, `src/tui/render/home.rs`, `src/tui/render/active.rs`, `src/tui/render/composer.rs`, `src/tui/render/modals.rs`
- Test: `tests/test_tui_markdown.rs`, `tests/test_tui_slash_and_scroll.rs`

**Interfaces:**
- Consumes: modul core `lontar::{agent, config, db, diff, document, provider, router, session, skills, tools}`
- Produces: `pub use` seluruh simbol publik `lontar::tui` di `src/tui/mod.rs` (`TuiApp`, `AppMode`, `ChatMessageItem`, `QueuedPrompt`, `ModelChoice`, `MODEL_CHOICES`, `PaletteItem`, `PALETTE_ITEMS`, `SlashCommandDef`, `SLASH_COMMANDS`, `ClickAction`, `ClickTarget`, `RichSpan`, `SessionDeleteConfirm`, `PendingConfirmState`, `mode_color_by_name`, `mode_name_normalized`, `last_assistant_message_text`, `format_all_messages_for_copy`, `base64_encode`, `copy_to_clipboard`, `open_url_in_browser`, `get_scanner_state`, `calculate_scanner_index`, `render_scanner_spans`, `render_interrupt_status_spans`, `format_api_error`, `resolve_char_with_shift`, `get_provider_guide`, `run_tui`, `split_markdown_preserving_links`, `parse_inline_spans_with_actions`, `parse_inline_spans`, `render_assistant_markdown_rich`, `render_assistant_markdown`).

- [ ] **Step 1: Buat direktori `src/tui/` dan `src/tui/render/`, pindahkan tiap domain ke file terpisah**
  - `mod.rs`: konstanta palet warna, `PLACEHOLDERS`, `TIPS`, deklarasi submodul, dan `pub use`.
  - `state.rs`: `TerminalGuard`, `AppMode`, `ChatMessageItem`, `QueuedPrompt`, `ClickAction`, `ClickTarget`, `RichSpan`, `SessionDeleteConfirm`, `PendingConfirmState`, `impl TuiApp` (kecuali filter model/palette).
  - `models.rs`, `commands.rs`, `clipboard.rs`, `tasks.rs`, `guide.rs`, `markdown.rs`, `events.rs`, `render/*`: pindahkan fungsi persis tanpa mengubah logika.

- [ ] **Step 2: Hapus `src/tui.rs` lama setelah `src/tui/mod.rs` siap dan pastikan tidak ada konflik modul**

- [ ] **Step 3: Verifikasi seluruh test suite**
  Run: `cd crootagent-dev/crootagent && cargo test`
  Expected: PASS 100%, termasuk `test_tui_markdown` dan `test_tui_slash_and_scroll` tanpa ubahan file test.

---

### Task 3: Core Media Engine (`src/media.rs`) & Preview Half-Block

**Files:**
- Modify: `Cargo.toml`, `src/lib.rs`
- Create: `src/media.rs`, `tests/test_media.rs`

**Interfaces:**
- Produces:
  - `pub enum MediaKind { Image, Audio, Video }`
  - `pub struct MediaMetadata { pub kind: MediaKind, pub mime_type: String, pub file_name: String, pub file_path: String, pub size_bytes: u64, pub width: Option<u32>, pub height: Option<u32>, pub duration_secs: Option<f64>, pub codec: Option<String>, pub fps: Option<f64>, pub has_audio: Option<bool> }`
  - `pub struct MediaEngine;`
    - `detect_kind(path: &Path) -> Option<MediaKind>`
    - `mime_for_path(path: &Path) -> Option<String>`
    - `has_ffmpeg() -> bool` / `has_ffprobe() -> bool`
    - `probe(path: &Path) -> Result<MediaMetadata>`
    - `render_halfblock_preview(path: &Path, max_w: u16, max_h: u16) -> Result<Vec<Line<'static>>>`
    - `extract_video_keyframes(path: &Path, count: usize, out_dir: &Path) -> Result<Vec<PathBuf>>`
    - `extract_audio(path: &Path, out_path: &Path, format: &str) -> Result<PathBuf>`
    - `trim_video(path: &Path, start: &str, duration: &str, out_path: &Path) -> Result<PathBuf>`
    - `convert_media(path: &Path, out_path: &Path, width: Option<u32>, fps: Option<u32>) -> Result<PathBuf>`
    - `encode_file_base64(path: &Path, max_bytes: u64) -> Result<String>`

- [ ] **Step 1: Tambah dependency `image` di `Cargo.toml` dan ekspor `pub mod media;` di `src/lib.rs`**

- [ ] **Step 2: Tulis test awal di `tests/test_media.rs`**
  Uji `detect_kind`, `mime_for_path`, `probe` PNG sintetis, `render_halfblock_preview` (verifikasi ada karakter `'▀'`), `encode_file_base64` batas ukuran, serta (jika `ffmpeg` tersedia) test video sintetis `testsrc` untuk `probe`, `extract_video_keyframes`, `extract_audio`, `trim_video`.

- [ ] **Step 3: Jalankan test untuk memastikan fail sebelum implementasi**
  Run: `cd crootagent-dev/crootagent && cargo test --test test_media`
  Expected: FAIL (belum ada `lontar::media`).

- [ ] **Step 4: Implementasikan `src/media.rs`**
  Gunakan `image` untuk decode/resize gambar & `▀` RGB half-block; gunakan `Command::new("ffprobe")`/`Command::new("ffmpeg")` dengan argumen array langsung dan pesan error jelas bila `ffmpeg` tidak ditemukan.

- [ ] **Step 5: Verifikasi `test_media` lulus**
  Run: `cd crootagent-dev/crootagent && cargo test --test test_media`
  Expected: PASS.

---

### Task 4: Session, SQLite `media_assets`, Provider Multimodal & Failover Sadar-Modalitas

**Files:**
- Modify: `src/session.rs`, `src/db.rs`, `src/provider/mod.rs`, `src/provider/gemini.rs`, `src/provider/openai.rs`, `src/provider/anthropic.rs`, `src/router.rs`
- Test: `tests/test_media.rs`, `tests/test_session.rs`, `tests/test_db.rs`, `tests/test_router.rs`

**Interfaces:**
- Consumes: `crate::media::{MediaEngine, MediaKind, MediaMetadata}`
- Produces:
  - `MediaAttachment` & `ChatMessage.attachments` (`#[serde(default, skip_serializing_if = "Vec::is_empty")]`) + `ChatMessage::user_with_attachments`
  - `DbMediaAsset` + `Database::{insert_media_asset, list_media_assets, delete_media_asset, clear_session_media}`
  - `provider::{provider_supports_vision, provider_supports_video}` + `LlmRouter::build_candidates_for_messages`
  - Helper serialisasi payload yang dapat diuji unit test di `GeminiProvider`, `OpenAiProvider`, `AnthropicProvider`

- [ ] **Step 1: Tambah test ke `tests/test_media.rs`**
  - Deserialisasi JSON `ChatMessage` lama tanpa field `attachments` sukses dengan `attachments.is_empty()`.
  - CRUD `media_assets` di `Database::open_in_memory()`.
  - `OpenAiProvider` payload builder: gambar menghasilkan array `content` berisi `image_url`; audio/non-vision menyertakan metadata teks tanpa crash.
  - `GeminiProvider` payload builder: lampiran ≤ 15 MB menghasilkan `inlineData`.
  - `LlmRouter`: saat pesan mengandung gambar/video, kandidat multimodal (`gemini`, `openai`, `anthropic`, `openrouter`) diprioritaskan sebelum provider teks-only; jika provider teks-only tetap terpilih/dijalankan, `OpenAiProvider` mendegradasi attachment menjadi ringkasan metadata teks alih-alih mengirim `image_url` ke endpoint teks-only (seperti `deepseek`/`groq` non-vision).

- [ ] **Step 2: Implementasikan `MediaAttachment` di `src/session.rs` dan `media_assets` di `src/db.rs`**

- [ ] **Step 3: Implementasikan dukungan multimodal di `src/provider/{mod,gemini,openai,anthropic}.rs` & `src/router.rs`**
  - `GeminiProvider`: `inlineData` (≤ 15 MB) dan Gemini Files API resumable upload + polling `ACTIVE` (> 15 MB).
  - `OpenAiProvider`: `image_url` base64 untuk gambar, auto-sampling 4 keyframe PNG untuk video (jika `ffmpeg` tersedia), dan fallback metadata teks untuk provider teks-only atau audio.
  - `AnthropicProvider`: blok `image` base64 + keyframe fallback video + metadata audio.
  - `LlmRouter`: cek apakah `messages` memiliki attachments dan urutkan kandidat failover agar provider multimodal diprioritaskan.

- [ ] **Step 4: Jalankan test**
  Run: `cd crootagent-dev/crootagent && cargo test --test test_media --test test_session --test test_db --test test_router`
  Expected: PASS.

---

### Task 5: Agent Inline Media, Grounding Katalog Media & Media Tools (`media_inspect`, `media_process`, `media_generate`)

**Files:**
- Create: `src/tools/media.rs`
- Modify: `src/tools/mod.rs`, `src/agent.rs`, `tests/test_tools.rs`, `tests/test_media.rs`

**Interfaces:**
- Consumes: `crate::media::MediaEngine`, `crate::config::Config`, `crate::db::Database`
- Produces:
  - `MediaInspectTool` (`media_inspect`, `is_destructive() == false`)
  - `MediaProcessTool` (`media_process`, `is_destructive() == true`)
  - `MediaGenerateTool` (`media_generate`, `is_destructive() == true`)
  - `Agent::process_inline_mentions_with_media(input: &str) -> (String, Vec<MediaAttachment>)`
  - `Agent::step_with_attachments(&self, session: &mut Session, user_input: &str, attachments: Vec<MediaAttachment>, mode: &str) -> Result<StepOutcome>`

- [ ] **Step 1: Tambah test di `tests/test_tools.rs` & `tests/test_media.rs`**
  - Update `test_tool_registry`: 12 total tools, 7 read-only (`media_inspect` non-destructive, `media_process` & `media_generate` destructive).
  - Uji `MediaInspectTool` pada PNG sintetis di `TempDir`.
  - Uji `Agent::process_inline_mentions_with_media` mengabaikan `user@example.com`, mengekstrak teks `@file.rs`, dan mengumpulkan `MediaAttachment` untuk `@foto.png` / `@clip.mp4`.

- [ ] **Step 2: Implementasikan `src/tools/media.rs`**
  - `media_inspect`: probe metadata + ringkasan stream.
  - `media_process`: aksi `extract_frames`, `extract_audio`, `trim`, `convert`, `thumbnail` via `MediaEngine`.
  - `media_generate`: aksi `image` (Gemini Imagen `:predict` atau OpenAI `/images/generations`), `video` (Gemini Veo `:predictLongRunning` + polling), `audio` (OpenAI `/audio/speech`); otomatis mencari API key yang tersedia di `Config::load()` jika provider aktif tidak mendukung generasi media.

- [ ] **Step 3: Daftarkan 3 tool di `src/tools/mod.rs` dan perbarui `src/agent.rs`**
  - Tambah `process_inline_mentions_with_media` & `step_with_attachments`.
  - Suntikkan katalog ringkas `media_assets` sesi dari SQLite ke konteks grounded (tanpa mengirim ulang biner penuh otomatis tiap giliran).
  - Tambah deskripsi konfirmasi HITL untuk `media_inspect`, `media_process`, `media_generate` di `build_confirm_request`.

- [ ] **Step 4: Jalankan test**
  Run: `cd crootagent-dev/crootagent && cargo test --test test_tools --test_media`
  Expected: PASS.

---

### Task 6: Subcommand CLI `lontar media`, `--media`, dan `/context add <media>`

**Files:**
- Modify: `src/cli.rs`, `src/main.rs`, `src/commands/mod.rs`, `src/commands/context.rs`, `src/commands/repl.rs`
- Create: `src/commands/media.rs`

**Interfaces:**
- Produces:
  - `Cli.media: Vec<String>` (`--media <PATH>`)
  - `Commands::Media(MediaArgs)` (`Inspect`, `ExtractFrames`, `ExtractAudio`, `Trim`, `Convert`, `Generate`, `Preview`, `List`)
  - `/context add <media>` menyimpan metadata ke SQLite `media_assets` melalui `MediaEngine::probe` + `Database::insert_media_asset`.

- [ ] **Step 1: Tambah `MediaArgs`, `MediaCommands`, dan `--media` di `src/cli.rs`**

- [ ] **Step 2: Buat `src/commands/media.rs` dan sambungkan di `src/main.rs`, `src/commands/context.rs`, `src/commands/repl.rs`**
  - Subcommand `preview` mencetak metadata + preview ANSI terminal dari `render_halfblock_preview`.
  - `run_single_task` dan `run_interactive_session` meneruskan `--media` ke `step_with_attachments`.
  - `lontar context add <media>` dan `lontar context list` mengenali file gambar/audio/video dan menyimpannya ke `media_assets`.

- [ ] **Step 3: Verifikasi CLI help & compile**
  Run: `cd crootagent-dev/crootagent && cargo run -- media --help && cargo test`
  Expected: PASS.

---

### Task 7: TUI Media Attachments, `/media` Slash Commands & Modal Media Inspector (`Ctrl+G` / `Ctrl+X v`)

**Files:**
- Modify: `src/tui/mod.rs`, `src/tui/state.rs`, `src/tui/commands.rs`, `src/tui/tasks.rs`, `src/tui/events.rs`, `src/tui/render/mod.rs`, `src/tui/render/home.rs`, `src/tui/render/active.rs`, `src/tui/render/composer.rs`, `src/tui/render/modals.rs`
- Create: `src/tui/render/media.rs`
- Modify/Test: `tests/test_tui_slash_and_scroll.rs`, `tests/test_media.rs`

**Interfaces:**
- Produces:
  - Field `TuiApp`: `pending_media: Vec<MediaAttachment>`, `queued_media: VecDeque<Vec<MediaAttachment>>`, `session_media: Vec<DbMediaAsset>`, `show_media_modal: bool`, `selected_media_index: usize`, `media_preview_lines: Vec<Line<'static>>`, `media_preview_path: Option<String>`
  - Method `TuiApp`: `attach_media_path(&mut self, path: &Path) -> Result<MediaAttachment>`, `open_media_modal(&mut self)`, `refresh_media_preview(&mut self)`
  - Slash commands baru di `SLASH_COMMANDS`: `/media`, `/media attach`, `/media preview`, `/media clear`
  - `PALETTE_ITEMS`: `"Media Inspector & Preview"` (`ctrl+g`, action `"media_ui"`)

- [ ] **Step 1: Tambah test di `tests/test_tui_slash_and_scroll.rs` / `tests/test_media.rs`**
  - Uji `attach_media_path` menambah PNG ke `pending_media`, `open_media_modal` membuka modal & menghasilkan `media_preview_lines` berisi `'▀'`, dan slash command `/media` terdeteksi di `get_matching_slash_commands()`.

- [ ] **Step 2: Tambah state & helper media di `src/tui/state.rs`, `src/tui/commands.rs`, `src/tui/tasks.rs`**
  - `spawn_agent_task_with_media` meneruskan `pending_media` ke `Agent::step_with_attachments` sementara `QueuedPrompt` tetap mempertahankan struct lamanya via `queued_media`.
  - Background task `BgTaskOutput::MediaProcessed` untuk operasi non-blocking dari TUI (`/media frames`, `/media audio`, `/media generate`).

- [ ] **Step 3: Implementasikan `src/tui/render/media.rs` & strip pill lampiran di `composer.rs` / `home.rs` / `active.rs`**
  - Tampilkan pill lampiran media aktif di atas composer saat `pending_media` tidak kosong.
  - Modal **Media Inspector** (`Ctrl+G`, `Ctrl+X v`, atau `/media preview`): panel kiri daftar media (`pending_media` + `session_media`), panel kanan metadata lengkap + preview half-block RGB (`▀`), shortcut `[Enter]` lampirkan ke prompt, `[O]` buka di OS player, `[F]` ekstrak frame (video), `[D]` hapus dari daftar/sesi, `[Esc]` tutup.

- [ ] **Step 4: Sambungkan keybindings & slash command `/media` + `/context add <media>` di `src/tui/events.rs`**

- [ ] **Step 5: Verifikasi menyeluruh akhir**
  Run: `cd crootagent-dev/crootagent && cargo test && cargo build --release`
  Expected: Seluruh unit & integration tests PASS 100%, release binary `target/release/lontar` berhasil di-build tanpa error.
