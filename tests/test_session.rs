use lontar::session::{ChatMessage, Session, SessionStore, ToolCall};

#[test]
fn test_chat_message_creation() {
    let msg_user = ChatMessage::user("Halo dunia");
    assert_eq!(msg_user.role, "user");
    assert_eq!(msg_user.content.as_deref(), Some("Halo dunia"));

    let msg_sys = ChatMessage::system("System instructions");
    assert_eq!(msg_sys.role, "system");
    assert_eq!(msg_sys.content.as_deref(), Some("System instructions"));

    let tool_call = ToolCall {
        id: "call_1".to_string(),
        name: "read_file".to_string(),
        arguments: r#"{"path":"test.txt"}"#.to_string(),
    };
    let msg_asst = ChatMessage::assistant(
        Some("Memeriksa file...".to_string()),
        Some(vec![tool_call]),
        Some("groq:llama-3.3-70b-versatile".to_string()),
    );
    assert_eq!(msg_asst.role, "assistant");
    assert_eq!(msg_asst.tool_calls.as_ref().unwrap().len(), 1);
    assert_eq!(msg_asst.model_attribution.as_deref(), Some("groq:llama-3.3-70b-versatile"));

    let msg_tool = ChatMessage::tool_response("call_1".to_string(), "File content here".to_string());
    assert_eq!(msg_tool.role, "tool");
    assert_eq!(msg_tool.tool_call_id.as_deref(), Some("call_1"));
}

#[test]
fn test_session_serialization() {
    let mut sess = Session {
        id: "test-sess-123".to_string(),
        name: "Test Session".to_string(),
        provider: "groq".to_string(),
        model: "llama-3.3-70b-versatile".to_string(),
        pinned: false,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        messages: Vec::new(),
    };

    sess.messages.push(ChatMessage::user("Test prompt"));
    sess.messages.push(ChatMessage::assistant(Some("Test response".to_string()), None, None));

    let json_str = serde_json::to_string(&sess).expect("Failed to serialize session");
    let deserialized: Session = serde_json::from_str(&json_str).expect("Failed to deserialize session");

    assert_eq!(deserialized.id, "test-sess-123");
    assert_eq!(deserialized.name, "Test Session");
    assert_eq!(deserialized.messages.len(), 2);
}

#[test]
fn test_session_placeholder_and_title_summarization() {
    assert!(SessionStore::is_unnamed_or_code(""));
    assert!(SessionStore::is_unnamed_or_code("   "));
    assert!(SessionStore::is_unnamed_or_code("Session-a1b2c3d4"));
    assert!(!SessionStore::is_unnamed_or_code("Buat Aplikasi Keuangan"));

    assert_eq!(SessionStore::display_name(""), "(Sesi Baru - menanti prompt)");
    assert_eq!(SessionStore::display_name("Session-1234abcd"), "(Sesi Baru - menanti prompt)");
    assert_eq!(SessionStore::display_name("Riset Rust CLI"), "Riset Rust CLI");

    // Short prompt -> clean capitalized title
    assert_eq!(
        SessionStore::summarize_title_from_prompt("buat app keuangan"),
        "Buat app keuangan"
    );

    // Long prompt -> condensed to <= 7 words / 46 chars with ellipsis
    let long = SessionStore::summarize_title_from_prompt(
        "Tolong buatkan aplikasi manajemen keuangan pribadi lengkap dengan dashboard grafik laporan bulanan dan export csv"
    );
    assert!(long.ends_with('…'));
    assert!(long.chars().count() <= 47);

    // @file and /skill prefix cleanup
    assert_eq!(
        SessionStore::summarize_title_from_prompt("analisa @crootagent/src/main.rs ini"),
        "Analisa main.rs ini"
    );
    assert_eq!(
        SessionStore::summarize_title_from_prompt("/skill web-examine riset tentang croot.js"),
        "Riset tentang croot.js"
    );

    // System prompt instructs model to confirm with numbered options instead of assuming
    let sys_prompt = lontar::agent::Agent::default_system_prompt();
    assert!(sys_prompt.contains("Jangan asal membuat asumsi"));
    assert!(sys_prompt.contains("opsi pilihan bernomor"));
}

#[test]
fn test_session_store_save_updates_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("LONTAR_CONFIG_DIR", dir.path());

    let old_ts = chrono::Utc::now() - chrono::Duration::hours(5);
    let sess = Session {
        id: "sess-updated-at-check".to_string(),
        name: "Sesi Timestamp".to_string(),
        provider: "groq".to_string(),
        model: "llama-3.3-70b-versatile".to_string(),
        pinned: false,
        created_at: old_ts,
        updated_at: old_ts,
        messages: vec![ChatMessage::user("Halo")],
    };
    SessionStore::save(&sess).expect("save failed");
    let loaded = SessionStore::load("sess-updated-at-check").expect("load failed");
    assert!(
        loaded.updated_at > old_ts,
        "Expected updated_at ({}) to advance past old timestamp ({})",
        loaded.updated_at,
        old_ts
    );
    std::env::remove_var("LONTAR_CONFIG_DIR");
}
