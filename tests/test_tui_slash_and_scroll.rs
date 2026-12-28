use std::path::PathBuf;
use chrono::Utc;
use lontar::document::DocumentEngine;
use lontar::tui::{TuiApp, SLASH_COMMANDS};
use lontar::session::Session;
use lontar::config::Config;

fn make_in_memory_session(provider: &str, model: &str) -> Session {
    Session {
        id: "test-in-memory-session".to_string(),
        name: "Test Session".to_string(),
        provider: provider.to_string(),
        model: model.to_string(),
        pinned: false,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        messages: Vec::new(),
    }
}

#[test]
fn test_slash_command_matching_and_dismissal() {
    let session = make_in_memory_session("openai", "gpt-4o");
    let config = Config::default();
    let mut app = TuiApp::new(session, config, false).unwrap();

    // 1. When typing '/', all commands should match
    app.input = "/".to_string();
    let matches = app.get_matching_slash_commands();
    assert_eq!(matches.len(), SLASH_COMMANDS.len());

    // 2. When typing '/co', should match /context add, /context list, /config set
    app.input = "/co".to_string();
    let matches = app.get_matching_slash_commands();
    let names: Vec<&str> = matches.iter().map(|m| m.name).collect();
    assert!(names.contains(&"/context add"));
    assert!(names.contains(&"/context list"));
    assert!(names.contains(&"/config set"));

    // 3. When typing '/context ', should match /context add, /context list, and /context remove
    app.input = "/context ".to_string();
    let matches = app.get_matching_slash_commands();
    let names: Vec<&str> = matches.iter().map(|m| m.name).collect();
    assert!(names.contains(&"/context add"));
    assert!(names.contains(&"/context list"));
    assert!(names.contains(&"/context remove"));
    assert_eq!(names.len(), 3);

    // 4. When typing '/context a', should only match /context add
    app.input = "/context a".to_string();
    let matches = app.get_matching_slash_commands();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].name, "/context add");

    // 5. When typing arguments like '/context add /path/to/file', suggestions should dismiss (empty)
    app.input = "/context add /Users/demo/file.pdf".to_string();
    let matches = app.get_matching_slash_commands();
    assert!(matches.is_empty(), "Slash suggestions should be dismissed while typing arguments!");
}

#[test]
fn test_user_screenshot_failing_strings_resolution() {
    // String case 1:
    let raw1 = "/Users/demo/Downloads/Soal_UTS_Network_Programming_TipeB1.pdf jelaskan ini sacsa ascas";
    let (path1, prompt1) = DocumentEngine::parse_path_and_prompt(raw1);
    assert_eq!(
        path1,
        PathBuf::from("/Users/demo/Downloads/Soal_UTS_Network_Programming_TipeB1.pdf")
    );
    assert_eq!(prompt1, Some("jelaskan ini sacsa ascas".to_string()));

    // String case 2 (macOS escaped spaces):
    let raw2 = "/Users/demo/Documents/Workspace/Perkuliahan/Pemograman/Pemograman\\ II/bab10.pdf baca ini";
    let (path2, prompt2) = DocumentEngine::parse_path_and_prompt(raw2);
    assert_eq!(
        path2,
        PathBuf::from("/Users/demo/Documents/Workspace/Perkuliahan/Pemograman/Pemograman II/bab10.pdf")
    );
    assert_eq!(prompt2, Some("baca ini".to_string()));
}

#[test]
fn test_horizontal_scrolling_viewport_calculations() {
    // Verify viewport calculations when input is long
    let total_chars: usize = 120;
    let avail_width: usize = 40;
    let margin = 4.min(avail_width / 4);

    // Test cursor at beginning:
    let cur_pos: usize = 0;
    let start = if cur_pos < avail_width.saturating_sub(margin) {
        0
    } else {
        (cur_pos + margin + 1)
            .saturating_sub(avail_width)
            .min(total_chars - avail_width)
    };
    let end = (start + avail_width).min(total_chars);
    assert_eq!(start, 0);
    assert_eq!(end, 40);

    // Test cursor at end:
    let cur_pos: usize = 120;
    let start = if cur_pos < avail_width.saturating_sub(margin) {
        0
    } else {
        (cur_pos + margin + 1)
            .saturating_sub(avail_width)
            .min(total_chars - avail_width)
    };
    let end = (start + avail_width).min(total_chars);
    assert_eq!(start, 80);
    assert_eq!(end, 120);

    // Visible slice length is never greater than avail_width
    assert!(end - start <= avail_width);
    // Relative cursor position is within [0, end - start]
    let slice_cur_pos = cur_pos - start;
    assert_eq!(slice_cur_pos, 40);
    assert!(slice_cur_pos <= avail_width);
}

#[test]
fn test_tui_apply_failover_and_configured_custom_provider_preserve() {
    use lontar::provider::FailoverInfo;

    let mut cfg = Config::default();
    // Keyless custom provider must still count as configured (not reset to lontar-free on restart)
    cfg.custom_providers.insert(
        "local-vllm".to_string(),
        lontar::config::CustomProviderConfig {
            name: "local-vllm".to_string(),
            base_url: "http://localhost:8000/v1".to_string(),
            api_key: None,
            model: "qwen2.5".to_string(),
        },
    );
    assert!(cfg.has_configured_provider("local-vllm"));

    let session = make_in_memory_session("local-vllm", "qwen2.5");
    let mut app = TuiApp::new(session, cfg, false).unwrap();

    assert_eq!(app.active_provider, "local-vllm");
    assert_eq!(app.active_model, "qwen2.5");

    // Simulate auto-switch notification + live model update (including discovered_models auto-sync!)
    let badge = app.apply_failover_with_save(
        Some(FailoverInfo {
            from_provider: "local-vllm".to_string(),
            from_model: "qwen2.5".to_string(),
            to_provider: "gemini".to_string(),
            to_model: "gemini-3.5-flash-lite".to_string(),
            reason: "model tidak tersedia / server sibuk".to_string(),
            discovered_models: Some(vec![
                "gemini-3.5-flash-lite".to_string(),
                "gemini-3.8-flash".to_string(),
            ]),
        }),
        false,
    );

    assert_eq!(app.active_provider, "gemini");
    assert_eq!(app.active_model, "gemini-3.5-flash-lite");
    assert_eq!(badge, "gemini-3.5-flash-lite gemini");
    assert!(app.messages.iter().any(|m| m.sender == "System" && m.text.contains("Auto-switch")));

    // Synced models from auto-switch must immediately show in Select Model modal & remove old static Gemini entries
    let gemini_in_modal: Vec<_> = app
        .get_filtered_models()
        .into_iter()
        .filter(|m| m.provider_id == "gemini")
        .collect();
    assert!(gemini_in_modal.iter().any(|m| m.model_id == "gemini-3.5-flash-lite" && m.tag == "● Active"));
    assert!(gemini_in_modal.iter().any(|m| m.model_id == "gemini-3.8-flash"));
    assert!(!gemini_in_modal.iter().any(|m| m.model_id == "gemini-3.5-flash"));

    // Transient failover (rate limit / timeout / 5xx) must NOT overwrite the user's primary selection
    let transient_badge = app.apply_failover_with_save(
        Some(FailoverInfo {
            from_provider: "gemini".to_string(),
            from_model: "gemini-3.5-flash-lite".to_string(),
            to_provider: "local-vllm".to_string(),
            to_model: "qwen2.5".to_string(),
            reason: "rate limit sementara (RPM/TPM) [HTTP 429: RPM burst]".to_string(),
            discovered_models: None,
        }),
        false,
    );
    assert_eq!(app.active_provider, "gemini");
    assert_eq!(app.active_model, "gemini-3.5-flash-lite");
    assert_eq!(transient_badge, "qwen2.5 local-vllm (failover)");
    assert!(app.messages.iter().any(|m| m.sender == "System" && m.text.contains("Failover sementara")));
}

#[test]
fn test_fetch_models_sync_adds_detected_and_removes_missing() {
    use lontar::router::LlmRouter;

    let mut cfg = Config::default();
    cfg.groq_api_key = Some("gsk-test".to_string());
    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let mut app = TuiApp::new(session, cfg, false).unwrap();

    // Before sync: static Groq models appear in Select Model modal
    let before_groq: Vec<String> = app
        .get_filtered_models()
        .into_iter()
        .filter(|m| m.provider_id == "groq")
        .map(|m| m.model_id)
        .collect();
    assert!(before_groq.contains(&"llama-3.3-70b-versatile".to_string()));
    assert!(before_groq.contains(&"llama-3.1-8b-instant".to_string()));

    // Exact 11 models returned by Groq API in user's screenshot
    let groq_live_raw = vec![
        "openai/gpt-oss-safeguard-20b".to_string(),
        "meta-llama/llama-prompt-guard-2-86m".to_string(),
        "qwen/qwen3.8-27b".to_string(),
        "canopylabs/orpheus-arabic-saudi".to_string(),
        "canopylabs/orpheus-v1-english".to_string(),
        "openai/gpt-oss-20b".to_string(),
        "allam-2-7b".to_string(),
        "openai/gpt-oss-120b".to_string(),
        "whisper-large-v3-turbo".to_string(),
        "whisper-large-v3".to_string(),
        "meta-llama/llama-prompt-guard-2-22m".to_string(),
    ];

    let summary = app.apply_fetched_models_with_save("groq", &groq_live_raw, false);
    assert!(summary.contains("4 model chat aktif"));
    assert!(summary.contains("+ Ditambahkan"));
    assert!(summary.contains("- Dihapus"));

    // Stale static models MUST be removed from Select Model modal (including "Recent")
    let after_groq: Vec<String> = app
        .get_filtered_models()
        .into_iter()
        .filter(|m| m.provider_id == "groq")
        .map(|m| m.model_id)
        .collect();
    assert!(!after_groq.contains(&"llama-3.3-70b-versatile".to_string()));
    assert!(!after_groq.contains(&"llama-3.1-8b-instant".to_string()));

    // Non-chat audio/guard models should NOT clutter chat selector
    assert!(!after_groq.contains(&"whisper-large-v3".to_string()));
    assert!(!after_groq.contains(&"canopylabs/orpheus-v1-english".to_string()));
    assert!(!after_groq.contains(&"meta-llama/llama-prompt-guard-2-86m".to_string()));

    // Live chat models MUST be added
    assert!(after_groq.contains(&"qwen/qwen3.8-27b".to_string()));
    assert!(after_groq.contains(&"openai/gpt-oss-120b".to_string()));
    assert!(after_groq.contains(&"openai/gpt-oss-20b".to_string()));
    assert!(after_groq.contains(&"allam-2-7b".to_string()));

    // Stale active model should have been switched automatically to flagship detected chat model
    assert_eq!(app.active_model, "openai/gpt-oss-120b");

    // Router failover should use synced live models and avoid removed static models
    let router = LlmRouter::new("groq", Some("openai/gpt-oss-120b"), &app.agent.config).unwrap();
    let fb_candidates = router.build_candidates("HTTP 429 rate limit");
    let same_prov_models: Vec<String> = fb_candidates
        .into_iter()
        .filter(|(p, _)| p == "groq")
        .map(|(_, m)| m)
        .collect();
    assert!(!same_prov_models.contains(&"llama-3.1-8b-instant".to_string()));
    assert!(same_prov_models.contains(&"qwen/qwen3.8-27b".to_string()));
}

#[test]
fn test_tui_prompt_queue_at_picker_and_modals() {
    use lontar::tui::QueuedPrompt;

    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let config = Config::default();
    let mut app = TuiApp::new(session, config, false).unwrap();

    // Queue FIFO ordering
    app.prompt_queue.push_back(QueuedPrompt {
        prompt: "Task pertama".to_string(),
        mode: "build".to_string(),
        artifact_path: None,
        display_text: "Task pertama".to_string(),
    });
    app.prompt_queue.push_back(QueuedPrompt {
        prompt: "Task kedua".to_string(),
        mode: "plan".to_string(),
        artifact_path: None,
        display_text: "Task kedua".to_string(),
    });
    assert_eq!(app.prompt_queue.len(), 2);
    assert_eq!(app.prompt_queue.pop_front().unwrap().prompt, "Task pertama");
    assert_eq!(app.prompt_queue.pop_front().unwrap().prompt, "Task kedua");

    // Modals open & close cleanly
    app.open_permissions_modal();
    assert!(app.show_permissions_modal);
    assert!(!app.show_usage_modal);

    app.open_usage_modal();
    assert!(app.show_usage_modal);
    assert!(!app.show_permissions_modal);

    // `@` picker autocomplete in current repo root
    app.input = "Analisa @Car".to_string();
    app.cursor_position = app.input.len();
    let (_start, matches) = app.get_matching_at_files();
    // Only assert autocomplete mechanics cleanly without assuming specific CWD contents
    if let Some(first) = matches.first().cloned() {
        assert!(app.complete_at_file(&first));
        assert!(app.input.contains('@'));
    }
}

#[test]
fn test_tui_session_batch_select_and_delete_confirmation() {
    use lontar::session::SessionHeader;

    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let config = Config::default();
    let mut app = TuiApp::new(session, config, false).unwrap();

    // Populate in-memory session headers (isolated from disk ~/.config/lontar)
    let now = Utc::now();
    app.sessions_list = vec![
        SessionHeader {
            id: "sess-1".to_string(),
            name: "Buat App Keuangan".to_string(),
            provider: "groq".to_string(),
            model: "llama-3.3-70b".to_string(),
            pinned: false,
            message_count: 4,
            updated_at: now,
        },
        SessionHeader {
            id: "sess-2".to_string(),
            name: "".to_string(),
            provider: "groq".to_string(),
            model: "llama-3.3-70b".to_string(),
            pinned: false,
            message_count: 0,
            updated_at: now,
        },
        SessionHeader {
            id: "sess-3".to_string(),
            name: "Riset CRootJS".to_string(),
            provider: "openrouter".to_string(),
            model: "mistral-nemo".to_string(),
            pinned: false,
            message_count: 2,
            updated_at: now,
        },
    ];
    app.show_sessions_modal = true;
    app.selected_session_index = 0;

    // 1. Single delete confirmation when no batch checkbox is selected
    app.request_delete_sessions_confirmation();
    let single_confirm = app.pending_session_delete.as_ref().expect("Expected single delete confirm");
    assert!(!single_confirm.is_batch);
    assert_eq!(single_confirm.ids, vec!["sess-1".to_string()]);
    assert_eq!(single_confirm.names, vec!["Buat App Keuangan".to_string()]);
    app.cancel_delete_sessions();
    assert!(app.pending_session_delete.is_none());

    // 2. Batch toggle & batch delete confirmation
    app.toggle_batch_select_session("sess-1");
    app.toggle_batch_select_session("sess-3");
    assert_eq!(app.batch_selected_session_ids.len(), 2);

    app.request_delete_sessions_confirmation();
    let batch_confirm = app.pending_session_delete.as_ref().expect("Expected batch delete confirm");
    assert!(batch_confirm.is_batch);
    assert_eq!(batch_confirm.ids.len(), 2);
    assert!(batch_confirm.ids.contains(&"sess-1".to_string()));
    assert!(batch_confirm.ids.contains(&"sess-3".to_string()));
    app.cancel_delete_sessions();
    assert!(app.pending_session_delete.is_none());

    // 3. Select all & deselect all visible
    app.batch_selected_session_ids.clear();
    app.toggle_batch_select_all_visible();
    assert_eq!(app.batch_selected_session_ids.len(), 3);
    app.toggle_batch_select_all_visible();
    assert!(app.batch_selected_session_ids.is_empty());
}

#[test]
fn test_tui_drag_selection_text_extraction() {
    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let config = Config::default();
    let mut app = TuiApp::new(session, config, false).unwrap();

    app.rendered_visual_lines = vec![
        "   Halo dunia pemrograman Rust".to_string(),
        "   Baris kedua teks jawaban".to_string(),
        "   Baris ketiga selesai".to_string(),
    ];
    app.selection_anchor = Some((0, 8));
    app.selection_cursor = Some((1, 14));

    let extracted = app.extract_selected_chat_text();
    assert_eq!(extracted, "dunia pemrograman Rust\n   Baris kedua");

    // Reverse drag direction (bottom-up) works identically
    app.selection_anchor = Some((1, 14));
    app.selection_cursor = Some((0, 8));
    assert_eq!(app.extract_selected_chat_text(), "dunia pemrograman Rust\n   Baris kedua");
}

#[test]
fn test_tui_media_attach_and_inspector_preview() {
    use image::{ImageBuffer, Rgba};
    use tempfile::tempdir;

    let session = make_in_memory_session("gemini", "gemini-3.5-flash");
    let config = Config::default();
    let mut app = TuiApp::new(session, config, false).unwrap();

    // Slash command matching includes /media commands
    app.input = "/media".to_string();
    let media_cmds = app.get_matching_slash_commands();
    let names: Vec<&str> = media_cmds.iter().map(|c| c.name).collect();
    assert!(names.contains(&"/media attach"));
    assert!(names.contains(&"/media preview"));
    assert!(names.contains(&"/media generate"));

    // Attach PNG and open Media Inspector modal
    let dir = tempdir().unwrap();
    let img_path = dir.path().join("preview_card.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(16, 16, |_, _| Rgba([40, 180, 240, 255]));
    img.save(&img_path).unwrap();

    let att = app.attach_media_path(&img_path).unwrap();
    assert_eq!(att.mime_type, "image/png");
    assert_eq!(app.pending_media.len(), 1);

    app.open_media_modal();
    assert!(app.show_media_modal);
    assert!(app.media_preview_meta.is_some());
    assert!(app.media_preview_lines.iter().any(|l| l.spans.iter().any(|s| s.content.contains('▀'))));

    // Queued media stays in sync when clearing queues and forcing prompts
    use lontar::tui::QueuedPrompt;
    app.pending_media.push(att.clone());
    app.queued_media.push_back(std::mem::take(&mut app.pending_media));
    app.prompt_queue.push_back(QueuedPrompt {
        prompt: "queued".to_string(),
        mode: "build".to_string(),
        artifact_path: None,
        display_text: "queued".to_string(),
    });
    assert_eq!(app.queued_media.len(), 1);
    app.clear_prompt_queue();
    assert!(app.prompt_queue.is_empty());
    assert!(app.queued_media.is_empty());

    // Batch `--media` helper attaches valid media and reports invalid paths without panicking
    let missing_path = dir.path().join("missing.png");
    let errs = app.attach_media_paths(&[
        img_path.to_string_lossy().to_string(),
        missing_path.to_string_lossy().to_string(),
    ]);
    assert_eq!(app.pending_media.len(), 1);
    assert_eq!(errs.len(), 1);
}

#[test]
fn test_recent_models_stay_above_all_groups_and_delete_model_and_connection() {
    let mut cfg = Config::default();
    cfg.groq_api_key = Some("gsk-test".to_string());
    cfg.set_custom_provider_in_memory(
        "huggingface",
        "https://router.huggingface.co/v1",
        Some("hf_test_secret"),
        "meta-llama/Llama-3.1-8B-Instruct",
    );

    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let mut app = TuiApp::new(session, cfg, false).unwrap();

    // Sync live models for groq (this previously pushed "GROQ (Synced Live)" BEFORE "Recent")
    let _ = app.apply_fetched_models_with_save(
        "groq",
        &[
            "openai/gpt-oss-120b".to_string(),
            "qwen/qwen3.8-27b".to_string(),
        ],
        false,
    );

    // Switch active model to Hugging Face model (without touching user disk config)
    app.agent
        .config
        .activate_provider_in_memory("huggingface", Some("meta-llama/Llama-3.1-8B-Instruct"));
    app.active_provider = "huggingface".to_string();
    app.active_model = "meta-llama/Llama-3.1-8B-Instruct".to_string();
    app.agent.update_provider("huggingface", Some("meta-llama/Llama-3.1-8B-Instruct"));

    let models = app.get_filtered_models();
    assert!(!models.is_empty());
    // Newly used model MUST appear at index 0 inside "Recent", ABOVE "Synced Live" & other groups
    assert_eq!(models[0].group, "Recent");
    assert_eq!(models[0].provider_id, "huggingface");
    assert_eq!(models[0].model_id, "meta-llama/Llama-3.1-8B-Instruct");
    assert_eq!(models[0].tag, "● Active");

    let last_recent_idx = models.iter().rposition(|m| m.group == "Recent").unwrap();
    let first_non_recent_idx = models.iter().position(|m| m.group != "Recent").unwrap();
    assert!(
        last_recent_idx < first_non_recent_idx,
        "Every Recent item must appear strictly above non-Recent groups"
    );

    // Delete single AI model from groq synced list while keeping groq API key intact
    let msg = app
        .remove_ai_model_with_save("groq", "qwen/qwen3.8-27b", false)
        .unwrap();
    assert!(msg.contains("qwen/qwen3.8-27b"));
    assert!(app.agent.config.has_configured_provider("groq"));
    assert!(!app
        .get_filtered_models()
        .iter()
        .any(|m| m.provider_id == "groq" && m.model_id == "qwen/qwen3.8-27b"));

    // Disconnect huggingface API connection completely
    let dc_msg = app
        .disconnect_provider_connection_with_save("huggingface", false)
        .unwrap();
    assert!(dc_msg.contains("huggingface"));
    assert!(!app.agent.config.has_configured_provider("huggingface"));
    assert!(!app
        .get_filtered_models()
        .iter()
        .any(|m| m.provider_id == "huggingface"));
    // Active provider must fallback cleanly away from deleted huggingface
    assert_ne!(app.active_provider, "huggingface");
}

#[test]
fn test_tui_export_import_keys() {
    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let mut cfg = Config::default_without_env();
    cfg.groq_api_key = Some("gsk-tui-sync".to_string());
    cfg.default_provider = "groq".to_string();

    let mut src_app = TuiApp::new(session.clone(), cfg, false).unwrap();
    src_app.input = "/export".to_string();
    let slash_names: Vec<&str> = src_app
        .get_matching_slash_commands()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(slash_names.contains(&"/export-keys"));

    src_app.input = "/im".to_string();
    let imp_names: Vec<&str> = src_app
        .get_matching_slash_commands()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(imp_names.contains(&"/import-keys"));

    let bundle = src_app.export_keys_bundle("7890", None, false).unwrap();
    assert!(bundle.starts_with("lontar1."));

    let mut dst_app = TuiApp::new(session, Config::default_without_env(), false).unwrap();
    let msg = dst_app
        .import_keys_bundle_with_save(&bundle, "7890", false, false)
        .unwrap();
    assert!(!msg.contains("7890"));
    assert_eq!(dst_app.agent.config.groq_api_key.as_deref(), Some("gsk-tui-sync"));
    assert_eq!(dst_app.active_provider, "groq");
}

#[test]
fn test_tui_language_slash_and_modal_switching() {
    use lontar::i18n::UiLang;

    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let mut cfg = Config::default_without_env();
    cfg.groq_api_key = Some("gsk-lang-test".to_string());
    cfg.default_provider = "groq".to_string();

    let mut app = TuiApp::new(session, cfg, false).unwrap();
    app.input = "/la".to_string();
    let matches: Vec<&str> = app
        .get_matching_slash_commands()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(matches.contains(&"/language"));

    app.open_language_modal();
    assert!(app.show_language_modal);

    app.apply_language_selection(UiLang::Ja, false);
    assert_eq!(app.ui_lang(), UiLang::Ja);
    assert!(app.messages.iter().any(|m| m.text.contains("日本語")));

    for cmd in ["/compact", "/undo", "/mcp", "/queue"] {
        app.input = cmd[..3].to_string();
        let m: Vec<&str> = app.get_matching_slash_commands().into_iter().map(|s| s.name).collect();
        assert!(m.contains(&cmd), "Missing slash command {} for prefix {}", cmd, app.input);
    }
    assert!(app.streaming_text.is_empty());
}

#[test]
fn test_tui_edit_and_delete_queued_prompts() {
    use lontar::tui::state::QueuedPrompt;

    let session = make_in_memory_session("groq", "llama-3.3-70b-versatile");
    let mut cfg = Config::default_without_env();
    cfg.groq_api_key = Some("gsk-queue-test".to_string());
    cfg.default_provider = "groq".to_string();

    let mut app = TuiApp::new(session, cfg, false).unwrap();
    app.prompt_queue.push_back(QueuedPrompt {
        prompt: "Prompt antrean pertama".to_string(),
        mode: "build".to_string(),
        artifact_path: None,
        display_text: "Prompt antrean pertama".to_string(),
    });
    app.queued_media.push_back(Vec::new());
    app.prompt_queue.push_back(QueuedPrompt {
        prompt: "Prompt antrean kedua".to_string(),
        mode: "build".to_string(),
        artifact_path: None,
        display_text: "Prompt antrean kedua".to_string(),
    });
    app.queued_media.push_back(Vec::new());

    // 1. In-place edit of item #1 via `/queue edit 1 <teks baru>`
    app.handle_queue_command("/queue edit 1 Prompt pertama direvisi");
    assert_eq!(app.prompt_queue.len(), 2);
    assert_eq!(app.prompt_queue[0].prompt, "Prompt pertama direvisi");
    assert_eq!(app.prompt_queue[0].display_text, "Prompt pertama direvisi");

    // 2. Pop last queued prompt into composer (same path as Ctrl+Y / `/queue edit`)
    let popped = app.pop_last_queued_for_edit().expect("should pop last queued");
    assert_eq!(popped.prompt, "Prompt antrean kedua");
    assert_eq!(app.input, "Prompt antrean kedua");
    assert_eq!(app.cursor_position, app.input.chars().count());
    assert_eq!(app.prompt_queue.len(), 1);
    assert_eq!(app.queued_media.len(), 1);

    // 3. Delete remaining queued prompt #1 via `/queue del 1`
    app.handle_queue_command("/queue del 1");
    assert!(app.prompt_queue.is_empty());
    assert!(app.queued_media.is_empty());

    // 4. Accidental 2000-char paste -> Ctrl+A arm + clear_input wipes all instantly
    app.input = "x".repeat(2000);
    app.cursor_position = 2000;
    app.input_select_all_armed = true;
    app.clear_input();
    assert!(app.input.is_empty());
    assert_eq!(app.cursor_position, 0);
    assert!(!app.input_select_all_armed);
}

#[test]
fn test_smart_retry_resumes_after_partial_tool_progress_and_formats_timeout_detail() {
    use lontar::session::{ChatMessage, ToolCall};
    use lontar::tui::{format_api_error, ChatMessageItem};

    let cfg = Config::default_without_env();
    let mut session = make_in_memory_session("inferway2", "qwen/qwen4-35b-a3b-uncensored");
    session.messages.push(ChatMessage::user("Refactor modul A dan B"));
    session.messages.push(ChatMessage::assistant(
        None,
        Some(vec![ToolCall {
            id: "call_1".to_string(),
            name: "edit_file".to_string(),
            arguments: r#"{"path":"src/a.rs"}"#.to_string(),
        }]),
        Some("inferway2:qwen/qwen4-35b-a3b-uncensored".to_string()),
    ));
    session.messages.push(ChatMessage::tool_response(
        "call_1".to_string(),
        "Berhasil mengedit src/a.rs".to_string(),
    ));

    let mut app = TuiApp::new(session, cfg, false).unwrap();
    app.last_submitted_prompt = Some(("Refactor modul A dan B".to_string(), Vec::new()));
    app.messages.push(ChatMessageItem {
        sender: "User".to_string(),
        text: "Refactor modul A dan B".to_string(),
        reasoning: None,
        tokens: None,
        mode_name: "Build".to_string(),
        mode_color: ratatui::style::Color::Yellow,
        model_info: "qwen4 inferway2".to_string(),
    });
    app.messages.push(ChatMessageItem {
        sender: "Error".to_string(),
        text: "✖ inferway2: Gagal terhubung ke jaringan provider".to_string(),
        reasoning: None,
        tokens: None,
        mode_name: "Build".to_string(),
        mode_color: ratatui::style::Color::Yellow,
        model_info: "qwen4 inferway2".to_string(),
    });

    assert!(app.has_partial_progress_after_last_user());
    let (resume_prompt, resume_media) = app
        .prepare_retry_or_regenerate()
        .expect("should produce resume prompt");
    assert!(resume_prompt.contains("Lanjutkan langsung"));
    assert!(resume_media.is_empty());
    // Must preserve the completed tool step in session history instead of wiping it
    assert_eq!(app.session.messages.iter().filter(|m| m.role == "tool").count(), 1);
    // Error banner popped, original User message preserved
    assert_eq!(app.messages.last().map(|m| m.sender.as_str()), Some("User"));

    // Timeout formatting must retain real provider name & duration detail
    let formatted = format_api_error(
        "koneksi timeout pada provider inferway2 (tidak ada respons dalam 90 detik)",
    );
    assert!(formatted.contains("inferway2"), "got: {}", formatted);
    assert!(formatted.contains("90 detik"), "got: {}", formatted);
}

#[test]
fn test_tui_cached_selection_and_token_cache() {
    let mut cfg = Config::default_without_env();
    cfg.groq_api_key = Some("gsk_dummy".to_string());
    let mut session = lontar::session::SessionStore::new_draft(
        Some("Cache Test".to_string()),
        "groq".to_string(),
        "llama-3.3-70b-versatile".to_string(),
    );
    session
        .messages
        .push(lontar::session::ChatMessage::user("Halo dunia, ini tes cache token."));

    let mut app = TuiApp::new(session, cfg, false).unwrap();
    let tok1 = app.cached_session_tokens();
    let tok2 = app.cached_session_tokens();
    assert!(tok1 > 0);
    assert_eq!(tok1, tok2);

    // Selection must work lazily from msg_render_cache even when rendered_visual_lines is empty
    assert!(app.rendered_visual_lines.is_empty());
    app.msg_render_cache.push(lontar::tui::state::CachedMsgRender {
        key: 42,
        width: 80,
        rows: Vec::new(),
        plain_lines: vec![
            "Baris pertama hasil cache".to_string(),
            "Baris kedua hasil cache".to_string(),
        ],
    });
    app.selection_anchor = Some((0, 6));
    app.selection_cursor = Some((0, 12));
    assert_eq!(app.extract_selected_chat_text(), "pertama");
}
