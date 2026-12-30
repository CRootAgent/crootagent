use lontar::config::{Config, PermissionMode, SkillActivation};
use tempfile::tempdir;

#[test]
fn test_default_config() {
    let cfg = Config::default();
    assert_eq!(cfg.default_provider, "groq");
    assert_eq!(cfg.max_iterations, 25);
    assert!(!cfg.auto_confirm);
    assert_eq!(cfg.permission_mode, PermissionMode::Default);
    assert_eq!(cfg.groq_model, "llama-3.3-70b-versatile");
    assert_eq!(cfg.gemini_model, "gemini-3.5-flash-lite");
    assert_eq!(cfg.openrouter_model, "meta-llama/llama-3.3-70b-instruct:free");
    assert_eq!(cfg.deepseek_model, "deepseek-flash");
    assert_eq!(cfg.ollama_model, "llama3.2");
}

#[test]
fn test_config_set_value() {
    let mut cfg = Config::default();
    assert!(cfg.set_value_in_memory("default_provider", "gemini").is_ok());
    assert_eq!(cfg.default_provider, "gemini");

    assert!(cfg.set_value_in_memory("auto_confirm", "true").is_ok());
    assert!(cfg.auto_confirm);

    assert!(cfg.set_value_in_memory("max_iterations", "50").is_ok());
    assert_eq!(cfg.max_iterations, 50);

    assert!(cfg.set_value_in_memory("groq_model", "llama-3.1-8b-instant").is_ok());
    assert_eq!(cfg.groq_model, "llama-3.1-8b-instant");

    assert!(cfg.set_value_in_memory("invalid_key_xyz", "value").is_err());

    // Custom provider config updates & persistence helpers (tested against isolated tempdir)
    cfg.set_custom_provider_in_memory("z.ai", "https://api.z.ai/api/paas/v4", Some("key-123"), "glm-4.5-flash");
    assert!(cfg.has_configured_provider("z.ai"));
    assert!(cfg.set_value_in_memory("z.ai_model", "glm-4.7-flash").is_ok());
    assert_eq!(cfg.get_model("z.ai"), "glm-4.7-flash");

    // Activating provider updates default_provider + model and persists across save_to/load_from
    cfg.activate_provider_in_memory("z.ai", Some("glm-4.7-flash"));
    assert_eq!(cfg.default_provider, "z.ai");

    let dir = tempdir().expect("tempdir failed");
    let cfg_file = dir.path().join("config.toml");
    cfg.save_to(&cfg_file).expect("save_to failed");
    let reloaded = Config::load_from(&cfg_file).expect("load_from failed");
    assert_eq!(reloaded.default_provider, "z.ai");
    assert_eq!(reloaded.get_model("z.ai"), "glm-4.7-flash");
    assert_eq!(reloaded.get_api_key("z.ai").as_deref(), Some("key-123"));

    // Model sync persistence: adding new detected models & removing stale ones survives TOML roundtrip
    let mut cfg_sync = Config::default();
    let live_groq = vec![
        "openai/gpt-oss-120b".to_string(),
        "qwen/qwen3.8-27b".to_string(),
    ];
    let sync_out = cfg_sync.sync_provider_models_in_memory(
        "groq",
        &live_groq,
        &["llama-3.3-70b-versatile", "llama-3.1-8b-instant"],
    );
    assert_eq!(sync_out.added.len(), 2);
    assert_eq!(sync_out.removed.len(), 2);
    assert_eq!(sync_out.switched_default_to.as_deref(), Some("openai/gpt-oss-120b"));
    assert_eq!(cfg_sync.get_model("groq"), "openai/gpt-oss-120b");

    let sync_file = dir.path().join("sync_config.toml");
    cfg_sync.save_to(&sync_file).expect("save sync_config failed");
    let reloaded_sync = Config::load_from(&sync_file).expect("load sync_config failed");
    assert_eq!(
        reloaded_sync.get_synced_models("groq").unwrap(),
        &live_groq
    );
    assert_eq!(reloaded_sync.get_model("groq"), "openai/gpt-oss-120b");
}

#[test]
fn test_config_toml_roundtrip() {
    let mut cfg = Config::default();
    cfg.default_provider = "deepseek".to_string();
    cfg.deepseek_api_key = Some("sk-secret-test".to_string());
    cfg.set_custom_provider_in_memory("z.ai", "https://api.z.ai/api/paas/v4", Some("key-zai"), "glm-4.5-flash");
    let toml_str = toml::to_string(&cfg).expect("Serialization to TOML failed");
    let parsed: Config = toml::from_str(&toml_str).expect("Deserialization from TOML failed");
    assert_eq!(parsed.default_provider, "deepseek");
    assert_eq!(parsed.deepseek_api_key.as_deref(), Some("sk-secret-test"));
    assert_eq!(parsed.groq_model, cfg.groq_model);
    assert_eq!(parsed.get_api_key("z.ai").as_deref(), Some("key-zai"));

    // Forward-compatibility: minimal TOML missing new fields still parses cleanly using defaults
    let legacy_toml = r#"
        default_provider = "gemini"
        gemini_api_key = "AIzaTest"
    "#;
    let legacy_parsed: Config = toml::from_str(legacy_toml).expect("Legacy TOML deserialization failed");
    assert_eq!(legacy_parsed.default_provider, "gemini");
    assert_eq!(legacy_parsed.gemini_api_key.as_deref(), Some("AIzaTest"));
    assert_eq!(legacy_parsed.permission_mode, PermissionMode::Default);

    // PermissionMode roundtrip + set_value_in_memory
    let mut perm_cfg = Config::default();
    assert!(perm_cfg.set_value_in_memory("permission_mode", "request_review").is_ok());
    assert_eq!(perm_cfg.permission_mode, PermissionMode::RequestReview);
    assert!(perm_cfg.set_value_in_memory("permission_mode", "turbo").is_ok());
    assert_eq!(perm_cfg.permission_mode, PermissionMode::Turbo);
    assert!(perm_cfg.auto_confirm);
    assert!(perm_cfg.set_value_in_memory("permission_mode", "auto").is_ok());
    assert_eq!(perm_cfg.permission_mode, PermissionMode::Auto);
    assert!(!perm_cfg.auto_confirm);
    assert!(perm_cfg.set_value_in_memory("permission_mode", "invalid-mode").is_err());

    assert!(perm_cfg.set_value_in_memory("exa_api_key", "exa-test-secret").is_ok());
    assert_eq!(perm_cfg.exa_api_key.as_deref(), Some("exa-test-secret"));

    perm_cfg.set_skill_mode_in_memory("ui-ux-pro-max", SkillActivation::Manual);
    assert_eq!(perm_cfg.get_skill_mode("ui-ux-pro-max"), SkillActivation::Manual);
    assert_eq!(perm_cfg.get_skill_mode("web-examine"), SkillActivation::Auto);

    let perm_toml = toml::to_string(&perm_cfg).unwrap();
    let perm_reloaded: Config = toml::from_str(&perm_toml).unwrap();
    assert_eq!(perm_reloaded.permission_mode, PermissionMode::Auto);
    assert_eq!(perm_reloaded.exa_api_key.as_deref(), Some("exa-test-secret"));
    assert_eq!(perm_reloaded.get_skill_mode("ui-ux-pro-max"), SkillActivation::Manual);

    // Recent models tracking + disconnect provider + remove single model roundtrip
    let mut rec_cfg = Config::default();
    rec_cfg.groq_api_key = Some("gsk-1".to_string());
    rec_cfg.gemini_api_key = Some("AIza-1".to_string());
    rec_cfg.set_custom_provider_in_memory(
        "huggingface",
        "https://router.huggingface.co/v1",
        Some("hf_abc"),
        "meta-llama/Llama-3.1-8B-Instruct",
    );
    rec_cfg.activate_provider_in_memory("gemini", Some("gemini-3.5-flash"));
    rec_cfg.activate_provider_in_memory("huggingface", Some("meta-llama/Llama-3.1-8B-Instruct"));
    assert_eq!(rec_cfg.recent_models[0].provider_id, "huggingface");
    assert_eq!(rec_cfg.recent_models[0].model_id, "meta-llama/Llama-3.1-8B-Instruct");
    assert_eq!(rec_cfg.recent_models[1].provider_id, "gemini");

    // Removing model hides/unlists without removing API key
    assert!(rec_cfg.remove_model_in_memory("gemini", "gemini-3.5-flash").unwrap());
    assert!(rec_cfg.is_model_hidden("gemini", "gemini-3.5-flash"));
    assert!(rec_cfg.has_configured_provider("gemini"));

    // Disconnecting custom provider removes credentials, endpoint & recent entries cleanly
    assert!(rec_cfg.disconnect_provider_in_memory("huggingface").unwrap());
    assert!(!rec_cfg.has_configured_provider("huggingface"));
    assert!(!rec_cfg.recent_models.iter().any(|r| r.provider_id == "huggingface"));
    assert_ne!(rec_cfg.default_provider, "huggingface");
}

#[test]
fn test_config_backup_and_corrupt_recovery() {
    let dir = tempdir().expect("tempdir failed");
    let cfg_file = dir.path().join("config.toml");
    let bak_file = dir.path().join("config.toml.bak");

    let mut cfg = Config::default();
    cfg.groq_api_key = Some("gsk-backup-keep".to_string());
    cfg.default_provider = "groq".to_string();
    cfg.save_to(&cfg_file).expect("save_to failed");
    assert!(bak_file.exists(), "backup file should be created when API key exists");

    // Corrupt primary config -> load_from must recover from .bak rather than resetting keys
    std::fs::write(&cfg_file, "broken = [unclosed").unwrap();
    let recovered = Config::load_from(&cfg_file).expect("load_from should recover from .bak");
    assert_eq!(recovered.groq_api_key.as_deref(), Some("gsk-backup-keep"));

    // Missing primary config with valid .bak -> load_from should restore from .bak
    std::fs::remove_file(&cfg_file).unwrap();
    let restored = Config::load_from(&cfg_file).expect("load_from should restore missing file from .bak");
    assert_eq!(restored.groq_api_key.as_deref(), Some("gsk-backup-keep"));

    // Corrupt primary AND no .bak -> load_from must return Err instead of silently wiping user config
    std::fs::remove_file(&bak_file).unwrap();
    std::fs::write(&cfg_file, "broken = [unclosed").unwrap();
    assert!(Config::load_from(&cfg_file).is_err());
}

#[test]
fn test_load_persisted_excludes_shell_env_and_normalizes_ollama() {
    let dir = tempdir().expect("tempdir failed");
    let cfg_path = dir.path().join("config.toml");

    // Empty/minimal TOML saved on disk with zero keys
    std::fs::write(&cfg_path, "default_provider = \"groq\"\n").unwrap();

    // Even if shell env sets SAMBANOVA_API_KEY, persisted-only loader must NOT pull it in
    std::env::set_var("SAMBANOVA_API_KEY", "samba-shell-secret-only");
    let persisted = Config::load_persisted_from(&cfg_path).unwrap();
    let fresh_path = dir.path().join("fresh_config.toml");
    let loaded_fresh = Config::load_from(&fresh_path).unwrap();
    let fresh_persisted = Config::load_persisted_from(&fresh_path).unwrap();
    std::env::remove_var("SAMBANOVA_API_KEY");

    assert_eq!(persisted.sambanova_api_key, None);
    assert_eq!(
        loaded_fresh.sambanova_api_key.as_deref(),
        Some("samba-shell-secret-only")
    );
    assert_eq!(fresh_persisted.sambanova_api_key, None);
    assert_eq!(
        Config::normalize_ollama_base_url("http://localhost:11434/"),
        "http://localhost:11434/v1"
    );
    assert_eq!(
        Config::normalize_ollama_base_url("http://localhost:11434/v1/"),
        "http://localhost:11434/v1"
    );
}

#[test]
fn test_cli_export_import_file_and_string() {
    let dir = tempdir().expect("tempdir failed");
    let src_cfg_path = dir.path().join("src_config.toml");
    let dst_cfg_path = dir.path().join("dst_config.toml");
    let bundle_file = dir.path().join("keys.lontar");

    let mut src_cfg = Config::default_without_env();
    src_cfg.groq_api_key = Some("gsk-from-cli".into());
    src_cfg.set_custom_provider_in_memory(
        "bytez",
        "https://api.bytez.com/models/v2/openai/v1",
        Some("btz-123"),
        "Qwen/Qwen3-4B",
    );
    src_cfg.default_provider = "bytez".into();
    src_cfg.save_to(&src_cfg_path).unwrap();

    std::fs::write(&dst_cfg_path, "default_provider = \"groq\"\n").unwrap();
    std::env::set_var("MISTRAL_API_KEY", "shell-mistral-should-not-export");

    let exported = lontar::sync::export_bundle_from_persisted_path(&src_cfg_path, "4321", "cli").unwrap();
    std::fs::write(&bundle_file, format!("\n  {}\n", exported)).unwrap();

    // Verify shell env key was not leaked into exported bundle
    let decoded = lontar::sync::decode_bundle_to_payload(&exported, "4321").unwrap();
    assert_eq!(decoded.providers.get("mistral").unwrap().api_key, None);

    // Import from .lontar file path cleanly into dst_cfg_path
    let summary = lontar::sync::import_bundle_source_to_path(
        bundle_file.to_str().unwrap(),
        "4321",
        &dst_cfg_path,
        false,
    )
    .unwrap();
    std::env::remove_var("MISTRAL_API_KEY");

    assert_eq!(summary.default_provider, "bytez");
    let reloaded = Config::load_persisted_from(&dst_cfg_path).unwrap();
    assert_eq!(reloaded.groq_api_key.as_deref(), Some("gsk-from-cli"));
    assert_eq!(reloaded.mistral_api_key, None);
    assert!(reloaded.has_configured_provider("bytez"));
    assert!(dst_cfg_path.with_extension("toml.bak").exists());
}

#[test]
fn test_language_selection_and_system_prompt_directive() {
    use lontar::agent::Agent;
    use lontar::i18n::UiLang;

    assert_eq!(UiLang::all().len(), 12);
    let mut cfg = Config::default_without_env();
    assert_eq!(cfg.effective_language(), UiLang::Id);

    cfg.set_value_in_memory("language", "en").unwrap();
    assert_eq!(cfg.effective_language(), UiLang::En);
    let en_prompt = Agent::system_prompt_for_config(&cfg);
    assert!(en_prompt.contains("Reply in English"));

    cfg.set_value_in_memory("bahasa", "japanese").unwrap();
    assert_eq!(cfg.effective_language(), UiLang::Ja);
    let ja_prompt = Agent::system_prompt_for_config(&cfg);
    assert!(ja_prompt.contains("日本語で回答"));
}

#[test]
fn test_config_mcp_compaction_and_unix_permissions() {
    use lontar::mcp::McpServerConfig;

    let dir = tempdir().unwrap();
    let cfg_path = dir.path().join("config.toml");

    let mut cfg = Config::default_without_env();
    cfg.groq_api_key = Some("gsk-secret-perm".into());
    cfg.set_value_in_memory("auto_compact", "false").unwrap();
    cfg.set_value_in_memory("compact_threshold_tokens", "45000").unwrap();
    cfg.set_value_in_memory("sandbox_shell", "true").unwrap();
    cfg.mcp_servers.insert(
        "github".into(),
        McpServerConfig {
            command: "npx".into(),
            args: vec!["-y".into(), "server-github".into()],
            env: Default::default(),
            enabled: true,
        },
    );
    cfg.save_to(&cfg_path).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let reloaded = Config::load_persisted_from(&cfg_path).unwrap();
    assert!(!reloaded.auto_compact);
    assert_eq!(reloaded.compact_threshold_tokens, 45_000);
    assert!(reloaded.sandbox_shell);
    assert_eq!(reloaded.mcp_servers.get("github").unwrap().command, "npx");
}

#[test]
fn test_reasoning_effort_xhigh_and_settings_roundtrip() {
    let dir = tempdir().unwrap();
    let cfg_path = dir.path().join("reasoning.toml");

    let mut cfg = Config::default_without_env();
    assert_eq!(cfg.normalized_reasoning_effort(), Some("high"));

    cfg.set_value_in_memory("reasoning_effort", "xhigh").unwrap();
    assert_eq!(cfg.normalized_reasoning_effort(), Some("xhigh"));
    cfg.set_value_in_memory("orchestrator_enabled", "true").unwrap();
    assert!(cfg.orchestrator_enabled);
    assert!(cfg.set_value_in_memory("reasoning_effort", "ultra").is_err());

    cfg.save_to(&cfg_path).unwrap();
    let reloaded = Config::load_persisted_from(&cfg_path).unwrap();
    assert_eq!(reloaded.normalized_reasoning_effort(), Some("xhigh"));
    assert!(reloaded.orchestrator_enabled);

    cfg.set_value_in_memory("reasoning_effort", "off").unwrap();
    assert_eq!(cfg.normalized_reasoning_effort(), None);
}
