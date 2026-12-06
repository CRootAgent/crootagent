use lontar::config::{Config, RecentModelEntry};
use lontar::sync::{
    apply_payload_to_config, decode_bundle_to_payload, export_bundle_from_config,
    export_bundle_with_nonce, payload_from_config, ImportMode, SyncPayloadV1,
    SyncProviderEntry,
};
use std::collections::BTreeMap;

#[test]
fn test_sync_roundtrip_filter_unconfigured_wrong_pin_and_merge() {
    let mut src_cfg = Config::default_without_env();
    src_cfg.groq_api_key = Some("gsk-live-123".into());
    src_cfg.groq_model = "llama-3.3-70b-versatile".into();
    src_cfg.gemini_api_key = None;
    src_cfg.gemini_model = "gemini-3.5-flash-lite".into();
    src_cfg.set_custom_provider_in_memory(
        "huggingface",
        "https://router.huggingface.co/v1",
        Some("hf_test_abc"),
        "Qwen/Qwen3-4B",
    );
    src_cfg.default_provider = "groq".into();

    // PIN too short (<4 chars) must fail
    assert!(export_bundle_from_config(&src_cfg, "123", "cli").is_err());

    let token = export_bundle_from_config(&src_cfg, "2468", "cli").unwrap();
    assert!(token.starts_with("lontar1."));

    // Wrong PIN, malformed string, and oversized input must fail cleanly
    assert!(decode_bundle_to_payload(&token, "9999").is_err());
    assert!(decode_bundle_to_payload("not-a-bundle", "2468").is_err());
    assert!(decode_bundle_to_payload(&"x".repeat(1_100_000), "2468").is_err());

    // Whitespace / newlines around .lontar file contents still decrypt cleanly
    let padded_token = format!("  \r\n{}\n  ", token);
    let decoded = decode_bundle_to_payload(&padded_token, "2468").unwrap();

    // Unconfigured built-in provider MUST NOT export default model to avoid overwriting receiver
    let gem_entry = decoded.providers.get("gemini").unwrap();
    assert_eq!(gem_entry.api_key, None);
    assert_eq!(gem_entry.model, None);

    let groq_entry = decoded.providers.get("groq").unwrap();
    assert_eq!(groq_entry.api_key.as_deref(), Some("gsk-live-123"));
    assert_eq!(groq_entry.model.as_deref(), Some("llama-3.3-70b-versatile"));

    let mut dst_cfg = Config::default_without_env();
    dst_cfg.gemini_api_key = Some("AIza-keep-existing".into());
    dst_cfg.gemini_model = "gemini-2.5-pro".into();
    dst_cfg.ollama_base_url = Some("http://localhost:11434".into());

    let summary = apply_payload_to_config(&mut dst_cfg, decoded, ImportMode::Merge);
    assert!(summary.imported_providers >= 2);
    assert_eq!(dst_cfg.gemini_api_key.as_deref(), Some("AIza-keep-existing"));
    assert_eq!(dst_cfg.gemini_model, "gemini-2.5-pro");
    assert_eq!(dst_cfg.groq_api_key.as_deref(), Some("gsk-live-123"));
    assert_eq!(dst_cfg.default_provider, "groq");
    assert_eq!(dst_cfg.ollama_base_url.as_deref(), Some("http://localhost:11434/v1"));
    assert!(dst_cfg.has_configured_provider("huggingface"));
}

#[test]
fn test_sync_deterministic_cross_platform_vector() {
    let salt: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let iv: [u8; 12] = [16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27];

    let mut providers = BTreeMap::new();
    providers.insert(
        "groq".to_string(),
        SyncProviderEntry {
            api_key: Some("gsk-vector-1234".to_string()),
            model: Some("llama-3.3-70b-versatile".to_string()),
            base_url: None,
        },
    );

    let payload = SyncPayloadV1 {
        v: 1,
        exported_at: "2026-12-02T01:30:00Z".to_string(),
        source: "cli".to_string(),
        default_provider: "groq".to_string(),
        providers,
        custom_providers: BTreeMap::new(),
        exa_api_key: None,
        recent_models: vec![RecentModelEntry {
            provider_id: "groq".to_string(),
            model_id: "llama-3.3-70b-versatile".to_string(),
        }],
        synced_models: BTreeMap::new(),
        hidden_models: Vec::new(),
    };

    let token = export_bundle_with_nonce(&payload, "lontar2026", &salt, &iv).unwrap();
    let expected_golden = "lontar1.AAECAwQFBgcICQoLDA0ODw.EBESExQVFhcYGRob.jku98diZ9a6DNLCX2j4OzvKK-Yz3OW95nH4hUDIJGtCJ_ztYoKKvPGh3vaaOcEFejG20z5jA43EIgg_NxBCSqbO-6CUnS5nF-9g769oVHeIInlJMLhvJT1bHBTF18g6GimlSjM1WvAI-L6iw3r5OGL8wKomU1mvAfwf36CUQYaLzY6RZp4eDL-IsXpqKGJcWhC2OrwqByMbQSy-JLg-C-S9IKrseBymaNzTKZXdxbRsl1eT-tDR3J4wJ6J7nN00bATemm6VPJGHw6e8ytI7do7HRdMLd8jrcqlvCR7BFjRTPxH4VAYPJWDcYEAGcxe3xh7I2vjmgKUEtQ2-3orNaSy6Y599hJdgZzEwWmq6FlNnKTd6BpwM8338p_KtZmrL50tQbtSEnyx5BE9SyI9LeRHw46xG2HT9jpNvtWLjzLV_lisQeDe1cJCDQuUCzEvYKkC3JUxpdQDKyLelupPi_Seh8fY1y9G4";
    assert_eq!(token, expected_golden);

    let roundtrip = decode_bundle_to_payload(&token, "lontar2026").unwrap();
    assert_eq!(
        roundtrip.providers.get("groq").and_then(|p| p.api_key.as_deref()),
        Some("gsk-vector-1234")
    );
    assert_eq!(roundtrip.default_provider, "groq");

    // Verify payload_from_config excludes default Ollama if user didn't touch it
    let empty_cfg = Config::default_without_env();
    let empty_payload = payload_from_config(&empty_cfg, "cli");
    assert_eq!(empty_payload.providers.get("ollama").unwrap().base_url, None);

    // Missing .lontar path must report missing file instead of treating filename as bundle token
    let tmp_cfg = std::env::temp_dir().join("lontar_missing_bundle_test_cfg.toml");
    let err = lontar::sync::import_bundle_source_to_path(
        "tidak-ada-berkas.lontar",
        "2468",
        &tmp_cfg,
        false,
    )
    .unwrap_err();
    assert!(
        err.to_string().to_lowercase().contains("tidak ditemukan"),
        "expected missing-file message, got: {err}"
    );
}
