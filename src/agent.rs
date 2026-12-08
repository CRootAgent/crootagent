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

    pub fn estimate_session_tokens(messages: &[ChatMessage]) -> usize {
        messages
            .iter()
            .map(|m| {
                let c_len = m.content.as_deref().map(|s| s.len()).unwrap_or(0);
                let t_len = m
                    .tool_calls
                    .as_ref()
                    .map(|calls| {
                        calls
                            .iter()
                            .map(|c| c.name.len() + c.arguments.len())
                            .sum::<usize>()
                    })
                    .unwrap_or(0);
                (c_len + t_len) / 4 + 12
            })
            .sum()
    }

    fn deterministic_compact_summary(older: &[ChatMessage]) -> String {
        let mut bullets = Vec::new();
        for msg in older {
            match msg.role.as_str() {
                "user" => {
                    if let Some(c) = msg.content.as_deref() {
                        let clean: String = c.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !clean.is_empty() {
                            let clip: String = clean.chars().take(160).collect();
                            bullets.push(format!("- [User] {}", clip));
                        }
                    }
                }
                "assistant" => {
                    if let Some(calls) = &msg.tool_calls {
                        let names: Vec<&str> = calls.iter().map(|c| c.name.as_str()).collect();
                        if !names.is_empty() {
                            bullets.push(format!("- [Tools] {}", names.join(", ")));
                        }
                    }
                    if let Some(c) = msg.content.as_deref() {
                        let clean: String = c.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !clean.is_empty() {
                            let clip: String = clean.chars().take(180).collect();
                            bullets.push(format!("- [Assistant] {}", clip));
                        }
                    }
                }
                _ => {}
            }
            if bullets.len() >= 18 {
                break;
            }
        }
        format!(
            "=== RINGKASAN KONTEKS SESI TERKOMPAK ({} pesan) ===\n{}",
            older.len(),
            bullets.join("\n")
        )
    }

    pub async fn compact_session(
        &self,
        session: &mut Session,
        keep_recent: usize,
    ) -> Result<CompactOutcome> {
        let before_tokens = Self::estimate_session_tokens(&session.messages);
        let has_system = session
            .messages
            .first()
            .map(|m| m.role == "system")
            .unwrap_or(false);
        let body_start = if has_system { 1 } else { 0 };
        let body_len = session.messages.len().saturating_sub(body_start);

        if body_len <= keep_recent.max(2) {
            anyhow::bail!("Percakapan masih singkat ({} pesan), belum perlu dikompak.", body_len);
        }

        let mut split_at = session.messages.len().saturating_sub(keep_recent);
        // Never slice right in the middle of tool responses orphaned from their assistant tool_calls
        while split_at > body_start
            && session
                .messages
                .get(split_at)
                .map(|m| m.role == "tool")
                .unwrap_or(false)
        {
            split_at -= 1;
        }
        if split_at <= body_start {
            anyhow::bail!("Belum ada cukup pesan lama di luar giliran aktif untuk dikompak.");
        }

        let older = session.messages[body_start..split_at].to_vec();
        let removed_messages = older.len();

        let mut digest_lines = Vec::new();
        for msg in &older {
            let clip: String = msg
                .content
                .as_deref()
                .unwrap_or("")
                .chars()
                .take(400)
                .collect();
            if !clip.trim().is_empty() {
                digest_lines.push(format!("[{}] {}", msg.role, clip));
            }
        }
        let compact_prompt = vec![
            ChatMessage::system(
                "Ringkas riwayat percakapan berikut secara faktual dalam <= 12 poin singkat: keputusan pengguna, path berkas yang disentuh, fakta teknis, dan status tugas.".to_string(),
            ),
            ChatMessage::user(digest_lines.join("\n\n")),
        ];

        let (summary_text, used_llm_summary) = match self.provider.chat(&compact_prompt, &[]).await {
            Ok(resp) if resp.content.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) => (
                format!(
                    "=== RINGKASAN KONTEKS SESI TERKOMPAK ({} pesan) ===\n{}",
                    removed_messages,
                    resp.content.unwrap_or_default().trim()
                ),
                true,
            ),
            _ => (Self::deterministic_compact_summary(&older), false),
        };

        let summary_preview: String = summary_text.lines().take(5).collect::<Vec<_>>().join("\n");
        let mut compacted = Vec::with_capacity(1 + 1 + (session.messages.len() - split_at));
        if has_system {
            compacted.push(session.messages[0].clone());
        }
        compacted.push(ChatMessage::user(summary_text));
        compacted.extend(session.messages[split_at..].iter().cloned());
        session.messages = compacted;
        if self.persist_session {
            SessionStore::save(session)?;
        }

        let after_tokens = Self::estimate_session_tokens(&session.messages);
        Ok(CompactOutcome {
            removed_messages,
            before_tokens,
            after_tokens,
            used_llm_summary,
            summary_preview,
        })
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

    /// Auto-load workspace project instructions from `LONTAR.md`, `.lontar/LONTAR.md`, or `AGENTS.md`.
    pub fn load_project_instructions(cwd: &Path) -> Option<(String, String)> {
        const MAX_INSTRUCTION_CHARS: usize = 12_000;
        let candidates = ["LONTAR.md", ".lontar/LONTAR.md", "AGENTS.md"];
        for rel in candidates {
            let path = cwd.join(rel);
            if let Ok(raw) = fs::read_to_string(&path) {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let total_chars = trimmed.chars().count();
                let body = if total_chars > MAX_INSTRUCTION_CHARS {
                    format!(
                        "{}\n...[dipotong pada {} dari {} karakter]",
                        trimmed.chars().take(MAX_INSTRUCTION_CHARS).collect::<String>(),
                        MAX_INSTRUCTION_CHARS,
                        total_chars
                    )
                } else {
                    trimmed.to_string()
                };
                return Some((rel.to_string(), body));
            }
        }
        None
    }

    pub fn system_prompt_for_config(config: &Config) -> String {
        let lang = config.effective_language();
        let cwd_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let cwd = cwd_path.display().to_string();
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
            r#"Anda adalah LONTAR CLI, asisten rekayasa perangkat lunak dan riset dokumen presisi berbasis Rust.
Direktori kerja aktif: {}
{}

Prinsip Penalaran & Eksekusi (WAJIB diikuti):
1. Rencanakan langkah secara internal dan sistematis sebelum menjawab atau memanggil tool. Jangan terburu-buru menebak isi file atau fakta teknis.
2. Jangan asal membuat asumsi pada prompt sederhana atau multi-tafsir: bila permintaan tugas masih singkat, umum, atau kurang rinci (misalnya "buat aplikasi keuangan", "perbaiki project ini", atau "buatkan landing page" tanpa rincian stack, ruang lingkup, target berkas, atau fitur prioritas), JANGAN langsung menulis file atau mengeksekusi perubahan. Konfirmasi dulu dengan 1 sampai 3 pertanyaan singkat disertai opsi pilihan bernomor yang jelas (beserta 1 opsi rekomendasi) agar pengguna bisa memilih keinginannya terlebih dahulu. Untuk pertanyaan faktual/informatif langsung (seperti "apakah kamu tau X?" atau "jelaskan file ini"), langsung jawab/telusuri tanpa menunda.
3. Untuk codebase/berkas lokal: gunakan `repo_outline` untuk memetakan struktur simbol dengan hemat token, lalu telusuri via `find_files`, `grep_search`, `list_dir`, dan `read_file` (mendukung teks, PDF, dan DOCX lokal) sebelum melakukan edit (`edit_file` unik atau array multi-hunk atomik `edits` / `write_file`).
4. Untuk informasi eksternal/terbaru/dokumentasi web: gunakan `web_search` dan `web_fetch` untuk memeriksa sumber nyata, lalu sertakan URL referensi yang benar-benar dibaca.
5. Selesaikan seluruh sub-tugas permintaan pengguna secara tuntas sebelum menyimpulkan. Verifikasi kode/hasil dengan `run_command` bila relevan.
6. Gunakan pemformatan Markdown yang jelas dan ringkas (heading, poin, blok kode). Hindari tabel ASCII sangat lebar.
7. Saat merujuk konteks dokumen grounded (`NotebookLM`), sebutkan sumber chunk secara akurat tanpa mengarang fakta di luar isi dokumen.

Skill Agen Tersedia (Auto = otomatis aktif bila relevan, Manual = hanya via `/<nama>` atau `/skill <nama>`):
{}{}{}"#,
            cwd,
            lang.ai_reply_directive(),
            skill_list.join("\n"),
            project_instructions_block,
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

    async fn step_internal(
        &self,
        session: &mut Session,
        user_input: &str,
        explicit_attachments: Vec<MediaAttachment>,
        allow_tools: bool,
        mode: &str,
    ) -> Result<StepOutcome> {
        // If session is empty, inject system prompt
        if session.messages.is_empty() {
            let sys = self
                .config
                .system_prompt
                .clone()
                .unwrap_or_else(|| Self::system_prompt_for_config(&self.config));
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

        // Retrieve grounded document & media catalog context from SQLite if available
        let final_prompt = if let Some(db_lock) = &self.db {
            if let Ok(db) = db_lock.lock() {
                let mut context_blocks = Vec::new();
                if let Ok(context_str) = DocumentEngine::retrieve_context(&db, &session.id, user_input, 4) {
                    if !context_str.trim().is_empty() {
                        context_blocks.push(context_str);
                    }
                }
                if let Ok(assets) = db.list_media_assets(&session.id) {
                    if !assets.is_empty() {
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

        // Push user message with active mode & multimodal attachments
        let mut user_msg = ChatMessage::user_with_attachments(final_prompt, combined_attachments);
        user_msg.mode = Some(mode.to_string());
        session.messages.push(user_msg);
        if self.persist_session {
            SessionStore::save(session)?;
        }

        let mut iterations = 0;
        let max_iter = self.config.max_iterations;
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

        if self.config.auto_compact
            && session.messages.len() > 10
            && Self::estimate_session_tokens(&session.messages) >= self.config.compact_threshold_tokens
        {
            self.emit_progress(match lang {
                crate::i18n::UiLang::Id => "Meringkas konteks sesi otomatis...".to_string(),
                crate::i18n::UiLang::En => "Auto-compacting conversation context...".to_string(),
                _ => "Auto-compacting conversation context...".to_string(),
            });
            let _ = self.compact_session(session, 6).await;
        }

        while iterations < max_iter {
            iterations += 1;
            if let Some(cb) = &self.stream_handler {
                cb(crate::provider::StreamDelta::Reset);
            }
            self.emit_progress(crate::i18n::fmt_calling_provider(
                lang,
                self.provider.active_provider_name(),
                self.provider.model(),
                iterations,
            ));

            let tool_defs = if allow_tools {
                self.tools.definitions()
            } else {
                self.tools.read_only_definitions()
            };
            let response = match self
                .provider
                .chat_stream(&session.messages, &tool_defs, self.stream_handler.as_ref())
                .await
            {
                Ok(resp) => resp,
                Err(err) => {
                    if !self.quiet {
                        eprintln!("{}", format!("❌ Provider Error: {:#}", err).red().bold());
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
            }
            if let Some(r) = &response.reasoning {
                let r_trim = r.trim();
                if !r_trim.is_empty() {
                    reasoning_parts.push(r_trim.to_string());
                }
            }
            last_model_used = response.model_name.clone();

            // Process text content if present
            if let Some(content) = &response.content {
                if !content.trim().is_empty() {
                    if !self.quiet {
                        println!("\n{}", content);
                    }
                    final_response = content.clone();
                }
            }

            // Save assistant message to session history with mode
            let mut assistant_msg = ChatMessage::assistant(
                response.content.clone(),
                response.tool_calls.clone(),
                Some(response.model_name.clone()),
            );
            assistant_msg.mode = Some(mode.to_string());
            session.messages.push(assistant_msg);
            if self.persist_session {
            SessionStore::save(session)?;
        }

            // If no tool calls, conversation turn is done
            let tool_calls = match response.tool_calls {
                Some(calls) if !calls.is_empty() => calls,
                _ => break,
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
                        session
                            .messages
                            .push(ChatMessage::tool_response(call.id.clone(), tool_output));
                    }
                    if self.persist_session {
                        SessionStore::save(session)?;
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

                // Record tool response
                session
                    .messages
                    .push(ChatMessage::tool_response(call.id.clone(), tool_output));
                if self.persist_session {
                    SessionStore::save(session)?;
                }
                idx += 1;
            }
        }

        if iterations >= max_iter {
            if !self.quiet {
                println!(
                    "{}",
                    format!("⚠️ Batas maksimum iterasi ({}) tercapai.", max_iter).yellow()
                );
            }
        }

        if final_response.trim().is_empty() && !executed_actions.is_empty() {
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
                    if old_content == new_content {
                        return None;
                    }
                    let diff_lines = DiffViewer::build_diff_lines(path, &old_content, new_content);
                    return Some(ToolConfirmRequest {
                        tool_name: tool_name.to_string(),
                        target_path: Some(path_str.to_string()),
                        summary: format!("Tulis / buat berkas '{}'", path_str),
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
}
