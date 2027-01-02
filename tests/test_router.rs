use lontar::agent::Agent;
use lontar::diff::DiffViewer;
use lontar::router::SUPPORTED_PROVIDERS;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

#[test]
fn test_supported_providers_list() {
    assert_eq!(SUPPORTED_PROVIDERS.len(), 10);

    let free_providers: Vec<_> = SUPPORTED_PROVIDERS.iter().filter(|p| p.is_free).collect();
    assert_eq!(free_providers.len(), 8);

    let ids: Vec<&str> = free_providers.iter().map(|p| p.id).collect();
    assert!(!ids.contains(&"lontar-free"));
    assert!(ids.contains(&"groq"));
    assert!(ids.contains(&"gemini"));
    assert!(ids.contains(&"openrouter"));
    assert!(ids.contains(&"deepseek"));
    assert!(ids.contains(&"github"));
    assert!(ids.contains(&"sambanova"));
    assert!(ids.contains(&"mistral"));
    assert!(ids.contains(&"ollama"));
}

#[test]
fn test_diff_viewer_render() {
    let old = "fn main() {\n    let a = 1;\n    println!(\"{}\", a);\n}";
    let new = "fn main() {\n    let a = 42;\n    println!(\"{}\", a);\n}";

    let diff_output = DiffViewer::render_diff(Path::new("main.rs"), old, new);
    assert!(diff_output.contains("DIFF PREVIEW: main.rs"));
    assert!(diff_output.contains("let a = 1;"));
    assert!(diff_output.contains("let a = 42;"));
}

#[test]
fn test_process_inline_mentions() {
    let dir = tempdir().expect("tempdir failed");
    let file_path = dir.path().join("catatan.txt");
    fs::write(&file_path, "Catatan rahasia algoritma").unwrap();

    let mention_str = format!("Tolong analisa file @{}", file_path.to_str().unwrap());
    let processed = Agent::process_inline_mentions(&mention_str);

    assert!(processed.contains("Konten File"));
    assert!(processed.contains("Catatan rahasia algoritma"));
}

#[test]
fn test_format_api_error_simplification() {
    use lontar::tui::format_api_error;

    // 401 Unauthorized with raw JSON
    let raw_gemini_401 = r#"Error dari Google Gemini API (HTTP 401 Unauthorized): { "error": { "code": 401, "message": "API key not valid. Please pass a valid API key.", "status": "UNAUTHENTICATED" } }"#;
    let formatted = format_api_error(raw_gemini_401);
    assert_eq!(formatted, "✖ Gemini: API key tidak valid atau salah (HTTP 401)");

    // 429 Quota
    let raw_groq_429 = "Groq API error HTTP 429: Resource exhausted / rate limit reached for model llama-3.3-70b";
    let formatted_groq = format_api_error(raw_groq_429);
    assert_eq!(formatted_groq, "✖ Groq: Kuota habis atau batas rate limit tercapai (HTTP 429)");

    // 404 Model not found
    let raw_404 = "OpenRouter error: model_not_found 'xyz' does not exist";
    let formatted_404 = format_api_error(raw_404);
    assert_eq!(formatted_404, "✖ OpenRouter: Model tidak ditemukan / tidak tersedia di tier ini (HTTP 404)");

    // 403 Forbidden
    let raw_403 = "HTTP 403: permission_denied country, region, or territory not supported";
    let formatted_403 = format_api_error(raw_403);
    assert!(formatted_403.contains("Wilayah/negara tidak didukung"));

    // Explicit provider error mentioning "google" in body must NOT misattribute to Gemini
    let raw_bytez_html = "Provider bytez mengembalikan halaman web HTML (HTTP 401), bukan JSON API. Pastikan Base URL benar. <!-- google login -->";
    let formatted_bytez = format_api_error(raw_bytez_html);
    assert!(!formatted_bytez.contains("Gemini"), "Must not blame Gemini: {}", formatted_bytez);
    assert!(formatted_bytez.contains("HTML") || formatted_bytez.contains("Base URL"));
}

#[test]
fn test_resolve_char_with_shift_and_symbols() {
    use crossterm::event::{KeyCode, KeyModifiers};
    use lontar::tui::resolve_char_with_shift;

    // Shift + '/' -> '?'
    assert_eq!(resolve_char_with_shift(KeyCode::Char('/'), KeyModifiers::SHIFT), Some('?'));

    // Shift + '1' -> '!'
    assert_eq!(resolve_char_with_shift(KeyCode::Char('1'), KeyModifiers::SHIFT), Some('!'));

    // Shift + 'a' -> 'A'
    assert_eq!(resolve_char_with_shift(KeyCode::Char('a'), KeyModifiers::SHIFT), Some('A'));

    // Normal '/' -> '/'
    assert_eq!(resolve_char_with_shift(KeyCode::Char('/'), KeyModifiers::NONE), Some('/'));

    // Already shifted '?' -> '?'
    assert_eq!(resolve_char_with_shift(KeyCode::Char('?'), KeyModifiers::NONE), Some('?'));
    assert_eq!(resolve_char_with_shift(KeyCode::Char('?'), KeyModifiers::SHIFT), Some('?'));

    // Ctrl+C -> None (ignored for normal typing)
    assert_eq!(resolve_char_with_shift(KeyCode::Char('c'), KeyModifiers::CONTROL), None);
}

#[test]
fn test_provider_guide_content() {
    use lontar::tui::get_provider_guide;

    let full_guide = get_provider_guide(None);
    assert!(full_guide.contains("Google Gemini"));
    assert!(full_guide.contains("Groq Cloud"));
    assert!(full_guide.contains("OpenRouter"));
    assert!(full_guide.contains("awesome-free-llm-apis"));
    assert!(full_guide.contains("free-ai-apis"));
    assert!(full_guide.contains("/custom"));

    let gemini_guide = get_provider_guide(Some("gemini"));
    assert!(gemini_guide.contains("gemini-3.5-flash-lite"));
    assert!(gemini_guide.contains("aistudio.google.com"));

    let deepseek_guide = get_provider_guide(Some("deepseek"));
    assert!(deepseek_guide.contains("deepseek-flash"));
    assert!(deepseek_guide.contains("deepseek-v4-pro"));
    assert!(deepseek_guide.contains("deepseek-reasoner"));
    assert!(deepseek_guide.contains("platform.deepseek.com"));

    let url_guide = get_provider_guide(Some("url"));
    assert!(url_guide.contains("router.huggingface.co/v1"));
    assert!(url_guide.contains("api.bytez.com/models/v2/openai/v1"));
}

#[test]
fn test_custom_provider_presets_and_base_url_normalization() {
    use lontar::config::Config;

    let hf = Config::preset_provider("huggingface").expect("huggingface preset must exist");
    assert_eq!(hf.base_url, "https://router.huggingface.co/v1");
    let bytez = Config::preset_provider("bytez").expect("bytez preset must exist");
    assert_eq!(bytez.base_url, "https://api.bytez.com/models/v2/openai/v1");

    // Trailing /chat/completions or /models gets stripped cleanly
    assert_eq!(
        Config::normalize_custom_base_url("https://router.huggingface.co/v1/chat/completions/"),
        "https://router.huggingface.co/v1"
    );
    assert_eq!(
        Config::normalize_custom_base_url("https://api.bytez.com/models/v2/openai/v1/models"),
        "https://api.bytez.com/models/v2/openai/v1"
    );

    // Dashboard web links are flagged
    assert!(Config::looks_like_dashboard_url("https://bytez.com/api/key"));
    assert!(Config::looks_like_dashboard_url("https://openrouter.ai/settings/keys"));
    assert!(!Config::looks_like_dashboard_url("https://api.bytez.com/models/v2/openai/v1"));
    assert!(!Config::looks_like_dashboard_url("https://router.huggingface.co/v1"));

    // Bytez native /list/models JSON & OpenAI /models JSON both parse cleanly
    use lontar::provider::parse_remote_models_json;
    let bytez_json = serde_json::json!({
        "error": null,
        "output": [
            { "modelId": "Qwen/Qwen3-4B", "task": "chat" },
            { "modelId": "meta-llama/Llama-3.1-8B-Instruct", "task": "chat" }
        ]
    });
    assert_eq!(
        parse_remote_models_json(&bytez_json),
        vec![
            "Qwen/Qwen3-4B".to_string(),
            "meta-llama/Llama-3.1-8B-Instruct".to_string()
        ]
    );
}

#[test]
fn test_custom_provider_registration() {
    use lontar::config::Config;
    use lontar::provider::create_provider;

    let mut cfg = Config::default();
    cfg.set_custom_provider_in_memory("cerebras", "https://api.cerebras.ai/v1", Some("csk-test"), "llama3.3-70b");

    assert!(cfg.custom_providers.contains_key("cerebras"));
    assert_eq!(cfg.get_api_key("cerebras"), Some("csk-test".to_string()));
    assert_eq!(cfg.get_model("cerebras"), "llama3.3-70b");
    assert_eq!(cfg.get_base_url("cerebras"), Some("https://api.cerebras.ai/v1".to_string()));

    let prov = create_provider("cerebras", None, &cfg);
    assert!(prov.is_ok());
    let prov = prov.unwrap();
    assert_eq!(prov.name(), "cerebras");
    assert_eq!(prov.model(), "llama3.3-70b");
}

#[test]
fn test_failover_classification_and_candidate_order() {
    use lontar::config::Config;
    use lontar::router::{
        classify_failover_reason, fallback_models_for_provider, is_account_exhausted_error,
        is_model_unavailable_error, LlmRouter,
    };

    // Auth / 401 should NOT auto-failover (must report invalid key)
    assert!(classify_failover_reason("Error HTTP 401 Unauthorized: API key not valid").is_none());
    assert!(classify_failover_reason("API key untuk 'gemini' belum diset").is_none());

    // Quota / tokens exhausted / rate limits SHOULD failover
    assert!(classify_failover_reason("HTTP 429 Too Many Requests: rate limit reached").is_some());
    assert!(classify_failover_reason("Error HTTP 402 Insufficient Balance").is_some());
    assert!(classify_failover_reason("RESOURCE_EXHAUSTED: quota exceeded for tokens per minute").is_some());

    // Model unavailable / deprecated / 404 / 503 SHOULD failover
    assert!(classify_failover_reason("HTTP 404 model_not_found").is_some());
    assert!(classify_failover_reason("Model is deprecated and does not exist").is_some());
    assert!(classify_failover_reason("HTTP 503 service unavailable / overloaded").is_some());
    assert!(is_model_unavailable_error("HTTP 404 Not Found: model does not exist"));
    assert!(is_account_exhausted_error("HTTP 402 Insufficient Balance"));

    // Alternate models on same provider exclude active model
    let gemini_alts = fallback_models_for_provider("gemini", "gemini-3.5-flash-lite");
    assert!(!gemini_alts.contains(&"gemini-3.5-flash-lite".to_string()));
    assert!(gemini_alts.contains(&"gemini-3.5-flash".to_string()));

    // Candidate order:
    // 1. Same-provider alternate models (unless account 402 exhausted)
    // 2. Custom providers (cerebras, z.ai)
    // 3. Configured built-in providers (gemini, deepseek, ...)
    // 4. ollama last resort (never lontar-free)
    let mut cfg = Config::default();
    cfg.deepseek_api_key = Some("sk-ds".to_string());
    cfg.gemini_api_key = Some("AIza-gem".to_string());
    cfg.set_custom_provider_in_memory("z.ai", "https://api.z.ai/api/paas/v4", Some("key-zai"), "glm-4.5-flash");

    let router = LlmRouter::new("deepseek", Some("deepseek-flash"), &cfg).unwrap();
    let rate_limit_candidates = router.build_candidates("HTTP 429 rate limit");
    // First candidates should be alternate deepseek models
    assert_eq!(rate_limit_candidates[0].0, "deepseek");
    assert_ne!(rate_limit_candidates[0].1, "deepseek-flash");
    // Custom & built-in providers with keys must be present, and lontar-free must NEVER be included
    let pos_zai = rate_limit_candidates.iter().position(|(p, _)| p == "z.ai").unwrap();
    let pos_gem = rate_limit_candidates.iter().position(|(p, _)| p == "gemini").unwrap();
    assert!(pos_zai < pos_gem);
    assert!(!rate_limit_candidates.iter().any(|(p, _)| p == "lontar-free"));

    // On 402 insufficient balance, skip same-provider deepseek models and jump straight to other providers
    let balance_candidates = router.build_candidates("HTTP 402 Insufficient Balance");
    assert!(!balance_candidates.iter().any(|(p, _)| p == "deepseek"));
    assert_eq!(balance_candidates[0].0, "z.ai");
}

#[tokio::test]
async fn test_router_live_http_failover_on_quota_and_unavailable() {
    use lontar::config::Config;
    use lontar::provider::LlmProvider;
    use lontar::router::LlmRouter;
    use lontar::session::ChatMessage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // Spin up a local HTTP mock server that simulates:
    // - port A ("alpha"): returns 404 model_not_found on "stale-model", and 429 on everything else
    // - port B ("beta"): returns 200 valid OpenAI JSON response on "beta-live"
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);

                let resp = if req.contains("GET /models") {
                    let body = r#"{"data":[{"id":"auto-discovered-chat"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else if req.contains("\"model\":\"alpha-404\"") {
                    let body = r#"{"error":{"message":"model_not_found"}}"#;
                    format!(
                        "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else if req.contains("\"model\":\"auto-discovered-chat\"") {
                    let body = r#"{"model":"auto-discovered-chat","choices":[{"message":{"role":"assistant","content":"Healed via /models!"},"finish_reason":"stop"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else if req.contains("\"model\":\"alpha-429\"") {
                    let body = r#"{"error":{"message":"Rate limit / quota exceeded"}}"#;
                    format!(
                        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else {
                    let body = r#"{"model":"beta-live","choices":[{"message":{"role":"assistant","content":"Answered by fallback beta!"},"finish_reason":"stop"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });

    let base_url = format!("http://{}", addr);

    // Case 1: 404 Model Not Found -> auto-heals via /models discovery on same provider!
    let mut cfg1 = Config::default();
    cfg1.set_custom_provider_in_memory("alpha", &base_url, Some("k1"), "alpha-404");
    cfg1.set_custom_provider_in_memory("beta", &base_url, Some("k2"), "beta-live");

    let mut router1 = LlmRouter::new("alpha", Some("alpha-404"), &cfg1).unwrap();
    router1.quiet = true;
    let res1 = router1.chat(&[ChatMessage::user("hi")], &[]).await.unwrap();
    assert_eq!(res1.content.as_deref(), Some("Healed via /models!"));
    let fb1 = res1.failover.expect("failover metadata expected on 404 heal");
    assert_eq!(fb1.from_model, "alpha-404");
    assert_eq!(fb1.to_provider, "alpha");
    assert_eq!(fb1.to_model, "auto-discovered-chat");

    // Case 2: 429 Quota Exhausted -> auto-switches across provider to beta!
    let mut cfg2 = Config::default();
    cfg2.set_custom_provider_in_memory("alpha", &base_url, Some("k1"), "alpha-429");
    cfg2.set_custom_provider_in_memory("beta", &base_url, Some("k2"), "beta-live");

    let mut router2 = LlmRouter::new("alpha", Some("alpha-429"), &cfg2).unwrap();
    router2.quiet = true;
    let res2 = router2.chat(&[ChatMessage::user("hi")], &[]).await.unwrap();
    assert_eq!(res2.content.as_deref(), Some("Answered by fallback beta!"));
    let fb2 = res2.failover.expect("failover metadata expected on 429 failover");
    assert_eq!(fb2.from_provider, "alpha");
    assert_eq!(fb2.to_provider, "beta");
    assert_eq!(fb2.to_model, "beta-live");
}

#[test]
fn test_filter_non_chat_and_pick_preferred_model() {
    use lontar::provider::{is_likely_chat_model, pick_preferred_chat_model};

    assert!(!is_likely_chat_model("whisper-large-v3"));
    assert!(!is_likely_chat_model("canopylabs/orpheus-v1-english"));
    assert!(!is_likely_chat_model("meta-llama/llama-prompt-guard-2-86m"));
    assert!(!is_likely_chat_model("openai/gpt-oss-safeguard-20b"));

    assert!(is_likely_chat_model("openai/gpt-oss-120b"));
    assert!(is_likely_chat_model("qwen/qwen3.8-27b"));
    assert!(is_likely_chat_model("allam-2-7b"));

    let preferred = pick_preferred_chat_model(&[
        "allam-2-7b".to_string(),
        "openai/gpt-oss-20b".to_string(),
        "openai/gpt-oss-120b".to_string(),
    ]);
    assert_eq!(preferred.as_deref(), Some("openai/gpt-oss-120b"));
}

#[test]
fn test_health_registry_and_split_think_blocks() {
    use lontar::provider::{split_think_blocks, TokenUsage};
    use lontar::router::{EndpointHealthState, HealthRegistry};

    let mut reg = HealthRegistry::default();
    reg.record_success(
        "groq",
        "openai/gpt-oss-120b",
        Some(&TokenUsage {
            prompt_tokens: 120,
            completion_tokens: 80,
            total_tokens: 200,
        }),
    );
    assert_eq!(
        reg.status_for("groq", "openai/gpt-oss-120b"),
        Some(EndpointHealthState::Ready)
    );

    reg.record_failure("gemini", "gemini-3.5-flash", "HTTP 429 quota exceeded");
    assert_eq!(
        reg.status_for("gemini", "gemini-3.5-flash"),
        Some(EndpointHealthState::QuotaExhausted)
    );

    reg.record_failure("openai", "gpt-bad", "HTTP 404 model_not_found");
    assert_eq!(
        reg.status_for("openai", "gpt-bad"),
        Some(EndpointHealthState::Unavailable)
    );

    reg.record_failure("deepseek", "deepseek-flash", "HTTP 401 Unauthorized");
    assert_eq!(
        reg.status_for("deepseek", "deepseek-flash"),
        Some(EndpointHealthState::AuthError)
    );

    let totals = reg.totals();
    assert_eq!(totals.prompt_tokens, 120);
    assert_eq!(totals.completion_tokens, 80);
    assert_eq!(totals.total_tokens, 200);

    let (reasoning, answer) =
        split_think_blocks("<think>Analisa langkah 1\nLangkah 2</think>Ringkasan akhir.");
    assert_eq!(reasoning.as_deref(), Some("Analisa langkah 1\nLangkah 2"));
    assert_eq!(answer, "Ringkasan akhir.");
}

#[test]
fn test_quoted_at_mention_and_skills_loading() {
    let dir = tempdir().unwrap();
    let spaced = dir.path().join("catatan rapat.txt");
    fs::write(&spaced, "Isi catatan rapat penting").unwrap();

    let prompt = format!("Rangkum @\"{}\"", spaced.to_string_lossy());
    let processed = Agent::process_inline_mentions(&prompt);
    assert!(processed.contains("Konten File"));
    assert!(processed.contains("Isi catatan rapat penting"));

    let skills = lontar::skills::load_all_skills();
    assert!(skills.iter().any(|s| s.name == "web-examine"));
    assert!(skills.iter().any(|s| s.name == "lontar-self"));
}

#[test]
fn test_third_party_skill_install_discovery_and_modes() {
    use lontar::config::{Config, SkillActivation};
    use lontar::skills::{
        build_skill_prompt_payload, install_skills_from_dir_into, load_skills_from_dir,
    };

    let src_repo = tempdir().unwrap();
    let nested_skill = src_repo.path().join(".claude").join("skills").join("ui-ux-pro-max");
    fs::create_dir_all(nested_skill.join("scripts")).unwrap();
    fs::create_dir_all(nested_skill.join("data")).unwrap();
    fs::write(
        nested_skill.join("SKILL.md"),
        "---\nname: ui-ux-pro-max\ndescription: UI/UX design system intelligence\n---\nRun python3 scripts/search.py before designing.",
    )
    .unwrap();
    fs::write(nested_skill.join("scripts").join("search.py"), "print('ok')\n").unwrap();
    fs::write(nested_skill.join("data").join("styles.csv"), "style\nminimalism\n").unwrap();

    // Also place a duplicate mirrored copy under `cli/assets` to ensure `.claude/skills` priority wins cleanly
    let dup = src_repo.path().join("cli").join("assets").join("ui-ux-pro-max");
    fs::create_dir_all(&dup).unwrap();
    fs::write(dup.join("SKILL.md"), "---\nname: ui-ux-pro-max\n---\nDuplicate").unwrap();

    let dest_root = tempdir().unwrap();
    let mut cfg = Config::default();
    let outcomes = install_skills_from_dir_into(
        src_repo.path(),
        dest_root.path(),
        SkillActivation::Manual,
        &mut cfg,
        false,
    )
    .unwrap();

    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].name, "ui-ux-pro-max");
    assert_eq!(outcomes[0].mode, SkillActivation::Manual);
    assert!(outcomes[0].has_scripts);
    assert!(outcomes[0].install_dir.join("scripts").join("search.py").exists());
    assert!(outcomes[0].install_dir.join("data").join("styles.csv").exists());
    assert_eq!(cfg.get_skill_mode("ui-ux-pro-max"), SkillActivation::Manual);

    // Load from isolated dest_root and verify base_dir + prompt payload
    let mut loaded = Vec::new();
    load_skills_from_dir(dest_root.path().to_path_buf(), "global", &mut loaded);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].base_dir.as_deref(), Some(outcomes[0].install_dir.as_path()));
    let payload = build_skill_prompt_payload(&loaded[0], "Buat dashboard keuangan");
    assert!(payload.contains("[SKILL AKTIF: ui-ux-pro-max]"));
    assert!(payload.contains("Skill Directory:"));
    assert!(payload.contains("scripts/search.py"));
}

#[tokio::test]
async fn test_agent_emits_live_progress_updates() {
    use std::sync::{Arc, Mutex};
    use lontar::provider::{LlmProvider, ProviderResponse};
    use lontar::session::{ChatMessage, ToolCall};
    use lontar::tools::{ToolDefinition, ToolRegistry};

    struct SequenceProvider {
        calls: Mutex<usize>,
        dir_path: String,
    }

    #[async_trait::async_trait]
    impl LlmProvider for SequenceProvider {
        fn name(&self) -> &'static str {
            "mockprov"
        }
        fn model(&self) -> &str {
            "mock-model"
        }
        async fn chat(
            &self,
            _messages: &[ChatMessage],
            _tools: &[ToolDefinition],
        ) -> anyhow::Result<ProviderResponse> {
            let mut n = self.calls.lock().unwrap();
            *n += 1;
            if *n == 1 {
                Ok(ProviderResponse {
                    content: None,
                    reasoning: None,
                    tool_calls: Some(vec![ToolCall {
                        id: "call_1".to_string(),
                        name: "list_dir".to_string(),
                        arguments: serde_json::json!({ "path": self.dir_path }).to_string(),
                    }]),
                    model_name: "mock-model".to_string(),
                    finish_reason: Some("tool_calls".to_string()),
                    usage: None,
                    failover: None,
                })
            } else {
                Ok(ProviderResponse {
                    content: Some("Selesai membaca direktori.".to_string()),
                    reasoning: None,
                    tool_calls: None,
                    model_name: "mock-model".to_string(),
                    finish_reason: Some("stop".to_string()),
                    usage: None,
                    failover: None,
                })
            }
        }
    }

    let tmp = tempdir().unwrap();
    fs::write(tmp.path().join("README.txt"), "hello").unwrap();

    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let events_cb = events.clone();

    let mut cfg = lontar::config::Config::default_without_env();
    cfg.set_value_in_memory("language", "en").unwrap();

    let provider = Arc::new(SequenceProvider {
        calls: Mutex::new(0),
        dir_path: tmp.path().to_string_lossy().to_string(),
    });
    let tools = ToolRegistry::new();
    let mut agent = Agent::with_options(provider, tools, cfg, true, true);
    agent.persist_session = false;
    agent.progress_handler = Some(Arc::new(move |msg| {
        events_cb.lock().unwrap().push(msg);
    }));

    let now = chrono::Utc::now();
    let mut sess = lontar::session::Session {
        id: "test-progress-session".to_string(),
        name: "Progress Test".to_string(),
        provider: "mockprov".to_string(),
        model: "mock-model".to_string(),
        pinned: false,
        created_at: now,
        updated_at: now,
        messages: Vec::new(),
    };
    let out = agent.step(&mut sess, "List directory").await.unwrap();
    assert_eq!(out, "Selesai membaca direktori.");

    let captured = events.lock().unwrap().clone();
    assert!(captured.iter().any(|s| s.contains("Preparing context")));
    assert!(captured.iter().any(|s| s.contains("mockprov") && s.contains("step 1")));
    assert!(captured.iter().any(|s| s.contains("list_dir")));
}

#[test]
fn test_sse_streaming_parsers_openai_anthropic_gemini() {
    use std::sync::{Arc, Mutex};
    use lontar::provider::anthropic::AnthropicStreamAcc;
    use lontar::provider::gemini::GeminiStreamAcc;
    use lontar::provider::openai::OpenAiStreamAcc;
    use lontar::provider::{SseLineReader, StreamDelta, StreamDeltaCallback, ThinkStreamFilter};

    // 1. SseLineReader handles split lines & CRLF + UTF-8 multi-byte
    let mut reader = SseLineReader::default();
    let p1 = reader.push_bytes("data: hal".as_bytes());
    assert!(p1.is_empty());
    let p2 = reader.push_bytes("o 世界\r\ndata: dua\n".as_bytes());
    assert_eq!(p2, vec!["data: halo 世界".to_string(), "data: dua".to_string()]);

    // 2. ThinkStreamFilter splits <think> even when tag is broken across chunks
    let deltas = Arc::new(Mutex::new(Vec::<StreamDelta>::new()));
    let deltas_ref = deltas.clone();
    let cb: StreamDeltaCallback = Arc::new(move |d| deltas_ref.lock().unwrap().push(d));
    let mut filter = ThinkStreamFilter::default();
    filter.push_chunk("<thi", Some(&cb));
    filter.push_chunk("nk>rahasia", Some(&cb));
    filter.push_chunk("</thi", Some(&cb));
    filter.push_chunk("nk>Hasil akhir", Some(&cb));
    filter.finish(Some(&cb));
    assert_eq!(filter.reasoning, "rahasia");
    assert_eq!(filter.visible, "Hasil akhir");

    // 3. OpenAI SSE accumulation (text + streamed tool_calls + usage)
    let mut oai = OpenAiStreamAcc::new("openai", "gpt-4o".into());
    oai.apply_sse_data(r#"{"choices":[{"delta":{"reasoning_content":"berpikir "}}]}"#, Some(&cb)).unwrap();
    oai.apply_sse_data(r#"{"choices":[{"delta":{"content":"Halo "}}]}"#, Some(&cb)).unwrap();
    oai.apply_sse_data(r#"{"choices":[{"delta":{"content":"dunia"}}]}"#, Some(&cb)).unwrap();
    oai.apply_sse_data(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_","arguments":"{\"path\":"}}]}}]}"#, None).unwrap();
    oai.apply_sse_data(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"file","arguments":"\"a.rs\"}"}}]},"finish_reason":"tool_calls"}]}"#, None).unwrap();
    oai.apply_sse_data(r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#, None).unwrap();
    assert!(oai.apply_sse_data("[DONE]", None).unwrap());
    let oai_resp = oai.into_response(None);
    assert_eq!(oai_resp.content.as_deref(), Some("Halo dunia"));
    assert_eq!(oai_resp.reasoning.as_deref(), Some("berpikir"));
    assert_eq!(oai_resp.tool_calls.as_ref().unwrap()[0].name, "read_file");
    assert_eq!(oai_resp.usage.unwrap().total_tokens, 15);

    // 4. Anthropic SSE accumulation
    let mut ant = AnthropicStreamAcc::new("claude-3-5-sonnet".into());
    ant.apply_sse_data(r#"{"type":"message_start","message":{"usage":{"input_tokens":12}}}"#, None).unwrap();
    ant.apply_sse_data(r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"cek..."}}"#, None).unwrap();
    ant.apply_sse_data(r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Siap!"}}"#, None).unwrap();
    ant.apply_sse_data(r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"tu_1","name":"list_dir"}}"#, None).unwrap();
    ant.apply_sse_data(r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\".\"}"}}"#, None).unwrap();
    ant.apply_sse_data(r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":8}}"#, None).unwrap();
    let ant_resp = ant.into_response();
    assert_eq!(ant_resp.content.as_deref(), Some("Siap!"));
    assert_eq!(ant_resp.reasoning.as_deref(), Some("cek..."));
    assert_eq!(ant_resp.tool_calls.as_ref().unwrap()[0].name, "list_dir");
    assert_eq!(ant_resp.usage.unwrap().total_tokens, 20);

    // 5. Gemini SSE accumulation
    let mut gem = GeminiStreamAcc::new("gemini-2.5-flash".into());
    gem.apply_sse_data(r#"{"candidates":[{"content":{"parts":[{"text":"pikir","thought":true}]}}]}"#, None).unwrap();
    gem.apply_sse_data(r#"{"candidates":[{"content":{"parts":[{"text":"Jawab "}]}},{"content":{}}]}"#, None).unwrap();
    gem.apply_sse_data(r#"{"candidates":[{"content":{"parts":[{"text":"Gemini","thought":false},{"functionCall":{"name":"grep_search","args":{"query":"fn"}}}]}}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":4,"totalTokenCount":9}}"#, None).unwrap();
    let gem_resp = gem.into_response();
    assert_eq!(gem_resp.content.as_deref(), Some("Jawab Gemini"));
    assert_eq!(gem_resp.reasoning.as_deref(), Some("pikir"));
    assert_eq!(gem_resp.tool_calls.as_ref().unwrap()[0].name, "grep_search");
    assert_eq!(gem_resp.usage.unwrap().total_tokens, 9);
}

#[tokio::test]
async fn test_agent_parallel_readonly_checkpoints_undo_and_compact() {
    use std::sync::{Arc, Mutex};
    use lontar::provider::{LlmProvider, ProviderResponse};
    use lontar::session::{ChatMessage, ToolCall};
    use lontar::tools::ToolRegistry;

    struct MultiTurnProvider {
        calls: Mutex<usize>,
        target_file: String,
    }

    #[async_trait::async_trait]
    impl LlmProvider for MultiTurnProvider {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn model(&self) -> &str {
            "mock-1"
        }
        async fn chat(
            &self,
            _messages: &[ChatMessage],
            _tools: &[lontar::tools::ToolDefinition],
        ) -> anyhow::Result<ProviderResponse> {
            let mut n = self.calls.lock().unwrap();
            *n += 1;
            if *n == 1 {
                // Two parallel read-only tools + one write tool in order
                Ok(ProviderResponse {
                    content: None,
                    reasoning: None,
                    tool_calls: Some(vec![
                        ToolCall {
                            id: "ro_1".into(),
                            name: "list_dir".into(),
                            arguments: serde_json::json!({ "path": Path::new(&self.target_file).parent().unwrap().to_str().unwrap() }).to_string(),
                        },
                        ToolCall {
                            id: "ro_2".into(),
                            name: "repo_outline".into(),
                            arguments: serde_json::json!({ "path": Path::new(&self.target_file).parent().unwrap().to_str().unwrap() }).to_string(),
                        },
                        ToolCall {
                            id: "wr_1".into(),
                            name: "write_file".into(),
                            arguments: serde_json::json!({ "path": self.target_file, "content": "updated\n" }).to_string(),
                        },
                    ]),
                    model_name: "mock-1".into(),
                    finish_reason: Some("tool_calls".into()),
                    usage: None,
                    failover: None,
                })
            } else {
                Ok(ProviderResponse {
                    content: Some("Tuntas.".into()),
                    reasoning: None,
                    tool_calls: None,
                    model_name: "mock-1".into(),
                    finish_reason: Some("stop".into()),
                    usage: None,
                    failover: None,
                })
            }
        }
    }

    let tmp = tempdir().unwrap();
    let fpath = tmp.path().join("demo.rs");
    fs::write(&fpath, "pub fn orig() {}\n").unwrap();

    let prov = Arc::new(MultiTurnProvider {
        calls: Mutex::new(0),
        target_file: fpath.to_string_lossy().to_string(),
    });
    let cfg = lontar::config::Config::default_without_env();
    let mut agent = Agent::with_options(prov, ToolRegistry::new(), cfg, true, true);
    agent.persist_session = false;

    let now = chrono::Utc::now();
    let mut sess = lontar::session::Session {
        id: "s-par-undo".into(),
        name: "Parallel Undo".into(),
        provider: "mock".into(),
        model: "mock-1".into(),
        pinned: false,
        created_at: now,
        updated_at: now,
        messages: Vec::new(),
    };
    let out = agent.step(&mut sess, "Periksa dan perbarui").await.unwrap();
    assert_eq!(out, "Tuntas.");
    assert_eq!(fs::read_to_string(&fpath).unwrap(), "updated\n");

    // Verify tool response order matched ro_1, ro_2, wr_1
    let tool_ids: Vec<&str> = sess
        .messages
        .iter()
        .filter(|m| m.role == "tool")
        .filter_map(|m| m.tool_call_id.as_deref())
        .collect();
    assert_eq!(tool_ids, vec!["ro_1", "ro_2", "wr_1"]);

    // Verify /undo restores exact original bytes!
    assert_eq!(agent.checkpoint_count(), 1);
    let undo_msg = agent.undo_last_checkpoint().unwrap();
    assert!(undo_msg.contains("Dikembalikan"));
    assert_eq!(fs::read_to_string(&fpath).unwrap(), "pub fn orig() {}\n");

    // Verify manual compaction preserves system + summary + tail
    for i in 0..12 {
        sess.messages.push(ChatMessage::user(format!("Prompt panjang ke-{} {}", i, "isi ".repeat(40))));
        sess.messages.push(ChatMessage::assistant(Some(format!("Jawaban ke-{}", i)), None, None));
    }
    let compact = agent.compact_session(&mut sess, 4).await.unwrap();
    assert!(compact.removed_messages > 5);
    assert!(compact.after_tokens < compact.before_tokens);
    assert_eq!(sess.messages[0].role, "system");
}

#[tokio::test]
async fn test_agent_records_32k_limit_against_active_failover_model() {
    use async_trait::async_trait;
    use lontar::agent::Agent;
    use lontar::provider::{LlmProvider, ProviderResponse};
    use lontar::session::ChatMessage;
    use lontar::tools::{ToolDefinition, ToolRegistry};
    use std::sync::{Arc, Mutex};

    struct Failover32kProvider {
        calls: Mutex<usize>,
        active_pair: Mutex<(String, String)>,
    }

    #[async_trait]
    impl LlmProvider for Failover32kProvider {
        fn name(&self) -> &'static str { "lontar-router" }
        fn active_provider_name(&self) -> &str { "gemini" }
        fn model(&self) -> &str { "gemini-3.5-flash-lite" }
        fn active_model_pair(&self) -> (String, String) {
            self.active_pair.lock().unwrap().clone()
        }
        async fn chat(&self, _messages: &[ChatMessage], _tools: &[ToolDefinition]) -> anyhow::Result<ProviderResponse> {
            let mut n = self.calls.lock().unwrap();
            *n += 1;
            if *n == 1 {
                // Simulate failover from primary gemini to 32k failover model hitting context overflow
                *self.active_pair.lock().unwrap() = ("apinex".to_string(), "qwen-failover-32k".to_string());
                anyhow::bail!("Error dari provider apinex (HTTP 400): maximum context length is 32768 tokens");
            }
            Ok(ProviderResponse {
                content: Some("Pulih pada model failover.".into()),
                reasoning: None,
                tool_calls: None,
                model_name: "apinex:qwen-failover-32k".into(),
                finish_reason: Some("stop".into()),
                usage: None,
                failover: None,
            })
        }
    }

    let prov = Arc::new(Failover32kProvider {
        calls: Mutex::new(0),
        active_pair: Mutex::new(("gemini".to_string(), "gemini-3.5-flash-lite".to_string())),
    });
    let cfg = lontar::config::Config::default_without_env();
    let mut agent = Agent::with_options(prov, ToolRegistry::new(), cfg, true, true);
    agent.persist_session = false;

    let now = chrono::Utc::now();
    let mut sess = lontar::session::Session {
        id: "s-failover-32k".into(),
        name: "Failover 32k".into(),
        provider: "gemini".into(),
        model: "gemini-3.5-flash-lite".into(),
        pinned: false,
        created_at: now,
        updated_at: now,
        messages: vec![ChatMessage::user("Ringkas ".repeat(1500))],
    };

    let reply = agent.step(&mut sess, "Lanjut analisis").await.unwrap();
    assert_eq!(reply, "Pulih pada model failover.");
    assert_eq!(
        lontar::config::Config::learned_context_window("apinex", "qwen-failover-32k"),
        Some(32_768)
    );
}

#[test]
fn test_failover_avoids_false_positives_on_numeric_ids_and_400_errors() {
    use lontar::agent::Agent;
    use lontar::provider::openai::OpenAiStreamAcc;
    use lontar::router::{
        classify_failover_reason, extract_http_status, extract_retry_after_secs,
        is_account_exhausted_error, is_transient_rate_limit_error,
    };

    // Random numbers inside JSON payloads must NEVER trigger HTTP 401/402/429/404/500 classification
    assert_eq!(
        extract_http_status(r#"Error dari provider custom (HTTP 400): {"request_id":"req_9842912","tokens":40200}"#),
        Some(400)
    );
    assert!(classify_failover_reason(
        r#"Error dari provider custom (HTTP 400): {"request_id":"req_9842912","tokens":40200,"message":"Invalid tool parameter"}"#
    )
    .is_none());
    assert!(!is_account_exhausted_error(
        r#"Error dari provider custom (HTTP 400): prompt used 40200 tokens"#
    ));

    // Context / input-token size errors without literal word "context" must be handled by compaction, not quota failover
    assert!(Agent::is_context_overflow_error(
        "Error dari provider custom (HTTP 400): input token count (41200) exceeds the maximum number of tokens allowed (32768)"
    ));
    assert!(Agent::is_context_overflow_error(
        "Error dari provider groq (HTTP 413): Request too large for model on tokens per minute (TPM): Limit 6000, Requested 14500"
    ));

    // Transient 429 vs permanent 402 account exhaustion must be distinguished clearly
    let rl = "Error dari provider groq (HTTP 429) [retry_after=3s]: Rate limit reached for RPM";
    assert!(is_transient_rate_limit_error(rl));
    assert!(!is_account_exhausted_error(rl));
    assert_eq!(extract_retry_after_secs(rl), Some(3));
    assert_eq!(classify_failover_reason(rl), Some("rate limit sementara (RPM/TPM)"));

    let bal = "Error dari provider apinex (HTTP 402): Insufficient balance on account";
    assert!(is_account_exhausted_error(bal));
    assert!(!is_transient_rate_limit_error(bal));
    assert_eq!(classify_failover_reason(bal), Some("saldo/kuota habis"));

    // Empty SSE delta keepalive frames must NOT advance progress_events
    let mut acc = OpenAiStreamAcc::new("openrouter", "test-model".to_string());
    assert_eq!(acc.progress_events(), 0);
    acc.apply_sse_data(r#"{"choices":[{"delta":{}}]}"#, None).unwrap();
    acc.apply_sse_data(r#"{"choices":[{"delta":{"content":""}}]}"#, None).unwrap();
    assert_eq!(acc.progress_events(), 0);
    acc.apply_sse_data(r#"{"choices":[{"delta":{"content":"Hi"}}]}"#, None).unwrap();
    assert_eq!(acc.progress_events(), 1);
}

#[tokio::test]
async fn test_router_retries_transient_429_before_failover_and_respects_auto_failover_toggle() {
    use lontar::config::Config;
    use lontar::provider::LlmProvider;
    use lontar::router::LlmRouter;
    use lontar::session::ChatMessage;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let alpha_hits = Arc::new(AtomicUsize::new(0));
    let alpha_hits_srv = alpha_hits.clone();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            let hits = alpha_hits_srv.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.contains("\"model\":\"alpha-flaky\"") {
                    let count = hits.fetch_add(1, Ordering::SeqCst) + 1;
                    if count == 1 {
                        let body = r#"{"error":{"message":"Rate limit reached, try again soon"}}"#;
                        format!(
                            "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        let body = r#"{"model":"alpha-flaky","choices":[{"message":{"role":"assistant","content":"Pulih tanpa failover!"},"finish_reason":"stop"}]}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                } else if req.contains("\"model\":\"alpha-always-429\"") {
                    let body = r#"{"error":{"message":"Rate limit reached"}}"#;
                    format!(
                        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else {
                    let body = r#"{"model":"beta-live","choices":[{"message":{"role":"assistant","content":"Beta fallback"},"finish_reason":"stop"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });

    let base_url = format!("http://{}", addr);

    // 1. Transient single 429 recovers on primary via retry with ZERO failover
    let mut cfg = Config::default_without_env();
    cfg.set_custom_provider_in_memory("alpha", &base_url, Some("k1"), "alpha-flaky");
    cfg.set_custom_provider_in_memory("beta", &base_url, Some("k2"), "beta-live");
    let mut router = LlmRouter::new("alpha", Some("alpha-flaky"), &cfg).unwrap();
    router.quiet = true;
    router.retry_delay_ms = 20;

    let res = router.chat(&[ChatMessage::user("hi")], &[]).await.unwrap();
    assert_eq!(res.content.as_deref(), Some("Pulih tanpa failover!"));
    assert!(res.failover.is_none(), "transient 429 recovered on retry must not fail over");
    assert_eq!(alpha_hits.load(Ordering::SeqCst), 2);

    // 2. When auto_failover = false, persistent 429 must return error instead of switching to beta
    let mut cfg_strict = Config::default_without_env();
    cfg_strict.auto_failover = false;
    cfg_strict.set_custom_provider_in_memory("alpha", &base_url, Some("k1"), "alpha-always-429");
    cfg_strict.set_custom_provider_in_memory("beta", &base_url, Some("k2"), "beta-live");
    let mut router_strict = LlmRouter::new("alpha", Some("alpha-always-429"), &cfg_strict).unwrap();
    router_strict.quiet = true;
    router_strict.retry_delay_ms = 20;

    let err = router_strict.chat(&[ChatMessage::user("hi")], &[]).await.unwrap_err();
    assert!(err.to_string().contains("429"));

    // 3. Single transient timeout/failure must NOT put primary in cooldown (next step retries primary immediately);
    //    only 2 consecutive transient failures trigger temporary cooldown.
    let mut reg = lontar::router::HealthRegistry::default();
    assert_eq!(reg.record_failure("inferway2", "qwen4-35b", "koneksi timeout"), 1);
    assert!(!reg.is_in_cooldown("inferway2", "qwen4-35b"));
    assert_eq!(reg.record_failure("inferway2", "qwen4-35b", "koneksi timeout"), 2);
    assert!(reg.is_in_cooldown("inferway2", "qwen4-35b"));
    reg.record_success("inferway2", "qwen4-35b", None);
    assert!(!reg.is_in_cooldown("inferway2", "qwen4-35b"));
}

#[test]
fn test_reasoning_effort_provider_payload_mapping() {
    use lontar::provider::{
        apply_anthropic_reasoning_effort, apply_anthropic_temperature,
        apply_gemini_reasoning_effort, apply_openai_reasoning_effort,
        apply_openai_temperature,
    };

    // OpenAI gpt-5 receives "xhigh"; older o3 caps at "high"; Groq gpt-oss receives "high"
    let mut gpt5 = serde_json::json!({});
    apply_openai_reasoning_effort(&mut gpt5, "openai", "gpt-5-mini", Some("xhigh"));
    assert_eq!(gpt5["reasoning_effort"], "xhigh");
    apply_openai_temperature(&mut gpt5, "openai", "gpt-5-mini", Some(0.2));
    assert!(gpt5.get("temperature").is_none());

    let mut o3 = serde_json::json!({});
    apply_openai_reasoning_effort(&mut o3, "openai", "o3-mini", Some("xhigh"));
    assert_eq!(o3["reasoning_effort"], "high");

    let mut groq_oss = serde_json::json!({});
    apply_openai_reasoning_effort(&mut groq_oss, "groq", "openai/gpt-oss-120b", Some("xhigh"));
    assert_eq!(groq_oss["reasoning_effort"], "high");

    let mut llama = serde_json::json!({});
    apply_openai_reasoning_effort(&mut llama, "groq", "llama-3.3-70b-versatile", Some("high"));
    assert!(llama.get("reasoning_effort").is_none());

    // Gemini 2.5+/3.x maps xhigh -> 16384 thinkingBudget
    let mut gem = serde_json::json!({});
    apply_gemini_reasoning_effort(&mut gem, "gemini-2.5-pro", Some("xhigh"));
    assert_eq!(gem["generationConfig"]["thinkingConfig"]["thinkingBudget"], 16384);

    // Anthropic Claude 4 haiku/sonnet maps xhigh -> 16384 budget and lifts max_tokens to 24576
    let mut claude = serde_json::json!({ "max_tokens": 8192 });
    apply_anthropic_reasoning_effort(&mut claude, "claude-haiku-4-5", Some("xhigh"));
    assert_eq!(claude["thinking"]["budget_tokens"], 16384);
    assert_eq!(claude["max_tokens"], 24576);
    apply_anthropic_temperature(&mut claude, Some(0.3));
    assert!(claude.get("temperature").is_none());
}

#[test]
fn test_reasoning_repetition_loop_and_cumulative_dedup() {
    use lontar::provider::openai::OpenAiStreamAcc;
    use lontar::provider::{detect_reasoning_repetition_loop, extract_non_cumulative_delta};

    // Cumulative reasoning gateways must yield only the newly appended suffix
    assert_eq!(extract_non_cumulative_delta("Langkah 1.", "Langkah 1. Langkah 2."), " Langkah 2.");
    assert_eq!(extract_non_cumulative_delta("Langkah 1.", "Langkah 1."), "");
    assert_eq!(extract_non_cumulative_delta("Langkah 1.", "Langkah 2."), "Langkah 2.");

    // Normal reasoning must NOT trigger false positives
    let normal = (1..=16)
        .map(|i| {
            format!(
                "Langkah analisis ke-{} memeriksa modul_{} pada baris {} lalu mencatat hasil evaluasi.",
                i, i, i * 10
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!detect_reasoning_repetition_loop(&normal));

    // Paraphrased / near-duplicate reasoning spiral MUST be caught (Check 3)
    let paraphrased_spiral = (1..=7)
        .map(|i| {
            format!(
                "Tunggu sebentar saya harus memeriksa ulang isi berkas bab{}.tex agar konsisten dengan struktur yang diminta.",
                i
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(detect_reasoning_repetition_loop(&paraphrased_spiral));

    // Hard runaway reasoning cap (>= 18,000 chars) MUST be caught (Check 0)
    let runaway = "a b c d e f g h i j ".repeat(1_000);
    assert!(detect_reasoning_repetition_loop(&runaway));

    // Degenerative 3x consecutive phrase loop MUST be caught
    let phrase_loop = format!(
        "{}{}",
        "Saya sedang memeriksa struktur proyek untuk memastikan tidak ada kesalahan sintaks. ".repeat(5),
        "Tunggu, saya perlu memeriksa ulang baris 42 di file src/router.rs lagi sebelum menulis. ".repeat(4)
    );
    assert!(detect_reasoning_repetition_loop(&phrase_loop));

    // Repeated identical line loop (>= 4x in recent window) MUST be caught
    let line_loop = format!(
        "{}\n{}",
        "Awal penalaran menganalisis berkas konfigurasi proyek dengan cermat.\n".repeat(4),
        "Saya harus mengecek ulang isi berkas bab4.tex agar tidak salah kutip.\n".repeat(5)
    );
    assert!(detect_reasoning_repetition_loop(&line_loop));

    // OpenAiStreamAcc deduplicates cumulative reasoning_content and aborts on repetition loop
    let mut acc = OpenAiStreamAcc::new("custom", "qwen-thinking".to_string());
    acc.apply_sse_data(r#"{"choices":[{"delta":{"reasoning_content":"Cek awal."}}]}"#, None).unwrap();
    acc.apply_sse_data(r#"{"choices":[{"delta":{"reasoning_content":"Cek awal. Lanjut cek."}}]}"#, None).unwrap();
    let resp = acc.into_response(None);
    assert_eq!(resp.reasoning.as_deref(), Some("Cek awal. Lanjut cek."));
}
