use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    RequestReview,
    Default,
    Auto,
    Turbo,
}

impl Default for PermissionMode {
    fn default() -> Self {
        Self::Default
    }
}

impl PermissionMode {
    pub fn all() -> [Self; 4] {
        [Self::RequestReview, Self::Default, Self::Auto, Self::Turbo]
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RequestReview => "request_review",
            Self::Default => "default",
            Self::Auto => "auto",
            Self::Turbo => "turbo",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::RequestReview => "Request Review",
            Self::Default => "Default",
            Self::Auto => "Auto",
            Self::Turbo => "Turbo",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Self::RequestReview => "Every command requires approval.",
            Self::Default => "Ask before sensitive operations.",
            Self::Auto => "Automatically decide if commands run.",
            Self::Turbo => "Run all commands without restrictions.",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().replace('-', "_").as_str() {
            "request_review" | "review" | "strict" => Some(Self::RequestReview),
            "default" | "standard" | "normal" => Some(Self::Default),
            "auto" | "smart" => Some(Self::Auto),
            "turbo" | "all" | "yes" | "bypass" => Some(Self::Turbo),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillActivation {
    Auto,
    Manual,
}

impl Default for SkillActivation {
    fn default() -> Self {
        Self::Auto
    }
}

impl SkillActivation {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Manual => "Manual",
        }
    }

    pub fn toggle(&self) -> Self {
        match self {
            Self::Auto => Self::Manual,
            Self::Manual => Self::Auto,
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "auto" | "otomatis" | "on" | "true" => Some(Self::Auto),
            "manual" | "command" | "explicit" | "off" | "false" => Some(Self::Manual),
            _ => None,
        }
    }
}

pub fn default_auto_compact() -> bool {
    true
}

pub fn default_compact_threshold_tokens() -> usize {
    64_000
}

pub fn default_notify_on_complete() -> bool {
    true
}

pub fn default_auto_failover() -> bool {
    true
}

pub fn default_reasoning_effort() -> Option<String> {
    Some("high".to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub default_provider: String,
    pub auto_confirm: bool,
    pub permission_mode: PermissionMode,
    pub max_iterations: usize,
    #[serde(default = "default_auto_compact")]
    pub auto_compact: bool,
    #[serde(default = "default_compact_threshold_tokens")]
    pub compact_threshold_tokens: usize,
    /// Optional explicit context window limit in tokens (e.g. 32768 for 32k APIs)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<usize>,
    pub sandbox_shell: bool,
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub temperature: Option<f32>,
    /// Reasoning effort for thinking models ("off", "low", "medium", "high", "xhigh")
    #[serde(default = "default_reasoning_effort")]
    pub reasoning_effort: Option<String>,
    /// Optional multi-step orchestrator mode (off by default to protect free-tier quotas)
    #[serde(default)]
    pub orchestrator_enabled: bool,
    /// Send desktop/terminal notification when a generation completes
    #[serde(default = "default_notify_on_complete")]
    pub notify_on_complete: bool,
    /// Automatically fail over to backup models/providers on rate limit, timeout, or outage
    #[serde(default = "default_auto_failover")]
    pub auto_failover: bool,
    pub language: Option<String>,

    // Groq (Free fast inference)
    pub groq_api_key: Option<String>,
    pub groq_base_url: Option<String>,
    pub groq_model: String,

    // Google Gemini (Free API tier)
    pub gemini_api_key: Option<String>,
    pub gemini_base_url: Option<String>,
    pub gemini_model: String,

    // OpenRouter (Free community models)
    pub openrouter_api_key: Option<String>,
    pub openrouter_base_url: Option<String>,
    pub openrouter_model: String,

    // DeepSeek (V3 / R1 / V4)
    pub deepseek_api_key: Option<String>,
    pub deepseek_base_url: Option<String>,
    pub deepseek_model: String,

    // GitHub Models (Free PAT tier)
    pub github_token: Option<String>,
    pub github_base_url: Option<String>,
    pub github_model: String,

    // SambaNova (Fast Llama-3.3 70B)
    pub sambanova_api_key: Option<String>,
    pub sambanova_base_url: Option<String>,
    pub sambanova_model: String,

    // Mistral NeMo
    pub mistral_api_key: Option<String>,
    pub mistral_base_url: Option<String>,
    pub mistral_model: String,

    // Ollama Local Offline
    pub ollama_base_url: Option<String>,
    pub ollama_model: String,

    // Commercial options (OpenAI & Anthropic)
    pub openai_api_key: Option<String>,
    pub openai_base_url: Option<String>,
    pub openai_model: String,

    pub anthropic_api_key: Option<String>,
    pub anthropic_base_url: Option<String>,
    pub anthropic_model: String,

    // Optional Web Search API (Exa AI for higher-reliability semantic search)
    pub exa_api_key: Option<String>,

    // Custom OpenAI-compatible Providers (e.g. z.ai, cerebras, together, vLLM, LMStudio, etc.)
    pub custom_providers: std::collections::HashMap<String, CustomProviderConfig>,

    // Per-provider models dynamically synced from live `/models` endpoints
    pub synced_models: std::collections::HashMap<String, Vec<String>>,

    // Per-skill activation mode ("auto" or "manual")
    pub skill_modes: std::collections::HashMap<String, SkillActivation>,

    // Recently used models ordered newest-first
    pub recent_models: Vec<RecentModelEntry>,

    // Models explicitly removed by the user from the model selector
    pub hidden_models: Vec<RecentModelEntry>,

    // External MCP servers (`stdio` JSON-RPC 2.0)
    pub mcp_servers: std::collections::BTreeMap<String, crate::mcp::McpServerConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentModelEntry {
    pub provider_id: String,
    pub model_id: String,
}

#[derive(Debug, Clone, Copy)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub base_url: &'static str,
    pub default_model: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct ModelSyncOutcome {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub total_live: usize,
    pub switched_default_to: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomProviderConfig {
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_provider: "groq".to_string(),
            auto_confirm: false,
            permission_mode: PermissionMode::Default,
            max_iterations: 25,
            auto_compact: true,
            compact_threshold_tokens: default_compact_threshold_tokens(),
            context_window: None,
            sandbox_shell: std::env::var("LONTAR_SANDBOX").ok().as_deref() == Some("1"),
            system_prompt: None,
            temperature: None,
            reasoning_effort: default_reasoning_effort(),
            orchestrator_enabled: false,
            notify_on_complete: default_notify_on_complete(),
            auto_failover: default_auto_failover(),
            language: std::env::var("LONTAR_LANG").ok().filter(|s| crate::i18n::UiLang::from_code(s).is_some()),

            groq_api_key: std::env::var("GROQ_API_KEY").ok(),
            groq_base_url: std::env::var("GROQ_BASE_URL").ok(),
            groq_model: "llama-3.3-70b-versatile".to_string(),

            gemini_api_key: std::env::var("GEMINI_API_KEY").ok(),
            gemini_base_url: std::env::var("GEMINI_BASE_URL").ok(),
            gemini_model: "gemini-3.5-flash-lite".to_string(),

            openrouter_api_key: std::env::var("OPENROUTER_API_KEY").ok(),
            openrouter_base_url: std::env::var("OPENROUTER_BASE_URL").ok(),
            openrouter_model: "meta-llama/llama-3.3-70b-instruct:free".to_string(),

            deepseek_api_key: std::env::var("DEEPSEEK_API_KEY").ok(),
            deepseek_base_url: std::env::var("DEEPSEEK_BASE_URL").ok(),
            deepseek_model: "deepseek-flash".to_string(),

            github_token: std::env::var("GITHUB_TOKEN").ok(),
            github_base_url: std::env::var("GITHUB_BASE_URL").ok(),
            github_model: "gpt-4o-mini".to_string(),

            sambanova_api_key: std::env::var("SAMBANOVA_API_KEY").ok(),
            sambanova_base_url: std::env::var("SAMBANOVA_BASE_URL").ok(),
            sambanova_model: "Meta-Llama-3.3-70B-Instruct".to_string(),

            mistral_api_key: std::env::var("MISTRAL_API_KEY").ok(),
            mistral_base_url: std::env::var("MISTRAL_BASE_URL").ok(),
            mistral_model: "mistral-nemo".to_string(),

            ollama_base_url: std::env::var("OLLAMA_HOST").ok().or_else(|| Some("http://localhost:11434/v1".to_string())),
            ollama_model: "llama3.2".to_string(),

            openai_api_key: std::env::var("OPENAI_API_KEY").ok(),
            openai_base_url: std::env::var("OPENAI_BASE_URL").ok(),
            openai_model: "gpt-4o-mini".to_string(),

            anthropic_api_key: std::env::var("ANTHROPIC_API_KEY").ok(),
            anthropic_base_url: std::env::var("ANTHROPIC_BASE_URL").ok(),
            anthropic_model: "claude-3-5-sonnet-20241022".to_string(),

            exa_api_key: std::env::var("EXA_API_KEY").ok(),

            custom_providers: std::collections::HashMap::new(),
            synced_models: std::collections::HashMap::new(),
            skill_modes: std::collections::HashMap::new(),
            recent_models: Vec::new(),
            hidden_models: Vec::new(),
            mcp_servers: std::collections::BTreeMap::new(),
        }
    }
}

impl Config {
    /// Normalize configured reasoning effort ("low", "medium", "high", "xhigh"), or None when off/unset.
    pub fn normalized_reasoning_effort(&self) -> Option<&'static str> {
        match self
            .reasoning_effort
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("low") => Some("low"),
            Some("medium") => Some("medium"),
            Some("high") => Some("high"),
            Some("xhigh") => Some("xhigh"),
            _ => None,
        }
    }

    /// Record a context-window token limit learned dynamically from an API error response.
    pub fn record_learned_context_window(provider: &str, model: &str, limit_tokens: usize) {
        if !(2_048..=4_000_000).contains(&limit_tokens) {
            return;
        }
        let cache = Self::learned_context_cache();
        if let Ok(mut map) = cache.lock() {
            let key = format!(
                "{}:{}",
                Self::canonical_provider_name(provider),
                model.trim().to_ascii_lowercase()
            );
            map.insert(key, limit_tokens);
        }
    }

    pub fn learned_context_window(provider: &str, model: &str) -> Option<usize> {
        let cache = Self::learned_context_cache();
        let map = cache.lock().ok()?;
        let key = format!(
            "{}:{}",
            Self::canonical_provider_name(provider),
            model.trim().to_ascii_lowercase()
        );
        map.get(&key).copied()
    }

    fn learned_context_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, usize>> {
        static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, usize>>> =
            std::sync::OnceLock::new();
        CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
    }

    /// Resolve effective context window (tokens) for a provider/model.
    pub fn effective_context_window(&self, provider: &str, model: &str) -> usize {
        if let Some(learned) = Self::learned_context_window(provider, model) {
            return learned;
        }
        if let Some(explicit) = self.context_window {
            return explicit.max(4_096);
        }
        let m = model.to_ascii_lowercase();
        if m.contains("8k") || m.contains("8192") {
            return 8_192;
        }
        if m.contains("16k") || m.contains("16384") {
            return 16_384;
        }
        if m.contains("32k") || m.contains("32768") || m.contains("gemma2-9b") || m.contains("mixtral-8x7b") {
            return 32_768;
        }
        if m.contains("gemini") {
            return 1_000_000;
        }
        128_000
    }

    /// Effective auto-compact token threshold adapted to the active model's context window.
    pub fn effective_compact_threshold(&self, provider: &str, model: &str) -> usize {
        let cw = self.effective_context_window(provider, model);
        // Reserve ~30% for output tokens, tool schemas, and safety margin
        let safe_input = (cw * 70) / 100;
        self.compact_threshold_tokens.min(safe_input).max(2_000)
    }

    /// Clean configuration defaults without inspecting shell environment variables.
    pub fn default_without_env() -> Self {
        Self {
            default_provider: "groq".to_string(),
            auto_confirm: false,
            permission_mode: PermissionMode::Default,
            max_iterations: 25,
            auto_compact: true,
            compact_threshold_tokens: default_compact_threshold_tokens(),
            context_window: None,
            sandbox_shell: false,
            system_prompt: None,
            temperature: None,
            reasoning_effort: default_reasoning_effort(),
            orchestrator_enabled: false,
            notify_on_complete: default_notify_on_complete(),
            auto_failover: default_auto_failover(),
            language: None,

            groq_api_key: None,
            groq_base_url: None,
            groq_model: "llama-3.3-70b-versatile".to_string(),

            gemini_api_key: None,
            gemini_base_url: None,
            gemini_model: "gemini-3.5-flash-lite".to_string(),

            openrouter_api_key: None,
            openrouter_base_url: None,
            openrouter_model: "meta-llama/llama-3.3-70b-instruct:free".to_string(),

            deepseek_api_key: None,
            deepseek_base_url: None,
            deepseek_model: "deepseek-flash".to_string(),

            github_token: None,
            github_base_url: None,
            github_model: "gpt-4o-mini".to_string(),

            sambanova_api_key: None,
            sambanova_base_url: None,
            sambanova_model: "Meta-Llama-3.3-70B-Instruct".to_string(),

            mistral_api_key: None,
            mistral_base_url: None,
            mistral_model: "mistral-nemo".to_string(),

            ollama_base_url: Some("http://localhost:11434/v1".to_string()),
            ollama_model: "llama3.2".to_string(),

            openai_api_key: None,
            openai_base_url: None,
            openai_model: "gpt-4o-mini".to_string(),

            anthropic_api_key: None,
            anthropic_base_url: None,
            anthropic_model: "claude-3-5-sonnet-20241022".to_string(),

            exa_api_key: None,

            custom_providers: std::collections::HashMap::new(),
            synced_models: std::collections::HashMap::new(),
            skill_modes: std::collections::HashMap::new(),
            recent_models: Vec::new(),
            hidden_models: Vec::new(),
            mcp_servers: std::collections::BTreeMap::new(),
        }
    }

    pub fn normalize_ollama_base_url(raw: &str) -> String {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return "http://localhost:11434/v1".to_string();
        }
        if trimmed.to_lowercase().ends_with("/v1") {
            trimmed.to_string()
        } else {
            format!("{}/v1", trimmed)
        }
    }

    fn parse_persisted_toml(content: &str) -> std::result::Result<Self, toml::de::Error> {
        let table: toml::map::Map<String, toml::Value> = toml::from_str(content)?;
        let mut parsed: Config = toml::from_str(content)?;
        let no_env = Self::default_without_env();

        if !table.contains_key("groq_api_key") {
            parsed.groq_api_key = None;
        }
        if !table.contains_key("groq_base_url") {
            parsed.groq_base_url = None;
        }
        if !table.contains_key("gemini_api_key") {
            parsed.gemini_api_key = None;
        }
        if !table.contains_key("gemini_base_url") {
            parsed.gemini_base_url = None;
        }
        if !table.contains_key("openrouter_api_key") {
            parsed.openrouter_api_key = None;
        }
        if !table.contains_key("openrouter_base_url") {
            parsed.openrouter_base_url = None;
        }
        if !table.contains_key("deepseek_api_key") {
            parsed.deepseek_api_key = None;
        }
        if !table.contains_key("deepseek_base_url") {
            parsed.deepseek_base_url = None;
        }
        if !table.contains_key("github_token") {
            parsed.github_token = None;
        }
        if !table.contains_key("github_base_url") {
            parsed.github_base_url = None;
        }
        if !table.contains_key("sambanova_api_key") {
            parsed.sambanova_api_key = None;
        }
        if !table.contains_key("sambanova_base_url") {
            parsed.sambanova_base_url = None;
        }
        if !table.contains_key("mistral_api_key") {
            parsed.mistral_api_key = None;
        }
        if !table.contains_key("mistral_base_url") {
            parsed.mistral_base_url = None;
        }
        if !table.contains_key("ollama_base_url") {
            parsed.ollama_base_url = no_env.ollama_base_url;
        }
        if !table.contains_key("openai_api_key") {
            parsed.openai_api_key = None;
        }
        if !table.contains_key("openai_base_url") {
            parsed.openai_base_url = None;
        }
        if !table.contains_key("anthropic_api_key") {
            parsed.anthropic_api_key = None;
        }
        if !table.contains_key("anthropic_base_url") {
            parsed.anthropic_base_url = None;
        }
        if !table.contains_key("exa_api_key") {
            parsed.exa_api_key = None;
        }
        if !table.contains_key("language") {
            parsed.language = None;
        }
        Ok(parsed)
    }

    pub fn config_dir() -> PathBuf {
        if let Ok(override_dir) = std::env::var("LONTAR_CONFIG_DIR") {
            if !override_dir.trim().is_empty() {
                return PathBuf::from(override_dir);
            }
        }
        if let Some(proj_dirs) = ProjectDirs::from("id", "lontar", "lontar") {
            proj_dirs.config_dir().to_path_buf()
        } else {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".config").join("lontar")
        }
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&Self::config_path())
    }

    pub fn load_persisted() -> Result<Self> {
        Self::load_persisted_from(&Self::config_path())
    }

    pub fn load_persisted_from(path: &std::path::Path) -> Result<Self> {
        let bak_path = path.with_extension("toml.bak");
        if path.exists() {
            let content = fs::read_to_string(path)
                .with_context(|| format!("Gagal membaca config dari {:?}", path))?;
            match Self::parse_persisted_toml(&content) {
                Ok(parsed) => Ok(parsed),
                Err(parse_err) => {
                    if bak_path.exists() {
                        if let Ok(bak_content) = fs::read_to_string(&bak_path) {
                            if let Ok(bak_parsed) = Self::parse_persisted_toml(&bak_content) {
                                eprintln!(
                                    "⚠️ config.toml rusak ({}), memulihkan dari backup {:?}",
                                    parse_err, bak_path
                                );
                                return Ok(bak_parsed);
                            }
                        }
                    }
                    Err(anyhow::Error::new(parse_err).context("Gagal parse format config.toml"))
                }
            }
        } else if bak_path.exists() {
            let bak_content = fs::read_to_string(&bak_path)
                .with_context(|| format!("Gagal membaca backup config dari {:?}", bak_path))?;
            let restored = Self::parse_persisted_toml(&bak_content)
                .with_context(|| "Gagal parse backup config.toml.bak")?;
            let _ = restored.save_to(path);
            Ok(restored)
        } else {
            Ok(Self::default_without_env())
        }
    }

    pub fn load_from(path: &std::path::Path) -> Result<Self> {
        let mut config = if path.exists() || path.with_extension("toml.bak").exists() {
            Self::load_persisted_from(path)?
        } else {
            let def = Self::default_without_env();
            let _ = def.save_to(path);
            def
        };

        // Environment variables override config file values only when non-empty
        let env_non_empty = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        if let Some(key) = env_non_empty("GROQ_API_KEY") {
            config.groq_api_key = Some(key);
        }
        if let Some(key) = env_non_empty("GEMINI_API_KEY") {
            config.gemini_api_key = Some(key);
        }
        if let Some(key) = env_non_empty("OPENROUTER_API_KEY") {
            config.openrouter_api_key = Some(key);
        }
        if let Some(key) = env_non_empty("DEEPSEEK_API_KEY") {
            config.deepseek_api_key = Some(key);
        }
        if let Some(key) = env_non_empty("GITHUB_TOKEN") {
            config.github_token = Some(key);
        }
        if let Some(key) = env_non_empty("SAMBANOVA_API_KEY") {
            config.sambanova_api_key = Some(key);
        }
        if let Some(key) = env_non_empty("MISTRAL_API_KEY") {
            config.mistral_api_key = Some(key);
        }
        if let Some(url) = env_non_empty("OLLAMA_HOST") {
            config.ollama_base_url = Some(url);
        }
        if let Some(key) = env_non_empty("OPENAI_API_KEY") {
            config.openai_api_key = Some(key);
        }
        if let Some(key) = env_non_empty("ANTHROPIC_API_KEY") {
            config.anthropic_api_key = Some(key);
        }
        if let Some(lang) = env_non_empty("LONTAR_LANG") {
            if let Some(parsed) = crate::i18n::UiLang::from_code(&lang) {
                config.language = Some(parsed.code().to_string());
            }
        }

        Ok(config)
    }

    pub fn effective_language(&self) -> crate::i18n::UiLang {
        self.language
            .as_deref()
            .and_then(crate::i18n::UiLang::from_code)
            .unwrap_or(crate::i18n::UiLang::Id)
    }

    /// Normalize provider aliases into a single canonical ID.
    pub fn canonical_provider_name(provider: &str) -> String {
        match provider.trim().to_lowercase().as_str() {
            "gemini" | "google" => "gemini".to_string(),
            "sambanova" | "samba" => "sambanova".to_string(),
            "anthropic" | "claude" => "anthropic".to_string(),
            "z.ai" | "zai" | "zhipu" | "bigmodel" => "z.ai".to_string(),
            "huggingface" | "hf" => "huggingface".to_string(),
            "nvidia" | "nim" => "nvidia".to_string(),
            "moonshot" | "kimi" => "moonshot".to_string(),
            "xai" | "grok" => "xai".to_string(),
            other => other.to_string(),
        }
    }

    /// Official Base URL and starter model presets so users don't have to hunt URLs manually.
    pub fn preset_provider(name: &str) -> Option<ProviderPreset> {
        let p = Self::canonical_provider_name(name);
        match p.as_str() {
            "deepseek" => Some(ProviderPreset {
                id: "deepseek",
                base_url: "https://api.deepseek.com",
                default_model: "deepseek-flash",
            }),
            "gemini" => Some(ProviderPreset {
                id: "gemini",
                base_url: "https://generativelanguage.googleapis.com",
                default_model: "gemini-3.5-flash-lite",
            }),
            "groq" => Some(ProviderPreset {
                id: "groq",
                base_url: "https://api.groq.com/openai/v1",
                default_model: "llama-3.3-70b-versatile",
            }),
            "openrouter" => Some(ProviderPreset {
                id: "openrouter",
                base_url: "https://openrouter.ai/api/v1",
                default_model: "nvidia/nemotron-3.5-lightning:free",
            }),
            "sambanova" => Some(ProviderPreset {
                id: "sambanova",
                base_url: "https://api.sambanova.ai/v1",
                default_model: "Meta-Llama-3.3-70B-Instruct",
            }),
            "mistral" => Some(ProviderPreset {
                id: "mistral",
                base_url: "https://api.mistral.ai/v1",
                default_model: "mistral-small-latest",
            }),
            "github" => Some(ProviderPreset {
                id: "github",
                base_url: "https://models.inference.ai.azure.com",
                default_model: "gpt-4o-mini",
            }),
            "openai" => Some(ProviderPreset {
                id: "openai",
                base_url: "https://api.openai.com/v1",
                default_model: "gpt-4o-mini",
            }),
            "anthropic" => Some(ProviderPreset {
                id: "anthropic",
                base_url: "https://api.anthropic.com",
                default_model: "claude-3-5-sonnet-20241022",
            }),
            "huggingface" => Some(ProviderPreset {
                id: "huggingface",
                base_url: "https://router.huggingface.co/v1",
                default_model: "meta-llama/Llama-3.1-8B-Instruct",
            }),
            "bytez" => Some(ProviderPreset {
                id: "bytez",
                base_url: "https://api.bytez.com/models/v2/openai/v1",
                default_model: "Qwen/Qwen3-4B",
            }),
            "z.ai" => Some(ProviderPreset {
                id: "z.ai",
                base_url: "https://api.z.ai/api/paas/v4",
                default_model: "glm-4.5-flash",
            }),
            "cerebras" => Some(ProviderPreset {
                id: "cerebras",
                base_url: "https://api.cerebras.ai/v1",
                default_model: "llama3.3-70b",
            }),
            "together" => Some(ProviderPreset {
                id: "together",
                base_url: "https://api.together.xyz/v1",
                default_model: "meta-llama/Llama-3.3-70B-Instruct-Turbo",
            }),
            "nvidia" => Some(ProviderPreset {
                id: "nvidia",
                base_url: "https://integrate.api.nvidia.com/v1",
                default_model: "meta/llama-3.3-70b-instruct",
            }),
            "fireworks" => Some(ProviderPreset {
                id: "fireworks",
                base_url: "https://api.fireworks.ai/inference/v1",
                default_model: "accounts/fireworks/models/llama-v3p3-70b-instruct",
            }),
            "siliconflow" => Some(ProviderPreset {
                id: "siliconflow",
                base_url: "https://api.siliconflow.com/v1",
                default_model: "Qwen/Qwen2.5-7B-Instruct",
            }),
            "deepinfra" => Some(ProviderPreset {
                id: "deepinfra",
                base_url: "https://api.deepinfra.com/v1/openai",
                default_model: "meta-llama/Llama-3.3-70B-Instruct",
            }),
            "hyperbolic" => Some(ProviderPreset {
                id: "hyperbolic",
                base_url: "https://api.hyperbolic.xyz/v1",
                default_model: "meta-llama/Llama-3.3-70B-Instruct",
            }),
            "moonshot" => Some(ProviderPreset {
                id: "moonshot",
                base_url: "https://api.moonshot.ai/v1",
                default_model: "kimi-k2-0711-preview",
            }),
            "xai" => Some(ProviderPreset {
                id: "xai",
                base_url: "https://api.x.ai/v1",
                default_model: "grok-3-mini",
            }),
            _ => None,
        }
    }

    /// Strip trailing full-endpoint suffixes (`/chat/completions`, `/models`) if user copied a cURL URL.
    pub fn normalize_custom_base_url(raw: &str) -> String {
        let mut cleaned = raw.trim().trim_end_matches('/').to_string();
        for suffix in ["/chat/completions", "/completions", "/models"] {
            if cleaned.to_lowercase().ends_with(suffix) {
                let keep = cleaned.len() - suffix.len();
                cleaned.truncate(keep);
                cleaned = cleaned.trim_end_matches('/').to_string();
            }
        }
        cleaned
    }

    /// Detect when a user pasted a web dashboard URL (e.g. `.../api/key`) instead of an API endpoint.
    pub fn looks_like_dashboard_url(raw: &str) -> bool {
        let lower = raw.trim().trim_end_matches('/').to_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return false;
        }
        let is_dashboard_path = lower.ends_with("/api/key")
            || lower.ends_with("/api-keys")
            || lower.ends_with("/api_keys")
            || lower.ends_with("/settings/keys")
            || lower.ends_with("/tokens")
            || lower.ends_with("/keys")
            || lower.ends_with("/dashboard");
        let looks_like_api_host_or_version = lower.contains("://api.")
            || lower.contains("://router.")
            || lower.contains("://integrate.")
            || lower.contains("/v1")
            || lower.contains("/v2")
            || lower.contains("/v4")
            || lower.contains("/openai");
        is_dashboard_path && !looks_like_api_host_or_version
    }

    pub fn is_builtin_provider(provider: &str) -> bool {
        matches!(
            Self::canonical_provider_name(provider).as_str(),
            "groq"
                | "gemini"
                | "openrouter"
                | "deepseek"
                | "github"
                | "sambanova"
                | "mistral"
                | "ollama"
                | "openai"
                | "anthropic"
        )
    }

    pub fn has_configured_provider(&self, provider: &str) -> bool {
        let p = Self::canonical_provider_name(provider);
        p == "ollama"
            || self.get_api_key(&p).is_some()
            || self.custom_providers.contains_key(&p)
    }

    /// Resolve first explicitly configured provider (checking keys & custom providers, skipping unconfigured defaults).
    pub fn first_configured_provider(&self) -> Option<String> {
        let def = Self::canonical_provider_name(&self.default_provider);
        if self.get_api_key(&def).is_some() || self.custom_providers.contains_key(&def) {
            return Some(def);
        }
        for p in [
            "groq",
            "gemini",
            "deepseek",
            "openrouter",
            "sambanova",
            "mistral",
            "github",
            "openai",
            "anthropic",
        ] {
            if self.get_api_key(p).is_some() {
                return Some(p.to_string());
            }
        }
        let mut custom_keys: Vec<String> = self.custom_providers.keys().cloned().collect();
        custom_keys.sort();
        custom_keys.into_iter().next()
    }

    pub fn effective_permission(&self, cli_yes: bool) -> PermissionMode {
        if cli_yes || self.auto_confirm {
            PermissionMode::Turbo
        } else {
            self.permission_mode
        }
    }

    pub fn save(&self) -> Result<()> {
        Self::save_to(self, &Self::config_path())
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)
                .with_context(|| format!("Gagal membuat direktori config {:?}", dir))?;
        }
        let toml_str = toml::to_string_pretty(self)
            .with_context(|| "Gagal serialize config to TOML")?;
        let tmp_path = path.with_extension("toml.tmp");
        fs::write(&tmp_path, &toml_str)
            .with_context(|| format!("Gagal menulis file sementara config ke {:?}", tmp_path))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp_path, path)
            .with_context(|| format!("Gagal menyimpan file config ke {:?}", path))?;
        // Keep backup whenever user has any saved API key or custom provider
        if self.first_configured_provider().is_some() {
            let bak_path = path.with_extension("toml.bak");
            let _ = fs::write(&bak_path, &toml_str);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&bak_path, fs::Permissions::from_mode(0o600));
            }
        }
        Ok(())
    }

    /// Set the saved default model for a built-in or custom provider in memory.
    pub fn set_provider_model_in_memory(&mut self, provider: &str, model: &str) {
        let canonical = Self::canonical_provider_name(provider);
        let m = model.trim();
        if m.is_empty() {
            return;
        }
        match canonical.as_str() {
            "groq" => self.groq_model = m.to_string(),
            "gemini" => self.gemini_model = m.to_string(),
            "openrouter" => self.openrouter_model = m.to_string(),
            "deepseek" => self.deepseek_model = m.to_string(),
            "github" => self.github_model = m.to_string(),
            "sambanova" => self.sambanova_model = m.to_string(),
            "mistral" => self.mistral_model = m.to_string(),
            "ollama" => self.ollama_model = m.to_string(),
            "openai" => self.openai_model = m.to_string(),
            "anthropic" => self.anthropic_model = m.to_string(),
            _ => {
                if let Some(custom) = self.custom_providers.get_mut(&canonical) {
                    custom.model = m.to_string();
                }
            }
        }
    }

    pub fn get_synced_models(&self, provider: &str) -> Option<&Vec<String>> {
        let canonical = Self::canonical_provider_name(provider);
        self.synced_models.get(&canonical)
    }

    /// Replace a provider's active model list with live-fetched models in memory,
    /// returning which models were added/removed and automatically switching the
    /// provider's default model if the previous model is no longer available.
    pub fn sync_provider_models_in_memory(
        &mut self,
        provider: &str,
        live_chat_models: &[String],
        baseline_static_models: &[&str],
    ) -> ModelSyncOutcome {
        let canonical = Self::canonical_provider_name(provider);

        let previous_list: Vec<String> = if let Some(prev) = self.synced_models.get(&canonical) {
            prev.clone()
        } else {
            let mut base: Vec<String> = baseline_static_models.iter().map(|s| s.to_string()).collect();
            let current = self.get_model(&canonical);
            if !current.is_empty()
                && current != "default-model"
                && !base.iter().any(|x| x.eq_ignore_ascii_case(&current))
            {
                base.push(current);
            }
            base
        };

        let mut dedup_live: Vec<String> = Vec::new();
        for m in live_chat_models {
            let trimmed = m.trim();
            if !trimmed.is_empty() && !dedup_live.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
                dedup_live.push(trimmed.to_string());
            }
        }

        let added: Vec<String> = dedup_live
            .iter()
            .filter(|m| !previous_list.iter().any(|p| p.eq_ignore_ascii_case(m)))
            .cloned()
            .collect();

        let removed: Vec<String> = previous_list
            .iter()
            .filter(|p| !dedup_live.iter().any(|m| m.eq_ignore_ascii_case(p)))
            .cloned()
            .collect();

        self.synced_models.insert(canonical.clone(), dedup_live.clone());

        // Prune stale recent entries and unhide newly synced models for this provider
        self.recent_models.retain(|r| {
            Self::canonical_provider_name(&r.provider_id) != canonical
                || dedup_live.iter().any(|lm| lm.eq_ignore_ascii_case(&r.model_id))
        });
        self.hidden_models.retain(|h| {
            Self::canonical_provider_name(&h.provider_id) != canonical
                || !dedup_live.iter().any(|lm| lm.eq_ignore_ascii_case(&h.model_id))
        });

        let current_model = self.get_model(&canonical);
        let switched_default_to = if !dedup_live.is_empty()
            && !dedup_live.iter().any(|m| m.eq_ignore_ascii_case(&current_model))
        {
            if let Some(best) = crate::provider::pick_preferred_chat_model(&dedup_live) {
                self.set_provider_model_in_memory(&canonical, &best);
                self.record_recent_model_in_memory(&canonical, &best);
                Some(best)
            } else {
                None
            }
        } else {
            None
        };

        ModelSyncOutcome {
            added,
            removed,
            total_live: dedup_live.len(),
            switched_default_to,
        }
    }

    pub fn sync_provider_models(
        &mut self,
        provider: &str,
        live_chat_models: &[String],
        baseline_static_models: &[&str],
    ) -> Result<ModelSyncOutcome> {
        let outcome = self.sync_provider_models_in_memory(provider, live_chat_models, baseline_static_models);
        self.save()?;
        Ok(outcome)
    }

    /// Record a `(provider, model)` at index 0 of `recent_models` (newest-first, max 8 entries).
    pub fn record_recent_model_in_memory(&mut self, provider: &str, model: &str) -> bool {
        let canonical = Self::canonical_provider_name(provider);
        let trimmed = model.trim();
        if trimmed.is_empty() || trimmed == "default-model" {
            return false;
        }
        self.hidden_models.retain(|h| {
            !(Self::canonical_provider_name(&h.provider_id) == canonical
                && h.model_id.eq_ignore_ascii_case(trimmed))
        });
        if let Some(first) = self.recent_models.first() {
            if Self::canonical_provider_name(&first.provider_id) == canonical
                && first.model_id == trimmed
            {
                return false;
            }
        }
        self.recent_models.retain(|r| {
            !(Self::canonical_provider_name(&r.provider_id) == canonical
                && r.model_id.eq_ignore_ascii_case(trimmed))
        });
        self.recent_models.insert(
            0,
            RecentModelEntry {
                provider_id: canonical,
                model_id: trimmed.to_string(),
            },
        );
        self.recent_models.truncate(8);
        true
    }

    pub fn record_recent_model_and_save(&mut self, provider: &str, model: &str) -> Result<bool> {
        let changed = self.record_recent_model_in_memory(provider, model);
        if changed {
            self.save()?;
        }
        Ok(changed)
    }

    pub fn is_model_hidden(&self, provider: &str, model: &str) -> bool {
        let canonical = Self::canonical_provider_name(provider);
        let trimmed = model.trim();
        self.hidden_models.iter().any(|h| {
            Self::canonical_provider_name(&h.provider_id) == canonical
                && h.model_id.eq_ignore_ascii_case(trimmed)
        })
    }

    /// Update active default_provider and model in memory without touching disk.
    pub fn activate_provider_in_memory(&mut self, provider: &str, model: Option<&str>) {
        let canonical = Self::canonical_provider_name(provider);
        self.default_provider = canonical.clone();
        if let Some(m) = model {
            self.set_provider_model_in_memory(&canonical, m);
        }
        let active_model = self.get_model(&canonical);
        self.record_recent_model_in_memory(&canonical, &active_model);
    }

    /// Persist active default_provider and model cleanly to disk so restarts preserve user choice.
    pub fn activate_provider_and_save(&mut self, provider: &str, model: Option<&str>) -> Result<()> {
        self.activate_provider_in_memory(provider, model);
        self.save()
    }

    pub fn set_value(&mut self, key: &str, value: &str) -> Result<()> {
        self.set_value_in_memory(key, value)?;
        self.save()
    }

    pub fn set_value_in_memory(&mut self, key: &str, value: &str) -> Result<()> {
        let trimmed = value.trim();
        let opt_val = || -> Option<String> {
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };

        match key {
            "default_provider" => self.default_provider = Self::canonical_provider_name(trimmed),
            "auto_confirm" => {
                let b = trimmed.parse().unwrap_or(false);
                self.auto_confirm = b;
                if b {
                    self.permission_mode = PermissionMode::Turbo;
                } else if self.permission_mode == PermissionMode::Turbo {
                    self.permission_mode = PermissionMode::Default;
                }
            }
            "permission_mode" | "permissions" => {
                let parsed = PermissionMode::from_str_loose(trimmed).ok_or_else(|| {
                    anyhow::anyhow!(
                        "Permission '{}' tidak valid. Pilih: request_review, default, auto, atau turbo.",
                        trimmed
                    )
                })?;
                self.permission_mode = parsed;
                self.auto_confirm = parsed == PermissionMode::Turbo;
            }
            "max_iterations" => self.max_iterations = trimmed.parse().unwrap_or(25),
            "auto_compact" => {
                self.auto_compact = matches!(trimmed.to_lowercase().as_str(), "true" | "1" | "on" | "yes");
            }
            "compact_threshold_tokens" => {
                if let Ok(n) = trimmed.parse::<usize>() {
                    self.compact_threshold_tokens = n.max(2000);
                }
            }
            "context_window" => {
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") || trimmed.eq_ignore_ascii_case("none") {
                    self.context_window = None;
                } else {
                    let n = trimmed.parse::<usize>().map_err(|_| {
                        anyhow::anyhow!("context_window '{}' tidak valid. Contoh: 32768 atau auto.", trimmed)
                    })?;
                    self.context_window = Some(n.max(4096));
                }
            }
            "sandbox_shell" => {
                self.sandbox_shell = matches!(trimmed.to_lowercase().as_str(), "true" | "1" | "on" | "yes");
            }
            "system_prompt" => {
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("default") {
                    self.system_prompt = None;
                } else {
                    self.system_prompt = Some(trimmed.to_string());
                }
            }
            "temperature" | "temp" => {
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("default") {
                    self.temperature = None;
                } else {
                    let t = trimmed.parse::<f32>().map_err(|_| {
                        anyhow::anyhow!("Temperature '{}' tidak valid. Gunakan angka 0.0 sampai 2.0.", trimmed)
                    })?;
                    if !(0.0..=2.0).contains(&t) {
                        anyhow::bail!("Temperature harus berada di rentang 0.0 sampai 2.0.");
                    }
                    self.temperature = Some(t);
                }
            }
            "reasoning_effort" | "reasoning" => {
                match trimmed.to_ascii_lowercase().as_str() {
                    "" | "off" | "none" | "default" => self.reasoning_effort = None,
                    "low" | "medium" | "high" | "xhigh" => {
                        self.reasoning_effort = Some(trimmed.to_ascii_lowercase());
                    }
                    _ => anyhow::bail!(
                        "Reasoning effort '{}' tidak valid. Pilihan: off, low, medium, high, xhigh.",
                        trimmed
                    ),
                }
            }
            "orchestrator_enabled" | "orchestrator" => {
                match trimmed.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => self.orchestrator_enabled = true,
                    "false" | "0" | "no" | "off" => self.orchestrator_enabled = false,
                    _ => anyhow::bail!(
                        "Nilai orchestrator_enabled '{}' tidak valid. Gunakan true/false.",
                        trimmed
                    ),
                }
            }
            "notify_on_complete" | "notify" => {
                match trimmed.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => self.notify_on_complete = true,
                    "false" | "0" | "no" | "off" => self.notify_on_complete = false,
                    _ => anyhow::bail!(
                        "Nilai notify_on_complete '{}' tidak valid. Gunakan true/false.",
                        trimmed
                    ),
                }
            }
            "auto_failover" | "failover" => {
                match trimmed.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => self.auto_failover = true,
                    "false" | "0" | "no" | "off" => self.auto_failover = false,
                    _ => anyhow::bail!(
                        "Nilai auto_failover '{}' tidak valid. Gunakan true/false.",
                        trimmed
                    ),
                }
            }
            "language" | "lang" | "bahasa" => {
                if trimmed.is_empty() {
                    self.language = None;
                } else {
                    let parsed = crate::i18n::UiLang::from_code(trimmed).ok_or_else(|| {
                        anyhow::anyhow!(
                            "Bahasa '{}' tidak valid. Pilihan: id, en, zh, es, hi, ar, pt, ru, ja, fr, de, ko.",
                            trimmed
                        )
                    })?;
                    self.language = Some(parsed.code().to_string());
                }
            }

            "groq_api_key" => self.groq_api_key = opt_val(),
            "groq_model" => self.groq_model = trimmed.to_string(),
            "groq_base_url" => self.groq_base_url = opt_val(),

            "gemini_api_key" => self.gemini_api_key = opt_val(),
            "gemini_model" => self.gemini_model = trimmed.to_string(),
            "gemini_base_url" => self.gemini_base_url = opt_val(),

            "openrouter_api_key" => self.openrouter_api_key = opt_val(),
            "openrouter_model" => self.openrouter_model = trimmed.to_string(),
            "openrouter_base_url" => self.openrouter_base_url = opt_val(),

            "deepseek_api_key" => self.deepseek_api_key = opt_val(),
            "deepseek_model" => self.deepseek_model = trimmed.to_string(),
            "deepseek_base_url" => self.deepseek_base_url = opt_val(),

            "github_token" => self.github_token = opt_val(),
            "github_model" => self.github_model = trimmed.to_string(),
            "github_base_url" => self.github_base_url = opt_val(),

            "sambanova_api_key" => self.sambanova_api_key = opt_val(),
            "sambanova_model" => self.sambanova_model = trimmed.to_string(),
            "sambanova_base_url" => self.sambanova_base_url = opt_val(),

            "mistral_api_key" => self.mistral_api_key = opt_val(),
            "mistral_model" => self.mistral_model = trimmed.to_string(),
            "mistral_base_url" => self.mistral_base_url = opt_val(),

            "ollama_base_url" => self.ollama_base_url = opt_val(),
            "ollama_model" => self.ollama_model = trimmed.to_string(),

            "openai_api_key" => self.openai_api_key = opt_val(),
            "openai_model" => self.openai_model = trimmed.to_string(),
            "openai_base_url" => self.openai_base_url = opt_val(),

            "anthropic_api_key" => self.anthropic_api_key = opt_val(),
            "anthropic_model" => self.anthropic_model = trimmed.to_string(),
            "anthropic_base_url" => self.anthropic_base_url = opt_val(),

            "exa_api_key" | "exa" => self.exa_api_key = opt_val(),

            _ => {
                // Support dynamic `<custom_provider>_{api_key,model,base_url}` updates
                let handled = if let Some(prefix) = key.strip_suffix("_api_key") {
                    let p = Self::canonical_provider_name(prefix);
                    if let Some(custom) = self.custom_providers.get_mut(&p) {
                        custom.api_key = opt_val();
                        true
                    } else {
                        false
                    }
                } else if let Some(prefix) = key.strip_suffix("_model") {
                    let p = Self::canonical_provider_name(prefix);
                    if let Some(custom) = self.custom_providers.get_mut(&p) {
                        custom.model = trimmed.to_string();
                        true
                    } else {
                        false
                    }
                } else if let Some(prefix) = key.strip_suffix("_base_url") {
                    let p = Self::canonical_provider_name(prefix);
                    if let Some(custom) = self.custom_providers.get_mut(&p) {
                        custom.base_url = trimmed.to_string();
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };

                if !handled {
                    anyhow::bail!("Key config '{}' tidak dikenali. Pilihan: default_provider, permission_mode, auto_confirm, exa_api_key, groq_api_key, gemini_api_key, openrouter_api_key, deepseek_api_key, github_token, sambanova_api_key, mistral_api_key, ollama_base_url, openai_api_key, anthropic_api_key, atau <custom>_model / <custom>_api_key.", key);
                }
            }
        }
        Ok(())
    }

    pub fn get_api_key(&self, provider: &str) -> Option<String> {
        let p = Self::canonical_provider_name(provider);
        let non_empty = |opt: &Option<String>| opt.clone().filter(|s| !s.trim().is_empty());

        if Self::is_builtin_provider(&p) {
            return match p.as_str() {
                "groq" => non_empty(&self.groq_api_key),
                "gemini" => non_empty(&self.gemini_api_key),
                "openrouter" => non_empty(&self.openrouter_api_key),
                "deepseek" => non_empty(&self.deepseek_api_key),
                "github" => non_empty(&self.github_token),
                "sambanova" => non_empty(&self.sambanova_api_key),
                "mistral" => non_empty(&self.mistral_api_key),
                "ollama" => Some("ollama_local".to_string()),
                "openai" => non_empty(&self.openai_api_key),
                "anthropic" => non_empty(&self.anthropic_api_key),
                _ => None,
            }
            .or_else(|| self.custom_providers.get(&p).and_then(|c| non_empty(&c.api_key)));
        }

        self.custom_providers.get(&p).and_then(|c| non_empty(&c.api_key))
    }

    pub fn get_model(&self, provider: &str) -> String {
        let p = Self::canonical_provider_name(provider);
        if Self::is_builtin_provider(&p) {
            return match p.as_str() {
                "groq" => self.groq_model.clone(),
                "gemini" => self.gemini_model.clone(),
                "openrouter" => self.openrouter_model.clone(),
                "deepseek" => self.deepseek_model.clone(),
                "github" => self.github_model.clone(),
                "sambanova" => self.sambanova_model.clone(),
                "mistral" => self.mistral_model.clone(),
                "ollama" => self.ollama_model.clone(),
                "openai" => self.openai_model.clone(),
                "anthropic" => self.anthropic_model.clone(),
                _ => "default-model".to_string(),
            };
        }
        if let Some(custom) = self.custom_providers.get(&p) {
            return custom.model.clone();
        }
        "default-model".to_string()
    }

    pub fn get_base_url(&self, provider: &str) -> Option<String> {
        let p = Self::canonical_provider_name(provider);
        match p.as_str() {
            "groq" => self.groq_base_url.clone().or_else(|| Some("https://api.groq.com/openai/v1".to_string())),
            "gemini" => self.gemini_base_url.clone().or_else(|| Some("https://generativelanguage.googleapis.com".to_string())),
            "openrouter" => self.openrouter_base_url.clone().or_else(|| Some("https://openrouter.ai/api/v1".to_string())),
            "deepseek" => self.deepseek_base_url.clone().or_else(|| Some("https://api.deepseek.com".to_string())),
            "github" => self.github_base_url.clone().or_else(|| Some("https://models.inference.ai.azure.com".to_string())),
            "sambanova" => self.sambanova_base_url.clone().or_else(|| Some("https://api.sambanova.ai/v1".to_string())),
            "mistral" => self.mistral_base_url.clone().or_else(|| Some("https://api.mistral.ai/v1".to_string())),
            "ollama" => self.ollama_base_url.clone().or_else(|| Some("http://localhost:11434/v1".to_string())),
            "openai" => self.openai_base_url.clone().or_else(|| Some("https://api.openai.com/v1".to_string())),
            "anthropic" => self.anthropic_base_url.clone().or_else(|| Some("https://api.anthropic.com".to_string())),
            _ => self.custom_providers.get(&p).map(|c| c.base_url.clone()),
        }
    }

    pub fn set_custom_provider_in_memory(&mut self, name: &str, base_url: &str, api_key: Option<&str>, model: &str) {
        let key = Self::canonical_provider_name(name);
        let entry = CustomProviderConfig {
            name: key.clone(),
            base_url: base_url.trim().to_string(),
            api_key: api_key.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            model: model.trim().to_string(),
        };
        self.custom_providers.insert(key.clone(), entry);
        self.record_recent_model_in_memory(&key, model);
    }

    /// Remove stored API credentials, custom endpoint definition, synced models, and recent history for a provider.
    pub fn disconnect_provider_in_memory(&mut self, provider: &str) -> Result<bool> {
        let canonical = Self::canonical_provider_name(provider);
        let mut removed = false;

        match canonical.as_str() {
            "groq" => if self.groq_api_key.take().is_some() { removed = true; },
            "gemini" => if self.gemini_api_key.take().is_some() { removed = true; },
            "openrouter" => if self.openrouter_api_key.take().is_some() { removed = true; },
            "deepseek" => if self.deepseek_api_key.take().is_some() { removed = true; },
            "github" => if self.github_token.take().is_some() { removed = true; },
            "sambanova" => if self.sambanova_api_key.take().is_some() { removed = true; },
            "mistral" => if self.mistral_api_key.take().is_some() { removed = true; },
            "ollama" => if self.ollama_base_url.take().is_some() { removed = true; },
            "openai" => if self.openai_api_key.take().is_some() { removed = true; },
            "anthropic" => if self.anthropic_api_key.take().is_some() { removed = true; },
            _ => {}
        }

        if self.custom_providers.remove(&canonical).is_some() {
            removed = true;
        }
        if self.synced_models.remove(&canonical).is_some() {
            removed = true;
        }

        let prev_recent = self.recent_models.len();
        self.recent_models
            .retain(|r| Self::canonical_provider_name(&r.provider_id) != canonical);
        if self.recent_models.len() != prev_recent {
            removed = true;
        }

        if self.default_provider.eq_ignore_ascii_case(&canonical) {
            self.default_provider = self
                .first_configured_provider()
                .unwrap_or_else(|| "groq".to_string());
        }

        Ok(removed)
    }

    pub fn disconnect_provider(&mut self, provider: &str) -> Result<bool> {
        let removed = self.disconnect_provider_in_memory(provider)?;
        self.save()?;
        Ok(removed)
    }

    /// Remove a single AI model from `recent_models`, `synced_models`, or hide static/custom fallback entries.
    pub fn remove_model_in_memory(&mut self, provider: &str, model: &str) -> Result<bool> {
        let canonical = Self::canonical_provider_name(provider);
        let trimmed = model.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Nama model tidak boleh kosong");
        }

        let mut removed = false;
        let prev_recent = self.recent_models.len();
        self.recent_models.retain(|r| {
            !(Self::canonical_provider_name(&r.provider_id) == canonical
                && r.model_id.eq_ignore_ascii_case(trimmed))
        });
        if self.recent_models.len() != prev_recent {
            removed = true;
        }

        let mut remaining_first: Option<String> = None;
        if let Some(list) = self.synced_models.get_mut(&canonical) {
            let prev = list.len();
            list.retain(|m| !m.eq_ignore_ascii_case(trimmed));
            if list.len() != prev {
                removed = true;
            }
            remaining_first = list.first().cloned();
            if list.is_empty() {
                self.synced_models.remove(&canonical);
            }
        }

        let custom_matched = self
            .custom_providers
            .get(&canonical)
            .map(|c| c.model.eq_ignore_ascii_case(trimmed))
            .unwrap_or(false);
        if custom_matched {
            if let Some(ref next_m) = remaining_first {
                if let Some(custom) = self.custom_providers.get_mut(&canonical) {
                    custom.model = next_m.clone();
                }
            }
            removed = true;
        }

        let needs_hide = Self::is_builtin_provider(&canonical) || (custom_matched && remaining_first.is_none());
        if needs_hide && !self.is_model_hidden(&canonical, trimmed) {
            self.hidden_models.push(RecentModelEntry {
                provider_id: canonical.clone(),
                model_id: trimmed.to_string(),
            });
            removed = true;
        }

        if self.get_model(&canonical).eq_ignore_ascii_case(trimmed) {
            if let Some(next_m) = remaining_first {
                self.set_provider_model_in_memory(&canonical, &next_m);
            }
        }

        Ok(removed)
    }

    pub fn remove_model(&mut self, provider: &str, model: &str) -> Result<bool> {
        let removed = self.remove_model_in_memory(provider, model)?;
        self.save()?;
        Ok(removed)
    }

    pub fn set_custom_provider(&mut self, name: &str, base_url: &str, api_key: Option<&str>, model: &str) -> Result<()> {
        self.set_custom_provider_in_memory(name, base_url, api_key, model);
        self.save()
    }

    pub fn get_skill_mode(&self, name: &str) -> SkillActivation {
        let key = name.trim().to_lowercase();
        self.skill_modes.get(&key).copied().unwrap_or(SkillActivation::Auto)
    }

    pub fn set_skill_mode_in_memory(&mut self, name: &str, mode: SkillActivation) {
        let key = name.trim().to_lowercase();
        if !key.is_empty() {
            self.skill_modes.insert(key, mode);
        }
    }

    pub fn set_skill_mode_and_save(&mut self, name: &str, mode: SkillActivation) -> Result<()> {
        self.set_skill_mode_in_memory(name, mode);
        self.save()
    }
}
