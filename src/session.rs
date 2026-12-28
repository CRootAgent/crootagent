use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

use crate::config::Config;
use crate::media::{MediaKind, MediaMetadata};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAttachment {
    pub path: String,
    pub mime_type: String,
    pub kind: MediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<MediaMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_attribution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MediaAttachment>,
    pub timestamp: DateTime<Utc>,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self::user_with_attachments(content, Vec::new())
    }

    pub fn user_with_attachments(content: impl Into<String>, attachments: Vec<MediaAttachment>) -> Self {
        Self {
            role: "user".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            model_attribution: None,
            mode: None,
            attachments,
            timestamp: Utc::now(),
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            model_attribution: None,
            mode: None,
            attachments: Vec::new(),
            timestamp: Utc::now(),
        }
    }

    pub fn assistant(content: Option<String>, tool_calls: Option<Vec<ToolCall>>, model: Option<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content,
            tool_calls,
            tool_call_id: None,
            model_attribution: model,
            mode: None,
            attachments: Vec::new(),
            timestamp: Utc::now(),
        }
    }

    pub fn tool_response(tool_call_id: String, content: String) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(content),
            tool_calls: None,
            tool_call_id: Some(tool_call_id),
            model_attribution: None,
            mode: None,
            attachments: Vec::new(),
            timestamp: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub pinned: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionHeader {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub pinned: bool,
    pub message_count: usize,
    pub updated_at: DateTime<Utc>,
}

pub struct SessionStore;

impl SessionStore {
    pub fn sessions_dir() -> PathBuf {
        Config::config_dir().join("sessions")
    }

    pub fn init() -> Result<()> {
        let dir = Self::sessions_dir();
        fs::create_dir_all(&dir)
            .with_context(|| format!("Gagal membuat direktori session {:?}", dir))?;
        Ok(())
    }

    /// Build a new in-memory draft session without writing to disk.
    /// Persisted lazily on the first user prompt or explicit save.
    pub fn new_draft(name: Option<String>, provider: String, model: String) -> Session {
        let id = Uuid::new_v4().to_string();
        let display_name = name.map(|n| n.trim().to_string()).unwrap_or_default();
        Session {
            id,
            name: display_name,
            provider,
            model,
            pinned: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            messages: Vec::new(),
        }
    }

    pub fn exists(id: &str) -> bool {
        Self::sessions_dir().join(format!("{}.json", id)).exists()
    }

    pub fn create(name: Option<String>, provider: String, model: String) -> Result<Session> {
        Self::init()?;
        let session = Self::new_draft(name, provider, model);
        Self::save(&session)?;
        Ok(session)
    }

    pub fn is_unnamed_or_code(name: &str) -> bool {
        let t = name.trim();
        if t.is_empty() {
            return true;
        }
        if let Some(hex) = t.strip_prefix("Session-") {
            return hex.len() == 8 && hex.chars().all(|c| c.is_ascii_hexdigit());
        }
        false
    }

    pub fn display_name(name: &str) -> &str {
        if Self::is_unnamed_or_code(name) {
            "(Sesi Baru - menanti prompt)"
        } else {
            name.trim()
        }
    }

    /// Derive a concise, human-readable session title from the user's first prompt.
    pub fn summarize_title_from_prompt(raw_prompt: &str) -> String {
        let mut s = raw_prompt.trim().to_string();

        // Strip UI helper prefixes such as `[Konteks: file.pdf]` or `/skill <name>`
        if s.starts_with("[Konteks:") {
            if let Some(end_bracket) = s.find(']') {
                s = s[end_bracket + 1..].trim().to_string();
            }
        }
        if let Some(rest) = s.strip_prefix("/skill ") {
            let mut parts = rest.trim().splitn(2, char::is_whitespace);
            let _skill_name = parts.next();
            if let Some(after) = parts.next() {
                s = after.trim().to_string();
            }
        } else {
            for prefix in ["/prd ", "/study-guide ", "/tasklist "] {
                if let Some(rest) = s.strip_prefix(prefix) {
                    s = rest.trim().to_string();
                    break;
                }
            }
        }

        // Convert `@path/to/file.ext` or `@"path/file.ext"` into clean basename
        let mut tokens: Vec<String> = Vec::new();
        for tok in s.split_whitespace() {
            let clean_tok = tok.trim_matches(|c| c == '"' || c == '\'' || c == '`' || c == '*' || c == '#');
            if let Some(at_path) = clean_tok.strip_prefix('@') {
                let base = std::path::Path::new(at_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(at_path)
                    .trim();
                if !base.is_empty() {
                    tokens.push(base.to_string());
                }
            } else if !clean_tok.is_empty() {
                tokens.push(clean_tok.to_string());
            }
        }

        let joined = tokens.join(" ");
        let trimmed = joined.trim();
        if trimmed.is_empty() {
            return "Percakapan Baru".to_string();
        }

        let max_words = 7;
        let max_chars = 46;
        let mut chosen_words: Vec<&str> = Vec::new();
        let mut current_len = 0usize;
        let all_words: Vec<&str> = trimmed.split_whitespace().collect();
        let mut was_truncated = false;

        for (idx, w) in all_words.iter().enumerate() {
            if idx >= max_words {
                was_truncated = true;
                break;
            }
            let w_chars = w.chars().count();
            let extra = if chosen_words.is_empty() { w_chars } else { w_chars + 1 };
            if current_len + extra > max_chars {
                if chosen_words.is_empty() {
                    let cut: String = w.chars().take(max_chars.saturating_sub(1)).collect();
                    return format!("{}…", cut);
                }
                was_truncated = true;
                break;
            }
            chosen_words.push(w);
            current_len += extra;
        }

        let mut summary = chosen_words.join(" ");
        summary = summary.trim_end_matches(|c: char| matches!(c, ',' | '.' | ';' | ':')).to_string();
        if was_truncated && !summary.is_empty() {
            summary.push('…');
        }

        let mut chars = summary.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => "Percakapan Baru".to_string(),
        }
    }

    pub fn save(session: &Session) -> Result<()> {
        Self::init()?;
        let mut snapshot = session.clone();
        snapshot.updated_at = Utc::now();
        let path = Self::sessions_dir().join(format!("{}.json", snapshot.id));
        let json = serde_json::to_vec(&snapshot)
            .with_context(|| "Gagal serialisasi session")?;
        let tmp_path = Self::sessions_dir().join(format!(".{}.tmp", snapshot.id));
        fs::write(&tmp_path, json)
            .with_context(|| format!("Gagal menulis file sementara session ke {:?}", tmp_path))?;
        if let Err(e) = fs::rename(&tmp_path, &path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e).with_context(|| format!("Gagal menyimpan atomik session ke {:?}", path));
        }
        Ok(())
    }

    pub fn load(id_or_prefix: &str) -> Result<Session> {
        Self::init()?;
        let dir = Self::sessions_dir();
        let direct_path = dir.join(format!("{}.json", id_or_prefix));
        if direct_path.exists() {
            let content = fs::read_to_string(&direct_path)?;
            return Ok(serde_json::from_str(&content)?);
        }

        // Search prefix or name match
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                let content = fs::read_to_string(&path)?;
                if let Ok(sess) = serde_json::from_str::<Session>(&content) {
                    if sess.id.starts_with(id_or_prefix) || sess.name == id_or_prefix {
                        return Ok(sess);
                    }
                }
            }
        }

        anyhow::bail!("Session dengan ID/nama '{}' tidak ditemukan.", id_or_prefix)
    }

    pub fn list() -> Result<Vec<SessionHeader>> {
        #[derive(Deserialize)]
        struct SessionHeaderFast {
            id: String,
            name: String,
            provider: String,
            model: String,
            #[serde(default)]
            pinned: bool,
            updated_at: DateTime<Utc>,
            #[serde(default)]
            messages: Vec<serde::de::IgnoredAny>,
        }

        Self::init()?;
        let dir = Self::sessions_dir();
        let mut headers = Vec::new();

        if dir.exists() {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("json") {
                    if let Ok(bytes) = fs::read(&path) {
                        if let Ok(session) = serde_json::from_slice::<SessionHeaderFast>(&bytes) {
                            // Prune legacy empty unnamed sessions so session history stays clean
                            if session.messages.is_empty()
                                && !session.pinned
                                && Self::is_unnamed_or_code(&session.name)
                            {
                                let _ = fs::remove_file(&path);
                                continue;
                            }
                            headers.push(SessionHeader {
                                id: session.id,
                                name: session.name,
                                provider: session.provider,
                                model: session.model,
                                pinned: session.pinned,
                                message_count: session.messages.len(),
                                updated_at: session.updated_at,
                            });
                        }
                    }
                }
            }
        }

        headers.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        Ok(headers)
    }

    pub fn toggle_pin(id_or_prefix: &str) -> Result<Session> {
        let mut session = Self::load(id_or_prefix)?;
        session.pinned = !session.pinned;
        session.updated_at = Utc::now();
        Self::save(&session)?;
        Ok(session)
    }

    pub fn rename(id_or_prefix: &str, new_name: &str) -> Result<Session> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Nama sesi baru tidak boleh kosong.");
        }
        let mut session = Self::load(id_or_prefix)?;
        session.name = trimmed.to_string();
        session.updated_at = Utc::now();
        Self::save(&session)?;
        Ok(session)
    }

    pub fn delete(id: &str) -> Result<()> {
        let session = Self::load(id)?;
        let path = Self::sessions_dir().join(format!("{}.json", session.id));
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn export_markdown(session: &Session, output_path: Option<String>) -> Result<PathBuf> {
        let path = output_path
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(format!("lontar-session-{}.md", &session.id[..8])));

        let mut md = String::new();
        md.push_str(&format!("# Session: {}\n\n", session.name));
        md.push_str(&format!("- **ID:** `{}`\n", session.id));
        md.push_str(&format!("- **Provider:** {}\n", session.provider));
        md.push_str(&format!("- **Model:** {}\n", session.model));
        md.push_str(&format!("- **Created:** {}\n", session.created_at.to_rfc3339()));
        md.push_str(&format!("- **Updated:** {}\n\n---\n\n", session.updated_at.to_rfc3339()));

        for msg in &session.messages {
            let role_badge = match msg.role.as_str() {
                "user" => "👤 User",
                "assistant" => "🤖 Assistant",
                "system" => "⚙️ System",
                "tool" => "🔧 Tool Result",
                _ => &msg.role,
            };
            md.push_str(&format!("### {}\n", role_badge));
            if let Some(attr) = &msg.model_attribution {
                md.push_str(&format!("*Model: {}*\n\n", attr));
            }
            if let Some(content) = &msg.content {
                md.push_str(&format!("{}\n\n", content));
            }
            if let Some(calls) = &msg.tool_calls {
                for call in calls {
                    md.push_str(&format!("*Tool Call:* `{}` (`{}`)\n```json\n{}\n```\n\n", call.name, call.id, call.arguments));
                }
            }
        }

        fs::write(&path, md)?;
        Ok(path)
    }
}
