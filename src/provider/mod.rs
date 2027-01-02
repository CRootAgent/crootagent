pub mod anthropic;
pub mod gemini;
pub mod openai;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use std::sync::Arc;

use crate::config::Config;
use crate::media::{MediaEngine, MediaKind, INLINE_MEDIA_MAX_BYTES};
use crate::session::{ChatMessage, MediaAttachment, ToolCall};
use crate::tools::ToolDefinition;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const PROVIDER_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
pub const PROVIDER_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
pub const PROVIDER_TTFB_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
pub const PROVIDER_STREAM_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(75);
pub const PROVIDER_STREAM_MAX_DURATION: std::time::Duration = std::time::Duration::from_secs(240);

/// Process-wide HTTP client with connection pooling, TCP keep-alive, HTTP/2, and gzip.
/// Cloning `reqwest::Client` is an O(1) Arc clone that preserves TLS sessions & open sockets.
pub fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(PROVIDER_CONNECT_TIMEOUT)
            .read_timeout(PROVIDER_READ_TIMEOUT)
            .pool_idle_timeout(std::time::Duration::from_secs(90))
            .pool_max_idle_per_host(8)
            .tcp_keepalive(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_default()
    })
}

pub fn parse_retry_after_header(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let raw = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)?;
    if let Ok(secs) = raw.parse::<f64>() {
        if secs.is_finite() && secs > 0.0 {
            return Some((secs.ceil() as u64).clamp(1, 120));
        }
    }
    None
}

pub fn format_provider_http_error(
    provider_label: &str,
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: &str,
) -> String {
    let retry_tag = parse_retry_after_header(headers)
        .map(|s| format!(" [retry_after={}s]", s))
        .unwrap_or_default();
    format!(
        "Error dari {} (HTTP {}){}: {}",
        provider_label,
        status.as_u16(),
        retry_tag,
        body
    )
}

pub async fn read_response_text_guarded(res: reqwest::Response, provider_name: &str) -> Result<String> {
    match tokio::time::timeout(PROVIDER_READ_TIMEOUT, res.text()).await {
        Ok(Ok(txt)) => Ok(txt),
        Ok(Err(e)) => Err(anyhow!(
            "Gagal membaca respons dari provider {}: {}",
            provider_name,
            e.without_url()
        )),
        Err(_) => bail!(
            "koneksi timeout pada provider {} (pembacaan respons melampaui {} detik)",
            provider_name,
            PROVIDER_READ_TIMEOUT.as_secs()
        ),
    }
}

pub async fn send_with_ttfb_timeout(
    req: reqwest::RequestBuilder,
    provider_name: &str,
    url_context: &str,
) -> Result<reqwest::Response> {
    match tokio::time::timeout(PROVIDER_TTFB_TIMEOUT, req.send()).await {
        Ok(Ok(res)) => Ok(res),
        Ok(Err(e)) => Err(anyhow!(
            "Gagal memanggil API provider {} di {}: {}",
            provider_name,
            url_context,
            e.without_url()
        )),
        Err(_) => bail!(
            "koneksi timeout pada provider {} (tidak ada respons dalam {} detik)",
            provider_name,
            PROVIDER_TTFB_TIMEOUT.as_secs()
        ),
    }
}

pub async fn next_sse_chunk_guarded(
    res: &mut reqwest::Response,
    provider_name: &str,
    stream_started: tokio::time::Instant,
    last_data_at: tokio::time::Instant,
    idle_timeout: std::time::Duration,
    max_duration: std::time::Duration,
) -> Result<Option<Vec<u8>>> {
    let now = tokio::time::Instant::now();
    let idle_rem = idle_timeout.saturating_sub(now.saturating_duration_since(last_data_at));
    let total_rem = max_duration.saturating_sub(now.saturating_duration_since(stream_started));
    let wait = idle_rem.min(total_rem);
    if wait.is_zero() {
        bail!(
            "koneksi timeout pada provider {} (stream diam >{}s atau melampaui batas {}s)",
            provider_name,
            idle_timeout.as_secs(),
            max_duration.as_secs()
        );
    }
    match tokio::time::timeout(wait, res.chunk()).await {
        Ok(Ok(opt)) => Ok(opt.map(|b| b.to_vec())),
        Ok(Err(e)) => Err(anyhow!(
            "Gagal membaca stream dari provider {}: {}",
            provider_name,
            e.without_url()
        )),
        Err(_) => bail!(
            "koneksi timeout pada provider {} (stream diam melebihi {} detik tanpa data)",
            provider_name,
            idle_timeout.as_secs()
        ),
    }
}

pub fn provider_supports_video(provider: &str) -> bool {
    matches!(Config::canonical_provider_name(provider).as_str(), "gemini" | "google")
}

pub fn provider_supports_vision(provider: &str, model: &str) -> bool {
    let p = Config::canonical_provider_name(provider);
    let m = model.to_lowercase();
    match p.as_str() {
        "gemini" | "google" | "anthropic" | "claude" => true,
        "openai" => !(m.contains("gpt-3.5") || m.starts_with("o1-mini") || m.starts_with("o3-mini") || m == "o1-preview"),
        "github" => m.contains("gpt-4o") || m.contains("vision") || m.contains("phi-3.5-vision"),
        "groq" => m.contains("vision") || m.contains("llama-4") || m.contains("scout") || m.contains("maverick"),
        "mistral" => m.contains("pixtral") || m.contains("small-3.1") || m.contains("mistral-small-latest"),
        "openrouter" => {
            m.contains("vision")
                || m.contains("vl")
                || m.contains("gemini")
                || m.contains("claude")
                || m.contains("gpt-4o")
                || m.contains("gpt-4.1")
                || m.contains("gemma-3")
                || m.contains("gemma-4")
                || m.contains("llama-4")
        }
        "ollama" => {
            m.contains("llava")
                || m.contains("vl")
                || m.contains("vision")
                || m.contains("minicpm-v")
                || m.contains("gemma3")
                || m.contains("gemma4")
                || m.contains("llama4")
        }
        _ => m.contains("vision") || m.contains("-vl") || m.contains("gpt-4o") || m.contains("gemini") || m.contains("claude"),
    }
}

pub fn format_attachment_summary(att: &MediaAttachment) -> String {
    if let Some(ref meta) = att.metadata {
        format!("[Lampiran Media ({}): {}]", meta.kind, meta.summary_line())
    } else {
        format!(
            "[Lampiran Media ({}): {} ({})]",
            att.kind, att.path, att.mime_type
        )
    }
}

pub fn extract_video_frames_temp(path: &Path, count: usize) -> Option<(PathBuf, Vec<PathBuf>)> {
    if !MediaEngine::has_ffmpeg() || !path.exists() {
        return None;
    }
    let tmp_dir = std::env::temp_dir().join(format!("lontar_frames_{}", Uuid::new_v4()));
    match MediaEngine::extract_video_keyframes(path, count, &tmp_dir) {
        Ok(frames) if !frames.is_empty() => Some((tmp_dir, frames)),
        _ => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            None
        }
    }
}

pub fn extract_video_keyframes_cached_b64(path: &Path, count: usize) -> Option<Vec<String>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::UNIX_EPOCH;

    type KeyframeCache = Mutex<HashMap<(String, u64, u128, usize), Vec<String>>>;
    static CACHE: OnceLock<KeyframeCache> = OnceLock::new();

    let meta = std::fs::metadata(path).ok()?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let canon = std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string();
    let cache_key = (canon, meta.len(), mtime_nanos, count);

    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(&cache_key) {
            return Some(hit.clone());
        }
    }

    let (tmp_dir, frames) = extract_video_frames_temp(path, count)?;
    let encoded: Vec<String> = frames
        .iter()
        .filter_map(|f| inline_image_base64(f))
        .collect();
    let _ = std::fs::remove_dir_all(&tmp_dir);
    if encoded.is_empty() {
        return None;
    }

    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 32 {
            guard.clear();
        }
        guard.insert(cache_key, encoded.clone());
    }
    Some(encoded)
}

pub fn inline_image_base64(path: &Path) -> Option<String> {
    MediaEngine::encode_file_base64(path, INLINE_MEDIA_MAX_BYTES).ok()
}

pub fn attachment_kind_label(kind: MediaKind) -> &'static str {
    kind.as_str()
}

pub use anthropic::AnthropicProvider;
pub use gemini::GeminiProvider;
pub use openai::OpenAiProvider;

#[derive(Debug, Clone)]
pub struct FailoverInfo {
    pub from_provider: String,
    pub from_model: String,
    pub to_provider: String,
    pub to_model: String,
    pub reason: String,
    pub discovered_models: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamDelta {
    Reset,
    Text(String),
    Reasoning(String),
}

pub type StreamDeltaCallback = Arc<dyn Fn(StreamDelta) + Send + Sync>;

/// Incremental line reader for SSE (`text/event-stream`) frames split across byte chunks.
#[derive(Default)]
pub struct SseLineReader {
    buf: Vec<u8>,
}

impl SseLineReader {
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(bytes);
        let mut lines = Vec::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes)
                .trim_end_matches(&['\r', '\n'][..])
                .to_string();
            lines.push(line);
        }
        lines
    }

    pub fn finish(mut self) -> Vec<String> {
        if self.buf.is_empty() {
            return Vec::new();
        }
        let line = String::from_utf8_lossy(&self.buf)
            .trim_end_matches(&['\r', '\n'][..])
            .to_string();
        self.buf.clear();
        if line.is_empty() {
            Vec::new()
        } else {
            vec![line]
        }
    }
}

/// Streaming `<think>...</think>` splitter that buffers partial tag prefixes across token chunks.
#[derive(Default)]
pub struct ThinkStreamFilter {
    in_think: bool,
    pending: String,
    pub reasoning: String,
    pub visible: String,
}

impl ThinkStreamFilter {
    fn hold_partial_suffix(buf: &mut String, tag: &str) -> String {
        let mut hold_len = 0usize;
        let max_check = buf.len().min(tag.len().saturating_sub(1));
        for len in (1..=max_check).rev() {
            if buf.is_char_boundary(buf.len() - len) {
                let tail = &buf[buf.len() - len..];
                if tag.starts_with(tail) {
                    hold_len = len;
                    break;
                }
            }
        }
        let split_at = buf.len() - hold_len;
        let emit = buf[..split_at].to_string();
        *buf = buf[split_at..].to_string();
        emit
    }

    pub fn push_chunk(&mut self, chunk: &str, on_delta: Option<&StreamDeltaCallback>) {
        if chunk.is_empty() {
            return;
        }
        self.pending.push_str(chunk);
        loop {
            if self.in_think {
                if let Some(end_idx) = self.pending.find("</think>") {
                    let thought = self.pending[..end_idx].to_string();
                    if !thought.is_empty() {
                        self.reasoning.push_str(&thought);
                        if let Some(cb) = on_delta {
                            cb(StreamDelta::Reasoning(thought));
                        }
                    }
                    self.pending.drain(..end_idx + "</think>".len());
                    self.in_think = false;
                } else {
                    let ready = Self::hold_partial_suffix(&mut self.pending, "</think>");
                    if !ready.is_empty() {
                        self.reasoning.push_str(&ready);
                        if let Some(cb) = on_delta {
                            cb(StreamDelta::Reasoning(ready));
                        }
                    }
                    break;
                }
            } else if let Some(start_idx) = self.pending.find("<think>") {
                let vis = self.pending[..start_idx].to_string();
                if !vis.is_empty() {
                    self.visible.push_str(&vis);
                    if let Some(cb) = on_delta {
                        cb(StreamDelta::Text(vis));
                    }
                }
                self.pending.drain(..start_idx + "<think>".len());
                self.in_think = true;
            } else {
                let ready = Self::hold_partial_suffix(&mut self.pending, "<think>");
                if !ready.is_empty() {
                    self.visible.push_str(&ready);
                    if let Some(cb) = on_delta {
                        cb(StreamDelta::Text(ready));
                    }
                }
                break;
            }
        }
    }

    pub fn finish(&mut self, on_delta: Option<&StreamDeltaCallback>) {
        if self.pending.is_empty() {
            return;
        }
        let rem = std::mem::take(&mut self.pending);
        if self.in_think {
            self.reasoning.push_str(&rem);
            if let Some(cb) = on_delta {
                cb(StreamDelta::Reasoning(rem));
            }
        } else {
            self.visible.push_str(&rem);
            if let Some(cb) = on_delta {
                cb(StreamDelta::Text(rem));
            }
        }
    }
}

/// Deduplicate gateways that emit cumulative reasoning strings instead of incremental deltas.
pub fn extract_non_cumulative_delta<'a>(accumulated: &str, incoming: &'a str) -> &'a str {
    if accumulated.is_empty() || incoming.is_empty() {
        return incoming;
    }
    if incoming == accumulated {
        return "";
    }
    if incoming.len() > accumulated.len() && incoming.starts_with(accumulated) {
        return &incoming[accumulated.len()..];
    }
    incoming
}

/// Detect degenerative reasoning repetition loops during SSE streaming (common in thinking models
/// like Qwen/DeepSeek-R1 at high budgets) so Lontar aborts early instead of hanging until timeout.
pub fn detect_reasoning_repetition_loop(text: &str) -> bool {
    if text.len() < 480 {
        return false;
    }
    let tail_chars: Vec<char> = text
        .chars()
        .rev()
        .take(1_600)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let tail: String = tail_chars.into_iter().collect();

    // Check 1: same non-trivial line repeated >= 4 times in the last 12 non-empty lines
    let recent_lines: Vec<String> = tail
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| l.chars().count() >= 24)
        .collect();
    if recent_lines.len() >= 4 {
        let window = &recent_lines[recent_lines.len().saturating_sub(12)..];
        if let Some(last) = window.last() {
            let hits = window.iter().filter(|l| *l == last).count();
            if hits >= 4 {
                return true;
            }
        }
    }

    // Check 0: hard runaway reasoning ceiling (~4.5k thinking tokens in one turn without exiting)
    if text.chars().count() >= 18_000 {
        return true;
    }

    // Check 2: exact 3x consecutive trailing phrase repeat (normalized whitespace, 32..=240 chars)
    let norm: Vec<char> = tail
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let n = norm.len();
    if n < 120 {
        return false;
    }
    let max_period = (n / 3).min(240);
    for period in 32..=max_period {
        let a = &norm[n - period..n];
        let b = &norm[n - 2 * period..n - period];
        if a == b {
            let c = &norm[n - 3 * period..n - 2 * period];
            if b == c {
                return true;
            }
        }
    }

    // Check 3: paraphrased/near-duplicate reasoning loop (same 8-word intra-line n-gram repeated
    // >= 6 times inside the last 1,600 chars — catches Qwen/DeepSeek-R1 "Wait, let me check..."
    // spirals without false positives on numbered lists or repeated module names)
    let mut ngram_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for line in tail.lines() {
        let words: Vec<String> = line
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| w.to_lowercase())
            .collect();
        if words.len() < 8 {
            continue;
        }
        for win in words.windows(8) {
            let key = win.join(" ");
            let entry = ngram_counts.entry(key).or_insert(0);
            *entry += 1;
            if *entry >= 6 {
                return true;
            }
        }
    }
    false
}

/// Separate `<think>...</think>` blocks returned inside `content` into structured `reasoning`.
pub fn split_think_blocks(raw: &str) -> (Option<String>, String) {
    let mut current = raw;
    let mut thoughts = Vec::new();
    let mut visible = String::new();

    while let Some(start) = current.find("<think>") {
        visible.push_str(&current[..start]);
        let after_open = &current[start + "<think>".len()..];
        if let Some(end) = after_open.find("</think>") {
            let thought = after_open[..end].trim();
            if !thought.is_empty() {
                thoughts.push(thought.to_string());
            }
            current = &after_open[end + "</think>".len()..];
        } else {
            let thought = after_open.trim();
            if !thought.is_empty() {
                thoughts.push(thought.to_string());
            }
            current = "";
            break;
        }
    }
    visible.push_str(current);

    let reasoning = if thoughts.is_empty() {
        None
    } else {
        Some(thoughts.join("\n\n"))
    };
    (reasoning, visible.trim().to_string())
}

#[derive(Debug, Clone)]
pub struct ProviderResponse {
    pub content: Option<String>,
    pub reasoning: Option<String>,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub model_name: String,
    #[allow(dead_code)]
    pub finish_reason: Option<String>,
    pub usage: Option<TokenUsage>,
    pub failover: Option<FailoverInfo>,
}

pub fn is_likely_chat_model(id: &str) -> bool {
    let lower = id.to_lowercase();
    let skip_terms = [
        "whisper",
        "distil-whisper",
        "tts",
        "orpheus",
        "playai",
        "kokoro",
        "dall-e",
        "embedding",
        "embed-",
        "rerank",
        "moderation",
        "guard",
        "prompt-guard",
        "safeguard",
        "shield",
        "imagen",
        "veo",
        "lyria",
        "aqa",
        "bison",
        "gecko",
        "transcribe",
        "audio",
    ];
    !skip_terms.iter().any(|t| lower.contains(t))
}

/// Rank detected chat models so flagship conversational models come first.
pub fn rank_chat_models(models: &[String]) -> Vec<String> {
    let chat_pool: Vec<&String> = models.iter().filter(|m| is_likely_chat_model(m)).collect();
    let mut ranked: Vec<String> = if chat_pool.is_empty() {
        models.to_vec()
    } else {
        chat_pool.into_iter().cloned().collect()
    };

    let score = |id: &str| -> i32 {
        let l = id.to_lowercase();
        let mut s = 0;
        if l.contains("120b") || l.contains("70b") {
            s += 40;
        } else if l.contains("32b") || l.contains("27b") || l.contains("20b") {
            s += 25;
        }
        if l.contains("flash") || l.contains("versatile") || l.contains("pro") {
            s += 30;
        }
        if l.contains("gpt-oss") || l.contains("qwen") || l.contains("deepseek") || l.contains("gemini") || l.contains("llama") {
            s += 20;
        }
        if l.contains("lite") || l.contains("instant") || l.contains("mini") || l.contains("7b") || l.contains("8b") {
            s -= 5;
        }
        s
    };

    ranked.sort_by(|a, b| score(b).cmp(&score(a)));
    ranked
}

/// Score detected chat models so flagship conversational models are chosen before tiny/niche ones.
pub fn pick_preferred_chat_model(models: &[String]) -> Option<String> {
    rank_chat_models(models).into_iter().next()
}

fn intern_provider_name(name: &str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static INTERNED: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let map = INTERNED.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().expect("provider name lock");
    if let Some(&existing) = guard.get(name) {
        return existing;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    guard.insert(name.to_string(), leaked);
    leaked
}

#[async_trait]
pub trait LlmProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn active_provider_name(&self) -> &str {
        self.name()
    }
    fn model(&self) -> &str;
    fn active_model_pair(&self) -> (String, String) {
        (self.active_provider_name().to_string(), self.model().to_string())
    }
    async fn chat(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<ProviderResponse>;

    async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        on_delta: Option<&StreamDeltaCallback>,
    ) -> Result<ProviderResponse> {
        let resp = self.chat(messages, tools).await?;
        if let Some(cb) = on_delta {
            if let Some(ref r) = resp.reasoning {
                if !r.trim().is_empty() {
                    cb(StreamDelta::Reasoning(r.clone()));
                }
            }
            if let Some(ref c) = resp.content {
                if !c.trim().is_empty() {
                    cb(StreamDelta::Text(c.clone()));
                }
            }
        }
        Ok(resp)
    }
}

pub fn create_provider(
    provider_name: &str,
    model_override: Option<&str>,
    config: &Config,
) -> Result<Arc<dyn LlmProvider>> {
    let p = Config::canonical_provider_name(provider_name);
    match p.as_str() {
        "groq" => {
            let api_key = config
                .groq_api_key
                .clone()
                .ok_or_else(|| anyhow!("API Key Groq belum diset. Jalankan 'lontar config set groq_api_key <KEY>' atau set env GROQ_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.groq_model.clone());
            let base_url = config
                .groq_base_url
                .clone()
                .unwrap_or_else(|| "https://api.groq.com/openai/v1".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("groq", api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "gemini" | "google" => {
            let api_key = config
                .gemini_api_key
                .clone()
                .ok_or_else(|| anyhow!("API Key Gemini belum diset. Jalankan 'lontar config set gemini_api_key <KEY>' atau set env GEMINI_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.gemini_model.clone());
            let base_url = config
                .gemini_base_url
                .clone()
                .unwrap_or_else(|| "https://generativelanguage.googleapis.com".to_string());
            Ok(Arc::new(
                GeminiProvider::new(api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "openrouter" => {
            let api_key = config
                .openrouter_api_key
                .clone()
                .ok_or_else(|| anyhow!("API Key OpenRouter belum diset. Jalankan 'lontar config set openrouter_api_key <KEY>' atau set env OPENROUTER_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.openrouter_model.clone());
            let base_url = config
                .openrouter_base_url
                .clone()
                .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("openrouter", api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "deepseek" => {
            let api_key = config
                .get_api_key("deepseek")
                .ok_or_else(|| anyhow!("API Key DeepSeek belum diset. Jalankan 'lontar config set deepseek_api_key <KEY>' atau set env DEEPSEEK_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.deepseek_model.clone());
            let base_url = config
                .deepseek_base_url
                .clone()
                .unwrap_or_else(|| "https://api.deepseek.com".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("deepseek", api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "github" => {
            let api_key = config
                .github_token
                .clone()
                .ok_or_else(|| anyhow!("GitHub Token belum diset. Jalankan 'lontar config set github_token <TOKEN>' atau set env GITHUB_TOKEN"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.github_model.clone());
            let base_url = config
                .github_base_url
                .clone()
                .unwrap_or_else(|| "https://models.inference.ai.azure.com".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("github", api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "sambanova" => {
            let api_key = config
                .sambanova_api_key
                .clone()
                .ok_or_else(|| anyhow!("API Key SambaNova belum diset. Jalankan 'lontar config set sambanova_api_key <KEY>' atau set env SAMBANOVA_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.sambanova_model.clone());
            let base_url = config
                .sambanova_base_url
                .clone()
                .unwrap_or_else(|| "https://api.sambanova.ai/v1".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("sambanova", api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "mistral" => {
            let api_key = config
                .mistral_api_key
                .clone()
                .ok_or_else(|| anyhow!("API Key Mistral belum diset. Jalankan 'lontar config set mistral_api_key <KEY>' atau set env MISTRAL_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.mistral_model.clone());
            let base_url = config
                .mistral_base_url
                .clone()
                .unwrap_or_else(|| "https://api.mistral.ai/v1".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("mistral", api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "ollama" => {
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.ollama_model.clone());
            let base_url = config
                .ollama_base_url
                .clone()
                .unwrap_or_else(|| "http://localhost:11434/v1".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("ollama", "ollama".to_string(), model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "openai" => {
            let api_key = config
                .openai_api_key
                .clone()
                .ok_or_else(|| anyhow!("API Key OpenAI belum diset. Jalankan 'lontar config set openai_api_key <KEY>' atau set env OPENAI_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.openai_model.clone());
            let base_url = config
                .openai_base_url
                .clone()
                .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
            Ok(Arc::new(
                OpenAiProvider::new("openai", api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        "anthropic" | "claude" => {
            let api_key = config
                .anthropic_api_key
                .clone()
                .ok_or_else(|| anyhow!("API Key Anthropic belum diset. Jalankan 'lontar config set anthropic_api_key <KEY>' atau set env ANTHROPIC_API_KEY"))?;
            let model = model_override
                .map(|m| m.to_string())
                .unwrap_or_else(|| config.anthropic_model.clone());
            let base_url = config
                .anthropic_base_url
                .clone()
                .unwrap_or_else(|| "https://api.anthropic.com".to_string());
            Ok(Arc::new(
                AnthropicProvider::new(api_key, model, base_url)
                    .with_temperature(config.temperature),
            ))
        }
        _ => {
            if let Some(custom) = config.custom_providers.get(&p) {
                let api_key = custom
                    .api_key
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "anonymous".to_string());
                let model = model_override
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| custom.model.clone());
                let interned_name = intern_provider_name(&custom.name);
                Ok(Arc::new(
                    OpenAiProvider::new(interned_name, api_key, model, custom.base_url.clone())
                        .with_temperature(config.temperature),
                ))
            } else {
                Err(anyhow!(
                    "Provider '{}' tidak dikenal. Provider gratis: groq, gemini, openrouter, deepseek, github, sambanova, mistral, ollama. Komersial: openai, anthropic, atau provider kustom.",
                    provider_name
                ))
            }
        }
    }
}

pub fn parse_remote_models_json(json_val: &serde_json::Value) -> Vec<String> {
    let mut models = Vec::new();
    if let Some(data) = json_val.get("data").and_then(|d| d.as_array()) {
        for item in data {
            if let Some(id) = item.get("id").and_then(|i| i.as_str()) {
                models.push(id.to_string());
            }
        }
    } else if let Some(output) = json_val.get("output").and_then(|o| o.as_array()) {
        for item in output {
            if let Some(id) = item.get("modelId").and_then(|i| i.as_str()) {
                models.push(id.to_string());
            }
        }
    }
    models
}

fn is_html_body(body: &str) -> bool {
    let lower = body.trim_start().to_lowercase();
    lower.starts_with("<!doctype") || lower.starts_with("<html") || lower.contains("<title>")
}

pub async fn fetch_remote_models(
    provider_name: &str,
    base_url: Option<&str>,
    api_key: Option<&str>,
) -> Result<Vec<String>> {
    let client = shared_http_client();

    let p = provider_name.to_lowercase();
    if p == "gemini" || p == "google" {
        let key = api_key.ok_or_else(|| anyhow!("API key Gemini diperlukan untuk mengambil daftar model"))?;
        let url = "https://generativelanguage.googleapis.com/v1beta/models";
        let res = client
            .get(url)
            .timeout(std::time::Duration::from_secs(10))
            .header("x-goog-api-key", key)
            .send()
            .await
            .map_err(|e| anyhow!("Gagal menghubungi API Gemini: {}", e.without_url()))?;
        if !res.status().is_success() {
            let err_txt = res.text().await.unwrap_or_default();
            bail!("Gagal memanggil API Gemini: {}", err_txt);
        }
        let json_val: serde_json::Value = res.json().await?;
        let mut models = Vec::new();
        if let Some(list) = json_val.get("models").and_then(|m| m.as_array()) {
            for item in list {
                let name = item.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let methods = item.get("supportedGenerationMethods").and_then(|m| m.as_array());
                let supports_generate = methods.map_or(false, |arr| {
                    arr.iter().any(|m| m.as_str() == Some("generateContent"))
                });
                if supports_generate {
                    let clean_name = name.trim_start_matches("models/").to_string();
                    models.push(clean_name);
                }
            }
        }
        return Ok(models);
    }

    // OpenAI-compatible (or Bytez native) /models endpoint
    let base = base_url.unwrap_or("https://api.openai.com/v1");
    let is_bytez = p == "bytez" || base.to_lowercase().contains("api.bytez.com");
    let url = if is_bytez {
        if let Some(b) = base_url.filter(|u| !u.contains("api.bytez.com")) {
            format!("{}/models", b.trim_end_matches('/'))
        } else {
            "https://api.bytez.com/models/v2/list/models?task=chat".to_string()
        }
    } else {
        let mut u = base.trim_end_matches('/').to_string();
        if !u.ends_with("/models") {
            u.push_str("/models");
        }
        u
    };

    let build_auth_req = |raw_bearer: bool| {
        let mut req = client.get(&url).timeout(std::time::Duration::from_secs(10));
        if let Some(key) = api_key {
            if !key.is_empty() && key != "anonymous" && key != "ollama" {
                let header_val = if raw_bearer {
                    format!("Bearer {}", key)
                } else {
                    key.to_string()
                };
                req = req.header("Authorization", header_val);
            }
        }
        req
    };

    // Bytez /list/models uses raw `Authorization: <key>`, while OpenAI-compatible uses `Bearer <key>`
    let mut res = build_auth_req(!is_bytez).send().await?;
    if is_bytez && res.status().as_u16() == 401 {
        res = build_auth_req(true).send().await?;
    }

    let status = res.status();
    let body_txt = res.text().await.unwrap_or_default();
    if !status.is_success() {
        if is_html_body(&body_txt) {
            if status.as_u16() == 404 {
                bail!(
                    "Provider {} tidak menyediakan endpoint listing `/models` (HTTP 404), namun endpoint chat tetap bisa dipakai dengan `/model {} <model_id>`.",
                    provider_name,
                    provider_name
                );
            }
            bail!(
                "Provider {} mengembalikan halaman web HTML (HTTP {}), bukan JSON API OpenAI-compatible. Periksa Base URL — gunakan URL endpoint SDK/API, bukan URL halaman web.",
                provider_name,
                status.as_u16()
            );
        }
        bail!(
            "Provider {} gagal memanggil /models (HTTP {}): {}",
            provider_name,
            status.as_u16(),
            body_txt
        );
    }

    if is_html_body(&body_txt) {
        bail!(
            "Provider {} mengembalikan halaman web HTML (HTTP {}), bukan JSON API OpenAI-compatible. Periksa Base URL — gunakan URL endpoint SDK/API, bukan URL halaman web.",
            provider_name,
            status.as_u16()
        );
    }

    let json_val: serde_json::Value = serde_json::from_str(&body_txt)?;
    Ok(parse_remote_models_json(&json_val))
}

static ACTIVE_REASONING_EFFORT: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(0);

/// Set active reasoning effort for outgoing provider requests (0=off, 1=low, 2=medium, 3=high, 4=xhigh).
pub fn set_active_reasoning_effort(effort: Option<&str>) {
    let code = match effort.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("low") => 1,
        Some("medium") => 2,
        Some("high") => 3,
        Some("xhigh") => 4,
        _ => 0,
    };
    ACTIVE_REASONING_EFFORT.store(code, std::sync::atomic::Ordering::Relaxed);
}

pub fn active_reasoning_effort() -> Option<&'static str> {
    match ACTIVE_REASONING_EFFORT.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Some("low"),
        2 => Some("medium"),
        3 => Some("high"),
        4 => Some("xhigh"),
        _ => None,
    }
}

fn effort_to_budget(effort: &str) -> Option<u64> {
    match effort {
        "low" => Some(1024),
        "medium" => Some(4096),
        "high" => Some(8192),
        "xhigh" => Some(16384),
        _ => None,
    }
}

/// Apply `reasoning_effort` only for OpenAI-compatible reasoning models to avoid HTTP 400.
pub fn apply_openai_reasoning_effort(
    body: &mut serde_json::Value,
    provider_name: &str,
    model: &str,
    effort: Option<&str>,
) {
    let Some(eff) = effort else { return };
    if !matches!(eff, "low" | "medium" | "high" | "xhigh") {
        return;
    }
    let m = model.to_ascii_lowercase();
    let supports = match provider_name {
        "openai" => {
            m.starts_with("o1")
                || m.starts_with("o3")
                || m.starts_with("o4")
                || m.starts_with("gpt-5")
                || m.contains("codex")
        }
        "openrouter" => {
            m.contains("o1")
                || m.contains("o3")
                || m.contains("o4")
                || m.contains("r1")
                || m.contains("reason")
                || m.contains("gpt-5")
                || m.contains("qwq")
        }
        "groq" => m.contains("gpt-oss") || m.contains("deepseek-r1") || m.contains("qwq"),
        _ => false,
    };
    if supports {
        // Older OpenAI/OpenRouter/Groq reasoning models cap at "high"; send "xhigh" only on gpt-5.
        let wire_effort = if eff == "xhigh" && !m.contains("gpt-5") {
            "high"
        } else {
            eff
        };
        body["reasoning_effort"] = serde_json::json!(wire_effort);
    }
}

/// Apply `thinkingConfig.thinkingBudget` for thinking-capable Gemini 2.5+/3.x models.
pub fn apply_gemini_reasoning_effort(
    body: &mut serde_json::Value,
    model: &str,
    effort: Option<&str>,
) {
    let Some(eff) = effort else { return };
    let Some(budget) = effort_to_budget(eff) else { return };
    let m = model.to_ascii_lowercase();
    if m.contains("2.5") || m.contains("3.") || m.contains("thinking") {
        let gen = body
            .as_object_mut()
            .unwrap()
            .entry("generationConfig")
            .or_insert_with(|| serde_json::json!({}));
        if let Some(obj) = gen.as_object_mut() {
            obj.insert(
                "thinkingConfig".to_string(),
                serde_json::json!({ "thinkingBudget": budget }),
            );
        }
    }
}

/// Apply `thinking.budget_tokens` for thinking-capable Claude 3.7+/4.x models.
pub fn apply_anthropic_reasoning_effort(
    body: &mut serde_json::Value,
    model: &str,
    effort: Option<&str>,
) {
    let Some(eff) = effort else { return };
    let Some(budget) = effort_to_budget(eff) else { return };
    let m = model.to_ascii_lowercase();
    if m.contains("3-7")
        || m.contains("3.7")
        || m.contains("sonnet-4")
        || m.contains("opus-4")
        || m.contains("haiku-4")
    {
        body["thinking"] = serde_json::json!({
            "type": "enabled",
            "budget_tokens": budget
        });
        // Anthropic requires max_tokens strictly greater than thinking.budget_tokens
        let cur_max = body.get("max_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let min_required = budget.saturating_add(8192);
        if cur_max < min_required {
            body["max_tokens"] = serde_json::json!(min_required);
        }
    }
}

fn round_temp(val: f32, max_val: f32) -> Option<f64> {
    if !val.is_finite() {
        return None;
    }
    let clamped = val.clamp(0.0, max_val) as f64;
    Some((clamped * 1000.0).round() / 1000.0)
}

/// Apply `temperature` to OpenAI-compatible payloads, skipping OpenAI reasoning models that reject it.
pub fn apply_openai_temperature(
    body: &mut serde_json::Value,
    provider_name: &str,
    model: &str,
    temperature: Option<f32>,
) {
    let Some(t) = temperature.and_then(|v| round_temp(v, 2.0)) else { return };
    if body.get("reasoning_effort").is_some() {
        return;
    }
    let m = model.to_ascii_lowercase();
    if provider_name == "openai" && (m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4")) {
        return;
    }
    body["temperature"] = serde_json::json!(t);
}

/// Apply `temperature` (clamped 0.0..=1.0) to Anthropic payloads when extended thinking is not enabled.
pub fn apply_anthropic_temperature(body: &mut serde_json::Value, temperature: Option<f32>) {
    let Some(t) = temperature.and_then(|v| round_temp(v, 1.0)) else { return };
    if body.get("thinking").is_some() {
        return;
    }
    body["temperature"] = serde_json::json!(t);
}

/// Apply `generationConfig.temperature` (clamped 0.0..=2.0) to Gemini payloads.
pub fn apply_gemini_temperature(body: &mut serde_json::Value, temperature: Option<f32>) {
    let Some(t) = temperature.and_then(|v| round_temp(v, 2.0)) else { return };
    let gen = body
        .as_object_mut()
        .unwrap()
        .entry("generationConfig")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(obj) = gen.as_object_mut() {
        obj.insert("temperature".to_string(), serde_json::json!(t));
    }
}

#[cfg(test)]
mod reasoning_effort_tests {
    use super::*;

    #[test]
    fn maps_reasoning_effort_only_on_supported_models() {
        let mut openai_o3 = serde_json::json!({ "model": "o3-mini" });
        apply_openai_reasoning_effort(&mut openai_o3, "openai", "o3-mini", Some("high"));
        assert_eq!(openai_o3["reasoning_effort"], "high");

        let mut openai_4o = serde_json::json!({ "model": "gpt-4o-mini" });
        apply_openai_reasoning_effort(&mut openai_4o, "openai", "gpt-4o-mini", Some("high"));
        assert!(openai_4o.get("reasoning_effort").is_none());

        let mut gem = serde_json::json!({ "contents": [] });
        apply_gemini_reasoning_effort(&mut gem, "gemini-2.5-flash", Some("medium"));
        assert_eq!(gem["generationConfig"]["thinkingConfig"]["thinkingBudget"], 4096);

        let mut ant = serde_json::json!({ "model": "claude-3-7-sonnet", "max_tokens": 8192 });
        apply_anthropic_reasoning_effort(&mut ant, "claude-3-7-sonnet", Some("high"));
        assert_eq!(ant["thinking"]["budget_tokens"], 8192);
        assert!(ant["max_tokens"].as_u64().unwrap() > ant["thinking"]["budget_tokens"].as_u64().unwrap());
    }

    #[test]
    fn maps_temperature_with_provider_guardrails() {
        let mut oai = serde_json::json!({ "model": "gpt-4o-mini" });
        apply_openai_temperature(&mut oai, "openai", "gpt-4o-mini", Some(0.4));
        assert_eq!(oai["temperature"], 0.4);

        let mut oai_reason = serde_json::json!({ "model": "o3-mini", "reasoning_effort": "high" });
        apply_openai_temperature(&mut oai_reason, "openai", "o3-mini", Some(0.4));
        assert!(oai_reason.get("temperature").is_none());

        let mut ant_plain = serde_json::json!({ "model": "claude-3-5-sonnet-20241022" });
        apply_anthropic_temperature(&mut ant_plain, Some(1.6));
        assert_eq!(ant_plain["temperature"], 1.0);

        let mut ant_think = serde_json::json!({ "model": "claude-3-7-sonnet", "thinking": { "type": "enabled", "budget_tokens": 4096 } });
        apply_anthropic_temperature(&mut ant_think, Some(0.5));
        assert!(ant_think.get("temperature").is_none());

        let mut gem = serde_json::json!({ "contents": [] });
        apply_gemini_reasoning_effort(&mut gem, "gemini-3.5-flash-lite", Some("low"));
        apply_gemini_temperature(&mut gem, Some(0.7));
        assert_eq!(gem["generationConfig"]["temperature"], 0.7);
        assert_eq!(gem["generationConfig"]["thinkingConfig"]["thinkingBudget"], 1024);
    }

    #[tokio::test]
    async fn aborts_keepalive_only_sse_stream_without_hanging() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 512];
                let _ = sock.read(&mut buf).await;
                let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                let _ = sock.write_all(hdr.as_bytes()).await;
                let ping = ": OPENROUTER PROCESSING\n\n";
                let frame = format!("{:x}\r\n{}\r\n", ping.len(), ping);
                for _ in 0..20 {
                    if sock.write_all(frame.as_bytes()).await.is_err() {
                        break;
                    }
                    let _ = sock.flush().await;
                    tokio::time::sleep(std::time::Duration::from_millis(35)).await;
                }
            }
        });

        let client = reqwest::Client::new();
        let mut res = client
            .get(format!("http://{}", addr))
            .send()
            .await
            .unwrap();
        let mut reader = SseLineReader::default();
        let started = tokio::time::Instant::now();
        let mut last_data_at = started;
        let idle = std::time::Duration::from_millis(160);
        let max_dur = std::time::Duration::from_secs(5);
        let mut got_err: Option<String> = None;

        loop {
            match next_sse_chunk_guarded(&mut res, "openrouter", started, last_data_at, idle, max_dur).await {
                Ok(Some(chunk)) => {
                    for line in reader.push_bytes(&chunk) {
                        if let Some(data) = line.strip_prefix("data:") {
                            if !data.trim().is_empty() {
                                last_data_at = tokio::time::Instant::now();
                            }
                        }
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    got_err = Some(e.to_string());
                    break;
                }
            }
        }
        server.abort();

        let err_msg = got_err.expect("keepalive-only SSE stream must time out cleanly");
        assert!(err_msg.contains("koneksi timeout"), "unexpected error: {}", err_msg);
        assert_eq!(
            crate::router::classify_failover_reason(&err_msg),
            Some("koneksi timeout")
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
