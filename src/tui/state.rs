use anyhow::Result;
use crossterm::{
    event::{DisableBracketedPaste, DisableMouseCapture, PopKeyboardEnhancementFlags},
    execute,
    terminal::{disable_raw_mode, LeaveAlternateScreen},
};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::Line,
};
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

use crate::agent::{Agent, ToolConfirmRequest};
use crate::config::{Config, PermissionMode, SkillActivation};
use crate::db::{Database, DbMediaAsset, DbSession};
use crate::document::DocumentEngine;
use crate::i18n::{self, UiLang};
use crate::media::{MediaEngine, MediaMetadata};
use crate::provider::{FailoverInfo, TokenUsage};
use crate::router::{HealthRegistry, LlmRouter};
use crate::session::{MediaAttachment, Session, SessionHeader, SessionStore};
use crate::skills;
use crate::tools::ToolRegistry;

use super::clipboard::{copy_to_clipboard, format_all_messages_for_copy, last_assistant_message_text};
use super::models::MODEL_CHOICES;
use super::{
    mode_color_by_name, mode_name_normalized, COLOR_BUILD, COLOR_PLAN, COLOR_STUDY,
    PLACEHOLDERS, TIPS,
};

pub(crate) struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout();
        let _ = stdout.write_all(b"\x1b[?1007l");
        let _ = stdout.flush();
        let _ = execute!(
            stdout,
            PopKeyboardEnhancementFlags,
            DisableMouseCapture,
            DisableBracketedPaste,
            LeaveAlternateScreen
        );
        let _ = disable_raw_mode();
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum AppMode {
    Build,
    Plan,
    Study,
}

impl AppMode {
    pub fn name(&self) -> &'static str {
        match self {
            AppMode::Build => "Build",
            AppMode::Plan => "Plan",
            AppMode::Study => "Study",
        }
    }

    pub fn color(&self) -> Color {
        match self {
            AppMode::Build => COLOR_BUILD,
            AppMode::Plan => COLOR_PLAN,
            AppMode::Study => COLOR_STUDY,
        }
    }

    pub fn next(&self) -> Self {
        match self {
            AppMode::Build => AppMode::Plan,
            AppMode::Plan => AppMode::Study,
            AppMode::Study => AppMode::Build,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChatMessageItem {
    pub sender: String,
    pub text: String,
    pub reasoning: Option<String>,
    pub tokens: Option<u64>,
    pub mode_name: String,
    pub mode_color: Color,
    pub model_info: String,
}

#[derive(Clone, Debug)]
pub struct QueuedPrompt {
    pub prompt: String,
    pub mode: String,
    pub artifact_path: Option<&'static str>,
    pub display_text: String,
}

pub struct TuiApp {
    pub session: Session,
    pub input: String,
    pub cursor_position: usize,
    pub input_select_all_armed: bool,
    pub slash_selected_index: usize,
    pub messages: Vec<ChatMessageItem>,
    pub grounded_docs: Vec<(String, String, i64)>, // (path, type, chunks)
    pub tasklist: Vec<(bool, String)>,
    pub active_provider: String,
    pub active_model: String,
    pub mode: AppMode,
    pub scroll_offset_from_bottom: usize,
    pub max_scroll: usize,
    pub should_quit: bool,
    pub agent: Agent,
    // Modals
    pub show_commands_modal: bool,
    pub command_search: String,
    pub selected_command_index: usize,
    pub palette_scroll_offset: usize,

    pub show_models_modal: bool,
    pub model_search: String,
    pub selected_model_index: usize,
    pub model_scroll_offset: usize,

    pub show_sessions_modal: bool,
    pub session_search: String,
    pub selected_session_index: usize,
    pub session_scroll_offset: usize,
    pub sessions_list: Vec<SessionHeader>,
    pub batch_selected_session_ids: std::collections::HashSet<String>,
    pub pending_session_delete: Option<SessionDeleteConfirm>,
    pub pending_model_delete: Option<ModelDeleteConfirm>,

    pub show_sources_modal: bool,
    pub pending_ctrl_x: bool,

    // Permissions, Skills & Endpoints/Usage Modals
    pub show_permissions_modal: bool,
    pub selected_permission_index: usize,
    pub show_usage_modal: bool,
    pub usage_scroll_offset: usize,
    pub show_skills_modal: bool,
    pub selected_skill_index: usize,
    pub skills_scroll_offset: usize,
    pub skills_list: Vec<skills::AgentSkill>,
    pub show_language_modal: bool,
    pub selected_language_index: usize,
    pub show_settings_modal: bool,
    pub selected_settings_index: usize,

    // Live `@` file picker index
    pub at_selected_index: usize,

    // Connect Provider Modal
    pub show_connect_modal: bool,
    pub connect_provider_id: String,
    pub connect_model_id: String,
    pub connect_api_key_input: String,
    pub connect_cursor_position: usize,

    // Async Loading, Prompt Queue & Interrupt
    pub is_loading: bool,
    pub loading_started_at: Option<Instant>,
    pub prompt_queue: std::collections::VecDeque<QueuedPrompt>,
    pub interrupt_armed: bool,
    pub armed_time: Option<Instant>,
    pub spinner_frame: usize,
    pub pending_confirm: Option<PendingConfirmState>,
    pub progress_status: Option<String>,
    pub progress_history: Vec<String>,
    pub streaming_text: String,
    pub streaming_reasoning: String,

    // Telemetry & Endpoint Health
    pub session_usage: TokenUsage,
    pub health: Arc<std::sync::Mutex<HealthRegistry>>,

    // Clickable Links, Selection & Clipboard
    pub rendered_chat_area: Rect,
    pub rendered_chat_scroll_y: usize,
    pub rendered_visual_lines: Vec<String>,
    pub rendered_click_targets: Vec<ClickTarget>,
    pub selection_anchor: Option<(usize, usize)>,
    pub selection_cursor: Option<(usize, usize)>,
    pub is_dragging_selection: bool,
    pub clipboard_notice: Option<(String, Instant)>,

    // Render & Workspace Performance Caches (prevent 25 FPS full-history reparsing & disk I/O)
    pub msg_render_cache: Vec<CachedMsgRender>,
    pub stream_render_cache: Option<CachedStreamRender>,
    pub loading_header_plain_lines: Vec<String>,
    pub cached_cwd: String,
    pub git_branch_cache: std::sync::Mutex<(Option<String>, Instant)>,
    pub ctx_tokens_cache: std::sync::Mutex<(usize, usize, usize)>,
    pub at_files_cache: std::sync::Mutex<Option<(Instant, std::path::PathBuf, Option<std::time::SystemTime>, Vec<String>)>>,

    // Error & Timing
    pub api_error: Option<String>,
    pub start_time: Instant,

    // Input History, Per-Session Drafts & Retry State
    pub prompt_history: Vec<String>,
    pub history_index: Option<usize>,
    pub history_draft: String,
    pub session_drafts: std::collections::HashMap<String, String>,
    pub last_submitted_prompt: Option<(String, Vec<MediaAttachment>)>,

    // Media Attachments & Inspector
    pub pending_media: Vec<MediaAttachment>,
    pub queued_media: std::collections::VecDeque<Vec<MediaAttachment>>,
    pub session_media: Vec<DbMediaAsset>,
    pub show_media_modal: bool,
    pub selected_media_index: usize,
    pub media_preview_lines: Vec<Line<'static>>,
    pub media_preview_path: Option<String>,
    pub media_preview_meta: Option<MediaMetadata>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickAction {
    OpenUrl(String),
    CopyText(String, &'static str),
    CopyAllMessages,
}

#[derive(Debug, Clone)]
pub struct CachedMsgRender {
    pub key: u64,
    pub width: usize,
    pub rows: Vec<Vec<RichSpan>>,
    pub plain_lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CachedStreamRender {
    pub text_len: usize,
    pub reasoning_len: usize,
    pub width: usize,
    pub rows: Vec<Vec<RichSpan>>,
    pub plain_lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ClickTarget {
    pub row: u16,
    pub start_col: u16,
    pub end_col: u16,
    pub action: ClickAction,
}

#[derive(Debug, Clone)]
pub struct RichSpan {
    pub text: String,
    pub style: Style,
    pub action: Option<ClickAction>,
}

#[derive(Debug, Clone)]
pub struct SessionDeleteConfirm {
    pub ids: Vec<String>,
    pub names: Vec<String>,
    pub is_batch: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelDeleteConfirm {
    pub provider_id: String,
    pub model_id: String,
    pub delete_connection: bool,
}

pub struct PendingConfirmState {
    pub request: ToolConfirmRequest,
    pub responder: tokio::sync::oneshot::Sender<bool>,
    pub scroll_offset: usize,
    pub max_scroll: usize,
}

impl TuiApp {
    pub fn new(session: Session, config: Config, cli_yes: bool) -> Result<Self> {
        let mut provider_name = Config::canonical_provider_name(&session.provider);
        let mut model_name = session.model.clone();

        // Use user's first configured provider if session provider has no API key (never fallback to lontar-free)
        if !config.has_configured_provider(&provider_name) {
            if let Some(first) = config.first_configured_provider() {
                provider_name = first.clone();
                model_name = config.get_model(&first);
            }
        }

        let health = Arc::new(std::sync::Mutex::new(HealthRegistry::default()));
        let mut router = LlmRouter::with_health(&provider_name, Some(&model_name), &config, health.clone())?;
        router.quiet = true;
        let tools = ToolRegistry::new();
        let mut agent = Agent::with_options(Arc::new(router), tools, config.clone(), cli_yes, true);
        agent.health = health.clone();
        agent
            .config
            .record_recent_model_in_memory(&provider_name, &model_name);

        // Load existing messages - strictly ignore internal system prompts
        let mut messages = Vec::new();
        for msg in &session.messages {
            if msg.role == "system" {
                continue;
            }
            let sender = match msg.role.as_str() {
                "user" => "User",
                "assistant" => "Lontar",
                "tool" => "Tool",
                _ => continue,
            };
            if let Some(content) = &msg.content {
                if content.starts_with("=== GROUNDED CONTEXT") && sender == "User" {
                    continue;
                }
                let mode_str = msg.mode.as_deref().unwrap_or("build");
                let mode_color = mode_color_by_name(mode_str);
                let mode_name = mode_name_normalized(mode_str);
                let model_info = msg.model_attribution.clone().unwrap_or_else(|| {
                    format!("{} {}", session.model, session.provider)
                });
                messages.push(ChatMessageItem {
                    sender: sender.to_string(),
                    text: content.clone(),
                    reasoning: None,
                    tokens: None,
                    mode_name: mode_name.to_string(),
                    mode_color,
                    model_info,
                });
            }
        }

        // Load documents & media assets from SQLite only for persisted sessions (reusing agent.db)
        let mut grounded_docs = Vec::new();
        let mut session_media = Vec::new();
        let is_persisted = !session.messages.is_empty() || SessionStore::exists(&session.id);
        if is_persisted {
            let load_from_db = |db: &Database, docs_out: &mut Vec<(String, String, i64)>, media_out: &mut Vec<DbMediaAsset>| {
                let _ = db.ensure_session(&DbSession {
                    id: session.id.clone(),
                    name: session.name.clone(),
                    created_at: session.created_at.to_rfc3339(),
                    updated_at: session.updated_at.to_rfc3339(),
                    provider: session.provider.clone(),
                    model: session.model.clone(),
                    total_tokens: 0,
                });
                if let Ok(docs) = db.list_documents(&session.id) {
                    for d in docs {
                        docs_out.push((d.file_path, d.file_type, d.chunk_count));
                    }
                }
                if let Ok(assets) = db.list_media_assets(&session.id) {
                    *media_out = assets;
                }
            };
            if let Some(ref db_lock) = agent.db {
                if let Ok(db) = db_lock.lock() {
                    load_from_db(&db, &mut grounded_docs, &mut session_media);
                }
            } else if let Ok(db) = Database::open_default() {
                load_from_db(&db, &mut grounded_docs, &mut session_media);
            }
        }

        let tasklist: Vec<(bool, String)> = fs::read_to_string("TASKLIST.md")
            .ok()
            .map(|md| DocumentEngine::parse_tasklist_markdown(&md))
            .unwrap_or_default();

        let has_key = agent.config.has_configured_provider(&provider_name);
        let api_error = if has_key {
            None
        } else {
            Some(format!(
                "✖ API key '{}' belum diset. Tekan Ctrl+X m -> Ctrl+A untuk pasang API key atau /custom.",
                provider_name
            ))
        };

        let sessions_list = SessionStore::list().unwrap_or_default();

        Ok(Self {
            session,
            input: String::new(),
            cursor_position: 0,
            input_select_all_armed: false,
            slash_selected_index: 0,
            messages,
            grounded_docs,
            tasklist,
            active_provider: provider_name,
            active_model: model_name,
            mode: AppMode::Build,
            scroll_offset_from_bottom: 0,
            max_scroll: 0,
            should_quit: false,
            agent,
            show_commands_modal: false,
            command_search: String::new(),
            selected_command_index: 0,
            palette_scroll_offset: 0,
            show_models_modal: false,
            model_search: String::new(),
            selected_model_index: 0,
            model_scroll_offset: 0,
            show_sessions_modal: false,
            session_search: String::new(),
            selected_session_index: 0,
            session_scroll_offset: 0,
            sessions_list,
            batch_selected_session_ids: std::collections::HashSet::new(),
            pending_session_delete: None,
            pending_model_delete: None,
            show_sources_modal: false,
            pending_ctrl_x: false,
            show_permissions_modal: false,
            selected_permission_index: 1,
            show_usage_modal: false,
            usage_scroll_offset: 0,
            show_skills_modal: false,
            selected_skill_index: 0,
            skills_scroll_offset: 0,
            skills_list: skills::load_all_skills(),
            show_language_modal: false,
            selected_language_index: config.effective_language().index(),
            show_settings_modal: false,
            selected_settings_index: 0,
            at_selected_index: 0,
            show_connect_modal: false,
            connect_provider_id: String::new(),
            connect_model_id: String::new(),
            connect_api_key_input: String::new(),
            connect_cursor_position: 0,
            is_loading: false,
            loading_started_at: None,
            prompt_queue: std::collections::VecDeque::new(),
            interrupt_armed: false,
            armed_time: None,
            spinner_frame: 0,
            pending_confirm: None,
            progress_status: None,
            progress_history: Vec::new(),
            streaming_text: String::new(),
            streaming_reasoning: String::new(),
            session_usage: TokenUsage::default(),
            health,
            rendered_chat_area: Rect::default(),
            rendered_chat_scroll_y: 0,
            rendered_visual_lines: Vec::new(),
            rendered_click_targets: Vec::new(),
            selection_anchor: None,
            selection_cursor: None,
            is_dragging_selection: false,
            clipboard_notice: None,
            msg_render_cache: Vec::new(),
            stream_render_cache: None,
            loading_header_plain_lines: Vec::new(),
            cached_cwd: Self::cwd_name(),
            git_branch_cache: std::sync::Mutex::new((Self::git_branch(), Instant::now())),
            ctx_tokens_cache: std::sync::Mutex::new((usize::MAX, 0, 0)),
            at_files_cache: std::sync::Mutex::new(None),
            api_error,
            start_time: Instant::now(),
            prompt_history: Vec::new(),
            history_index: None,
            history_draft: String::new(),
            session_drafts: std::collections::HashMap::new(),
            last_submitted_prompt: None,
            pending_media: Vec::new(),
            queued_media: std::collections::VecDeque::new(),
            session_media,
            show_media_modal: false,
            selected_media_index: 0,
            media_preview_lines: Vec::new(),
            media_preview_path: None,
            media_preview_meta: None,
        })
    }

    /// Persist user-chosen provider and model permanently to `config.toml` and active session.
    pub fn persist_active_provider(&mut self, provider: &str, model: Option<&str>) {
        let canonical = Config::canonical_provider_name(provider);
        let resolved_model = model
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(|m| m.to_string())
            .unwrap_or_else(|| self.agent.config.get_model(&canonical));

        let _ = self
            .agent
            .config
            .activate_provider_and_save(&canonical, Some(&resolved_model));
        self.active_provider = canonical.clone();
        self.active_model = resolved_model.clone();
        self.agent.update_provider(&canonical, Some(&resolved_model));
        self.session.provider = canonical;
        self.session.model = resolved_model;
        let _ = SessionStore::save(&self.session);
        self.api_error = None;
    }

    pub fn record_active_model_used(&mut self, persist: bool) {
        if persist {
            let _ = self
                .agent
                .config
                .record_recent_model_and_save(&self.active_provider, &self.active_model);
        } else {
            self.agent
                .config
                .record_recent_model_in_memory(&self.active_provider, &self.active_model);
        }
    }

    pub fn disconnect_provider_connection_with_save(
        &mut self,
        provider: &str,
        persist: bool,
    ) -> Result<String> {
        let canonical = Config::canonical_provider_name(provider);
        let removed = if persist {
            self.agent.config.disconnect_provider(&canonical)?
        } else {
            self.agent.config.disconnect_provider_in_memory(&canonical)?
        };

        if let Ok(mut reg) = self.health.lock() {
            reg.entries
                .retain(|(p, _), _| !Config::canonical_provider_name(p).eq_ignore_ascii_case(&canonical));
        }

        if Config::canonical_provider_name(&self.active_provider).eq_ignore_ascii_case(&canonical) {
            let next_prov = self.agent.config.default_provider.clone();
            let next_mdl = self.agent.config.get_model(&next_prov);
            self.active_provider = next_prov.clone();
            self.active_model = next_mdl.clone();
            self.agent.update_provider(&next_prov, Some(&next_mdl));
            self.session.provider = next_prov;
            self.session.model = next_mdl;
            if persist {
                let _ = SessionStore::save(&self.session);
            }
        }

        let len = self.get_filtered_models().len();
        if len == 0 {
            self.selected_model_index = 0;
            self.model_scroll_offset = 0;
        } else if self.selected_model_index >= len {
            self.selected_model_index = len - 1;
            self.model_scroll_offset = self.model_scroll_offset.min(self.selected_model_index);
        }

        if removed {
            Ok(format!(
                "✔ Koneksi API '{}' (API key, custom URL & cache model) berhasil dihapus.",
                canonical
            ))
        } else {
            Ok(format!(
                "ℹ Tidak ada koneksi aktif yang tersimpan untuk '{}'.",
                canonical
            ))
        }
    }

    pub fn remove_ai_model_with_save(
        &mut self,
        provider: &str,
        model: &str,
        persist: bool,
    ) -> Result<String> {
        let canonical = Config::canonical_provider_name(provider);
        let trimmed = model.trim();
        let _ = if persist {
            self.agent.config.remove_model(&canonical, trimmed)?
        } else {
            self.agent.config.remove_model_in_memory(&canonical, trimmed)?
        };

        if let Ok(mut reg) = self.health.lock() {
            reg.entries.remove(&(canonical.clone(), trimmed.to_string()));
        }

        let is_active_target = Config::canonical_provider_name(&self.active_provider)
            .eq_ignore_ascii_case(&canonical)
            && self.active_model.eq_ignore_ascii_case(trimmed);
        if is_active_target {
            let candidates = self.get_filtered_models();
            if let Some(next_item) = candidates
                .iter()
                .find(|m| Config::canonical_provider_name(&m.provider_id) == canonical)
                .or_else(|| candidates.first())
            {
                let next_p = Config::canonical_provider_name(&next_item.provider_id);
                let next_m = next_item.model_id.clone();
                if persist {
                    self.agent.config.activate_provider_and_save(&next_p, Some(&next_m))?;
                } else {
                    self.agent.config.activate_provider_in_memory(&next_p, Some(&next_m));
                }
                self.active_provider = next_p.clone();
                self.active_model = next_m.clone();
                self.agent.update_provider(&next_p, Some(&next_m));
                self.session.provider = next_p;
                self.session.model = next_m;
                if persist {
                    let _ = SessionStore::save(&self.session);
                }
            }
        }

        let len = self.get_filtered_models().len();
        if len == 0 {
            self.selected_model_index = 0;
            self.model_scroll_offset = 0;
        } else if self.selected_model_index >= len {
            self.selected_model_index = len - 1;
            self.model_scroll_offset = self.model_scroll_offset.min(self.selected_model_index);
        }

        Ok(format!(
            "✔ Model '{}' ({}) berhasil dihapus dari daftar.",
            trimmed, canonical
        ))
    }

    pub fn export_keys_bundle(
        &self,
        pin: &str,
        out_path: Option<&std::path::Path>,
        use_persisted_config: bool,
    ) -> Result<String> {
        let cfg = if use_persisted_config {
            Config::load_persisted()?
        } else {
            self.agent.config.clone()
        };
        let bundle = crate::sync::export_bundle_from_config(&cfg, pin, "cli")?;
        if let Some(p) = out_path {
            std::fs::write(p, &bundle)?;
        }
        Ok(bundle)
    }

    pub fn import_keys_bundle_with_save(
        &mut self,
        source_or_file: &str,
        pin: &str,
        replace: bool,
        persist: bool,
    ) -> Result<String> {
        let summary = if persist {
            let mut base = Config::load_persisted().unwrap_or_else(|_| Config::default_without_env());
            let sum = crate::sync::import_bundle_source_to_config(
                &mut base,
                source_or_file,
                pin,
                replace,
            )?;
            base.save()?;
            // Preserve live session view updated with persisted merged keys + runtime env if any
            let _ = crate::sync::import_bundle_source_to_config(
                &mut self.agent.config,
                source_or_file,
                pin,
                replace,
            );
            sum
        } else {
            crate::sync::import_bundle_source_to_config(
                &mut self.agent.config,
                source_or_file,
                pin,
                replace,
            )?
        };

        let next_prov = Config::canonical_provider_name(&summary.default_provider);
        let next_mdl = self.agent.config.get_model(&next_prov);
        self.active_provider = next_prov.clone();
        self.active_model = next_mdl.clone();
        self.agent.update_provider(&next_prov, Some(&next_mdl));
        self.session.provider = next_prov.clone();
        self.session.model = next_mdl.clone();
        self.api_error = None;
        if persist {
            let _ = SessionStore::save(&self.session);
        }

        let len = self.get_filtered_models().len();
        if len == 0 {
            self.selected_model_index = 0;
            self.model_scroll_offset = 0;
        } else if self.selected_model_index >= len {
            self.selected_model_index = len - 1;
            self.model_scroll_offset = self.model_scroll_offset.min(self.selected_model_index);
        }

        Ok(format!(
            "✔ Paket kunci Lontar dari '{}' berhasil diimpor ({} provider aktif, default: {} [{}]).",
            summary.source, summary.imported_providers, next_mdl, next_prov
        ))
    }

    /// Reflect automatic model/provider failover in UI state, sync any newly discovered models,
    /// and notify the user cleanly.
    pub fn apply_failover(&mut self, failover: Option<FailoverInfo>) -> String {
        self.apply_failover_with_save(failover, true)
    }

    pub fn apply_failover_with_save(&mut self, failover: Option<FailoverInfo>, persist: bool) -> String {
        if let Some(info) = failover {
            let is_permanent = info.discovered_models.is_some()
                || info.reason.contains("tidak ditemukan")
                || info.reason.contains("tidak tersedia");

            if is_permanent {
                self.active_provider = info.to_provider.clone();
                self.active_model = info.to_model.clone();
                self.agent.update_provider(&info.to_provider, Some(&info.to_model));
                self.session.provider = info.to_provider.clone();
                self.session.model = info.to_model.clone();
                if persist {
                    let _ = SessionStore::save(&self.session);
                }

                let mut synced_count = 0usize;
                if let Some(ref discovered) = info.discovered_models {
                    let canonical = Config::canonical_provider_name(&info.to_provider);
                    let baseline_static: Vec<&str> = MODEL_CHOICES
                        .iter()
                        .filter(|m| Config::canonical_provider_name(m.provider_id) == canonical)
                        .map(|m| m.model_id)
                        .collect();

                    if persist {
                        let _ = self.agent.config.sync_provider_models(&canonical, discovered, &baseline_static);
                        let _ = self.agent.config.activate_provider_and_save(&canonical, Some(&info.to_model));
                    } else {
                        self.agent.config.sync_provider_models_in_memory(&canonical, discovered, &baseline_static);
                        self.agent.config.activate_provider_in_memory(&canonical, Some(&info.to_model));
                    }
                    synced_count = discovered.len();
                } else if info.from_provider.eq_ignore_ascii_case(&info.to_provider)
                    && info.reason.contains("tidak tersedia")
                {
                    if persist {
                        let _ = self.agent.config.activate_provider_and_save(&info.to_provider, Some(&info.to_model));
                    } else {
                        self.agent.config.activate_provider_in_memory(&info.to_provider, Some(&info.to_model));
                    }
                }

                let sync_note = if synced_count > 0 {
                    format!(" Daftar {} model di menu Select Model otomatis diperbarui.", synced_count)
                } else {
                    String::new()
                };
                self.messages.push(ChatMessageItem {
                    sender: "System".to_string(),
                    text: format!(
                        "↻ Auto-switch: '{}' ({}) {}, otomatis beralih ke '{}' ({}).{}",
                        info.from_model, info.from_provider, info.reason, info.to_model, info.to_provider, sync_note
                    ),
                    reasoning: None,
                    tokens: None,
                    mode_name: self.mode.name().to_string(),
                    mode_color: self.mode.color(),
                    model_info: format!("{} {}", info.to_model, info.to_provider),
                });
                return format!("{} {}", self.active_model, self.active_provider);
            }

            // Transient failover (429 rate limit, 5xx, timeout, network): keep user's primary selection
            // so the next prompt automatically tries their preferred provider again.
            self.messages.push(ChatMessageItem {
                sender: "System".to_string(),
                text: format!(
                    "↻ Failover sementara: '{}' ({}) {}, giliran ini dilayani '{}' ({}). Provider utama tetap dipertahankan.",
                    info.from_model, info.from_provider, info.reason, info.to_model, info.to_provider
                ),
                reasoning: None,
                tokens: None,
                mode_name: self.mode.name().to_string(),
                mode_color: self.mode.color(),
                model_info: format!("{} {} (failover)", info.to_model, info.to_provider),
            });
            return format!("{} {} (failover)", info.to_model, info.to_provider);
        }
        format!("{} {}", self.active_model, self.active_provider)
    }

    /// Synchronize fetched models for `provider`: add live chat models, remove undetected static ones,
    /// and update the active model if the previous default is no longer available on the API.
    pub fn apply_fetched_models_with_save(
        &mut self,
        provider: &str,
        raw_models: &[String],
        persist: bool,
    ) -> String {
        if raw_models.is_empty() {
            return format!("Tidak ditemukan model aktif dari endpoint provider '{}'.", provider);
        }

        let canonical = Config::canonical_provider_name(provider);
        let prev_active_model = self.agent.config.get_model(&canonical);

        let filtered_chat: Vec<String> = raw_models
            .iter()
            .filter(|m| crate::provider::is_likely_chat_model(m))
            .cloned()
            .collect();
        let skipped_non_chat = raw_models.len().saturating_sub(filtered_chat.len());
        let chat_models = if filtered_chat.is_empty() {
            raw_models.to_vec()
        } else {
            filtered_chat
        };

        let baseline_static: Vec<&str> = MODEL_CHOICES
            .iter()
            .filter(|m| Config::canonical_provider_name(m.provider_id) == canonical)
            .map(|m| m.model_id)
            .collect();

        let outcome = if persist {
            self.agent
                .config
                .sync_provider_models(&canonical, &chat_models, &baseline_static)
                .unwrap_or_else(|_| {
                    self.agent
                        .config
                        .sync_provider_models_in_memory(&canonical, &chat_models, &baseline_static)
                })
        } else {
            self.agent
                .config
                .sync_provider_models_in_memory(&canonical, &chat_models, &baseline_static)
        };

        if let Some(ref new_default) = outcome.switched_default_to {
            if Config::canonical_provider_name(&self.active_provider) == canonical {
                self.active_model = new_default.clone();
                self.session.model = new_default.clone();
                self.agent.update_provider(&canonical, Some(new_default));
                if persist {
                    let _ = SessionStore::save(&self.session);
                }
            }
        }

        let mut lines = Vec::new();
        let skip_note = if skipped_non_chat > 0 {
            format!(" ({} non-chat seperti TTS/Whisper/Guard dilewati)", skipped_non_chat)
        } else {
            String::new()
        };
        lines.push(format!(
            "✔ Sync selesai! {} model chat aktif dari '{}' disimpan{}:",
            outcome.total_live, canonical, skip_note
        ));

        for m in chat_models.iter().take(10) {
            lines.push(format!("• `{}`", m));
        }
        if chat_models.len() > 10 {
            lines.push(format!("...dan {} model lainnya.", chat_models.len() - 10));
        }

        if !outcome.added.is_empty() {
            lines.push(format!(
                "+ Ditambahkan ({}): {}",
                outcome.added.len(),
                outcome.added.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if !outcome.removed.is_empty() {
            lines.push(format!(
                "- Dihapus karena tidak tersedia ({}): {}",
                outcome.removed.len(),
                outcome.removed.join(", ")
            ));
        }
        if let Some(new_default) = outcome.switched_default_to {
            lines.push(format!(
                "↻ Model default '{}' diperbarui otomatis: `{}` → `{}`",
                canonical, prev_active_model, new_default
            ));
        }
        lines.push("💡 Daftar model di Select Model (`ctrl+x m`) & auto-failover sudah otomatis terupdate.".to_string());
        lines.join("\n")
    }

    pub fn scroll_up(&mut self, delta: usize) {
        self.scroll_offset_from_bottom = (self.scroll_offset_from_bottom + delta).min(self.max_scroll);
    }

    pub fn scroll_down(&mut self, delta: usize) {
        self.scroll_offset_from_bottom = self.scroll_offset_from_bottom.saturating_sub(delta);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll_offset_from_bottom = 0;
    }

    pub fn refresh_tasklist_from_file(&mut self) {
        if let Ok(md) = fs::read_to_string("TASKLIST.md") {
            let parsed = DocumentEngine::parse_tasklist_markdown(&md);
            if !parsed.is_empty() {
                self.tasklist = parsed;
            }
        }
    }

    pub fn refresh_docs(&mut self) {
        if let Ok(db) = Database::open_default() {
            if let Ok(docs) = db.list_documents(&self.session.id) {
                self.grounded_docs.clear();
                for d in docs {
                    self.grounded_docs.push((d.file_path, d.file_type, d.chunk_count));
                }
            }
            if let Ok(assets) = db.list_media_assets(&self.session.id) {
                self.session_media = assets;
            }
        }
    }

    pub fn refresh_media(&mut self) {
        if let Ok(db) = Database::open_default() {
            if let Ok(assets) = db.list_media_assets(&self.session.id) {
                self.session_media = assets;
            }
        }
    }

    pub fn refresh_sessions(&mut self) {
        self.sessions_list = SessionStore::list().unwrap_or_default();
    }

    pub fn start_new_session(&mut self) -> Result<()> {
        if !self.input.is_empty() {
            self.session_drafts.insert(self.session.id.clone(), self.input.clone());
        } else {
            self.session_drafts.remove(&self.session.id);
        }
        let new_sess = SessionStore::new_draft(None, self.active_provider.clone(), self.active_model.clone());
        self.session = new_sess;
        self.messages.clear();
        self.input.clear();
        self.cursor_position = 0;
        self.history_index = None;
        self.history_draft.clear();
        self.last_submitted_prompt = None;
        self.slash_selected_index = 0;
        self.scroll_to_bottom();
        self.api_error = None;
        self.show_commands_modal = false;
        self.show_models_modal = false;
        self.show_sessions_modal = false;
        self.show_sources_modal = false;
        self.show_connect_modal = false;
        self.show_permissions_modal = false;
        self.show_usage_modal = false;
        self.pending_ctrl_x = false;
        self.reset_active_generation_state();
        self.clear_prompt_queue();
        self.pending_media.clear();
        self.grounded_docs.clear();
        self.session_media.clear();
        self.show_media_modal = false;
        self.media_preview_lines.clear();
        self.media_preview_path = None;
        self.media_preview_meta = None;
        self.session_usage = TokenUsage::default();
        self.agent.clear_checkpoints();
        self.refresh_sessions();
        Ok(())
    }

    pub fn load_selected_session(&mut self, session_id: &str) -> Result<()> {
        if !self.input.is_empty() {
            self.session_drafts.insert(self.session.id.clone(), self.input.clone());
        } else {
            self.session_drafts.remove(&self.session.id);
        }
        let loaded = SessionStore::load(session_id)?;
        self.session = loaded.clone();
        self.messages.clear();

        for msg in &loaded.messages {
            if msg.role == "system" {
                continue;
            }
            let sender = match msg.role.as_str() {
                "user" => "User",
                "assistant" => "Lontar",
                "tool" => "Tool",
                _ => continue,
            };
            if let Some(content) = &msg.content {
                if content.starts_with("=== GROUNDED CONTEXT") && sender == "User" {
                    continue;
                }
                let mode_str = msg.mode.as_deref().unwrap_or("build");
                let mode_color = mode_color_by_name(mode_str);
                let mode_name = mode_name_normalized(mode_str);
                let model_info = msg.model_attribution.clone().unwrap_or_else(|| {
                    format!("{} {}", loaded.model, loaded.provider)
                });
                self.messages.push(ChatMessageItem {
                    sender: sender.to_string(),
                    text: content.clone(),
                    reasoning: None,
                    tokens: None,
                    mode_name: mode_name.to_string(),
                    mode_color,
                    model_info,
                });
            }
        }

        self.active_provider = loaded.provider.clone();
        self.active_model = loaded.model.clone();
        self.agent.update_provider(&loaded.provider, Some(&loaded.model));
        if let Ok(db) = Database::open_default() {
            let _ = db.ensure_session(&DbSession {
                id: loaded.id.clone(),
                name: loaded.name.clone(),
                created_at: loaded.created_at.to_rfc3339(),
                updated_at: loaded.updated_at.to_rfc3339(),
                provider: loaded.provider.clone(),
                model: loaded.model.clone(),
                total_tokens: 0,
            });
        }
        self.refresh_docs();
        let restored_draft = self.session_drafts.get(&loaded.id).cloned().unwrap_or_default();
        self.cursor_position = restored_draft.chars().count();
        self.input = restored_draft;
        self.history_index = None;
        self.history_draft.clear();
        self.last_submitted_prompt = None;
        self.scroll_to_bottom();
        self.api_error = None;
        self.show_sessions_modal = false;
        self.show_connect_modal = false;
        self.show_permissions_modal = false;
        self.show_usage_modal = false;
        self.reset_active_generation_state();
        self.clear_prompt_queue();
        self.pending_media.clear();
        self.show_media_modal = false;
        self.media_preview_lines.clear();
        self.media_preview_path = None;
        self.media_preview_meta = None;
        self.session_usage = TokenUsage::default();
        self.agent.clear_checkpoints();
        Ok(())
    }

    pub fn delete_selected_session(&mut self, session_id: &str) -> Result<()> {
        let _ = SessionStore::delete(session_id);
        if let Ok(db) = Database::open_default() {
            let _ = db.delete_session(session_id);
        }
        self.batch_selected_session_ids.remove(session_id);
        self.refresh_sessions();
        if self.session.id == session_id {
            self.start_new_session()?;
        }
        Ok(())
    }

    pub fn ensure_session_title_from_prompt(&mut self, raw_prompt: &str) {
        if SessionStore::is_unnamed_or_code(&self.session.name) {
            let new_title = SessionStore::summarize_title_from_prompt(raw_prompt);
            self.session.name = new_title.clone();
            let _ = SessionStore::save(&self.session);
            if let Ok(db) = Database::open_default() {
                let _ = db.ensure_session(&DbSession {
                    id: self.session.id.clone(),
                    name: new_title.clone(),
                    created_at: self.session.created_at.to_rfc3339(),
                    updated_at: self.session.updated_at.to_rfc3339(),
                    provider: self.session.provider.clone(),
                    model: self.session.model.clone(),
                    total_tokens: 0,
                });
                let _ = db.update_session_name(&self.session.id, &new_title);
            }
            self.refresh_sessions();
        }
    }

    pub fn open_sessions_modal(&mut self) {
        self.close_all_modals();
        self.show_sessions_modal = true;
        self.session_search.clear();
        self.selected_session_index = 0;
        self.session_scroll_offset = 0;
        self.pending_session_delete = None;
        self.batch_selected_session_ids.clear();
        self.refresh_sessions();
    }

    pub fn toggle_batch_select_session(&mut self, session_id: &str) {
        if self.batch_selected_session_ids.contains(session_id) {
            self.batch_selected_session_ids.remove(session_id);
        } else {
            self.batch_selected_session_ids.insert(session_id.to_string());
        }
    }

    pub fn toggle_batch_select_all_visible(&mut self) {
        let visible_ids: Vec<String> = self
            .get_filtered_sessions()
            .into_iter()
            .map(|s| s.id.clone())
            .collect();
        if visible_ids.is_empty() {
            return;
        }
        let all_selected = visible_ids
            .iter()
            .all(|id| self.batch_selected_session_ids.contains(id));
        if all_selected {
            for id in visible_ids {
                self.batch_selected_session_ids.remove(&id);
            }
        } else {
            for id in visible_ids {
                self.batch_selected_session_ids.insert(id);
            }
        }
    }

    pub fn request_delete_sessions_confirmation(&mut self) {
        if !self.batch_selected_session_ids.is_empty() {
            let mut ids = Vec::new();
            let mut names = Vec::new();
            for s in &self.sessions_list {
                if self.batch_selected_session_ids.contains(&s.id) {
                    ids.push(s.id.clone());
                    names.push(SessionStore::display_name(&s.name).to_string());
                }
            }
            if !ids.is_empty() {
                self.pending_session_delete = Some(SessionDeleteConfirm {
                    ids,
                    names,
                    is_batch: true,
                });
                return;
            }
        }

        let target = {
            let filtered = self.get_filtered_sessions();
            filtered
                .get(self.selected_session_index)
                .map(|s| (s.id.clone(), SessionStore::display_name(&s.name).to_string()))
        };
        if let Some((id, name)) = target {
            self.pending_session_delete = Some(SessionDeleteConfirm {
                ids: vec![id],
                names: vec![name],
                is_batch: false,
            });
        }
    }

    pub fn confirm_delete_sessions(&mut self) -> Result<()> {
        let Some(confirm) = self.pending_session_delete.take() else {
            return Ok(());
        };
        let active_was_deleted = confirm.ids.iter().any(|id| id == &self.session.id);

        if let Ok(db) = Database::open_default() {
            for id in &confirm.ids {
                let _ = SessionStore::delete(id);
                let _ = db.delete_session(id);
                self.batch_selected_session_ids.remove(id);
            }
        } else {
            for id in &confirm.ids {
                let _ = SessionStore::delete(id);
                self.batch_selected_session_ids.remove(id);
            }
        }

        if active_was_deleted {
            let new_sess = SessionStore::new_draft(None, self.active_provider.clone(), self.active_model.clone());
            self.session = new_sess;
            self.messages.clear();
            self.grounded_docs.clear();
            self.clear_prompt_queue();
            self.pending_media.clear();
            self.session_media.clear();
            self.session_usage = TokenUsage::default();
        }

        self.refresh_sessions();
        let remaining_len = self.get_filtered_sessions().len();
        if remaining_len == 0 {
            self.selected_session_index = 0;
            self.session_scroll_offset = 0;
        } else if self.selected_session_index >= remaining_len {
            self.selected_session_index = remaining_len - 1;
            self.session_scroll_offset = self.session_scroll_offset.min(self.selected_session_index);
        }
        Ok(())
    }

    pub fn cancel_delete_sessions(&mut self) {
        self.pending_session_delete = None;
    }

    pub fn set_clipboard_notice(&mut self, msg: impl Into<String>) {
        self.clipboard_notice = Some((msg.into(), Instant::now()));
    }

    pub fn clear_selection(&mut self) {
        self.selection_anchor = None;
        self.selection_cursor = None;
        self.is_dragging_selection = false;
    }

    fn visual_plain_line_count(&self) -> usize {
        if !self.rendered_visual_lines.is_empty() {
            return self.rendered_visual_lines.len();
        }
        let msg_total: usize = self.msg_render_cache.iter().map(|c| c.plain_lines.len()).sum();
        let hdr_total = if self.is_loading { self.loading_header_plain_lines.len() } else { 0 };
        let stream_total = if self.is_loading {
            self.stream_render_cache
                .as_ref()
                .map(|s| s.plain_lines.len())
                .unwrap_or(0)
        } else {
            0
        };
        msg_total + hdr_total + stream_total
    }

    fn visual_plain_line_at(&self, idx: usize) -> Option<&str> {
        if !self.rendered_visual_lines.is_empty() {
            return self.rendered_visual_lines.get(idx).map(|s| s.as_str());
        }
        let mut cursor = idx;
        for c in &self.msg_render_cache {
            if cursor < c.plain_lines.len() {
                return Some(c.plain_lines[cursor].as_str());
            }
            cursor -= c.plain_lines.len();
        }
        if self.is_loading {
            if cursor < self.loading_header_plain_lines.len() {
                return Some(self.loading_header_plain_lines[cursor].as_str());
            }
            cursor -= self.loading_header_plain_lines.len();
            if let Some(ref s) = self.stream_render_cache {
                if cursor < s.plain_lines.len() {
                    return Some(s.plain_lines[cursor].as_str());
                }
            }
        }
        None
    }

    pub fn extract_selected_chat_text(&self) -> String {
        let (Some(a), Some(b)) = (self.selection_anchor, self.selection_cursor) else {
            return String::new();
        };
        let total = self.visual_plain_line_count();
        if total == 0 {
            return String::new();
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let max_row = total.saturating_sub(1);
        let r0 = start.0.min(max_row);
        let r1 = end.0.min(max_row);
        let mut out_lines = Vec::new();
        for r in r0..=r1 {
            let Some(line) = self.visual_plain_line_at(r) else {
                continue;
            };
            let line_chars: Vec<char> = line.chars().collect();
            let c_from = if r == r0 { start.1.min(line_chars.len()) } else { 0 };
            let c_to = if r == r1 {
                (end.1 + 1).min(line_chars.len())
            } else {
                line_chars.len()
            };
            if c_from <= c_to {
                let slice: String = line_chars[c_from..c_to].iter().collect();
                out_lines.push(slice.trim_end().to_string());
            }
        }
        out_lines.join("\n").trim().to_string()
    }

    pub fn copy_last_assistant_reply(&mut self) {
        if let Some(text) = last_assistant_message_text(&self.messages) {
            if copy_to_clipboard(&text).is_ok() {
                let n = text.chars().count();
                self.set_clipboard_notice(format!("✔ Jawaban terakhir disalin ({} karakter)", n));
            } else {
                self.set_clipboard_notice("✖ Gagal menyalin ke clipboard OS");
            }
        } else {
            self.set_clipboard_notice("Belum ada jawaban Lontar untuk disalin.");
        }
    }

    pub fn copy_all_conversation(&mut self) {
        let formatted = format_all_messages_for_copy(&self.messages);
        if formatted.is_empty() {
            self.set_clipboard_notice("Belum ada percakapan untuk disalin.");
            return;
        }
        if copy_to_clipboard(&formatted).is_ok() {
            let n = formatted.chars().count();
            self.set_clipboard_notice(format!("✔ Seluruh percakapan disalin ({} karakter)", n));
        } else {
            self.set_clipboard_notice("✖ Gagal menyalin ke clipboard OS");
        }
    }

    pub fn cwd_name() -> String {
        std::env::current_dir()
            .map(|p| p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string_lossy().to_string()))
            .unwrap_or_else(|_| "workspace".to_string())
    }

    pub fn cached_cwd_name(&self) -> &str {
        &self.cached_cwd
    }

    pub fn git_branch() -> Option<String> {
        if let Ok(head) = fs::read_to_string(".git/HEAD") {
            let trimmed = head.trim();
            if trimmed.starts_with("ref: refs/heads/") {
                return Some(trimmed.trim_start_matches("ref: refs/heads/").to_string());
            } else if !trimmed.is_empty() {
                return Some("detached".to_string());
            }
        }
        None
    }

    pub fn cached_git_branch(&self) -> Option<String> {
        if let Ok(mut guard) = self.git_branch_cache.lock() {
            if guard.1.elapsed() >= std::time::Duration::from_secs(4) {
                guard.0 = Self::git_branch();
                guard.1 = Instant::now();
            }
            return guard.0.clone();
        }
        Self::git_branch()
    }

    pub fn cached_session_tokens(&self) -> usize {
        let msg_count = self.session.messages.len();
        let last_len = self
            .session
            .messages
            .last()
            .and_then(|m| m.content.as_ref().map(|s| s.len()))
            .unwrap_or(0);
        if let Ok(mut guard) = self.ctx_tokens_cache.lock() {
            if guard.0 == msg_count && guard.1 == last_len {
                return guard.2;
            }
            let est = Agent::estimate_session_tokens(&self.session.messages);
            *guard = (msg_count, last_len, est);
            return est;
        }
        Agent::estimate_session_tokens(&self.session.messages)
    }


    pub fn get_filtered_sessions(&self) -> Vec<&SessionHeader> {
        let q = self.session_search.to_lowercase();
        if q.is_empty() {
            self.sessions_list.iter().collect()
        } else {
            self.sessions_list
                .iter()
                .filter(|s| {
                    s.name.to_lowercase().contains(&q)
                        || s.id.to_lowercase().contains(&q)
                        || s.provider.to_lowercase().contains(&q)
                        || s.model.to_lowercase().contains(&q)
                })
                .collect()
        }
    }

    pub fn current_placeholder(&self) -> &'static str {
        let idx = (self.start_time.elapsed().as_secs() / 4) as usize % PLACEHOLDERS.len();
        PLACEHOLDERS[idx]
    }

    pub fn current_tip(&self) -> &'static str {
        let idx = (self.start_time.elapsed().as_secs() / 5) as usize % TIPS.len();
        TIPS[idx]
    }


    pub(crate) fn close_all_modals(&mut self) {
        self.show_commands_modal = false;
        self.show_models_modal = false;
        self.show_sessions_modal = false;
        self.show_sources_modal = false;
        self.show_connect_modal = false;
        self.show_permissions_modal = false;
        self.show_usage_modal = false;
        self.show_skills_modal = false;
        self.show_media_modal = false;
        self.show_language_modal = false;
        self.show_settings_modal = false;
        self.pending_session_delete = None;
        self.pending_model_delete = None;
    }

    pub fn clear_input(&mut self) {
        self.input.clear();
        self.cursor_position = 0;
        self.input_select_all_armed = false;
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
    }

    pub fn clear_prompt_queue(&mut self) -> usize {
        let dropped = self.prompt_queue.len();
        self.prompt_queue.clear();
        self.queued_media.clear();
        dropped
    }

    /// Pulls a 1-based queued prompt back into the composer input (and restores its queued media)
    /// so the user can edit it and re-queue or force-run.
    pub fn pop_queued_at_for_edit(&mut self, one_based_index: usize) -> Option<QueuedPrompt> {
        if one_based_index == 0 || one_based_index > self.prompt_queue.len() {
            return None;
        }
        let idx = one_based_index - 1;
        let item = self.prompt_queue.remove(idx)?;
        if idx < self.queued_media.len() {
            if let Some(media) = self.queued_media.remove(idx) {
                if !media.is_empty() {
                    self.pending_media.extend(media);
                }
            }
        }
        self.input = item.prompt.clone();
        self.cursor_position = self.input_char_len();
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
        Some(item)
    }

    /// Pulls the most recently queued prompt back into the composer for quick editing.
    pub fn pop_last_queued_for_edit(&mut self) -> Option<QueuedPrompt> {
        let len = self.prompt_queue.len();
        if len == 0 {
            None
        } else {
            self.pop_queued_at_for_edit(len)
        }
    }

    /// Updates a 1-based queued prompt's text directly in place without removing it from the queue.
    pub fn edit_queued_prompt(&mut self, one_based_index: usize, new_text: &str) -> Result<String, String> {
        let trimmed = new_text.trim();
        if trimmed.is_empty() {
            return Err("Teks pengganti tidak boleh kosong.".to_string());
        }
        if one_based_index == 0 || one_based_index > self.prompt_queue.len() {
            return Err(format!(
                "Nomor antrean #{} tidak ditemukan (total antrean: {}).",
                one_based_index,
                self.prompt_queue.len()
            ));
        }
        let item = &mut self.prompt_queue[one_based_index - 1];
        item.prompt = trimmed.to_string();
        item.display_text = trimmed.to_string();
        Ok(trimmed.to_string())
    }

    /// Removes a 1-based queued prompt and its corresponding queued media attachments.
    pub fn remove_queued_prompt(&mut self, one_based_index: usize) -> Option<QueuedPrompt> {
        if one_based_index == 0 || one_based_index > self.prompt_queue.len() {
            return None;
        }
        let idx = one_based_index - 1;
        let item = self.prompt_queue.remove(idx)?;
        if idx < self.queued_media.len() {
            self.queued_media.remove(idx);
        }
        Some(item)
    }

    /// Handles `/queue`, `/queue list`, `/queue edit [N] [teks]`, `/queue del <N>`, and `/queue clear`.
    pub fn handle_queue_command(&mut self, raw_cmd: &str) {
        let rest = raw_cmd.trim().strip_prefix("/queue").unwrap_or("").trim();
        let reply = if rest.is_empty() || rest == "list" {
            if self.prompt_queue.is_empty() {
                "Antrean prompt kosong.".to_string()
            } else {
                let lines: Vec<String> = self
                    .prompt_queue
                    .iter()
                    .enumerate()
                    .map(|(i, q)| format!("  #{}: {}", i + 1, q.display_text))
                    .collect();
                format!(
                    "⏳ Daftar Antrean ({}):\n{}\nGunakan `Ctrl+R` atau `/queue edit [nomor] [teks baru]` untuk mengedit, `/queue del <nomor>` untuk menghapus.",
                    self.prompt_queue.len(),
                    lines.join("\n")
                )
            }
        } else if rest == "clear" {
            let dropped = self.clear_prompt_queue();
            format!("🗑 {} prompt dalam antrean dibersihkan.", dropped)
        } else if rest == "edit" || rest.starts_with("edit ") {
            let arg = rest.strip_prefix("edit").unwrap_or("").trim();
            if arg.is_empty() {
                match self.pop_last_queued_for_edit() {
                    Some(item) => format!("✎ Prompt antrean terakhir dimuat ke input untuk diedit: {}", item.display_text),
                    None => "Antrean prompt kosong, tidak ada yang bisa diedit.".to_string(),
                }
            } else {
                let mut parts = arg.splitn(2, char::is_whitespace);
                let idx_tok = parts.next().unwrap_or("").trim_start_matches('#');
                let new_text = parts.next().unwrap_or("").trim();
                match idx_tok.parse::<usize>() {
                    Ok(n) if new_text.is_empty() => match self.pop_queued_at_for_edit(n) {
                        Some(item) => format!("✎ Antrean #{} dimuat ke input untuk diedit: {}", n, item.display_text),
                        None => format!("Nomor antrean #{} tidak ditemukan (total: {}).", n, self.prompt_queue.len()),
                    },
                    Ok(n) => match self.edit_queued_prompt(n, new_text) {
                        Ok(updated) => format!("✎ Antrean #{} diperbarui: {}", n, updated),
                        Err(e) => e,
                    },
                    Err(_) => {
                        // Treat `/queue edit <teks baru>` as editing the last queued prompt in place
                        let last_idx = self.prompt_queue.len();
                        match self.edit_queued_prompt(last_idx, arg) {
                            Ok(updated) => format!("✎ Antrean #{} diperbarui: {}", last_idx, updated),
                            Err(e) => e,
                        }
                    }
                }
            }
        } else if rest.starts_with("del ") || rest.starts_with("rm ") {
            let idx_tok = rest
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .trim_start_matches('#');
            match idx_tok.parse::<usize>() {
                Ok(n) => match self.remove_queued_prompt(n) {
                    Some(item) => format!("🗑 Antrean #{} dihapus: {}", n, item.display_text),
                    None => format!("Nomor antrean #{} tidak ditemukan (total: {}).", n, self.prompt_queue.len()),
                },
                Err(_) => "Format: `/queue del <nomor>` (contoh: `/queue del 1`).".to_string(),
            }
        } else {
            "Perintah antrean: `/queue`, `/queue edit [nomor] [teks baru]`, `/queue del <nomor>`, `/queue clear`, atau `Ctrl+R`.".to_string()
        };

        self.messages.push(ChatMessageItem {
            sender: "System".to_string(),
            text: reply,
            reasoning: None,
            tokens: None,
            mode_name: self.mode.name().to_string(),
            mode_color: self.mode.color(),
            model_info: format!("{} {}", self.active_model, self.active_provider),
        });
        self.scroll_to_bottom();
    }

    pub fn attach_media_paths(&mut self, paths: &[String]) -> Vec<String> {
        let mut errors = Vec::new();
        for p in paths {
            if let Err(e) = self.attach_media_path(Path::new(p)) {
                errors.push(format!("Gagal melampirkan '{}': {}", p, e));
            }
        }
        errors
    }

    pub fn attach_media_path(&mut self, path: &Path) -> Result<MediaAttachment> {
        let meta = MediaEngine::probe(path)?;
        let path_str = path.to_string_lossy().to_string();
        let att = MediaAttachment {
            path: path_str.clone(),
            mime_type: meta.mime_type.clone(),
            kind: meta.kind,
            metadata: Some(meta.clone()),
            caption: None,
        };
        if !self.pending_media.iter().any(|m| m.path == path_str) {
            self.pending_media.push(att.clone());
        }
        if let Ok(db) = Database::open_default() {
            let _ = db.ensure_session(&DbSession {
                id: self.session.id.clone(),
                name: self.session.name.clone(),
                created_at: self.session.created_at.to_rfc3339(),
                updated_at: self.session.updated_at.to_rfc3339(),
                provider: self.session.provider.clone(),
                model: self.session.model.clone(),
                total_tokens: 0,
            });
            let _ = db.insert_media_asset(&DbMediaAsset {
                id: Uuid::new_v4().to_string(),
                session_id: self.session.id.clone(),
                file_path: path_str,
                media_kind: meta.kind.as_str().to_string(),
                mime_type: meta.mime_type,
                file_size: meta.size_bytes as i64,
                duration_secs: meta.duration_secs,
                width: meta.width.map(|w| w as i64),
                height: meta.height.map(|h| h as i64),
                created_at: chrono::Utc::now().to_rfc3339(),
            });
            self.refresh_media();
        }
        Ok(att)
    }

    pub fn media_inspector_items(&self) -> Vec<(String, String, bool)> {
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for m in &self.pending_media {
            if seen.insert(m.path.clone()) {
                let label = m
                    .metadata
                    .as_ref()
                    .map(|md| md.summary_line())
                    .unwrap_or_else(|| format!("{} {}", m.kind.icon(), m.path));
                items.push((m.path.clone(), label, true));
            }
        }
        for a in &self.session_media {
            if seen.insert(a.file_path.clone()) {
                let name = Path::new(&a.file_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| a.file_path.clone());
                items.push((a.file_path.clone(), format!("[{}] {}", a.media_kind, name), false));
            }
        }
        items
    }

    pub fn open_media_modal(&mut self) {
        self.close_all_modals();
        self.refresh_media();
        self.show_media_modal = true;
        let items = self.media_inspector_items();
        if self.selected_media_index >= items.len() {
            self.selected_media_index = 0;
        }
        self.refresh_media_preview();
    }

    pub fn refresh_media_preview(&mut self) {
        let items = self.media_inspector_items();
        let Some((path_str, _, _)) = items.get(self.selected_media_index) else {
            self.media_preview_path = None;
            self.media_preview_meta = None;
            self.media_preview_lines.clear();
            return;
        };
        let path = Path::new(path_str);
        self.media_preview_path = Some(path_str.clone());
        self.media_preview_meta = MediaEngine::probe(path).ok();
        self.media_preview_lines = MediaEngine::render_halfblock_preview(path, 44, 14).unwrap_or_default();
    }

    pub fn toggle_selected_media_attachment(&mut self) {
        let items = self.media_inspector_items();
        let Some((path_str, _, is_pending)) = items.get(self.selected_media_index).cloned() else {
            return;
        };
        if is_pending {
            self.pending_media.retain(|m| m.path != path_str);
            self.set_clipboard_notice("Lampiran media dilepas dari prompt");
        } else if self.attach_media_path(Path::new(&path_str)).is_ok() {
            self.set_clipboard_notice("✔ Media dilampirkan ke prompt");
        }
    }

    pub fn remove_selected_media(&mut self) {
        let items = self.media_inspector_items();
        let Some((path_str, _, _)) = items.get(self.selected_media_index).cloned() else {
            return;
        };
        self.pending_media.retain(|m| m.path != path_str);
        if let Ok(db) = Database::open_default() {
            let matching_ids: Vec<String> = self
                .session_media
                .iter()
                .filter(|a| a.file_path == path_str)
                .map(|a| a.id.clone())
                .collect();
            for id in matching_ids {
                let _ = db.delete_media_asset(&id);
            }
            self.refresh_media();
        }
        let len = self.media_inspector_items().len();
        if self.selected_media_index >= len && len > 0 {
            self.selected_media_index = len - 1;
        }
        self.refresh_media_preview();
    }

    pub fn open_selected_media_in_os(&self) -> Result<()> {
        let Some(ref path_str) = self.media_preview_path else {
            anyhow::bail!("Tidak ada media terpilih");
        };
        #[cfg(target_os = "macos")]
        {
            Command::new("open").arg(path_str).spawn()?;
        }
        #[cfg(target_os = "windows")]
        {
            Command::new("cmd").args(["/C", "start", "", path_str]).spawn()?;
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Command::new("xdg-open").arg(path_str).spawn()?;
        }
        Ok(())
    }

    pub fn open_skills_modal(&mut self) {
        self.close_all_modals();
        self.skills_list = skills::load_all_skills();
        self.show_skills_modal = true;
        self.selected_skill_index = 0;
        self.skills_scroll_offset = 0;
    }

    pub fn toggle_selected_skill_mode(&mut self) -> Option<(String, SkillActivation)> {
        let sk = self.skills_list.get(self.selected_skill_index)?;
        let next_mode = self.agent.config.get_skill_mode(&sk.name).toggle();
        let _ = self.agent.config.set_skill_mode_and_save(&sk.name, next_mode);
        Some((sk.name.clone(), next_mode))
    }

    pub fn remove_selected_skill(&mut self) -> Result<String> {
        let sk = self
            .skills_list
            .get(self.selected_skill_index)
            .ok_or_else(|| anyhow::anyhow!("Tidak ada skill yang dipilih."))?
            .clone();
        let _ = skills::remove_installed_skill(&sk.name, &mut self.agent.config)?;
        self.skills_list = skills::load_all_skills();
        if self.selected_skill_index >= self.skills_list.len() && !self.skills_list.is_empty() {
            self.selected_skill_index = self.skills_list.len() - 1;
        }
        Ok(sk.name)
    }

    pub fn open_permissions_modal(&mut self) {
        self.close_all_modals();
        self.show_permissions_modal = true;
        let current = self.agent.effective_permission();
        self.selected_permission_index = PermissionMode::all()
            .iter()
            .position(|m| *m == current)
            .unwrap_or(1);
    }

    pub fn ui_lang(&self) -> UiLang {
        self.agent.config.effective_language()
    }

    pub fn open_language_modal(&mut self) {
        self.close_all_modals();
        self.show_language_modal = true;
        self.selected_language_index = self.ui_lang().index();
    }

    pub const SETTINGS_ROW_COUNT: usize = 9;

    pub fn open_settings_modal(&mut self) {
        self.close_all_modals();
        self.show_settings_modal = true;
    }

    /// Cycle the highlighted row in `/settings`. Returns `true` when it opens the Language modal.
    pub fn cycle_settings_row(&mut self, dir: i32) -> bool {
        let step = if dir < 0 { -1isize } else { 1isize };
        let sync_sys_prompt = |app: &mut Self| {
            if let Some(first) = app.session.messages.first_mut() {
                if first.role == "system" {
                    let sys = app
                        .agent
                        .config
                        .system_prompt
                        .clone()
                        .unwrap_or_else(|| Agent::system_prompt_for_config(&app.agent.config));
                    first.content = Some(sys);
                }
            }
        };

        match self.selected_settings_index {
            0 => {
                // Reasoning effort
                let opts = ["off", "low", "medium", "high", "xhigh"];
                let cur = self.agent.config.normalized_reasoning_effort().unwrap_or("off");
                let idx = opts.iter().position(|o| *o == cur).unwrap_or(3) as isize;
                let next = opts[(idx + step).rem_euclid(opts.len() as isize) as usize];
                let _ = self.agent.config.set_value("reasoning_effort", next);
                crate::provider::set_active_reasoning_effort(
                    self.agent.config.normalized_reasoning_effort(),
                );
            }
            1 => {
                // Temperature
                let opts: [Option<f32>; 11] = [
                    None,
                    Some(0.0),
                    Some(0.1),
                    Some(0.2),
                    Some(0.3),
                    Some(0.5),
                    Some(0.7),
                    Some(1.0),
                    Some(1.2),
                    Some(1.5),
                    Some(2.0),
                ];
                let cur = self.agent.config.temperature;
                let idx = match cur {
                    None => 0,
                    Some(v) => opts
                        .iter()
                        .enumerate()
                        .skip(1)
                        .min_by(|a, b| {
                            (a.1.unwrap() - v)
                                .abs()
                                .partial_cmp(&(b.1.unwrap() - v).abs())
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|(i, _)| i)
                        .unwrap_or(0),
                } as isize;
                let next = opts[(idx + step).rem_euclid(opts.len() as isize) as usize];
                let val_str = match next {
                    None => "default".to_string(),
                    Some(t) => format!("{:.1}", t),
                };
                let _ = self.agent.config.set_value("temperature", &val_str);
            }
            2 => {
                let next = !self.agent.config.orchestrator_enabled;
                let _ = self
                    .agent
                    .config
                    .set_value("orchestrator_enabled", if next { "true" } else { "false" });
                sync_sys_prompt(self);
            }
            3 => {
                let next = !self.agent.config.auto_failover;
                let _ = self
                    .agent
                    .config
                    .set_value("auto_failover", if next { "true" } else { "false" });
            }
            4 => {
                let next = !self.agent.config.notify_on_complete;
                let _ = self
                    .agent
                    .config
                    .set_value("notify_on_complete", if next { "true" } else { "false" });
            }
            5 => {
                let opts = [25usize, 50, 100, 150];
                let cur = self.agent.config.max_iterations;
                let idx = opts
                    .iter()
                    .position(|&v| v >= cur)
                    .unwrap_or(opts.len() - 1) as isize;
                let next = opts[(idx + step).rem_euclid(opts.len() as isize) as usize];
                let _ = self
                    .agent
                    .config
                    .set_value("max_iterations", &next.to_string());
            }
            6 => {
                let opts: [Option<usize>; 4] = [None, Some(32768), Some(65536), Some(131072)];
                let cur = self.agent.config.context_window;
                let idx = opts.iter().position(|&v| v == cur).unwrap_or(0) as isize;
                let next = opts[(idx + step).rem_euclid(opts.len() as isize) as usize];
                let val_str = match next {
                    None => "auto".to_string(),
                    Some(n) => n.to_string(),
                };
                let _ = self.agent.config.set_value("context_window", &val_str);
            }
            7 => {
                let opts = crate::config::PermissionMode::all();
                let cur = self.agent.config.permission_mode;
                let idx = opts.iter().position(|&m| m == cur).unwrap_or(1) as isize;
                let next = opts[(idx + step).rem_euclid(opts.len() as isize) as usize];
                let _ = self.agent.config.set_value("permission_mode", next.as_str());
            }
            8 => {
                self.open_language_modal();
                return true;
            }
            _ => {}
        }
        false
    }

    pub fn apply_language_selection(&mut self, lang: UiLang, persist: bool) {
        if persist {
            let _ = self.agent.config.set_value("language", lang.code());
        } else {
            let _ = self.agent.config.set_value_in_memory("language", lang.code());
        }
        self.selected_language_index = lang.index();
        let active_prov = self.active_provider.clone();
        let active_mdl = self.active_model.clone();
        self.agent.update_provider(&active_prov, Some(&active_mdl));
        if let Some(first) = self.session.messages.first_mut() {
            if first.role == "system" {
                let sys = self
                    .agent
                    .config
                    .system_prompt
                    .clone()
                    .unwrap_or_else(|| Agent::system_prompt_for_config(&self.agent.config));
                first.content = Some(sys);
            }
        }
        if persist {
            let _ = SessionStore::save(&self.session);
        }
        self.messages.push(ChatMessageItem {
            sender: "System".to_string(),
            text: i18n::fmt_language_saved(lang),
            reasoning: None,
            tokens: None,
            mode_name: self.mode.name().to_string(),
            mode_color: self.mode.color(),
            model_info: format!("{} {}", self.active_model, self.active_provider),
        });
        self.scroll_to_bottom();
    }

    pub fn open_usage_modal(&mut self) {
        self.close_all_modals();
        self.show_usage_modal = true;
        self.usage_scroll_offset = 0;
    }

    fn file_completion_context(&self) -> Option<(usize, String, bool)> {
        let up_to_cursor: String = self.input.chars().take(self.cursor_position).collect();

        for prefix in ["/attach ", "/media attach ", "/context add "] {
            if let Some(rest) = up_to_cursor.strip_prefix(prefix) {
                if rest.contains(char::is_whitespace) && !rest.starts_with('"') {
                    continue;
                }
                let clean_q = rest.trim_start_matches('"').to_lowercase();
                return Some((prefix.len(), clean_q, false));
            }
        }

        let at_pos = up_to_cursor.rfind('@')?;
        if at_pos > 0 {
            let prev = up_to_cursor[..at_pos].chars().next_back().unwrap_or(' ');
            if prev.is_alphanumeric() || prev == '_' {
                return None;
            }
        }
        let query = &up_to_cursor[at_pos + 1..];
        if query.contains(char::is_whitespace) && !query.starts_with('"') {
            return None;
        }
        let clean_q = query.trim_start_matches('"').to_lowercase();
        Some((at_pos, clean_q, true))
    }

    /// Detect an active `@query`, `/attach query`, `/media attach query`, or `/context add query` completion target.
    /// Uses a short-lived in-memory workspace file index keyed by cwd + root mtime so typing `@` never blocks the UI thread.
    pub fn get_matching_at_files(&self) -> (usize, Vec<String>) {
        let Some((trigger_idx, clean_q, _)) = self.file_completion_context() else {
            return (0, Vec::new());
        };
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let dir_mtime = fs::metadata(&cwd).and_then(|m| m.modified()).ok();

        let filter_from = |all_files: &[String]| -> Vec<String> {
            let q = clean_q.to_lowercase();
            all_files
                .iter()
                .filter(|f| {
                    if q.is_empty() {
                        true
                    } else {
                        f.to_lowercase().contains(&q)
                    }
                })
                .take(8)
                .cloned()
                .collect()
        };

        if let Ok(mut guard) = self.at_files_cache.lock() {
            let cache_valid = guard.as_ref().map_or(false, |(ts, cached_cwd, cached_mtime, _)| {
                ts.elapsed() < std::time::Duration::from_secs(3)
                    && *cached_cwd == cwd
                    && *cached_mtime == dir_mtime
            });
            if !cache_valid {
                let mut all_files = Vec::new();
                crate::tools::find_files::collect_workspace_files(Path::new("."), "", 1_500, &mut all_files);
                *guard = Some((Instant::now(), cwd, dir_mtime, all_files));
            }
            if let Some((_, _, _, ref indexed)) = *guard {
                return (trigger_idx, filter_from(indexed));
            }
        }

        let mut files = Vec::new();
        crate::tools::find_files::collect_workspace_files(Path::new("."), &clean_q, 8, &mut files);
        (trigger_idx, files)
    }

    pub fn complete_at_file(&mut self, chosen_path: &str) -> bool {
        let Some((trigger_idx, _, is_at_mention)) = self.file_completion_context() else {
            return false;
        };
        let mut files = Vec::new();
        let (_, matches) = self.get_matching_at_files();
        files.extend(matches);
        if files.is_empty() {
            return false;
        }
        let before = self.input[..trigger_idx].to_string();
        let cursor_byte: usize = self
            .input
            .char_indices()
            .nth(self.cursor_position)
            .map(|(idx, _)| idx)
            .unwrap_or(self.input.len());
        let after_cursor = self.input[cursor_byte..].to_string();

        let formatted_ref = if is_at_mention {
            if chosen_path.contains(char::is_whitespace) {
                format!("@\"{}\" ", chosen_path)
            } else {
                format!("@{} ", chosen_path)
            }
        } else if chosen_path.contains(char::is_whitespace) {
            format!("\"{}\" ", chosen_path)
        } else {
            format!("{} ", chosen_path)
        };
        let new_cursor_chars = before.chars().count() + formatted_ref.chars().count();
        self.input = format!("{}{}{}", before, formatted_ref, after_cursor);
        self.cursor_position = new_cursor_chars;
        self.at_selected_index = 0;
        true
    }

    pub fn reset_active_generation_state(&mut self) {
        self.is_loading = false;
        self.loading_started_at = None;
        self.progress_status = None;
        self.progress_history.clear();
        self.streaming_text.clear();
        self.streaming_reasoning.clear();
        self.stream_render_cache = None;
        self.loading_header_plain_lines.clear();
        self.interrupt_armed = false;
        self.armed_time = None;
        self.pending_confirm = None;
    }

    pub fn clear_conversation_history(&mut self) {
        self.messages.clear();
        self.msg_render_cache.clear();
        self.stream_render_cache = None;
        self.loading_header_plain_lines.clear();
        self.rendered_visual_lines.clear();
        self.session.messages.retain(|m| m.role == "system");
        let _ = SessionStore::save(&self.session);
        self.agent.clear_checkpoints();
        self.last_submitted_prompt = None;
        self.clear_selection();
        self.scroll_to_bottom();
    }

    pub fn input_char_len(&self) -> usize {
        self.input.chars().count()
    }

    pub fn cursor_byte_idx(&self) -> usize {
        char_to_byte_idx(&self.input, self.cursor_position)
    }

    pub fn insert_text_at_cursor(&mut self, text: &str) {
        let byte_idx = self.cursor_byte_idx();
        self.input.insert_str(byte_idx, text);
        self.cursor_position += text.chars().count();
        self.history_index = None;
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
    }

    pub fn delete_char_before_cursor(&mut self) {
        if self.cursor_position == 0 {
            return;
        }
        let end_b = self.cursor_byte_idx();
        let start_b = char_to_byte_idx(&self.input, self.cursor_position - 1);
        self.input.replace_range(start_b..end_b, "");
        self.cursor_position -= 1;
        self.history_index = None;
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
    }

    pub fn delete_char_at_cursor(&mut self) {
        let char_len = self.input_char_len();
        if self.cursor_position >= char_len {
            return;
        }
        let start_b = self.cursor_byte_idx();
        let end_b = char_to_byte_idx(&self.input, self.cursor_position + 1);
        self.input.replace_range(start_b..end_b, "");
        self.history_index = None;
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
    }

    pub fn delete_word_before_cursor(&mut self) {
        let target_char = prev_word_boundary(&self.input, self.cursor_position);
        if target_char == self.cursor_position {
            return;
        }
        let start_b = char_to_byte_idx(&self.input, target_char);
        let end_b = self.cursor_byte_idx();
        self.input.replace_range(start_b..end_b, "");
        self.cursor_position = target_char;
        self.history_index = None;
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
    }

    pub fn move_cursor_word_left(&mut self) {
        self.cursor_position = prev_word_boundary(&self.input, self.cursor_position);
    }

    pub fn move_cursor_word_right(&mut self) {
        self.cursor_position = next_word_boundary(&self.input, self.cursor_position);
    }

    pub fn record_prompt_history(&mut self, prompt: &str) {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.prompt_history.last().map(|s| s.as_str()) != Some(trimmed) {
            self.prompt_history.push(trimmed.to_string());
            if self.prompt_history.len() > 100 {
                self.prompt_history.remove(0);
            }
        }
        self.history_index = None;
        self.history_draft.clear();
    }

    pub fn history_prev(&mut self) -> bool {
        if self.prompt_history.is_empty() {
            return false;
        }
        let next_idx = match self.history_index {
            None => {
                self.history_draft = self.input.clone();
                self.prompt_history.len() - 1
            }
            Some(0) => 0,
            Some(idx) => idx - 1,
        };
        self.history_index = Some(next_idx);
        self.input = self.prompt_history[next_idx].clone();
        self.cursor_position = self.input_char_len();
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
        true
    }

    pub fn history_next(&mut self) -> bool {
        let Some(curr) = self.history_index else {
            return false;
        };
        if curr + 1 < self.prompt_history.len() {
            let next_idx = curr + 1;
            self.history_index = Some(next_idx);
            self.input = self.prompt_history[next_idx].clone();
        } else {
            self.history_index = None;
            self.input = std::mem::take(&mut self.history_draft);
        }
        self.cursor_position = self.input_char_len();
        self.slash_selected_index = 0;
        self.at_selected_index = 0;
        true
    }

    /// Pop the latest user turn (and any trailing assistant/tool/error replies) for `/edit` or `/regenerate`.
    fn pop_last_turn_prompt(&mut self) -> Option<String> {
        let last_user_ui_idx = self.messages.iter().rposition(|m| m.sender == "User")?;
        let prompt_from_ui = self.messages[last_user_ui_idx].text.clone();
        self.messages.truncate(last_user_ui_idx);

        if let Some(last_user_sess_idx) = self.session.messages.iter().rposition(|m| {
            m.role == "user"
                && !m
                    .content
                    .as_deref()
                    .unwrap_or("")
                    .starts_with("=== GROUNDED CONTEXT")
        }) {
            let raw_prompt = self.session.messages[last_user_sess_idx]
                .content
                .clone()
                .unwrap_or(prompt_from_ui);
            self.session.messages.truncate(last_user_sess_idx);
            let _ = SessionStore::save(&self.session);
            return Some(raw_prompt);
        }

        Some(prompt_from_ui)
    }

    pub fn prepare_edit_last_user_prompt(&mut self) -> Option<String> {
        let prompt = self.pop_last_turn_prompt()?;
        self.input = prompt.clone();
        self.cursor_position = self.input_char_len();
        self.history_index = None;
        self.api_error = None;
        Some(prompt)
    }

    pub fn sync_session_progress_from_disk(&mut self) -> usize {
        let Ok(disk_sess) = SessionStore::load(&self.session.id) else {
            return 0;
        };
        if disk_sess.messages.len() <= self.session.messages.len() {
            return 0;
        }
        let added_tools = disk_sess.messages[self.session.messages.len()..]
            .iter()
            .filter(|m| m.role == "tool")
            .count();
        self.session = disk_sess;
        added_tools
    }

    pub fn has_partial_progress_after_last_user(&self) -> bool {
        let Some(last_user_idx) = self.session.messages.iter().rposition(|m| m.role == "user") else {
            return false;
        };
        self.session.messages[last_user_idx + 1..]
            .iter()
            .any(|m| m.role == "tool")
    }

    pub fn prepare_retry_or_regenerate(&mut self) -> Option<(String, Vec<MediaAttachment>)> {
        let last_was_error = self.messages.last().map(|m| m.sender == "Error").unwrap_or(false);
        if last_was_error {
            if self.has_partial_progress_after_last_user() {
                while self.messages.last().map(|m| m.sender == "Error").unwrap_or(false) {
                    self.messages.pop();
                }
                self.api_error = None;
                return Some((
                    "Lanjutkan langsung dari hasil langkah tool terakhir di atas tanpa mengulang perintah atau perubahan file yang sudah selesai."
                        .to_string(),
                    Vec::new(),
                ));
            }
            if let Some((prompt, media)) = self.last_submitted_prompt.clone() {
                while self.messages.last().map(|m| m.sender == "Error").unwrap_or(false) {
                    self.messages.pop();
                }
                if self.messages.last().map(|m| m.sender == "User").unwrap_or(false) {
                    self.messages.pop();
                }
                if let Some(last_user_sess_idx) = self.session.messages.iter().rposition(|m| m.role == "user") {
                    if last_user_sess_idx + 1 == self.session.messages.len() {
                        self.session.messages.truncate(last_user_sess_idx);
                        let _ = SessionStore::save(&self.session);
                    }
                }
                self.api_error = None;
                return Some((prompt, media));
            }
        }
        let prompt = self.pop_last_turn_prompt()?;
        self.api_error = None;
        let media = self
            .last_submitted_prompt
            .as_ref()
            .filter(|(p, _)| p == &prompt)
            .map(|(_, m)| m.clone())
            .unwrap_or_default();
        Some((prompt, media))
    }

    /// Handle pasted or dragged text from Finder/Explorer/Clipboard.
    pub fn handle_pasted_input(&mut self, raw: &str) {
        let dropped = parse_dropped_file_paths(raw);
        if !dropped.is_empty() {
            let trimmed_cmd = self.input.trim_start();
            let in_path_command = trimmed_cmd.starts_with("/attach ")
                || trimmed_cmd.starts_with("/media attach ")
                || trimmed_cmd.starts_with("/context add ");

            let mut attached_names = Vec::new();
            for path in dropped {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string());
                let raw_path = path.to_string_lossy().to_string();
                if !in_path_command && crate::media::MediaEngine::detect_kind(&path).is_some() {
                    if self.attach_media_path(&path).is_ok() {
                        attached_names.push(name);
                    }
                } else {
                    let insertion = if in_path_command {
                        if raw_path.contains(char::is_whitespace) {
                            format!("\"{}\" ", raw_path)
                        } else {
                            format!("{} ", raw_path)
                        }
                    } else if raw_path.contains(char::is_whitespace) {
                        format!("@\"{}\" ", raw_path)
                    } else {
                        format!("@{} ", raw_path)
                    };
                    self.insert_text_at_cursor(&insertion);
                    attached_names.push(name);
                }
            }
            if !attached_names.is_empty() {
                self.set_clipboard_notice(format!("✔ Berkas disisipkan: {}", attached_names.join(", ")));
            }
            return;
        }

        let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        let clean = normalized.trim_end_matches('\n');
        if !clean.is_empty() {
            self.insert_text_at_cursor(clean);
        }
    }
}

fn decode_file_uri(token: &str) -> String {
    let without_scheme = token
        .strip_prefix("file://localhost")
        .or_else(|| token.strip_prefix("file://"))
        .unwrap_or(token);
    let bytes = without_scheme.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn resolve_candidate_path(token: &str) -> std::path::PathBuf {
    let decoded = if token.starts_with("file://") {
        decode_file_uri(token)
    } else {
        token.to_string()
    };
    let trimmed = decoded.trim();
    if trimmed.starts_with("~/") || trimmed == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return std::path::PathBuf::from(trimmed.replacen('~', &home, 1));
        }
    }
    std::path::PathBuf::from(trimmed)
}

/// Extract existing local file or folder paths from Finder/Explorer drag & drop text.
pub fn parse_dropped_file_paths(raw: &str) -> Vec<std::path::PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = trimmed.chars().peekable();

    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                current.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' if current.is_empty() => {
                quote = Some(c);
            }
            '\\' => {
                if let Some(&next_c) = chars.peek() {
                    if matches!(next_c, ' ' | '\\' | '\'' | '"' | '(' | ')' | '&') {
                        current.push(next_c);
                        chars.next();
                        continue;
                    }
                }
                current.push('\\');
            }
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    if tokens.is_empty() {
        return Vec::new();
    }

    let mut resolved = Vec::with_capacity(tokens.len());
    for tok in &tokens {
        let p = resolve_candidate_path(tok);
        if p.as_os_str().is_empty() || !p.exists() {
            return Vec::new();
        }
        resolved.push(p);
    }
    resolved
}

pub fn char_to_byte_idx(s: &str, char_pos: usize) -> usize {
    s.char_indices()
        .nth(char_pos)
        .map(|(idx, _)| idx)
        .unwrap_or(s.len())
}

pub fn prev_word_boundary(s: &str, cursor_chars: usize) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let mut i = cursor_chars.min(chars.len());
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    while i > 0 && !chars[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

pub fn next_word_boundary(s: &str, cursor_chars: usize) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    let mut i = cursor_chars.min(len);
    while i < len && !chars[i].is_whitespace() {
        i += 1;
    }
    while i < len && chars[i].is_whitespace() {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::{char_to_byte_idx, next_word_boundary, parse_dropped_file_paths, prev_word_boundary};

    #[test]
    fn utf8_char_boundaries_handle_emoji_and_multibyte_text() {
        let sample = "Halo 🚀 dunia 日本語";
        let char_len = sample.chars().count();
        assert_eq!(char_to_byte_idx(sample, char_len), sample.len());
        assert_eq!(prev_word_boundary(sample, char_len), 13);
        assert_eq!(prev_word_boundary(sample, 13), 7);
        assert_eq!(next_word_boundary(sample, 0), 5);
        assert_eq!(next_word_boundary(sample, 5), 7);
    }

    #[test]
    fn parse_dropped_file_paths_handles_spaces_quotes_and_file_urls() {
        let temp_root = std::env::temp_dir().join(format!("lontar_drop_{}", uuid::Uuid::new_v4()));
        let spaced_dir = temp_root.join("my folder");
        std::fs::create_dir_all(&spaced_dir).unwrap();
        let file_a = spaced_dir.join("test note.txt");
        let file_b = spaced_dir.join("second.md");
        std::fs::write(&file_a, "halo").unwrap();
        std::fs::write(&file_b, "dunia").unwrap();

        let escaped_a = file_a.to_string_lossy().replace(' ', "\\ ");
        let quoted_b = format!("'{}'", file_b.to_string_lossy());
        let combined = format!("{} {}", escaped_a, quoted_b);
        let parsed = parse_dropped_file_paths(&combined);
        assert_eq!(parsed, vec![file_a.clone(), file_b.clone()]);

        let file_url = format!("file://{}", file_a.to_string_lossy().replace(' ', "%20"));
        assert_eq!(parse_dropped_file_paths(&file_url), vec![file_a.clone()]);

        assert!(parse_dropped_file_paths("tolong bantu cek bug ini").is_empty());

        let _ = std::fs::remove_dir_all(&temp_root);
    }
}

