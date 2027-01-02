use anyhow::Result;
use crate::session::{ChatMessage, Session, SessionStore};
use super::{Agent, CompactOutcome};

impl Agent {
    pub fn is_truncated_finish_reason(reason: Option<&str>) -> bool {
        let Some(r) = reason else {
            return false;
        };
        matches!(
            r.trim().to_ascii_lowercase().as_str(),
            "length" | "max_tokens" | "max_output_tokens"
        )
    }

    /// Exclude pure RPM/concurrency HTTP 429 rate limits so they route to retry/failover,
    /// while still catching single-request context/input-token/TPM size overflows.
    pub fn is_context_overflow_error(err_text: &str) -> bool {
        let low = err_text.to_ascii_lowercase();
        let explicit_size_overflow = low.contains("context_length_exceeded")
            || low.contains("maximum context length")
            || low.contains("context window")
            || low.contains("exceeds the context")
            || low.contains("prompt is too long")
            || low.contains("request too large")
            || low.contains("payload too large")
            || low.contains("reduce the length")
            || low.contains("input token count")
            || low.contains("exceeds the maximum number of tokens")
            || low.contains("max_input_tokens")
            || low.contains("http 413")
            || low.contains("status 413")
            || (low.contains("413") && low.contains("too large"));
        if explicit_size_overflow {
            return true;
        }
        if low.contains("rate limit")
            || low.contains("rate_limit")
            || low.contains("too many requests")
            || low.contains("per minute")
            || low.contains("tpm")
            || low.contains("rpm")
            || low.contains("quota")
            || low.contains("http 429")
            || low.contains("status 429")
        {
            return false;
        }
        low.contains("too many tokens")
            || (low.contains("context") && low.contains("token") && (low.contains("limit") || low.contains("exceed")))
            || (low.contains("prompt") && low.contains("token") && (low.contains("limit") || low.contains("exceed")))
            || (low.contains("input") && low.contains("token") && low.contains("exceed"))
    }

    /// Parse a numeric context-window limit (e.g. 32768) from provider error text if present.
    pub fn parse_context_limit_from_error(err_text: &str) -> Option<usize> {
        let low = err_text.to_ascii_lowercase();
        let mut best: Option<usize> = None;
        for raw_tok in low.split(|c: char| !c.is_ascii_digit() && c != ',') {
            let digits: String = raw_tok.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() < 4 || digits.len() > 7 {
                continue;
            }
            if let Ok(n) = digits.parse::<usize>() {
                if (4_096..=2_000_000).contains(&n) {
                    // Prefer standard power-of-two / round context sizes (8192, 16384, 32768, 32000, 65536, 128000, etc.)
                    let is_round = matches!(
                        n,
                        4096 | 8192 | 16384 | 24576 | 32000 | 32768 | 49152 | 64000 | 65536 | 128000 | 131072 | 200000 | 262144 | 1000000
                    );
                    if is_round {
                        return Some(n);
                    }
                    if best.is_none() {
                        best = Some(n);
                    }
                }
            }
        }
        best
    }

    /// Condense large historical `tool` outputs (older than `keep_recent` messages) while
    /// preserving the first header lines (file path / match count / truncation notice) and tail
    /// so deep-research findings remain traceable.
    fn is_protected_rule_tool_output(content: &str) -> bool {
        let first_line = content.lines().next().unwrap_or("").to_ascii_lowercase();
        if !first_line.starts_with("--- menampilkan baris") {
            return false;
        }
        [
            "lontar.md",
            "agents.md",
            "claude.md",
            "rules",
            "aturan",
            "guideline",
            "pedoman",
            "standar",
            "instruction",
            "cursorrules",
            "spec.md",
            "prd.md",
        ]
        .iter()
        .any(|kw| first_line.contains(kw))
    }

    pub fn prune_old_tool_outputs(messages: &mut [ChatMessage], keep_recent: usize) -> usize {
        if messages.len() <= keep_recent {
            return 0;
        }
        let cutoff = messages.len().saturating_sub(keep_recent);
        let mut pruned = 0usize;
        for msg in &mut messages[..cutoff] {
            if msg.role == "tool" {
                if let Some(content) = &msg.content {
                    let threshold = if Self::is_protected_rule_tool_output(content) {
                        16_000
                    } else {
                        1_600
                    };
                    if content.len() > threshold {
                        let header: String = content
                            .lines()
                            .take(6)
                            .collect::<Vec<_>>()
                            .join("\n")
                            .chars()
                            .take(360)
                            .collect();
                        let tail: String = content
                            .lines()
                            .rev()
                            .take(2)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join("\n")
                            .chars()
                            .take(140)
                            .collect();
                        let total_chars = content.len();
                        let total_lines = content.lines().count();
                        msg.content = Some(format!(
                            "[Output tool diringkas: {} karakter, {} baris | header:\n{}\n| akhir: {}]",
                            total_chars,
                            total_lines,
                            header.trim(),
                            tail.trim()
                        ));
                        pruned += 1;
                    }
                }
            }
        }
        pruned
    }

    /// Emergency trim when a strict small-context API (e.g. 32k) rejects the prompt even after compaction.
    /// Inserts the digest as a `user` message so providers like Gemini never overwrite system instructions.
    pub(super) fn emergency_trim_for_context_limit(session: &mut Session, target_tokens: usize) {
        let has_system = session
            .messages
            .first()
            .map(|m| m.role == "system")
            .unwrap_or(false);
        let body_start = if has_system { 1 } else { 0 };
        let mut dropped: Vec<ChatMessage> = Vec::new();
        while session.messages.len() > body_start + 2
            && Self::estimate_session_tokens(&session.messages) > target_tokens
        {
            let removed = session.messages.remove(body_start);
            dropped.push(removed);
            // Also drop any orphaned tool responses immediately following a removed assistant tool call
            while session.messages.len() > body_start + 1
                && session
                    .messages
                    .get(body_start)
                    .map(|m| m.role == "tool")
                    .unwrap_or(false)
            {
                dropped.push(session.messages.remove(body_start));
            }
        }
        if !dropped.is_empty() {
            let digest = Self::deterministic_compact_summary(&dropped);
            session.messages.insert(body_start, ChatMessage::user(digest));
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
                            let clip: String = clean.chars().take(260).collect();
                            bullets.push(format!("- [User] {}", clip));
                        }
                    }
                }
                "assistant" => {
                    if let Some(calls) = &msg.tool_calls {
                        let desc: Vec<String> = calls
                            .iter()
                            .map(|c| {
                                let arg_clip: String = c.arguments.chars().take(90).collect();
                                format!("{}({})", c.name, arg_clip)
                            })
                            .collect();
                        if !desc.is_empty() {
                            bullets.push(format!("- [Tools] {}", desc.join(", ")));
                        }
                    }
                    if let Some(c) = msg.content.as_deref() {
                        let clean: String = c.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !clean.is_empty() {
                            let clip: String = clean.chars().take(320).collect();
                            bullets.push(format!("- [Assistant] {}", clip));
                        }
                    }
                }
                "tool" => {
                    if let Some(c) = msg.content.as_deref() {
                        let first_line: String = c
                            .lines()
                            .find(|l| !l.trim().is_empty())
                            .unwrap_or("")
                            .chars()
                            .take(200)
                            .collect();
                        if !first_line.is_empty() {
                            bullets.push(format!("- [ToolOut] {} ({} chars)", first_line, c.len()));
                        }
                    }
                }
                _ => {}
            }
            if bullets.len() >= 36 {
                break;
            }
        }
        format!(
            "=== RINGKASAN KONTEKS SESI TERKOMPAK ({} pesan) ===\n{}",
            older.len(),
            bullets.join("\n")
        )
    }

    /// Fast, zero-LLM deterministic compaction used during long multi-step agent loops and
    /// emergency context-overflow recovery so compaction completes in <1ms and never triggers
    /// a thinking-model reasoning loop.
    pub fn compact_session_fast(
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
        let summary_text = Self::deterministic_compact_summary(&older);
        let summary_preview: String = summary_text.lines().take(5).collect::<Vec<_>>().join("\n");

        let mut compacted = Vec::with_capacity(1 + 1 + (session.messages.len() - split_at));
        if has_system {
            compacted.push(session.messages[0].clone());
        }
        compacted.push(ChatMessage::user(summary_text));
        compacted.extend(session.messages[split_at..].iter().cloned());
        session.messages = compacted;
        session.updated_at = chrono::Utc::now();
        if self.persist_session {
            SessionStore::save(session)?;
        }

        let after_tokens = Self::estimate_session_tokens(&session.messages);
        Ok(CompactOutcome {
            removed_messages,
            before_tokens,
            after_tokens,
            used_llm_summary: false,
            summary_preview,
        })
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
            if let Some(calls) = &msg.tool_calls {
                let desc: Vec<String> = calls
                    .iter()
                    .map(|c| format!("{}({})", c.name, c.arguments.chars().take(120).collect::<String>()))
                    .collect();
                if !desc.is_empty() {
                    digest_lines.push(format!("[assistant:tool_calls] {}", desc.join(", ")));
                }
            }
            let clip: String = msg
                .content
                .as_deref()
                .unwrap_or("")
                .chars()
                .take(1_200)
                .collect();
            if !clip.trim().is_empty() {
                digest_lines.push(format!("[{}] {}", msg.role, clip));
            }
        }
        let compact_prompt = vec![
            ChatMessage::system(
                "Ringkas riwayat percakapan berikut secara faktual dan padat (<= 20 poin): pertahankan keputusan pengguna, daftar path berkas + rentang baris yang sudah diperiksa, simbol penting, temuan/bug spesifik, dan file yang BELUM diperiksa.".to_string(),
            ),
            ChatMessage::user(digest_lines.join("\n\n")),
        ];

        let (summary_text, used_llm_summary) = match tokio::time::timeout(
            std::time::Duration::from_secs(18),
            self.provider.chat(&compact_prompt, &[]),
        )
        .await
        {
            Ok(Ok(resp)) if resp.content.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) => (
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
        session.updated_at = chrono::Utc::now();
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

}
