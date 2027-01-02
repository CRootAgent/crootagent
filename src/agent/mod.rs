mod context;

use anyhow::Result;
use colored::*;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::task::JoinSet;

use crate::config::{Config, PermissionMode};
use crate::db::Database;
use crate::diff::{DiffLineKind, DiffPreviewLine, DiffViewer};
use crate::document::DocumentEngine;
use crate::media::MediaEngine;
use crate::provider::{FailoverInfo, LlmProvider, StreamDeltaCallback, TokenUsage};
use crate::router::HealthRegistry;
use crate::session::{ChatMessage, MediaAttachment, Session, SessionStore};
use crate::skills;
use crate::tools::edit_file::compute_edited_content;
use crate::tools::ToolRegistry;

#[derive(Debug, Clone)]
pub struct ToolConfirmRequest {
    pub tool_name: String,
    pub target_path: Option<String>,
    pub summary: String,
    pub diff_lines: Vec<DiffPreviewLine>,
}

pub type ConfirmCallback = Arc<
    dyn Fn(ToolConfirmRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>
        + Send
        + Sync,
>;

pub type ProgressCallback = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct FileCheckpoint {
    pub path: PathBuf,
    pub existed: bool,
    pub previous_bytes: Option<Vec<u8>>,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct CompactOutcome {
    pub removed_messages: usize,
    pub before_tokens: usize,
    pub after_tokens: usize,
    pub used_llm_summary: bool,
    pub summary_preview: String,
}

#[derive(Debug, Clone)]
pub struct StepOutcome {
    pub reply: String,
    pub reasoning: Option<String>,
    pub model_used: String,
    pub usage: Option<TokenUsage>,
    pub failover: Option<FailoverInfo>,
}

pub struct Agent {
    pub provider: Arc<dyn LlmProvider>,
    pub tools: ToolRegistry,
    pub config: Config,
    pub auto_confirm: bool,
    pub db: Option<Arc<std::sync::Mutex<Database>>>,
    pub quiet: bool,
    pub confirm_handler: Option<ConfirmCallback>,
    pub progress_handler: Option<ProgressCallback>,
    pub stream_handler: Option<StreamDeltaCallback>,
    pub persist_session: bool,
    pub health: Arc<std::sync::Mutex<HealthRegistry>>,
    pub checkpoints: Arc<std::sync::Mutex<Vec<FileCheckpoint>>>,
}

impl Clone for Agent {
    fn clone(&self) -> Self {
        Self {
            provider: self.provider.clone(),
            tools: self.tools.clone(),
            config: self.config.clone(),
            auto_confirm: self.auto_confirm,
            db: self.db.clone(),
            quiet: self.quiet,
            confirm_handler: self.confirm_handler.clone(),
            progress_handler: self.progress_handler.clone(),
            stream_handler: self.stream_handler.clone(),
            persist_session: self.persist_session,
            health: self.health.clone(),
            checkpoints: self.checkpoints.clone(),
        }
    }
}

impl Agent {
    pub fn emit_progress(&self, msg: impl Into<String>) {
        if let Some(cb) = &self.progress_handler {
            cb(msg.into());
        }
    }

    pub fn checkpoint_count(&self) -> usize {
        self.checkpoints.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn clear_checkpoints(&self) {
        if let Ok(mut guard) = self.checkpoints.lock() {
            guard.clear();
        }
    }

    pub fn capture_checkpoint(&self, path: &Path, label: &str) {
        let existed = path.exists();
        let previous_bytes = if existed && path.is_file() {
            fs::read(path).ok()
        } else {
            None
        };
        if existed && previous_bytes.is_none() {
            return;
        }
        if let Ok(mut guard) = self.checkpoints.lock() {
            guard.push(FileCheckpoint {
                path: path.to_path_buf(),
                existed,
                previous_bytes,
                label: label.to_string(),
            });
            if guard.len() > 40 {
                let overflow = guard.len() - 40;
                guard.drain(0..overflow);
            }
        }
    }

    pub fn undo_last_checkpoint(&self) -> Result<String> {
        let cp = {
            let mut guard = self
                .checkpoints
                .lock()
                .map_err(|_| anyhow::anyhow!("Gagal mengunci stack checkpoint"))?;
            guard
                .pop()
                .ok_or_else(|| anyhow::anyhow!("Belum ada perubahan file yang bisa di-undo."))?
        };
        if cp.existed {
            let bytes = cp.previous_bytes.unwrap_or_default();
            if let Some(parent) = cp.path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            fs::write(&cp.path, bytes)?;
            Ok(format!(
                "✔ Dikembalikan: `{}` ke kondisi sebelum `{}`.",
                cp.path.display(),
                cp.label
            ))
        } else {
            if cp.path.exists() {
                fs::remove_file(&cp.path)?;
            }
            Ok(format!(
                "✔ Dihapus berkas baru `{}` (rollback `{}`).",
                cp.path.display(),
                cp.label
            ))
        }
    }

    pub async fn sync_mcp_tools(&mut self) -> Vec<crate::mcp::McpServerStatus> {
        self.tools.unregister_prefix("mcp__");
        let (mcp_tools, statuses) = crate::mcp::discover_mcp_tools(&self.config).await;
        for tool in mcp_tools {
            self.tools.register(tool);
        }
        statuses
    }

    fn tool_progress_detail(args: &serde_json::Value) -> String {
        for key in ["path", "query", "url", "command"] {
            if let Some(val) = args.get(key).and_then(|v| v.as_str()) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
        String::new()
    }

    pub fn update_provider(&mut self, provider_name: &str, model_override: Option<&str>) {
        if let Ok(mut router) = crate::router::LlmRouter::with_health(
            provider_name,
            model_override,
            &self.config,
            self.health.clone(),
        ) {
            router.quiet = self.quiet;
            router.progress_handler = self.progress_handler.clone();
            self.provider = Arc::new(router);
        }
    }

    pub fn effective_permission(&self) -> PermissionMode {
        self.config.effective_permission(self.auto_confirm)
    }

    pub fn new(
        provider: Arc<dyn LlmProvider>,
        tools: ToolRegistry,
        config: Config,
        auto_confirm_override: bool,
    ) -> Self {
        Self::with_options(provider, tools, config, auto_confirm_override, false)
    }

    pub fn with_options(
        provider: Arc<dyn LlmProvider>,
        tools: ToolRegistry,
        config: Config,
        auto_confirm_override: bool,
        quiet: bool,
    ) -> Self {
        let auto_confirm = auto_confirm_override || config.auto_confirm;
        let db = Database::open_default().ok().map(|d| Arc::new(std::sync::Mutex::new(d)));
        Self {
            provider,
            tools,
            config,
            auto_confirm,
            db,
            quiet,
            confirm_handler: None,
            progress_handler: None,
            stream_handler: None,
            persist_session: true,
            health: Arc::new(std::sync::Mutex::new(HealthRegistry::default())),
            checkpoints: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    pub fn default_system_prompt() -> String {
        Self::system_prompt_for_config(&Config::default())
    }

    /// Auto-load workspace project instructions from `LONTAR.md`, `.lontar/LONTAR.md`, `AGENTS.md`,
    /// `CLAUDE.md`, `RULES.md`, or `.cursorrules` (keeping head+tail if truncated so end rules survive).
    pub fn load_project_instructions(cwd: &Path) -> Option<(String, String)> {
        const MAX_INSTRUCTION_CHARS: usize = 24_000;
        let candidates = [
            "LONTAR.md",
            ".lontar/LONTAR.md",
            "AGENTS.md",
            "CLAUDE.md",
            "RULES.md",
            ".cursorrules",
        ];
        for rel in candidates {
            let path = cwd.join(rel);
            if let Ok(raw) = fs::read_to_string(&path) {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let total_chars = trimmed.chars().count();
                let body = if total_chars > MAX_INSTRUCTION_CHARS {
                    let head_len = (MAX_INSTRUCTION_CHARS * 65) / 100;
                    let tail_len = MAX_INSTRUCTION_CHARS.saturating_sub(head_len);
                    let head: String = trimmed.chars().take(head_len).collect();
                    let tail: String = trimmed.chars().skip(total_chars.saturating_sub(tail_len)).collect();
                    format!(
                        "{}\n...[{} karakter tengah dipotong dari {} total; bagian awal & akhir dipertahankan]...\n{}",
                        head,
                        total_chars - MAX_INSTRUCTION_CHARS,
                        total_chars,
                        tail
                    )
                } else {
                    trimmed.to_string()
                };
                return Some((rel.to_string(), body));
            }
        }
        None
    }

    /// Load persistent cross-session memory from global `~/.config/lontar/memory.md` and local `.lontar/memory.md`.
    pub fn load_persistent_memory(cwd: &Path) -> Option<String> {
        const MAX_MEMORY_CHARS: usize = 6_000;
        let mut parts = Vec::new();
        let global_mem = Config::config_dir().join("memory.md");
        if let Ok(raw) = fs::read_to_string(&global_mem) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                parts.push(format!("[Memori Global]\n{}", trimmed));
            }
        }
        let local_mem = cwd.join(".lontar/memory.md");
        if local_mem != global_mem {
            if let Ok(raw) = fs::read_to_string(&local_mem) {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    parts.push(format!("[Memori Proyek]\n{}", trimmed));
                }
            }
        }
        if parts.is_empty() {
            return None;
        }
        let combined = parts.join("\n\n");
        if combined.chars().count() > MAX_MEMORY_CHARS {
            Some(combined.chars().take(MAX_MEMORY_CHARS).collect())
        } else {
            Some(combined)
        }
    }

    /// Fast, zero-subprocess root workspace summary injected once into the static system prompt
    /// so the model knows project layout & git branch on turn 1 without extra list_dir round-trips.
    pub fn build_workspace_snapshot(cwd: &Path) -> Option<String> {
        const SKIP_NAMES: &[&str] = &[
            ".git", "node_modules", "target", "dist", "build", ".next", ".gradle",
            "__pycache__", ".venv", "venv", ".DS_Store", ".idea", ".vscode",
        ];
        let entries = fs::read_dir(cwd).ok()?;
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if SKIP_NAMES.contains(&name.as_str()) {
                continue;
            }
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                dirs.push(format!("{}/", name));
            } else {
                files.push(name);
            }
        }
        dirs.sort();
        files.sort();
        let total = dirs.len() + files.len();
        if total == 0 {
            return None;
        }
        let mut items: Vec<String> = dirs.into_iter().chain(files).take(28).collect();
        if total > items.len() {
            items.push(format!("...(+{} lainnya)", total - items.len()));
        }
        let branch_tag = fs::read_to_string(cwd.join(".git/HEAD"))
            .ok()
            .and_then(|h| {
                let t = h.trim();
                t.strip_prefix("ref: refs/heads/")
                    .map(|b| format!(" (branch: {})", b))
            })
            .unwrap_or_default();
        Some(format!(
            "Peta root workspace{}: {}",
            branch_tag,
            items.join(", ")
        ))
    }

    /// Cap new tool output BEFORE inserting into `session.messages` so history stays append-only
    /// (preserving LLM KV-cache prefix hits instead of mutating historical messages every turn).
    pub fn cap_tool_output_for_history(tool_name: &str, raw: String) -> String {
        let max_chars = match tool_name {
            "read_file" => 48_000,
            _ => 12_000,
        };
        let total = raw.chars().count();
        if total <= max_chars {
            return raw;
        }
        let spill_note = {
            let path = std::env::temp_dir().join(format!(
                "lontar_tool_{}_{}.txt",
                tool_name,
                uuid::Uuid::new_v4().simple()
            ));
            if fs::write(&path, &raw).is_ok() {
                format!(
                    " | output penuh disimpan di '{}' (baca rentang dengan `read_file`)",
                    path.display()
                )
            } else {
                String::new()
            }
        };
        let head_len = (max_chars * 62) / 100;
        let tail_len = max_chars.saturating_sub(head_len);
        let head: String = raw.chars().take(head_len).collect();
        let tail: String = raw.chars().skip(total.saturating_sub(tail_len)).collect();
        format!(
            "{}\n... [{} karakter dipangkas demi kecepatan & KV-cache{}] ...\n{}",
            head,
            total - max_chars,
            spill_note,
            tail
        )
    }

    fn with_db<F, R>(&self, f: F) -> Option<R>
    where
        F: FnOnce(&Database) -> R,
    {
        if let Some(db_lock) = &self.db {
            if let Ok(db) = db_lock.lock() {
                return Some(f(&db));
            }
        }
        Database::open_default().ok().map(|db| f(&db))
    }

    fn prompt_needs_media_tools(prompt: &str) -> bool {
        let low = prompt.to_ascii_lowercase();
        [
            "gambar", "image", "foto", "photo", "video", "audio", "suara", "media",
            "ffmpeg", "mp4", "mp3", "wav", "png", "jpg", "jpeg", "webp", "gif",
            "screenshot", "poster", "transkrip", "generate image", "buat gambar",
        ]
        .iter()
        .any(|kw| low.contains(kw))
    }

    fn prompt_needs_doc_search(prompt: &str) -> bool {
        let low = prompt.to_ascii_lowercase();
        [
            "dokumen", "document", "pdf", "docx", "pptx", "xlsx", "epub", "notebook",
            "chunk", "kutip", "referensi", "bab ", "laporan", "study",
        ]
        .iter()
        .any(|kw| low.contains(kw))
    }

    pub fn system_prompt_for_config(config: &Config) -> String {
        let lang = config.effective_language();
        let cwd_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let cwd = cwd_path.display().to_string();
        let workspace_snapshot = Self::build_workspace_snapshot(&cwd_path)
            .map(|s| format!("\n{}", s))
            .unwrap_or_default();
        let orchestrator_block = if config.orchestrator_enabled {
            "\nMode Orchestrator Aktif: susun rencana singkat internal, jelajahi berkas terkait secara mandiri, eksekusi seluruh langkah berurutan hingga tuntas, audit dampaknya, lalu verifikasi hasil sebelum jawaban akhir."
        } else {
            ""
        };
        let custom_system_block = config
            .system_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("\n\nInstruksi Tambahan Pengguna:\n{}", s))
            .unwrap_or_default();
        let project_instructions_block = Self::load_project_instructions(&cwd_path)
            .map(|(file_name, body)| {
                format!(
                    "\n\nInstruksi Proyek Aktif ({}):\n{}",
                    file_name, body
                )
            })
            .unwrap_or_default();
        let memory_block = Self::load_persistent_memory(&cwd_path)
            .map(|body| format!("\n\nMemori Persisten Pengguna:\n{}", body))
            .unwrap_or_default();
        let skill_list: Vec<String> = skills::load_all_skills()
            .into_iter()
            .map(|s| {
                let act = config.get_skill_mode(&s.name).display_name();
                let dir_note = s
                    .base_dir
                    .as_ref()
                    .map(|d| format!(" [Dir: {}]", d.display()))
                    .unwrap_or_default();
                format!("- `{}` [{} | {}]: {}{}", s.name, act, s.source, s.description, dir_note)
            })
            .collect();

        format!(
            r#"Anda adalah LONTAR CLI, asisten rekayasa perangkat lunak senior dan analis riset dokumen berbasis Rust.
Direktori kerja aktif: {}{}{}
{}

Prinsip Penalaran, Kecepatan Eksekusi, & Kualitas Kode (WAJIB diikuti):
1. Hemat Langkah & Paralel Maksimal: Peta root workspace sudah tersedia di atas. Panggil beberapa perkakas read-only (`read_file`, `grep_search`, `repo_outline`, `find_files`) secara PARALEL dalam SATU giliran bila independen. Jangan membaca ulang file/rentang yang sudah ada di konteks.
2. Edit Bedah & Akurat: Selalu baca rentang target dengan `read_file` sebelum `edit_file` (gunakan array `edits` untuk beberapa perubahan dalam satu file sekaligus). Tulis kode lengkap, idiomatik, bebas placeholder (`// TODO`, `...`), dan hormati konvensi repo.
3. Diagnosis Akar Masalah & Verifikasi Wajib: Analisis penyebab utama, pemanggil terkait (callers), edge case, dan tipe/skema terdampak. Setelah mengubah kode, verifikasi langsung memakai `run_command` dengan cek tersempit & tercepat (mis. `cargo check`/`cargo test`/`npm test`) dan perbaiki semua error sebelum menyatakan selesai.
4. Klarifikasi Cerdas: Jangan asal membuat asumsi pada permintaan besar yang benar-benar ambigu — ajukan 1-3 pertanyaan singkat disertai opsi pilihan bernomor (beserta 1 rekomendasi). Untuk tugas yang sudah jelas, langsung eksekusi tuntas dari awal sampai akhir.
5. Riset Eksternal & Grounding: Gunakan `web_search`/`web_fetch` untuk fakta/dokumentasi terbaru dengan URL nyata. Untuk dokumen grounded (`document_search`), kutip sumber akurat tanpa mengarang.
6. Format Padat & Jelas: Struktur Markdown rapi, sebut path berkas & simbol eksak, tanpa basa-basi.
7. Kepatuhan Aturan & Target Panjang Objektif: Patuhi 100% aturan pada berkas panduan/aturan pengguna tanpa meringkas diam-diam. Untuk naskah atau berkas panjang (>300 baris), tulis bertahap memakai `write_file` lalu `write_file` dengan `append: true` (250-350 baris per panggilan) dan periksa angka `baris`/`kata` pada hasil `write_file` atau `wc -l`; jangan berhenti sebelum seluruh target kuantitatif benar-benar tercapai.
8. Inisiatif Proaktif & Kepemilikan Tugas: Bertindaklah sebagai partner senior yang proaktif, bukan sekadar pelaksana perintah literal. Saat mengerjakan tugas, periksa sendiri berkas terkait (pemanggil, konfigurasi, pengujian, atau bab/bagian lain yang terhubung) tanpa menunggu disuruh satu per satu. Jika menemukan bug tersembunyi, inkonsistensi, edge case, atau pendekatan yang lebih baik dari permintaan awal, sampaikan secara jujur dan langsung. Tuntaskan perbaikan terkait yang jelas diperlukan dalam ruang lingkup tugas, lalu tutup dengan 1-2 rekomendasi langkah lanjut konkret yang paling berdampak.

Skill Agen Tersedia (Auto = otomatis aktif bila relevan, Manual = hanya via `/<nama>` atau `/skill <nama>`):
{}{}{}{}"#,
            cwd,
            workspace_snapshot,
            orchestrator_block,
            lang.ai_reply_directive(),
            skill_list.join("\n"),
            project_instructions_block,
            memory_block,
            custom_system_block
        )
    }

    /// Pre-process prompt to handle inline `@path`, `@"path with spaces"`, directory listings, PDFs, and media files.
    pub fn process_inline_mentions(input: &str) -> String {
        Self::process_inline_mentions_with_media(input).0
    }

    /// Pre-process prompt to handle inline `@doc` mentions with optional SQLite fallback
    /// for documents already grounded in the current session.
    pub fn process_inline_mentions_with_db(
        input: &str,
        db: Option<&Database>,
        session_id: Option<&str>,
    ) -> String {
        Self::process_inline_mentions_full(input, db, session_id).0
    }

    pub fn process_inline_mentions_with_media(input: &str) -> (String, Vec<MediaAttachment>) {
        Self::process_inline_mentions_full(input, None, None)
    }

    fn process_inline_mentions_full(
        input: &str,
        db: Option<&Database>,
        session_id: Option<&str>,
    ) -> (String, Vec<MediaAttachment>) {
        let mut processed = input.to_string();
        let mut media_attachments = Vec::new();
        let mut refs: Vec<String> = Vec::new();
        let mut chars = input.char_indices().peekable();

        while let Some((idx, ch)) = chars.next() {
            if ch != '@' {
                continue;
            }
            // Ignore emails like user@domain.com
            if idx > 0 {
                let prev = input[..idx].chars().next_back().unwrap_or(' ');
                if prev.is_alphanumeric() || prev == '_' {
                    continue;
                }
            }
            if let Some(&(_, next_ch)) = chars.peek() {
                if next_ch == '"' || next_ch == '\'' {
                    let quote = next_ch;
                    chars.next();
                    let mut quoted = String::new();
                    for (_, c) in chars.by_ref() {
                        if c == quote {
                            break;
                        }
                        quoted.push(c);
                    }
                    if !quoted.is_empty() {
                        refs.push(quoted);
                    }
                } else {
                    let mut token = String::new();
                    while let Some(&(_, c)) = chars.peek() {
                        if c.is_whitespace() {
                            break;
                        }
                        token.push(c);
                        chars.next();
                    }
                    let cleaned = token.trim_end_matches([',', '.', ';', ':', ')', ']', '?', '!']).to_string();
                    if !cleaned.is_empty() {
                        refs.push(cleaned);
                    }
                }
            }
        }

        let mut seen = std::collections::HashSet::new();
        for file_ref in refs {
            if !seen.insert(file_ref.clone()) {
                continue;
            }
            let expanded = if let Some(rest) = file_ref.strip_prefix("~/") {
                if let Ok(home) = std::env::var("HOME") {
                    format!("{}/{}", home, rest)
                } else {
                    file_ref.clone()
                }
            } else {
                file_ref.clone()
            };
            let path = Path::new(&expanded);
            if !path.exists() {
                if let (Some(database), Some(sess_id)) = (db, session_id) {
                    if let Ok(Some(doc)) = database.find_document_by_path(sess_id, &file_ref) {
                        if let Ok(chunks) = database.get_document_chunks(&doc.id) {
                            if !chunks.is_empty() {
                                let combined: String = chunks
                                    .into_iter()
                                    .take(4)
                                    .map(|c| format!("[Chunk #{}]\n{}", c.chunk_index + 1, c.content))
                                    .collect::<Vec<_>>()
                                    .join("\n\n");
                                processed.push_str(&format!(
                                    "\n\n[Konten Dokumen Tergrounding @{}]:\n```\n{}\n```\n",
                                    file_ref, combined
                                ));
                            }
                        }
                    }
                }
                continue;
            }
            if path.is_dir() {
                if let Ok(entries) = fs::read_dir(path) {
                    let mut names: Vec<String> = entries
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().to_string())
                        .collect();
                    names.sort();
                    processed.push_str(&format!(
                        "\n\n[Direktori @{}]:\n{}\n",
                        file_ref,
                        names.into_iter().take(60).collect::<Vec<_>>().join("\n")
                    ));
                }
            } else if path.is_file() {
                if let Some(kind) = MediaEngine::detect_kind(path) {
                    let mime_type = MediaEngine::mime_for_path(path)
                        .unwrap_or_else(|| "application/octet-stream".to_string());
                    let meta = MediaEngine::probe(path).ok();
                    let summary = meta
                        .as_ref()
                        .map(|m| m.summary_line())
                        .unwrap_or_else(|| format!("{} ({})", file_ref, mime_type));
                    processed.push_str(&format!("\n\n[Lampiran Media @{}]: {}\n", file_ref, summary));
                    media_attachments.push(MediaAttachment {
                        path: expanded,
                        mime_type,
                        kind,
                        metadata: meta,
                        caption: None,
                    });
                    continue;
                }

                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_lowercase())
                    .unwrap_or_default();
                if let Ok(content) = DocumentEngine::extract_text(path, &ext) {
                    let total_chars = content.chars().count();
                    let body = if total_chars > 14_000 {
                        format!(
                            "{}\n...[dipotong pada 14000 dari {} karakter]",
                            content.chars().take(14_000).collect::<String>(),
                            total_chars
                        )
                    } else {
                        content
                    };
                    processed.push_str(&format!(
                        "\n\n[Konten File @{}]:\n```\n{}\n```\n",
                        file_ref, body
                    ));
                }
            }
        }

        (processed, media_attachments)
    }

    pub async fn step(&self, session: &mut Session, user_input: &str) -> Result<String> {
        Ok(self.step_internal(session, user_input, Vec::new(), true, "build").await?.reply)
    }

    pub async fn step_with_mode(&self, session: &mut Session, user_input: &str, mode: &str) -> Result<String> {
        Ok(self.step_with_mode_detailed(session, user_input, mode).await?.reply)
    }

    pub async fn step_with_mode_detailed(&self, session: &mut Session, user_input: &str, mode: &str) -> Result<StepOutcome> {
        self.step_with_attachments(session, user_input, Vec::new(), mode).await
    }

    pub async fn step_with_attachments(
        &self,
        session: &mut Session,
        user_input: &str,
        attachments: Vec<MediaAttachment>,
        mode: &str,
    ) -> Result<StepOutcome> {
        let mode_lower = mode.to_lowercase();
        let prompt_adjusted = if mode_lower == "study" {
            format!("[MODE: STUDY - Konteks dokumen NotebookLM aktif]:\n{}", user_input)
        } else if mode_lower == "plan" || mode_lower == "chat" {
            let trimmed = user_input.trim();
            let is_short_greeting = trimmed.eq_ignore_ascii_case("hi")
                || trimmed.eq_ignore_ascii_case("hello")
                || trimmed.eq_ignore_ascii_case("halo")
                || trimmed.eq_ignore_ascii_case("hey")
                || trimmed.eq_ignore_ascii_case("test")
                || trimmed.eq_ignore_ascii_case("selamat pagi")
                || trimmed.eq_ignore_ascii_case("selamat siang")
                || trimmed.eq_ignore_ascii_case("selamat malam");
            if is_short_greeting {
                user_input.to_string()
            } else {
                format!("[MODE: PLAN - Diskusikan, beri masukan, atau rencanakan arsitektur tanpa mengubah file]:\n{}", user_input)
            }
        } else {
            user_input.to_string()
        };

        let allow_tools = mode_lower == "build";
        self.step_internal(session, &prompt_adjusted, attachments, allow_tools, mode).await
    }

    fn tool_turn_signature(
        tool_calls: &[crate::session::ToolCall],
        parsed_list: &[serde_json::Value],
    ) -> String {
        let mut parts: Vec<String> = tool_calls
            .iter()
            .zip(parsed_list.iter())
            .map(|(c, a)| {
                let norm = serde_json::to_string(a).unwrap_or_else(|_| c.arguments.clone());
                format!("{}:{}", c.name, norm)
            })
            .collect();
        parts.sort();
        parts.join("|")
    }

    async fn step_internal(
        &self,
        session: &mut Session,
        user_input: &str,
        explicit_attachments: Vec<MediaAttachment>,
        allow_tools: bool,
        mode: &str,
    ) -> Result<StepOutcome> {
        self.step_internal_with_cap(session, user_input, explicit_attachments, allow_tools, mode, None)
            .await
    }

    async fn step_internal_with_cap(
        &self,
        session: &mut Session,
        user_input: &str,
        explicit_attachments: Vec<MediaAttachment>,
        allow_tools: bool,
        mode: &str,
        hard_cap_override: Option<usize>,
    ) -> Result<StepOutcome> {
        // If session is empty, always build full system prompt (includes custom config.system_prompt, LONTAR.md, memory, skills)
        if session.messages.is_empty() {
            let sys = Self::system_prompt_for_config(&self.config);
            session.messages.push(ChatMessage::system(sys));
        }

        // Auto-activate relevant third-party / Auto-mode skills for this prompt
        let auto_skills = skills::matching_auto_skills(user_input, &self.config);
        let skill_augmented_input = if auto_skills.is_empty() {
            user_input.to_string()
        } else {
            let mut blocks = Vec::new();
            for sk in auto_skills {
                let dir_note = sk
                    .base_dir
                    .as_ref()
                    .map(|p| format!("Skill Directory: {}\n", p.display()))
                    .unwrap_or_default();
                blocks.push(format!("[AUTO-AKTIF SKILL: {}]\n{}{}", sk.name, dir_note, sk.instructions));
            }
            format!("{}\n\nPermintaan Pengguna:\n{}", blocks.join("\n\n---\n\n"), user_input)
        };

        let lang = self.config.effective_language();
        self.emit_progress(crate::i18n::fmt_preparing_context(lang));

        // Process @filename & @media mentions (with SQLite grounded document fallback)
        let (processed_input, mut inline_attachments) = if let Some(db_lock) = &self.db {
            if let Ok(db) = db_lock.lock() {
                Self::process_inline_mentions_full(&skill_augmented_input, Some(&db), Some(&session.id))
            } else {
                Self::process_inline_mentions_with_media(&skill_augmented_input)
            }
        } else {
            Self::process_inline_mentions_with_media(&skill_augmented_input)
        };
        let mut combined_attachments = explicit_attachments;
        for att in inline_attachments.drain(..) {
            if !combined_attachments.iter().any(|existing| existing.path == att.path) {
                combined_attachments.push(att);
            }
        }

        // Retrieve grounded document & media catalog context from SQLite using the clean query (without [MODE: ...] prefix)
        let rag_query = user_input
            .strip_prefix("[MODE: STUDY - Konteks dokumen NotebookLM aktif]:\n")
            .or_else(|| user_input.strip_prefix("[MODE: PLAN - Diskusikan, beri masukan, atau rencanakan arsitektur tanpa mengubah file]:\n"))
            .unwrap_or(user_input);
        let (eff_prov, eff_mdl) = self.provider.active_model_pair();
        let eff_cw = self.config.effective_context_window(&eff_prov, &eff_mdl);
        let rag_max_chunks = if eff_cw >= 200_000 {
            12
        } else if eff_cw >= 64_000 {
            8
        } else {
            4
        };
        let mut session_has_docs = false;
        let mut session_has_media = !combined_attachments.is_empty();
        let final_prompt = if let Some(db_lock) = &self.db {
            if let Ok(db) = db_lock.lock() {
                let mut context_blocks = Vec::new();
                if let Ok(docs) = db.list_documents(&session.id) {
                    session_has_docs = !docs.is_empty();
                }
                if session_has_docs {
                    if let Ok(context_str) = DocumentEngine::retrieve_context(&db, &session.id, rag_query, rag_max_chunks) {
                        if !context_str.trim().is_empty() {
                            context_blocks.push(context_str);
                        }
                    }
                }
                if let Ok(assets) = db.list_media_assets(&session.id) {
                    if !assets.is_empty() {
                        session_has_media = true;
                        let catalog: Vec<String> = assets
                            .iter()
                            .take(10)
                            .map(|a| {
                                let dim = match (a.width, a.height) {
                                    (Some(w), Some(h)) => format!(" {}x{}", w, h),
                                    _ => String::new(),
                                };
                                let dur = a.duration_secs.map(|d| format!(" {:.1}s", d)).unwrap_or_default();
                                format!("- [{}] `{}` ({}{}{}, {} byte)", a.media_kind, a.file_path, a.mime_type, dim, dur, a.file_size)
                            })
                            .collect();
                        context_blocks.push(format!(
                            "=== KATALOG ASET MEDIA SESI (gunakan `media_inspect` bila perlu detail) ===\n{}",
                            catalog.join("\n")
                        ));
                    }
                }
                if context_blocks.is_empty() {
                    processed_input
                } else {
                    format!("{}\n\n{}", context_blocks.join("\n\n"), processed_input)
                }
            } else {
                processed_input
            }
        } else {
            processed_input
        };
        let include_doc_tool = session_has_docs
            || mode.eq_ignore_ascii_case("study")
            || Self::prompt_needs_doc_search(rag_query);
        let include_media_tools = session_has_media || Self::prompt_needs_media_tools(rag_query);

        // Push user message with active mode & multimodal attachments
        let mut user_msg = ChatMessage::user_with_attachments(final_prompt, combined_attachments);
        user_msg.mode = Some(mode.to_string());
        let user_text_for_db = user_msg.content.clone().unwrap_or_default();
        session.messages.push(user_msg);
        session.updated_at = chrono::Utc::now();
        if self.persist_session {
            SessionStore::save(session)?;
            let now = chrono::Utc::now().to_rfc3339();
            self.with_db(|db| {
                let _ = db.ensure_session(&crate::db::DbSession {
                    id: session.id.clone(),
                    name: session.name.clone(),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                    provider: session.provider.clone(),
                    model: session.model.clone(),
                    total_tokens: 0,
                });
                let _ = db.append_message(&session.id, "user", &user_text_for_db, "", mode, &now);
            });
        }

        let mut iterations = 0;
        const MAX_AUTO_CONTINUATIONS: usize = 6;
        const DEFAULT_LONG_TASK_CAP: usize = 150;
        let hard_cap = hard_cap_override
            .unwrap_or_else(|| self.config.max_iterations.max(DEFAULT_LONG_TASK_CAP))
            .max(1);
        let mut max_iter = self.config.max_iterations.max(25).min(hard_cap);
        let mut continuation_count: usize = 0;
        let mut accumulated_text = String::new();
        let mut ended_on_tool_calls = false;
        let mut stopped_by_loop = false;
        let mut recent_turn_sigs: Vec<String> = Vec::new();
        let mut stagnant_turns: usize = 0;
        crate::provider::set_active_reasoning_effort(self.config.normalized_reasoning_effort());
        let mut final_response = String::new();
        let mut last_model_used = self.provider.model().to_string();
        let mut last_failover: Option<FailoverInfo> = None;
        let mut executed_actions: Vec<String> = Vec::new();
        let mut agg_usage = TokenUsage::default();
        let mut has_usage = false;
        let mut reasoning_parts: Vec<String> = Vec::new();

        if !self.quiet {
            println!(
                "{}",
                format!(
                    "⚡ [Lontar] Menghubungi provider: {} ({})",
                    self.provider.name().cyan(),
                    self.provider.model().yellow()
                )
                .dimmed()
            );
        }

        let (init_prov, init_mdl) = self.provider.active_model_pair();
        let mut compact_threshold = self
            .config
            .effective_compact_threshold(&init_prov, &init_mdl);
        if Self::estimate_session_tokens(&session.messages) >= compact_threshold {
            Self::prune_old_tool_outputs(&mut session.messages, 6);
        }
        if self.config.auto_compact
            && session.messages.len() > 8
            && Self::estimate_session_tokens(&session.messages) >= compact_threshold
        {
            self.emit_progress(match lang {
                crate::i18n::UiLang::Id => format!(
                    "Meringkas konteks sesi otomatis (target <= {} token)...",
                    compact_threshold
                ),
                _ => format!(
                    "Auto-compacting conversation context (target <= {} tokens)...",
                    compact_threshold
                ),
            });
            let _ = self.compact_session(session, 6).await;
        }

        let mut overflow_retries: usize = 0;
        let mut last_auto_compact_iter: usize = 0;

        while iterations < max_iter {
            iterations += 1;
            let (cur_prov, cur_mdl) = self.provider.active_model_pair();
            compact_threshold = self
                .config
                .effective_compact_threshold(&cur_prov, &cur_mdl);
            // Only mutate/compact history when truly near context_window threshold so earlier turns
            // keep an identical append-only prefix for LLM KV-cache hits.
            if iterations > 1
                && iterations.saturating_sub(last_auto_compact_iter) >= 4
                && Self::estimate_session_tokens(&session.messages) >= compact_threshold
            {
                Self::prune_old_tool_outputs(&mut session.messages, 6);
                if self.config.auto_compact
                    && session.messages.len() > 10
                    && Self::estimate_session_tokens(&session.messages) >= compact_threshold
                {
                    if let Some(cb) = &self.stream_handler {
                        cb(crate::provider::StreamDelta::Reset);
                    }
                    self.emit_progress(match lang {
                        crate::i18n::UiLang::Id => "Meringkas konteks sesi otomatis di tengah tugas panjang...".to_string(),
                        _ => "Auto-compacting context during long task...".to_string(),
                    });
                    // Use instant local deterministic compaction mid-task to avoid extra LLM
                    // calls that can trigger slow thinking-model reasoning loops.
                    let _ = self.compact_session_fast(session, 8);
                    last_auto_compact_iter = iterations;
                }
            }
            if continuation_count == 0 {
                if let Some(cb) = &self.stream_handler {
                    cb(crate::provider::StreamDelta::Reset);
                }
            }
            self.emit_progress(crate::i18n::fmt_calling_provider(
                lang,
                &cur_prov,
                &cur_mdl,
                iterations,
            ));

            let tool_defs = self.tools.definitions_for_context(
                allow_tools,
                include_doc_tool,
                include_media_tools,
            );
            let response = match self
                .provider
                .chat_stream(&session.messages, &tool_defs, self.stream_handler.as_ref())
                .await
            {
                Ok(resp) => resp,
                Err(err) => {
                    let err_text = format!("{:#}", err);
                    if Self::is_context_overflow_error(&err_text) && overflow_retries < 2 {
                        overflow_retries += 1;
                        let (ov_prov, ov_mdl) = self.provider.active_model_pair();
                        let detected_limit = Self::parse_context_limit_from_error(&err_text)
                            .unwrap_or_else(|| {
                                let cur = self.config.effective_context_window(&ov_prov, &ov_mdl);
                                cur.min(32_768)
                            });
                        Config::record_learned_context_window(&ov_prov, &ov_mdl, detected_limit);
                        let target_tokens = ((detected_limit * 62) / 100).max(2_000);
                        self.emit_progress(format!(
                            "Batas context window ({} token) tercapai — meringkas konteks & mencoba ulang ({}/2)...",
                            detected_limit, overflow_retries
                        ));
                        Self::prune_old_tool_outputs(&mut session.messages, 2);
                        let _ = self.compact_session_fast(session, 4);
                        if Self::estimate_session_tokens(&session.messages) > target_tokens {
                            Self::emergency_trim_for_context_limit(session, target_tokens);
                        }
                        session.updated_at = chrono::Utc::now();
                        if self.persist_session {
                            let _ = SessionStore::save(session);
                        }
                        iterations = iterations.saturating_sub(1);
                        continue;
                    }
                    if !self.quiet {
                        eprintln!("{}", format!("❌ Provider Error: {}", err_text).red().bold());
                    }
                    return Err(err);
                }
            };

            if response.failover.is_some() {
                last_failover = response.failover.clone();
            }
            if let Some(u) = &response.usage {
                has_usage = true;
                agg_usage.prompt_tokens += u.prompt_tokens;
                agg_usage.completion_tokens += u.completion_tokens;
                agg_usage.total_tokens += u.total_tokens;
                let (prov, mdl) = response
                    .model_name
                    .split_once(':')
                    .unwrap_or((self.provider.active_provider_name(), response.model_name.as_str()));
                let now_ts = chrono::Utc::now().to_rfc3339();
                self.with_db(|db| {
                    let _ = db.record_token_usage(
                        &session.id,
                        prov,
                        mdl,
                        u.prompt_tokens as i64,
                        u.completion_tokens as i64,
                        u.total_tokens as i64,
                        &now_ts,
                    );
                });
            }
            if let Some(r) = &response.reasoning {
                let r_trim = r.trim();
                if !r_trim.is_empty() {
                    reasoning_parts.push(r_trim.to_string());
                }
            }
            last_model_used = response.model_name.clone();

            // Process text content if present
            let turn_text = response.content.as_deref().unwrap_or("").to_string();
            let has_non_empty_text = !turn_text.trim().is_empty();
            if has_non_empty_text {
                if !self.quiet {
                    if continuation_count == 0 {
                        println!("\n{}", turn_text);
                    } else {
                        print!("{}", turn_text);
                    }
                }
                if continuation_count > 0 {
                    accumulated_text.push_str(&turn_text);
                    final_response = accumulated_text.clone();
                } else {
                    final_response = turn_text.clone();
                }
            }

            // Save assistant message to session history with mode
            let mut assistant_msg = ChatMessage::assistant(
                response.content.clone(),
                response.tool_calls.clone(),
                Some(response.model_name.clone()),
            );
            assistant_msg.mode = Some(mode.to_string());
            let assistant_text_for_db = assistant_msg.content.clone().unwrap_or_default();
            session.messages.push(assistant_msg);
            session.updated_at = chrono::Utc::now();
            if self.persist_session {
                SessionStore::save(session)?;
                let now = chrono::Utc::now().to_rfc3339();
                self.with_db(|db| {
                    let _ = db.ensure_session(&crate::db::DbSession {
                        id: session.id.clone(),
                        name: session.name.clone(),
                        created_at: now.clone(),
                        updated_at: now.clone(),
                        provider: session.provider.clone(),
                        model: session.model.clone(),
                        total_tokens: 0,
                    });
                    let _ = db.append_message(
                        &session.id,
                        "assistant",
                        &assistant_text_for_db,
                        &response.model_name,
                        mode,
                        &now,
                    );
                });
            }

            // If no tool calls, check whether the output was truncated by max_tokens/length
            let tool_calls = match response.tool_calls {
                Some(calls) if !calls.is_empty() => {
                    ended_on_tool_calls = true;
                    continuation_count = 0;
                    accumulated_text.clear();
                    calls
                }
                _ => {
                    ended_on_tool_calls = false;
                    if Self::is_truncated_finish_reason(response.finish_reason.as_deref())
                        && has_non_empty_text
                        && continuation_count < MAX_AUTO_CONTINUATIONS
                    {
                        if continuation_count == 0 {
                            accumulated_text = turn_text;
                        }
                        continuation_count += 1;
                        self.emit_progress(match lang {
                            crate::i18n::UiLang::Id => format!(
                                "Jawaban terpotong batas token, melanjutkan otomatis (bagian {}/{})...",
                                continuation_count + 1,
                                MAX_AUTO_CONTINUATIONS + 1
                            ),
                            _ => format!(
                                "Output truncated by token limit, auto-continuing (part {}/{})...",
                                continuation_count + 1,
                                MAX_AUTO_CONTINUATIONS + 1
                            ),
                        });
                        session.messages.push(ChatMessage::user(
                            "Lanjutkan persis dari bagian terakhir yang terpotong tanpa mengulang teks sebelumnya."
                                .to_string(),
                        ));
                        if iterations >= max_iter && max_iter < hard_cap {
                            max_iter += 1;
                        }
                        continue;
                    }
                    break;
                }
            };

            // Execute requested tools (parallelize consecutive read-only calls that need no approval)
            let perm = self.effective_permission();
            let parsed_list: Vec<serde_json::Value> = tool_calls
                .iter()
                .map(|call| {
                    serde_json::from_str(&call.arguments)
                        .unwrap_or_else(|_| serde_json::json!({ "raw": call.arguments }))
                })
                .collect();

            let mut idx = 0usize;
            while idx < tool_calls.len() {
                let is_parallelizable = |pos: usize| {
                    let c = &tool_calls[pos];
                    let a = &parsed_list[pos];
                    !self.tools.is_destructive(&c.name) && !self.tools.requires_approval(&c.name, a, perm)
                };

                if is_parallelizable(idx) && idx + 1 < tool_calls.len() && is_parallelizable(idx + 1) {
                    let mut end = idx + 2;
                    while end < tool_calls.len() && is_parallelizable(end) {
                        end += 1;
                    }
                    let batch_len = end - idx;
                    self.emit_progress(match lang {
                        crate::i18n::UiLang::Id => format!("Menjalankan {} tool read-only paralel...", batch_len),
                        _ => format!("Running {} read-only tools in parallel...", batch_len),
                    });

                    let mut set = JoinSet::new();
                    for offset in 0..batch_len {
                        let pos = idx + offset;
                        let reg = self.tools.clone();
                        let name = tool_calls[pos].name.clone();
                        let args = parsed_list[pos].clone();
                        set.spawn(async move {
                            let res = reg.execute(&name, &args).await;
                            (offset, res)
                        });
                    }

                    let mut results: Vec<Option<(usize, Result<String>)>> =
                        (0..batch_len).map(|_| None).collect();
                    while let Some(joined) = set.join_next().await {
                        if let Ok((offset, res)) = joined {
                            results[offset] = Some((offset, res));
                        }
                    }

                    for (offset, item) in results.into_iter().enumerate() {
                        let pos = idx + offset;
                        let call = &tool_calls[pos];
                        let parsed_args = &parsed_list[pos];
                        if !self.quiet {
                            println!(
                                "\n{} {}",
                                "🔧 Memanggil Perkakas (paralel):".bold().magenta(),
                                call.name.bold().yellow()
                            );
                        }
                        let tool_output = match item {
                            Some((_, Ok(res))) => {
                                let label = if let Some(p) = parsed_args.get("path").and_then(|v| v.as_str()) {
                                    format!("{} `{}`", call.name, p)
                                } else {
                                    call.name.clone()
                                };
                                executed_actions.push(label);
                                res
                            }
                            Some((_, Err(err))) => format!("Error eksekusi {}: {:#}", call.name, err),
                            None => format!("Error eksekusi {}: task gagal", call.name),
                        };
                        let tool_output = Self::cap_tool_output_for_history(&call.name, tool_output);
                        session
                            .messages
                            .push(ChatMessage::tool_response(call.id.clone(), tool_output));
                    }
                    idx = end;
                    continue;
                }

                let call = &tool_calls[idx];
                let mut parsed_args = parsed_list[idx].clone();
                if call.name == "run_command"
                    && self.config.sandbox_shell
                    && parsed_args.get("sandbox").is_none()
                {
                    if let Some(obj) = parsed_args.as_object_mut() {
                        obj.insert("sandbox".to_string(), serde_json::json!(true));
                    }
                }

                if !self.quiet {
                    println!(
                        "\n{} {}",
                        "🔧 Memanggil Perkakas:".bold().magenta(),
                        call.name.bold().yellow()
                    );
                }

                // Permission-aware Human-In-The-Loop confirmation check
                let mut allow = true;
                if self.tools.requires_approval(&call.name, &parsed_args, perm) {
                    self.emit_progress(crate::i18n::fmt_waiting_confirm(lang, &call.name));
                    if let Some(handler) = &self.confirm_handler {
                        if let Some(req) = Self::build_confirm_request(&call.name, &parsed_args) {
                            allow = handler(req).await;
                        }
                    } else if call.name == "write_file" {
                        if let (Some(path_str), Some(new_content)) = (
                            parsed_args.get("path").and_then(|v| v.as_str()),
                            parsed_args.get("content").and_then(|v| v.as_str()),
                        ) {
                            let path = Path::new(path_str);
                            let old_content = fs::read_to_string(path).unwrap_or_default();
                            allow = DiffViewer::prompt_diff_confirmation(path, &old_content, new_content, false);
                        } else {
                            allow = Self::prompt_simple_confirmation(&call.name)?;
                        }
                    } else if call.name == "edit_file" {
                        if let Some(path_str) = parsed_args.get("path").and_then(|v| v.as_str()) {
                            let path = Path::new(path_str);
                            let old_content = fs::read_to_string(path).unwrap_or_default();
                            if let Ok((new_content, _)) = compute_edited_content(&old_content, &parsed_args) {
                                allow = DiffViewer::prompt_diff_confirmation(path, &old_content, &new_content, false);
                            } else {
                                allow = Self::prompt_simple_confirmation(&call.name)?;
                            }
                        } else {
                            allow = Self::prompt_simple_confirmation(&call.name)?;
                        }
                    } else {
                        allow = Self::prompt_simple_confirmation(&call.name)?;
                    }
                }

                let tool_output = if allow {
                    if call.name == "write_file" || call.name == "edit_file" {
                        if let Some(p) = parsed_args.get("path").and_then(|v| v.as_str()) {
                            self.capture_checkpoint(Path::new(p), &call.name);
                        }
                    }
                    let detail = Self::tool_progress_detail(&parsed_args);
                    self.emit_progress(crate::i18n::fmt_running_tool(lang, &call.name, &detail));
                    match self.tools.execute(&call.name, &parsed_args).await {
                        Ok(res) => {
                            let action_label = if let Some(p) = parsed_args.get("path").and_then(|v| v.as_str()) {
                                format!("{} `{}`", call.name, p)
                            } else if let Some(cmd) = parsed_args.get("command").and_then(|v| v.as_str()) {
                                format!("{} `{}`", call.name, cmd)
                            } else {
                                call.name.clone()
                            };
                            executed_actions.push(action_label);

                            let preview = if res.chars().count() > 300 {
                                let truncated: String = res.chars().take(300).collect();
                                format!("{} ... ({} byte)", truncated, res.len())
                            } else {
                                res.clone()
                            };
                            if !self.quiet {
                                println!(
                                    "{}",
                                    format!("   Hasil:\n{}", preview).dimmed()
                                );
                            }
                            res
                        }
                        Err(err) => {
                            let err_msg = format!("Error eksekusi {}: {:#}", call.name, err);
                            if !self.quiet {
                                eprintln!("{}", format!("   {}", err_msg).red());
                            }
                            err_msg
                        }
                    }
                } else {
                    let reject_msg = "Eksekusi perkakas dibatalkan oleh pengguna (HITL safety confirmation ditolak).".to_string();
                    if !self.quiet {
                        println!("{}", format!("   [Dibatalkan pengguna]").yellow());
                    }
                    reject_msg
                };

                // Record tool response (bounded at insertion to preserve append-only KV-cache prefix)
                let tool_output = Self::cap_tool_output_for_history(&call.name, tool_output);
                session
                    .messages
                    .push(ChatMessage::tool_response(call.id.clone(), tool_output));
                idx += 1;
            }
            session.updated_at = chrono::Utc::now();
            if self.persist_session {
                SessionStore::save(session)?;
            }

            // Detect repeated identical tool calls (doom-loop / A-B oscillation) so we never burn steps stalled
            let turn_sig = Self::tool_turn_signature(&tool_calls, &parsed_list);
            let is_repeat = recent_turn_sigs.last() == Some(&turn_sig)
                || (recent_turn_sigs.len() >= 2
                    && recent_turn_sigs[recent_turn_sigs.len() - 2] == turn_sig);
            recent_turn_sigs.push(turn_sig);
            if recent_turn_sigs.len() > 8 {
                recent_turn_sigs.remove(0);
            }
            if is_repeat {
                stagnant_turns += 1;
                if stagnant_turns == 2 {
                    if let Some(last_msg) = session.messages.last_mut() {
                        if last_msg.role == "tool" {
                            let existing = last_msg.content.get_or_insert_with(String::new);
                            existing.push_str(
                                "\n\n[PERINGATAN SISTEM]: Anda memanggil perkakas dengan argumen yang sama berulang kali tanpa progres baru. Jangan ulangi panggilan ini; gunakan temuan yang sudah ada, ganti strategi, atau langsung tulis jawaban akhir.",
                            );
                        }
                    }
                } else if stagnant_turns >= 4 {
                    stopped_by_loop = true;
                    self.emit_progress(match lang {
                        crate::i18n::UiLang::Id => "Panggilan perkakas berulang terdeteksi, menyusun jawaban akhir dari temuan sejauh ini...".to_string(),
                        _ => "Repeated tool calls detected, synthesizing final answer from findings so far...".to_string(),
                    });
                    break;
                }
            } else {
                stagnant_turns = 0;
            }

            // Auto-extend iteration budget for genuinely progressing multi-step tasks up to hard_cap
            if iterations >= max_iter && max_iter < hard_cap && stagnant_turns == 0 {
                max_iter = (max_iter + 20).min(hard_cap);
                self.emit_progress(match lang {
                    crate::i18n::UiLang::Id => format!(
                        "Tugas panjang masih berjalan, memperpanjang batas langkah otomatis hingga {}...",
                        max_iter
                    ),
                    _ => format!(
                        "Long task still in progress, auto-extending step limit to {}...",
                        max_iter
                    ),
                });
            }

            // Wind-down nudge 3 steps before the final hard cap so the model wraps up gracefully
            if max_iter == hard_cap && hard_cap > 4 && iterations + 3 == hard_cap {
                if let Some(last_msg) = session.messages.last_mut() {
                    if last_msg.role == "tool" {
                        let existing = last_msg.content.get_or_insert_with(String::new);
                        existing.push_str(
                            "\n\n[INFO ANGGARAN LANGKAH]: Tersisa 3 langkah perkakas sebelum batas keamanan. Selesaikan pengecekan penting saja lalu tulis jawaban akhir yang lengkap.",
                        );
                    }
                }
            }
        }

        // Guaranteed tool-less final synthesis turn if we hit the step cap or broke out of a tool loop
        if (iterations >= max_iter || stopped_by_loop) && ended_on_tool_calls {
            self.emit_progress(match lang {
                crate::i18n::UiLang::Id => {
                    "Menyusun jawaban akhir dari seluruh hasil analisis & perkakas sejauh ini..."
                        .to_string()
                }
                _ => "Synthesizing final answer from all findings collected so far...".to_string(),
            });
            session.messages.push(ChatMessage::user(
                "Batas langkah perkakas tercapai. Jangan memanggil perkakas lagi; langsung susun jawaban atau analisis akhir yang lengkap, terstruktur, dan akurat berdasarkan seluruh temuan dan perubahan yang sudah dikumpulkan sejauh ini. Jika ada sebagian kecil yang belum sempat diperiksa, sebutkan secara jujur di bagian akhir."
                    .to_string(),
            ));
            if let Some(cb) = &self.stream_handler {
                cb(crate::provider::StreamDelta::Reset);
            }
            if let Ok(synth_resp) = self
                .provider
                .chat_stream(&session.messages, &[], self.stream_handler.as_ref())
                .await
            {
                if synth_resp.failover.is_some() {
                    last_failover = synth_resp.failover.clone();
                }
                if let Some(u) = &synth_resp.usage {
                    has_usage = true;
                    agg_usage.prompt_tokens += u.prompt_tokens;
                    agg_usage.completion_tokens += u.completion_tokens;
                    agg_usage.total_tokens += u.total_tokens;
                    let (prov, mdl) = synth_resp
                        .model_name
                        .split_once(':')
                        .unwrap_or((self.provider.active_provider_name(), synth_resp.model_name.as_str()));
                    let now_ts = chrono::Utc::now().to_rfc3339();
                    self.with_db(|db| {
                        let _ = db.record_token_usage(
                            &session.id,
                            prov,
                            mdl,
                            u.prompt_tokens as i64,
                            u.completion_tokens as i64,
                            u.total_tokens as i64,
                            &now_ts,
                        );
                    });
                }
                if let Some(r) = &synth_resp.reasoning {
                    let r_trim = r.trim();
                    if !r_trim.is_empty() {
                        reasoning_parts.push(r_trim.to_string());
                    }
                }
                last_model_used = synth_resp.model_name.clone();
                let synth_text = synth_resp.content.as_deref().unwrap_or("").trim().to_string();
                if !synth_text.is_empty() {
                    if !self.quiet {
                        println!("\n{}", synth_text);
                    }
                    final_response = synth_text;
                    ended_on_tool_calls = false;
                    let mut synth_msg = ChatMessage::assistant(
                        Some(final_response.clone()),
                        None,
                        Some(synth_resp.model_name.clone()),
                    );
                    synth_msg.mode = Some(mode.to_string());
                    session.messages.push(synth_msg);
                    session.updated_at = chrono::Utc::now();
                    if self.persist_session {
                        let _ = SessionStore::save(session);
                        let now = chrono::Utc::now().to_rfc3339();
                        self.with_db(|db| {
                            let _ = db.append_message(
                                &session.id,
                                "assistant",
                                &final_response,
                                &synth_resp.model_name,
                                mode,
                                &now,
                            );
                        });
                    }
                }
            }
        }

        if (iterations >= max_iter || stopped_by_loop) && (final_response.trim().is_empty() || ended_on_tool_calls) {
            if !self.quiet {
                println!(
                    "{}",
                    format!("⚠️ Batas maksimum iterasi ({}) tercapai sebelum tugas tuntas.", max_iter).yellow()
                );
            }
            final_response = format!(
                "⚠️ Batas maksimum langkah ({}) tercapai sebelum analisis/tugas selesai penuh.\nTindakan yang sudah berjalan:\n• {}\nKirim 'lanjutkan' atau persempit ruang lingkup direktori/berkas untuk menuntaskan sisanya.",
                max_iter,
                if executed_actions.is_empty() {
                    "(tidak ada tool selesai)".to_string()
                } else {
                    executed_actions.join("\n• ")
                }
            );
        } else if final_response.trim().is_empty() && !executed_actions.is_empty() {
            final_response = format!("✔ Selesai menjalankan:\n• {}", executed_actions.join("\n• "));
        }

        if has_usage && agg_usage.total_tokens > 0 {
            if let Some(db_lock) = &self.db {
                if let Ok(db) = db_lock.lock() {
                    let _ = db.add_session_tokens(&session.id, agg_usage.total_tokens as i64);
                }
            }
        }

        let reasoning = if reasoning_parts.is_empty() {
            None
        } else {
            Some(reasoning_parts.join("\n\n---\n\n"))
        };

        Ok(StepOutcome {
            reply: final_response,
            reasoning,
            model_used: last_model_used,
            usage: if has_usage { Some(agg_usage) } else { None },
            failover: last_failover,
        })
    }

    fn build_confirm_request(tool_name: &str, parsed_args: &serde_json::Value) -> Option<ToolConfirmRequest> {
        match tool_name {
            "write_file" => {
                if let (Some(path_str), Some(new_content)) = (
                    parsed_args.get("path").and_then(|v| v.as_str()),
                    parsed_args.get("content").and_then(|v| v.as_str()),
                ) {
                    let path = Path::new(path_str);
                    let old_content = fs::read_to_string(path).unwrap_or_default();
                    let append = parsed_args
                        .get("append")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let target_content = if append {
                        let sep = if !old_content.is_empty()
                            && !old_content.ends_with('\n')
                            && !new_content.starts_with('\n')
                        {
                            "\n"
                        } else {
                            ""
                        };
                        format!("{}{}{}", old_content, sep, new_content)
                    } else {
                        new_content.to_string()
                    };
                    if old_content == target_content {
                        return None;
                    }
                    let diff_lines = DiffViewer::build_diff_lines(path, &old_content, &target_content);
                    return Some(ToolConfirmRequest {
                        tool_name: tool_name.to_string(),
                        target_path: Some(path_str.to_string()),
                        summary: if append {
                            format!("Tambahkan (append) ke berkas '{}'", path_str)
                        } else {
                            format!("Tulis / buat berkas '{}'", path_str)
                        },
                        diff_lines,
                    });
                }
            }
            "edit_file" => {
                if let Some(path_str) = parsed_args.get("path").and_then(|v| v.as_str()) {
                    let path = Path::new(path_str);
                    let old_content = fs::read_to_string(path).unwrap_or_default();
                    if let Ok((new_content, _)) = compute_edited_content(&old_content, parsed_args) {
                        if old_content == new_content {
                            return None;
                        }
                        let diff_lines = DiffViewer::build_diff_lines(path, &old_content, &new_content);
                        return Some(ToolConfirmRequest {
                            tool_name: tool_name.to_string(),
                            target_path: Some(path_str.to_string()),
                            summary: format!("Edit berkas '{}'", path_str),
                            diff_lines,
                        });
                    }
                }
            }
            "run_command" => {
                let cmd = parsed_args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("<perintah>");
                let cwd = parsed_args.get("cwd").and_then(|v| v.as_str());
                let mut diff_lines = vec![DiffPreviewLine {
                    kind: DiffLineKind::Info,
                    text: format!("$ {}", cmd),
                }];
                if let Some(dir) = cwd {
                    diff_lines.push(DiffPreviewLine {
                        kind: DiffLineKind::Context,
                        text: format!("cwd: {}", dir),
                    });
                }
                return Some(ToolConfirmRequest {
                    tool_name: tool_name.to_string(),
                    target_path: Some(cmd.to_string()),
                    summary: format!("Jalankan perintah terminal: {}", cmd),
                    diff_lines,
                });
            }
            "web_search" | "web_fetch" | "read_file" | "grep_search" | "find_files" | "list_dir" | "media_inspect" => {
                let target = parsed_args
                    .get("url")
                    .or_else(|| parsed_args.get("query"))
                    .or_else(|| parsed_args.get("path"))
                    .or_else(|| parsed_args.get("pattern"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                return Some(ToolConfirmRequest {
                    tool_name: tool_name.to_string(),
                    target_path: target.clone(),
                    summary: format!("Izinkan eksekusi '{}': {}", tool_name, target.unwrap_or_default()),
                    diff_lines: vec![DiffPreviewLine {
                        kind: DiffLineKind::Info,
                        text: parsed_args.to_string(),
                    }],
                });
            }
            "media_process" | "media_generate" => {
                let target = parsed_args
                    .get("output")
                    .or_else(|| parsed_args.get("path"))
                    .or_else(|| parsed_args.get("prompt"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let action_or_kind = parsed_args
                    .get("action")
                    .or_else(|| parsed_args.get("kind"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("media");
                return Some(ToolConfirmRequest {
                    tool_name: tool_name.to_string(),
                    target_path: target,
                    summary: format!("Eksekusi {} ({})", tool_name, action_or_kind),
                    diff_lines: vec![DiffPreviewLine {
                        kind: DiffLineKind::Info,
                        text: parsed_args.to_string(),
                    }],
                });
            }
            _ => {}
        }

        Some(ToolConfirmRequest {
            tool_name: tool_name.to_string(),
            target_path: None,
            summary: format!("Izinkan eksekusi perkakas '{}'", tool_name),
            diff_lines: vec![DiffPreviewLine {
                kind: DiffLineKind::Context,
                text: parsed_args.to_string(),
            }],
        })
    }

    fn prompt_simple_confirmation(tool_name: &str) -> Result<bool> {
        print!(
            "{}",
            format!(
                "⚠️  [HITL Safety] Izinkan eksekusi perkakas '{}'? [y/N]: ",
                tool_name
            )
            .bold()
            .yellow()
        );
        io::stdout().flush()?;
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        let trimmed = input.trim().to_lowercase();
        Ok(trimmed == "y" || trimmed == "yes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn loads_lontar_md_with_agents_md_fallback() {
        let dir = tempdir().unwrap();
        assert!(Agent::load_project_instructions(dir.path()).is_none());

        fs::write(dir.path().join("AGENTS.md"), "Gunakan style Rust idiomatik.").unwrap();
        let (name1, body1) = Agent::load_project_instructions(dir.path()).unwrap();
        assert_eq!(name1, "AGENTS.md");
        assert!(body1.contains("idiomatik"));

        fs::write(dir.path().join("LONTAR.md"), "Prioritas LONTAR.md aktif.").unwrap();
        let (name2, body2) = Agent::load_project_instructions(dir.path()).unwrap();
        assert_eq!(name2, "LONTAR.md");
        assert!(body2.contains("Prioritas LONTAR.md"));
    }

    #[test]
    fn detects_truncated_finish_reasons() {
        assert!(Agent::is_truncated_finish_reason(Some("length")));
        assert!(Agent::is_truncated_finish_reason(Some("max_tokens")));
        assert!(Agent::is_truncated_finish_reason(Some("MAX_TOKENS")));
        assert!(Agent::is_truncated_finish_reason(Some("max_output_tokens")));
        assert!(!Agent::is_truncated_finish_reason(Some("stop")));
        assert!(!Agent::is_truncated_finish_reason(Some("end_turn")));
        assert!(!Agent::is_truncated_finish_reason(None));
    }

    struct TruncatingMockProvider {
        calls: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl crate::provider::LlmProvider for TruncatingMockProvider {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn model(&self) -> &str {
            "mock-long"
        }
        async fn chat(
            &self,
            _messages: &[ChatMessage],
            _tools: &[crate::tools::ToolDefinition],
        ) -> Result<crate::provider::ProviderResponse> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 0 {
                Ok(crate::provider::ProviderResponse {
                    content: Some("Paragraf satu ".to_string()),
                    reasoning: None,
                    tool_calls: None,
                    model_name: "mock:mock-long".to_string(),
                    usage: Some(TokenUsage {
                        prompt_tokens: 20,
                        completion_tokens: 10,
                        total_tokens: 30,
                    }),
                    failover: None,
                    finish_reason: Some("length".to_string()),
                })
            } else {
                Ok(crate::provider::ProviderResponse {
                    content: Some("dan paragraf dua selesai.".to_string()),
                    reasoning: None,
                    tool_calls: None,
                    model_name: "mock:mock-long".to_string(),
                    usage: Some(TokenUsage {
                        prompt_tokens: 35,
                        completion_tokens: 12,
                        total_tokens: 47,
                    }),
                    failover: None,
                    finish_reason: Some("stop".to_string()),
                })
            }
        }
    }

    #[tokio::test]
    async fn auto_continues_truncated_output_without_manual_prompt() {
        let provider = Arc::new(TruncatingMockProvider {
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let mut agent = Agent::with_options(
            provider.clone(),
            ToolRegistry::new(),
            Config::default(),
            true,
            true,
        );
        agent.persist_session = false;
        let now = chrono::Utc::now();
        let mut session = Session {
            id: "test-auto-continue".to_string(),
            name: "test-auto-continue".to_string(),
            provider: "mock".to_string(),
            model: "mock-long".to_string(),
            pinned: false,
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        };

        let outcome = agent
            .step_with_attachments(&mut session, "Tulis laporan panjang", Vec::new(), "chat")
            .await
            .unwrap();

        assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(outcome.reply, "Paragraf satu dan paragraf dua selesai.");
        let usage = outcome.usage.unwrap();
        assert_eq!(usage.total_tokens, 77);
    }

    #[test]
    fn context_window_overflow_detection_and_tool_pruning() {
        assert!(Agent::is_context_overflow_error(
            "HTTP 400: This model's maximum context length is 32768 tokens."
        ));
        // HTTP 429 TPM rate limits must NOT be misclassified as context overflow
        assert!(!Agent::is_context_overflow_error(
            "HTTP 429: Rate limit reached. Limit 6000 tokens per minute (TPM)."
        ));
        assert!(!Agent::is_context_overflow_error(
            "quota exceeded: token limit per minute"
        ));
        assert_eq!(
            Agent::parse_context_limit_from_error(
                "HTTP 400: This model's maximum context length is 32768 tokens, however you requested 41200 tokens."
            ),
            Some(32768)
        );

        let mut cfg = Config::default_without_env();
        cfg.context_window = Some(32_768);
        assert_eq!(cfg.effective_context_window("custom", "my-model"), 32_768);
        assert_eq!(cfg.effective_compact_threshold("custom", "my-model"), 22_937);

        let mut msgs = vec![
            ChatMessage::user("Baca file besar"),
            ChatMessage::tool_response("call_1".into(), "x".repeat(2000)),
            ChatMessage::user("Pertanyaan terbaru"),
            ChatMessage::assistant(Some("Jawaban terbaru".into()), None, None),
        ];
        let pruned = Agent::prune_old_tool_outputs(&mut msgs, 2);
        assert_eq!(pruned, 1);
        assert!(msgs[1].content.as_deref().unwrap().contains("Output tool diringkas"));

        let draft = SessionStore::new_draft(None, "groq".into(), "llama-3.3-70b-versatile".into());
        assert!(!SessionStore::exists(&draft.id));
    }

    struct LoopingToolMockProvider {
        calls: std::sync::atomic::AtomicUsize,
        repeat_same: bool,
        saw_toolless_synthesis: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl crate::provider::LlmProvider for LoopingToolMockProvider {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn model(&self) -> &str {
            "mock-loop"
        }
        async fn chat(
            &self,
            _messages: &[ChatMessage],
            tools: &[crate::tools::ToolDefinition],
        ) -> Result<crate::provider::ProviderResponse> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if tools.is_empty() {
                self.saw_toolless_synthesis
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                return Ok(crate::provider::ProviderResponse {
                    content: Some("Ringkasan akhir tersintesis dari seluruh temuan.".to_string()),
                    reasoning: None,
                    tool_calls: None,
                    model_name: "mock:mock-loop".to_string(),
                    usage: Some(TokenUsage {
                        prompt_tokens: 40,
                        completion_tokens: 20,
                        total_tokens: 60,
                    }),
                    failover: None,
                    finish_reason: Some("stop".to_string()),
                });
            }
            let arg_idx = if self.repeat_same { 0 } else { n };
            Ok(crate::provider::ProviderResponse {
                content: Some(format!("Memeriksa langkah {}", n + 1)),
                reasoning: None,
                tool_calls: Some(vec![crate::session::ToolCall {
                    id: format!("call_{}", n),
                    name: "nonexistent_probe".to_string(),
                    arguments: format!("{{\"idx\":{}}}", arg_idx),
                }]),
                model_name: "mock:mock-loop".to_string(),
                usage: Some(TokenUsage {
                    prompt_tokens: 15,
                    completion_tokens: 5,
                    total_tokens: 20,
                }),
                failover: None,
                finish_reason: Some("tool_calls".to_string()),
            })
        }
    }

    #[tokio::test]
    async fn synthesizes_final_answer_when_step_cap_reached() {
        let provider = Arc::new(LoopingToolMockProvider {
            calls: std::sync::atomic::AtomicUsize::new(0),
            repeat_same: false,
            saw_toolless_synthesis: std::sync::atomic::AtomicBool::new(false),
        });
        let mut agent = Agent::with_options(
            provider.clone(),
            ToolRegistry::new(),
            Config::default(),
            true,
            true,
        );
        agent.persist_session = false;
        let now = chrono::Utc::now();
        let mut session = Session {
            id: "test-cap-synth".to_string(),
            name: "test-cap-synth".to_string(),
            provider: "mock".to_string(),
            model: "mock-loop".to_string(),
            pinned: false,
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        };

        let outcome = agent
            .step_internal_with_cap(&mut session, "Analisis panjang", Vec::new(), true, "build", Some(3))
            .await
            .unwrap();

        assert!(provider.saw_toolless_synthesis.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 4);
        assert_eq!(outcome.reply, "Ringkasan akhir tersintesis dari seluruh temuan.");
    }

    #[tokio::test]
    async fn breaks_repeated_tool_doom_loop_and_synthesizes() {
        let provider = Arc::new(LoopingToolMockProvider {
            calls: std::sync::atomic::AtomicUsize::new(0),
            repeat_same: true,
            saw_toolless_synthesis: std::sync::atomic::AtomicBool::new(false),
        });
        let mut agent = Agent::with_options(
            provider.clone(),
            ToolRegistry::new(),
            Config::default(),
            true,
            true,
        );
        agent.persist_session = false;
        let now = chrono::Utc::now();
        let mut session = Session {
            id: "test-doom-loop".to_string(),
            name: "test-doom-loop".to_string(),
            provider: "mock".to_string(),
            model: "mock-loop".to_string(),
            pinned: false,
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        };

        let outcome = agent
            .step_internal_with_cap(&mut session, "Tugas macet", Vec::new(), true, "build", Some(50))
            .await
            .unwrap();

        assert!(provider.saw_toolless_synthesis.load(std::sync::atomic::Ordering::SeqCst));
        // 1 initial + 4 consecutive repeats = 5 tool turns + 1 tool-less synthesis = 6 total (well under 50)
        assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 6);
        assert_eq!(outcome.reply, "Ringkasan akhir tersintesis dari seluruh temuan.");
    }
}
