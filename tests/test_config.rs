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
