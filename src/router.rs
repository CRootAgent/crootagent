use anyhow::Result;
use async_trait::async_trait;
use colored::Colorize;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::config::Config;
use crate::provider::{
    create_provider, fetch_remote_models, is_likely_chat_model, provider_supports_video,
    provider_supports_vision, rank_chat_models, FailoverInfo, LlmProvider, ProviderResponse,
    StreamDeltaCallback, TokenUsage,
};
use crate::session::ChatMessage;
use crate::tools::ToolDefinition;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointHealthState {
    Ready,
    QuotaExhausted,
    Unavailable,
    AuthError,
    NetworkError,
}

impl EndpointHealthState {
    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Ready => "● Tersedia",
            Self::QuotaExhausted => "⚠ Limit/Habis",
            Self::Unavailable => "✖ Model 404",
            Self::AuthError => "✖ Key Invalid",
            Self::NetworkError => "⚠ Gangguan",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModelHealthEntry {
    pub provider: String,
    pub model: String,
    pub state: EndpointHealthState,
    pub last_message: Option<String>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub requests: u64,
    pub consecutive_failures: u32,
    pub cooldown_until: Option<std::time::Instant>,
}

#[derive(Debug, Default)]
pub struct HealthRegistry {
    pub entries: HashMap<(String, String), ModelHealthEntry>,
}

impl HealthRegistry {
    pub fn record_success(&mut self, provider: &str, model: &str, usage: Option<&TokenUsage>) {
        let key = (Config::canonical_provider_name(provider), model.trim().to_string());
        let entry = self.entries.entry(key.clone()).or_insert_with(|| ModelHealthEntry {
            provider: key.0,
            model: key.1,
            state: EndpointHealthState::Ready,
            last_message: None,
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            requests: 0,
            consecutive_failures: 0,
            cooldown_until: None,
        });
        entry.state = EndpointHealthState::Ready;
        entry.last_message = Some("OK".to_string());
        entry.consecutive_failures = 0;
        entry.cooldown_until = None;
        entry.requests += 1;
        if let Some(u) = usage {
            entry.prompt_tokens += u.prompt_tokens;
            entry.completion_tokens += u.completion_tokens;
            entry.total_tokens += u.total_tokens;
        }
    }

    pub fn record_failure(&mut self, provider: &str, model: &str, err_msg: &str) -> u32 {
        let state = classify_health_error(err_msg);
        let key = (Config::canonical_provider_name(provider), model.trim().to_string());
        let entry = self.entries.entry(key.clone()).or_insert_with(|| ModelHealthEntry {
            provider: key.0,
            model: key.1,
            state: state.clone(),
            last_message: None,
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            requests: 0,
            consecutive_failures: 0,
            cooldown_until: None,
        });
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        let hard_failure = matches!(state, EndpointHealthState::AuthError | EndpointHealthState::Unavailable)
            || is_account_exhausted_error(err_msg);
        let cooldown_secs = if hard_failure {
            180
        } else if entry.consecutive_failures >= 2 {
            match state {
                EndpointHealthState::QuotaExhausted => {
                    extract_retry_after_secs(err_msg).unwrap_or(30).clamp(15, 60)
                }
                EndpointHealthState::NetworkError => 30,
                _ => 0,
            }
        } else {
            // Single transient glitch (slow prefill timeout / momentary 429 / 5xx):
            // do not lock out the user's chosen provider on the very next step.
            0
        };
        let cooldown_until = if cooldown_secs > 0 {
            Some(std::time::Instant::now() + std::time::Duration::from_secs(cooldown_secs))
        } else {
            None
        };
        entry.state = state;
        entry.cooldown_until = cooldown_until;
        let compact: String = err_msg.chars().take(90).collect();
        entry.last_message = Some(compact);
        entry.requests += 1;
        entry.consecutive_failures
    }

    pub fn is_in_cooldown(&self, provider: &str, model: &str) -> bool {
        let key = (Config::canonical_provider_name(provider), model.trim().to_string());
        self.entries
            .get(&key)
            .and_then(|e| e.cooldown_until)
            .map(|until| std::time::Instant::now() < until)
            .unwrap_or(false)
    }

    pub fn is_auth_error(&self, provider: &str, model: &str) -> bool {
        let key = (Config::canonical_provider_name(provider), model.trim().to_string());
        self.entries
            .get(&key)
            .map(|e| e.state == EndpointHealthState::AuthError)
            .unwrap_or(false)
    }

    pub fn status_for(&self, provider: &str, model: &str) -> Option<EndpointHealthState> {
        let key = (Config::canonical_provider_name(provider), model.trim().to_string());
        self.entries.get(&key).map(|e| e.state.clone())
    }

    pub fn totals(&self) -> TokenUsage {
        let mut sum = TokenUsage::default();
        for e in self.entries.values() {
            sum.prompt_tokens += e.prompt_tokens;
            sum.completion_tokens += e.completion_tokens;
            sum.total_tokens += e.total_tokens;
        }
        sum
    }

    pub fn snapshot(&self) -> Vec<ModelHealthEntry> {
        let mut list: Vec<ModelHealthEntry> = self.entries.values().cloned().collect();
        list.sort_by(|a, b| a.provider.cmp(&b.provider).then(a.model.cmp(&b.model)));
        list
    }
}

/// Parse an explicit HTTP status code (e.g. `HTTP 429`, `status 402`, `(404)`) without colliding
/// with arbitrary digits inside JSON request IDs, timestamps, or token counts.
pub fn extract_http_status(err_msg: &str) -> Option<u16> {
    let lower = err_msg.to_ascii_lowercase();
    for marker in ["http ", "http/", "status ", "status:", "status="] {
        let mut search = lower.as_str();
        while let Some(idx) = search.find(marker) {
            let after = &search[idx + marker.len()..];
            let trimmed = if marker == "http/" {
                // Skip HTTP/1.1 or HTTP/2 version token before status code
                after
                    .split_once(char::is_whitespace)
                    .map(|(_, rest)| rest.trim_start())
                    .unwrap_or("")
            } else {
                after.trim_start()
            };
            let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.len() == 3 {
                if let Ok(code) = digits.parse::<u16>() {
                    if (400..=599).contains(&code) {
                        return Some(code);
                    }
                }
            }
            search = &search[idx + marker.len()..];
        }
    }
    None
}

/// Extract Retry-After seconds from either `[retry_after=Ns]` header tag or provider message text.
pub fn extract_retry_after_secs(err_msg: &str) -> Option<u64> {
    let lower = err_msg.to_ascii_lowercase();
    if let Some(pos) = lower.find("[retry_after=") {
        let rest = &lower[pos + "[retry_after=".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(s) = digits.parse::<u64>() {
            if s > 0 {
                return Some(s.clamp(1, 120));
            }
        }
    }
    for marker in ["try again in ", "retry after ", "retry in ", "wait "] {
        if let Some(pos) = lower.find(marker) {
            let rest = lower[pos + marker.len()..].trim_start();
            let num_str: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let unit_rest = rest[num_str.len()..].trim_start();
            if let Ok(val) = num_str.parse::<f64>() {
                if val.is_finite() && val > 0.0 {
                    if unit_rest.starts_with("ms") {
                        return Some(((val / 1000.0).ceil() as u64).clamp(1, 120));
                    }
                    if unit_rest.starts_with('s') {
                        return Some((val.ceil() as u64).clamp(1, 120));
                    }
                }
            }
        }
    }
    None
}

/// Extract a short, sanitized snippet of the provider's actual HTTP status and error message
/// so failover notices explain *why* the switch happened instead of hiding it.
pub fn extract_provider_error_snippet(err_msg: &str) -> Option<String> {
    let status = extract_http_status(err_msg);
    let json_msg = err_msg.find('{').and_then(|start| {
        serde_json::from_str::<serde_json::Value>(&err_msg[start..])
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .or_else(|| v.get("message"))
                    .or_else(|| v.get("detail"))
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string())
            })
    });
    let raw_detail = json_msg.unwrap_or_else(|| {
        let stripped = if let Some(idx) = err_msg.find("): ") {
            &err_msg[idx + 3..]
        } else if let Some(idx) = err_msg.find("]: ") {
            &err_msg[idx + 3..]
        } else {
            err_msg
        };
        stripped.to_string()
    });
    let clean: String = raw_detail
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(88)
        .collect();
    match (status, clean.is_empty()) {
        (Some(code), false) => Some(format!("HTTP {}: {}", code, clean)),
        (Some(code), true) => Some(format!("HTTP {}", code)),
        (None, false) => Some(clean),
        (None, true) => None,
    }
}

pub fn format_failover_reason_with_detail(base_reason: &str, err_msg: &str) -> String {
    match extract_provider_error_snippet(err_msg) {
        Some(detail) if !detail.eq_ignore_ascii_case(base_reason) => {
            format!("{} [{}]", base_reason, detail)
        }
        _ => base_reason.to_string(),
    }
}

pub fn classify_health_error(err_msg: &str) -> EndpointHealthState {
    let lower = err_msg.to_lowercase();
    let status = extract_http_status(err_msg);
    if matches!(status, Some(401 | 403))
        || lower.contains("unauthorized")
        || lower.contains("unauthenticated")
        || lower.contains("invalid api key")
        || lower.contains("api_key_invalid")
        || lower.contains("belum diset")
    {
        EndpointHealthState::AuthError
    } else if is_model_unavailable_error(err_msg) {
        EndpointHealthState::Unavailable
    } else if is_account_exhausted_error(err_msg) || is_transient_rate_limit_error(err_msg) {
        EndpointHealthState::QuotaExhausted
    } else {
        EndpointHealthState::NetworkError
    }
}

#[derive(Debug, Clone)]
pub struct ProviderSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub default_model: &'static str,
    pub is_free: bool,
    pub env_var: &'static str,
    pub base_url: &'static str,
}

pub const SUPPORTED_PROVIDERS: &[ProviderSpec] = &[
    ProviderSpec {
        id: "groq",
        display_name: "Groq Cloud (Fast Llama 3.3 70B)",
        default_model: "llama-3.3-70b-versatile",
        is_free: true,
        env_var: "GROQ_API_KEY",
        base_url: "https://api.groq.com/openai/v1",
    },
    ProviderSpec {
        id: "gemini",
        display_name: "Google Gemini 3.5 Flash-Lite (Free API)",
        default_model: "gemini-3.5-flash-lite",
        is_free: true,
        env_var: "GEMINI_API_KEY",
        base_url: "https://generativelanguage.googleapis.com",
    },
    ProviderSpec {
        id: "openrouter",
        display_name: "OpenRouter Free Models (:free)",
        default_model: "meta-llama/llama-3.3-70b-instruct:free",
        is_free: true,
        env_var: "OPENROUTER_API_KEY",
        base_url: "https://openrouter.ai/api/v1",
    },
    ProviderSpec {
        id: "deepseek",
        display_name: "DeepSeek (V4.1 Flash / V4 Pro / R1)",
        default_model: "deepseek-flash",
        is_free: true,
        env_var: "DEEPSEEK_API_KEY",
        base_url: "https://api.deepseek.com",
    },
    ProviderSpec {
        id: "github",
        display_name: "GitHub Models (Free Tier via PAT)",
        default_model: "gpt-4o-mini",
        is_free: true,
        env_var: "GITHUB_TOKEN",
        base_url: "https://models.inference.ai.azure.com",
    },
    ProviderSpec {
        id: "sambanova",
        display_name: "SambaNova Cloud (Llama 3.3 70B Free)",
        default_model: "Meta-Llama-3.3-70B-Instruct",
        is_free: true,
        env_var: "SAMBANOVA_API_KEY",
        base_url: "https://api.sambanova.ai/v1",
    },
    ProviderSpec {
        id: "mistral",
        display_name: "Mistral NeMo / Small",
        default_model: "mistral-nemo",
        is_free: true,
        env_var: "MISTRAL_API_KEY",
        base_url: "https://api.mistral.ai/v1",
    },
    ProviderSpec {
        id: "ollama",
        display_name: "Ollama Local (100% Free & Offline)",
        default_model: "llama3.2",
        is_free: true,
        env_var: "OLLAMA_HOST",
        base_url: "http://localhost:11434/v1",
    },
    ProviderSpec {
        id: "openai",
        display_name: "OpenAI GPT-4o / gpt-4o-mini",
        default_model: "gpt-4o-mini",
        is_free: false,
        env_var: "OPENAI_API_KEY",
        base_url: "https://api.openai.com/v1",
    },
    ProviderSpec {
        id: "anthropic",
        display_name: "Anthropic Claude 3.5 Sonnet",
        default_model: "claude-3-5-sonnet-20241022",
        is_free: false,
        env_var: "ANTHROPIC_API_KEY",
        base_url: "https://api.anthropic.com",
    },
];

/// Returns true when the error is a transient rate-limit / RPM / TPM / concurrency burst
/// (HTTP 429) where a short backoff retry on the primary provider is worthwhile before failing over.
pub fn is_transient_rate_limit_error(err_msg: &str) -> bool {
    if is_account_exhausted_error(err_msg) {
        return false;
    }
    let status = extract_http_status(err_msg);
    if status == Some(429) {
        return true;
    }
    let lower = err_msg.to_lowercase();
    lower.contains("rate_limit")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || lower.contains("requests per minute")
        || lower.contains("tokens per minute")
        || lower.contains("concurrency limit")
        || lower.contains("resource_exhausted")
        || lower.contains("quota exceeded")
        || lower.contains("free usage limit reached")
        || lower.contains("limit reached")
}

/// Returns true when the upstream server has a temporary 5xx / overload hiccup.
pub fn is_transient_server_error(err_msg: &str) -> bool {
    let status = extract_http_status(err_msg);
    if matches!(status, Some(500 | 502 | 503 | 529)) {
        return true;
    }
    let lower = err_msg.to_lowercase();
    lower.contains("overloaded")
        || lower.contains("service unavailable")
        || lower.contains("temporarily unavailable")
        || lower.contains("bad gateway")
        || lower.contains("internal server error")
        || lower.contains("at capacity")
}

/// Return human-readable failover reason if an error indicates account exhaustion, rate limit,
/// timeout, network failure, unavailable model, or upstream server outage.
/// Returns None for missing credentials / invalid API keys (401/403) or HTTP 400 validation errors.
pub fn classify_failover_reason(err_msg: &str) -> Option<&'static str> {
    let lower = err_msg.to_lowercase();
    let status = extract_http_status(err_msg);

    // Missing or invalid credentials should be reported directly rather than hidden behind a different provider.
    if status == Some(401)
        || (status == Some(403) && !is_account_exhausted_error(err_msg))
        || lower.contains("belum diset")
        || lower.contains("unauthorized")
        || lower.contains("unauthenticated")
        || lower.contains("api_key_invalid")
        || lower.contains("invalid api key")
        || lower.contains("invalid_api_key")
        || lower.contains("api key not valid")
        || lower.contains("authentication failed")
    {
        return None;
    }

    if is_account_exhausted_error(err_msg) {
        return Some("saldo/kuota habis");
    }

    if is_transient_rate_limit_error(err_msg) {
        return Some("rate limit sementara (RPM/TPM)");
    }

    if matches!(status, Some(408 | 504))
        || lower.contains("timed out")
        || lower.contains("timeout")
    {
        return Some("koneksi timeout");
    }

    if lower.contains("connection reset")
        || lower.contains("connection refused")
        || lower.contains("error sending request")
        || lower.contains("broken pipe")
        || lower.contains("failed to lookup address")
        || lower.contains("dns error")
    {
        return Some("koneksi terputus atau gangguan jaringan");
    }

    if is_model_unavailable_error(err_msg) {
        return Some("model tidak ditemukan atau tidak tersedia");
    }

    if is_transient_server_error(err_msg) {
        return Some("server penyedia sedang gangguan/padat");
    }

    None
}

/// Returns true when the entire account/billing balance on a provider is depleted,
/// so retrying the same provider or alternate models on it wouldn't help.
pub fn is_account_exhausted_error(err_msg: &str) -> bool {
    let status = extract_http_status(err_msg);
    if status == Some(402) {
        return true;
    }
    let lower = err_msg.to_lowercase();
    lower.contains("insufficient balance")
        || lower.contains("insufficient_balance")
        || lower.contains("insufficient_quota")
        || lower.contains("insufficient quota")
        || lower.contains("insufficient credit")
        || lower.contains("insufficient_credits")
        || lower.contains("out of credits")
        || lower.contains("credit balance is too low")
        || lower.contains("exceeded your current quota")
        || lower.contains("billing")
        || lower.contains("monthly quota")
        || lower.contains("daily quota")
        || lower.contains("out of tokens")
        || lower.contains("free_limit")
        || lower.contains("free limit")
}

/// Returns true when the specific model ID was rejected (404 / deprecated / unknown),
/// making live `/models` discovery on the same provider worthwhile.
pub fn is_model_unavailable_error(err_msg: &str) -> bool {
    let status = extract_http_status(err_msg);
    if matches!(status, Some(404 | 410)) {
        return true;
    }
    let lower = err_msg.to_lowercase();
    lower.contains("model_not_found")
        || lower.contains("model not found")
        || lower.contains("does not exist")
        || lower.contains("deprecated")
        || lower.contains("decommissioned")
        || lower.contains("retired")
        || lower.contains("no endpoints found")
}

/// Alternate chat models within the same provider when a specific model hits TPM/RPM or is unavailable.
pub fn fallback_models_for_provider(provider: &str, current_model: &str) -> Vec<String> {
    let p = Config::canonical_provider_name(provider);
    let pool: &[&str] = match p.as_str() {
        "gemini" => &[
            "gemini-3.5-flash-lite",
            "gemini-3.5-flash",
            "gemini-3.8-flash",
            "gemini-flash-latest",
            "gemini-2.5-flash-lite",
        ],
        "deepseek" => &["deepseek-flash", "deepseek-chat", "deepseek-v4-pro", "deepseek-reasoner"],
        "groq" => &[
            "llama-3.3-70b-versatile",
            "llama-3.1-8b-instant",
            "openai/gpt-oss-120b",
        ],
        "openrouter" => &[
            "nvidia/nemotron-3.5-lightning:free",
            "meta-llama/llama-3.3-70b-instruct:free",
            "google/gemma-4-26b-a4b-it:free",
            "deepseek/deepseek-r1:free",
            "openrouter/free",
        ],
        "z.ai" => &["glm-4.5-flash", "glm-4.7-flash"],
        "sambanova" => &["Meta-Llama-3.3-70B-Instruct", "Qwen2.5-72B-Instruct"],
        "cerebras" => &["llama3.3-70b", "llama-3.3-70b", "llama3.1-8b"],
        "mistral" => &["mistral-small-latest", "mistral-nemo"],
        _ => &[],
    };

    pool.iter()
        .filter(|&&m| !m.eq_ignore_ascii_case(current_model))
        .map(|&m| m.to_string())
        .collect()
}

pub struct PlaceholderProvider {
    pub provider_id: String,
    pub model_name: String,
}

#[async_trait]
impl LlmProvider for PlaceholderProvider {
    fn name(&self) -> &'static str {
        "placeholder"
    }

    fn model(&self) -> &str {
        &self.model_name
    }

    async fn chat(
        &self,
        _messages: &[ChatMessage],
        _tools: &[ToolDefinition],
    ) -> Result<ProviderResponse> {
        anyhow::bail!(
            "API key untuk '{}' belum diset. Gunakan /config set {}_api_key <KEY> atau /model ollama",
            self.provider_id,
            self.provider_id
        )
    }
}

pub type RouterProgressCallback = Arc<dyn Fn(String) + Send + Sync>;

pub struct LlmRouter {
    primary_provider: Arc<dyn LlmProvider>,
    primary_name: String,
    active_target: Mutex<Option<(String, String, Arc<dyn LlmProvider>, bool)>>,
    config: Config,
    pub quiet: bool,
    pub health: Arc<Mutex<HealthRegistry>>,
    pub progress_handler: Option<RouterProgressCallback>,
    pub retry_delay_ms: u64,
}

impl LlmRouter {
    pub fn new(provider_name: &str, model_override: Option<&str>, config: &Config) -> Result<Self> {
        Self::with_health(provider_name, model_override, config, Arc::new(Mutex::new(HealthRegistry::default())))
    }

    pub fn with_health(
        provider_name: &str,
        model_override: Option<&str>,
        config: &Config,
        health: Arc<Mutex<HealthRegistry>>,
    ) -> Result<Self> {
        let canonical = Config::canonical_provider_name(provider_name);
        let model = model_override
            .map(|m| m.to_string())
            .unwrap_or_else(|| config.get_model(&canonical));

        let primary: Arc<dyn LlmProvider> = match create_provider(&canonical, model_override, config) {
            Ok(p) => p,
            Err(_) => Arc::new(PlaceholderProvider {
                provider_id: canonical.clone(),
                model_name: model,
            }),
        };

        Ok(Self {
            primary_provider: primary,
            primary_name: canonical,
            active_target: Mutex::new(None),
            config: config.clone(),
            quiet: false,
            health,
            progress_handler: None,
            retry_delay_ms: 1500,
        })
    }

    fn record_active_target(
        &self,
        provider: &str,
        model: &str,
        client: Arc<dyn LlmProvider>,
        permanent: bool,
    ) {
        if let Ok(mut guard) = self.active_target.lock() {
            *guard = Some((provider.to_string(), model.to_string(), client, permanent));
        }
    }

    fn current_target(&self) -> (String, String, Arc<dyn LlmProvider>) {
        if let Ok(mut guard) = self.active_target.lock() {
            if let Some((ref p, ref m, ref arc, permanent)) = *guard {
                let primary_in_cooldown = self
                    .health
                    .lock()
                    .map(|reg| reg.is_in_cooldown(&self.primary_name, self.primary_provider.model()))
                    .unwrap_or(false);
                if permanent || primary_in_cooldown {
                    return (p.clone(), m.clone(), arc.clone());
                }
                // Primary cooled down: automatically return to user's preferred primary provider.
                *guard = None;
            }
        }
        (
            self.primary_name.clone(),
            self.primary_provider.model().to_string(),
            self.primary_provider.clone(),
        )
    }

    fn emit_progress(&self, msg: String) {
        if let Some(cb) = &self.progress_handler {
            cb(msg);
        }
    }

    pub fn update_provider(&mut self, provider_name: &str, model_override: Option<&str>, config: &Config) {
        self.config = config.clone();
        let canonical = Config::canonical_provider_name(provider_name);
        self.primary_name = canonical.clone();
        let model = model_override
            .map(|m| m.to_string())
            .unwrap_or_else(|| config.get_model(&canonical));

        self.primary_provider = match create_provider(&canonical, model_override, config) {
            Ok(p) => p,
            Err(_) => Arc::new(PlaceholderProvider {
                provider_id: canonical,
                model_name: model,
            }),
        };
        if let Ok(mut guard) = self.active_target.lock() {
            *guard = None;
        }
    }

    /// Build ordered failover candidates across user-configured models & providers only:
    /// 1. Alternate models on the same provider (unless account balance is depleted)
    /// 2. User-configured custom providers (z.ai, cerebras, etc.)
    /// 3. User-configured built-in providers with API keys set
    pub fn build_candidates(&self, err_msg: &str) -> Vec<(String, String)> {
        self.build_candidates_for_messages(err_msg, false)
    }

    pub fn build_candidates_for_messages(&self, err_msg: &str, has_media: bool) -> Vec<(String, String)> {
        let mut seen = HashSet::new();
        let primary_model = self.primary_provider.model().to_string();
        seen.insert((self.primary_name.to_lowercase(), primary_model.to_lowercase()));

        let mut candidates = Vec::new();
        let mut push_candidate = |prov: String, mdl: String| {
            let key = (prov.to_lowercase(), mdl.to_lowercase());
            if !mdl.trim().is_empty() && seen.insert(key) {
                candidates.push((prov, mdl));
            }
        };

        // 1. Same-provider alternate models (prefer synced live models if user ran `/models fetch`, else static defaults)
        if !is_account_exhausted_error(err_msg) && self.config.has_configured_provider(&self.primary_name) {
            if let Some(synced) = self.config.get_synced_models(&self.primary_name) {
                for live_model in synced
                    .iter()
                    .filter(|m| is_likely_chat_model(m) && !m.eq_ignore_ascii_case(&primary_model))
                    .take(4)
                {
                    push_candidate(self.primary_name.clone(), live_model.clone());
                }
            } else {
                for alt_model in fallback_models_for_provider(&self.primary_name, &primary_model).into_iter().take(3) {
                    push_candidate(self.primary_name.clone(), alt_model);
                }
            }
        }

        // 2. Other user-configured custom providers (sorted for deterministic behavior)
        let mut custom_keys: Vec<String> = self.config.custom_providers.keys().cloned().collect();
        custom_keys.sort();
        for key in custom_keys {
            if key != self.primary_name.to_lowercase() {
                if let Some(custom) = self.config.custom_providers.get(&key) {
                    push_candidate(key, custom.model.clone());
                }
            }
        }

        // 3. Other built-in providers that have API keys configured
        let builtin_with_keys = [
            "gemini",
            "deepseek",
            "groq",
            "openrouter",
            "sambanova",
            "mistral",
            "github",
            "openai",
            "anthropic",
        ];
        for p in builtin_with_keys {
            if p != self.primary_name.to_lowercase() && self.config.get_api_key(p).is_some() {
                push_candidate(p.to_string(), self.config.get_model(p));
            }
        }

        // 4. Local Ollama only if explicitly synced or selected
        if self.primary_name.to_lowercase() != "ollama" && self.config.get_synced_models("ollama").is_some() {
            push_candidate("ollama".to_string(), self.config.get_model("ollama"));
        }

        if has_media {
            // Prioritize video-native -> vision-capable -> text-only metadata fallback
            candidates.sort_by_key(|(prov, mdl)| {
                if provider_supports_video(prov) {
                    0u8
                } else if provider_supports_vision(prov, mdl) {
                    1u8
                } else {
                    2u8
                }
            });
        }

        candidates
    }

    async fn call_with_optional_stream(
        provider: &dyn LlmProvider,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        on_delta: Option<&StreamDeltaCallback>,
        emitted: &Arc<AtomicBool>,
    ) -> Result<ProviderResponse> {
        let had_prior_output = emitted.swap(false, Ordering::SeqCst);
        if let Some(cb) = on_delta {
            if had_prior_output {
                cb(crate::provider::StreamDelta::Reset);
            }
            let cb_owned = cb.clone();
            let flag = emitted.clone();
            let wrapped: StreamDeltaCallback = Arc::new(move |delta| {
                if !matches!(delta, crate::provider::StreamDelta::Reset) {
                    flag.store(true, Ordering::SeqCst);
                }
                cb_owned(delta);
            });
            provider.chat_stream(messages, tools, Some(&wrapped)).await
        } else {
            provider.chat(messages, tools).await
        }
    }

    async fn try_dynamic_model_discovery(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        already_tried: &mut HashSet<(String, String)>,
        reason: &str,
        on_delta: Option<&StreamDeltaCallback>,
        emitted: &Arc<AtomicBool>,
    ) -> Result<Option<ProviderResponse>> {
        let lang = self.config.effective_language();
        self.emit_progress(crate::i18n::fmt_discovering_models(lang, &self.primary_name));
        let base_url = self.config.get_base_url(&self.primary_name);
        let api_key = self.config.get_api_key(&self.primary_name);
        let Ok(remote_models) = fetch_remote_models(&self.primary_name, base_url.as_deref(), api_key.as_deref()).await else {
            return Ok(None);
        };

        let ranked_chat = rank_chat_models(&remote_models);
        let discovered_list = if ranked_chat.is_empty() {
            None
        } else {
            Some(ranked_chat.clone())
        };

        for remote_mdl in ranked_chat.into_iter().take(3) {
            let key = (self.primary_name.to_lowercase(), remote_mdl.to_lowercase());
            if !already_tried.insert(key) {
                continue;
            }
            self.emit_progress(crate::i18n::fmt_failover_trying(lang, &self.primary_name, &remote_mdl));
            if let Ok(prov) = create_provider(&self.primary_name, Some(&remote_mdl), &self.config) {
                match Self::call_with_optional_stream(prov.as_ref(), messages, tools, on_delta, emitted).await {
                    Ok(mut resp) => {
                        self.record_active_target(&self.primary_name, &remote_mdl, prov.clone(), true);
                        if let Ok(mut reg) = self.health.lock() {
                            reg.record_success(&self.primary_name, &remote_mdl, resp.usage.as_ref());
                        }
                        resp.failover = Some(FailoverInfo {
                            from_provider: self.primary_name.clone(),
                            from_model: self.primary_provider.model().to_string(),
                            to_provider: self.primary_name.clone(),
                            to_model: remote_mdl,
                            reason: reason.to_string(),
                            discovered_models: discovered_list,
                        });
                        return Ok(Some(resp));
                    }
                    Err(e) => {
                        let e_msg = e.to_string();
                        if !emitted.load(Ordering::SeqCst)
                            && crate::agent::Agent::is_context_overflow_error(&e_msg)
                        {
                            self.record_active_target(&self.primary_name, &remote_mdl, prov.clone(), true);
                            return Err(e);
                        }
                        if let Ok(mut reg) = self.health.lock() {
                            reg.record_failure(&self.primary_name, &remote_mdl, &e_msg);
                        }
                        if emitted.load(Ordering::SeqCst) {
                            return Err(e);
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    async fn execute_with_failover(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        on_delta: Option<&StreamDeltaCallback>,
    ) -> Result<ProviderResponse> {
        let emitted = Arc::new(AtomicBool::new(false));
        let (active_prov_name, active_model_name, active_client) = self.current_target();
        match Self::call_with_optional_stream(
            active_client.as_ref(),
            messages,
            tools,
            on_delta,
            &emitted,
        )
        .await
        {
            Ok(resp) => {
                if let Ok(mut reg) = self.health.lock() {
                    reg.record_success(&active_prov_name, &active_model_name, resp.usage.as_ref());
                }
                Ok(resp)
            }
            Err(mut e) => {
                let mut err_msg = e.to_string();
                // Let Agent's 32k context-overflow recovery prune/compact & retry first
                // instead of marking a healthy small-context endpoint as failed.
                if crate::agent::Agent::is_context_overflow_error(&err_msg) {
                    return Err(e);
                }

                // Never stitch half of a streamed answer onto another model's output
                if emitted.load(Ordering::SeqCst) {
                    if let Ok(mut reg) = self.health.lock() {
                        reg.record_failure(&active_prov_name, &active_model_name, &err_msg);
                    }
                    return Err(e);
                }

                // Short retry on transient RPM/TPM 429 or temporary 5xx hiccup before abandoning
                // the user's preferred provider (skip retry when Retry-After > 8s to stay responsive).
                let is_transient =
                    is_transient_rate_limit_error(&err_msg) || is_transient_server_error(&err_msg);
                if is_transient {
                    let retry_after = extract_retry_after_secs(&err_msg);
                    let should_retry_now = retry_after.map(|s| s <= 8).unwrap_or(true);
                    if should_retry_now {
                        let wait = retry_after
                            .map(std::time::Duration::from_secs)
                            .unwrap_or_else(|| std::time::Duration::from_millis(self.retry_delay_ms));
                        let wait_secs = (wait.as_secs_f32()).max(0.5);
                        self.emit_progress(format!(
                            "Rate limit/gangguan sementara di {}:{}, mencoba ulang dalam {:.1}s...",
                            active_prov_name, active_model_name, wait_secs
                        ));
                        tokio::time::sleep(wait).await;
                        match Self::call_with_optional_stream(
                            active_client.as_ref(),
                            messages,
                            tools,
                            on_delta,
                            &emitted,
                        )
                        .await
                        {
                            Ok(resp) => {
                                if let Ok(mut reg) = self.health.lock() {
                                    reg.record_success(
                                        &active_prov_name,
                                        &active_model_name,
                                        resp.usage.as_ref(),
                                    );
                                }
                                return Ok(resp);
                            }
                            Err(retry_err) => {
                                err_msg = retry_err.to_string();
                                e = retry_err;
                                if crate::agent::Agent::is_context_overflow_error(&err_msg)
                                    || emitted.load(Ordering::SeqCst)
                                {
                                    return Err(e);
                                }
                            }
                        }
                    }
                }

                let primary_consecutive_failures = if let Ok(mut reg) = self.health.lock() {
                    reg.record_failure(&active_prov_name, &active_model_name, &err_msg)
                } else {
                    1
                };

                if !self.config.auto_failover {
                    return Err(e);
                }

                let Some(base_reason) = classify_failover_reason(&err_msg) else {
                    return Err(e);
                };
                let detailed_reason = format_failover_reason_with_detail(base_reason, &err_msg);
                let is_permanent_switch = is_model_unavailable_error(&err_msg);
                let should_stick_fallback = is_permanent_switch
                    || is_account_exhausted_error(&err_msg)
                    || primary_consecutive_failures >= 2;

                if !self.quiet {
                    eprintln!(
                        "{}",
                        format!(
                            "⚠️ Model '{}' ({}) {}. Memulai auto-switch...",
                            active_model_name,
                            active_prov_name,
                            detailed_reason
                        )
                        .yellow()
                        .bold()
                    );
                }

                const MAX_FAILOVER_BUDGET: std::time::Duration = std::time::Duration::from_secs(90);
                const MAX_FAILOVER_CANDIDATES: usize = 5;
                let failover_started = std::time::Instant::now();
                let mut candidates_attempted: usize = 0;
                let mut tried = HashSet::new();
                tried.insert((
                    active_prov_name.to_lowercase(),
                    active_model_name.to_lowercase(),
                ));
                tried.insert((
                    self.primary_name.to_lowercase(),
                    self.primary_provider.model().to_lowercase(),
                ));

                let already_synced = self.config.get_synced_models(&self.primary_name).is_some();
                if is_permanent_switch
                    && !already_synced
                    && self.config.has_configured_provider(&self.primary_name)
                {
                    if let Some(resp) = self
                        .try_dynamic_model_discovery(
                            messages,
                            tools,
                            &mut tried,
                            &detailed_reason,
                            on_delta,
                            &emitted,
                        )
                        .await?
                    {
                        return Ok(resp);
                    }
                }

                let has_media = messages.iter().any(|m| !m.attachments.is_empty());
                let raw_candidates = self.build_candidates_for_messages(&err_msg, has_media);
                let all_candidates: Vec<(String, String)> = {
                    let mut ready = Vec::new();
                    let mut cooled_non_auth = Vec::new();
                    if let Ok(reg) = self.health.lock() {
                        for cand in raw_candidates {
                            if reg.is_auth_error(&cand.0, &cand.1) {
                                continue;
                            }
                            if reg.is_in_cooldown(&cand.0, &cand.1) {
                                cooled_non_auth.push(cand);
                            } else {
                                ready.push(cand);
                            }
                        }
                    } else {
                        ready = raw_candidates;
                    }
                    if ready.is_empty() {
                        cooled_non_auth.into_iter().take(2).collect()
                    } else {
                        ready
                    }
                };
                let (same_prov, other_prov): (Vec<_>, Vec<_>) = if has_media {
                    (all_candidates, Vec::new())
                } else {
                    all_candidates
                        .into_iter()
                        .partition(|(p, _)| p.eq_ignore_ascii_case(&self.primary_name))
                };

                for (fb_prov, fb_mdl) in same_prov {
                    if candidates_attempted >= MAX_FAILOVER_CANDIDATES
                        || failover_started.elapsed() >= MAX_FAILOVER_BUDGET
                    {
                        anyhow::bail!(
                            "Auto-failover melampaui batas waktu ({}s / {} kandidat); error utama: {}",
                            MAX_FAILOVER_BUDGET.as_secs(),
                            candidates_attempted,
                            err_msg
                        );
                    }
                    if !tried.insert((fb_prov.to_lowercase(), fb_mdl.to_lowercase())) {
                        continue;
                    }
                    candidates_attempted += 1;
                    self.emit_progress(format!(
                        "Failover ({}): {} -> {} ({})",
                        detailed_reason, active_prov_name, fb_prov, fb_mdl
                    ));
                    if let Ok(provider) = create_provider(&fb_prov, Some(&fb_mdl), &self.config) {
                        match Self::call_with_optional_stream(provider.as_ref(), messages, tools, on_delta, &emitted).await {
                            Ok(mut resp) => {
                                if should_stick_fallback {
                                    self.record_active_target(&fb_prov, &fb_mdl, provider.clone(), is_permanent_switch);
                                }
                                if let Ok(mut reg) = self.health.lock() {
                                    reg.record_success(&fb_prov, &fb_mdl, resp.usage.as_ref());
                                }
                                resp.failover = Some(FailoverInfo {
                                    from_provider: active_prov_name.clone(),
                                    from_model: active_model_name.clone(),
                                    to_provider: fb_prov,
                                    to_model: fb_mdl,
                                    reason: detailed_reason.clone(),
                                    discovered_models: None,
                                });
                                return Ok(resp);
                            }
                            Err(fb_err) => {
                                let fb_err_msg = fb_err.to_string();
                                if !emitted.load(Ordering::SeqCst)
                                    && crate::agent::Agent::is_context_overflow_error(&fb_err_msg)
                                {
                                    self.record_active_target(&fb_prov, &fb_mdl, provider.clone(), is_permanent_switch);
                                    return Err(fb_err);
                                }
                                if let Ok(mut reg) = self.health.lock() {
                                    reg.record_failure(&fb_prov, &fb_mdl, &fb_err_msg);
                                }
                                if emitted.load(Ordering::SeqCst) {
                                    return Err(fb_err);
                                }
                            }
                        }
                    }
                }

                if is_permanent_switch
                    && already_synced
                    && self.config.has_configured_provider(&self.primary_name)
                {
                    if let Some(resp) = self
                        .try_dynamic_model_discovery(
                            messages,
                            tools,
                            &mut tried,
                            &detailed_reason,
                            on_delta,
                            &emitted,
                        )
                        .await?
                    {
                        return Ok(resp);
                    }
                }

                for (fb_prov, fb_mdl) in other_prov {
                    if candidates_attempted >= MAX_FAILOVER_CANDIDATES
                        || failover_started.elapsed() >= MAX_FAILOVER_BUDGET
                    {
                        anyhow::bail!(
                            "Auto-failover melampaui batas waktu ({}s / {} kandidat); error utama: {}",
                            MAX_FAILOVER_BUDGET.as_secs(),
                            candidates_attempted,
                            err_msg
                        );
                    }
                    candidates_attempted += 1;
                    self.emit_progress(format!(
                        "Failover ({}): {} -> {} ({})",
                        detailed_reason, active_prov_name, fb_prov, fb_mdl
                    ));
                    if !self.quiet {
                        eprintln!(
                            "{}",
                            format!("🔄 Auto-switch mencoba {}:{}...", fb_prov, fb_mdl).cyan()
                        );
                    }
                    if let Ok(provider) = create_provider(&fb_prov, Some(&fb_mdl), &self.config) {
                        match Self::call_with_optional_stream(provider.as_ref(), messages, tools, on_delta, &emitted).await {
                            Ok(mut resp) => {
                                if should_stick_fallback {
                                    self.record_active_target(&fb_prov, &fb_mdl, provider.clone(), is_permanent_switch);
                                }
                                if let Ok(mut reg) = self.health.lock() {
                                    reg.record_success(&fb_prov, &fb_mdl, resp.usage.as_ref());
                                }
                                if !self.quiet {
                                    eprintln!(
                                        "{}",
                                        format!("✅ Auto-switch berhasil ke {} ({})!", fb_prov, fb_mdl)
                                            .green()
                                            .bold()
                                    );
                                }
                                resp.failover = Some(FailoverInfo {
                                    from_provider: active_prov_name.clone(),
                                    from_model: active_model_name.clone(),
                                    to_provider: fb_prov,
                                    to_model: fb_mdl,
                                    reason: detailed_reason.clone(),
                                    discovered_models: None,
                                });
                                return Ok(resp);
                            }
                            Err(fb_err) => {
                                let fb_err_msg = fb_err.to_string();
                                if !emitted.load(Ordering::SeqCst)
                                    && crate::agent::Agent::is_context_overflow_error(&fb_err_msg)
                                {
                                    self.record_active_target(&fb_prov, &fb_mdl, provider.clone(), is_permanent_switch);
                                    return Err(fb_err);
                                }
                                if let Ok(mut reg) = self.health.lock() {
                                    reg.record_failure(&fb_prov, &fb_mdl, &fb_err_msg);
                                }
                                if !self.quiet {
                                    eprintln!(
                                        "{}",
                                        format!("❌ Candidate {}:{} gagal: {}", fb_prov, fb_mdl, fb_err)
                                            .dimmed()
                                    );
                                }
                                if emitted.load(Ordering::SeqCst) {
                                    return Err(fb_err);
                                }
                            }
                        }
                    }
                }

                Err(e)
            }
        }
    }
}

#[async_trait]
impl LlmProvider for LlmRouter {
    fn name(&self) -> &'static str {
        "lontar-router"
    }

    fn active_provider_name(&self) -> &str {
        &self.primary_name
    }

    fn model(&self) -> &str {
        self.primary_provider.model()
    }

    fn active_model_pair(&self) -> (String, String) {
        if let Ok(guard) = self.active_target.lock() {
            if let Some((ref p, ref m, _, _)) = *guard {
                return (p.clone(), m.clone());
            }
        }
        (self.primary_name.clone(), self.primary_provider.model().to_string())
    }

    async fn chat(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<ProviderResponse> {
        self.execute_with_failover(messages, tools, None).await
    }

    async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        on_delta: Option<&StreamDeltaCallback>,
    ) -> Result<ProviderResponse> {
        self.execute_with_failover(messages, tools, on_delta).await
    }
}
