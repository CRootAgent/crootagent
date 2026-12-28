use lontar::db::{Database, DbChunk, DbDocument, DbSession, DbTestLog};

#[test]
fn test_db_initialization_and_seeding() {
    let db = Database::open_in_memory().expect("Failed to open in-memory database");
    let providers = db.list_providers().expect("Failed to list providers");

    assert_eq!(providers.len(), 8);
    let groq = providers.iter().find(|p| p.id == "groq").expect("Groq provider missing");
    assert!(groq.is_free);
    assert_eq!(groq.default_model, "llama-3.3-70b-versatile");

    let gemini = providers.iter().find(|p| p.id == "gemini").expect("Gemini provider missing");
    assert!(gemini.is_free);
}

#[test]
fn test_db_session_crud() {
    let db = Database::open_in_memory().expect("Failed to open in-memory database");
    let session = DbSession {
        id: "sess-abc-123".to_string(),
        name: "Proyek 2 Sprint".to_string(),
        created_at: "2026-11-23T10:00:00Z".to_string(),
        updated_at: "2026-11-23T10:30:00Z".to_string(),
        provider: "groq".to_string(),
        model: "llama-3.3-70b-versatile".to_string(),
        total_tokens: 1540,
    };

    // Insert
    db.insert_session(&session).expect("Failed to insert session");

    // Read / Get
    let fetched = db.get_session("sess-abc-123").expect("Query failed");
    assert!(fetched.is_some());
    let fetched = fetched.unwrap();
    assert_eq!(fetched.name, "Proyek 2 Sprint");
    assert_eq!(fetched.provider, "groq");
    assert_eq!(fetched.total_tokens, 1540);

    // List
    let list = db.list_sessions().expect("Failed to list sessions");
    assert_eq!(list.len(), 1);

    // Delete
    let deleted = db.delete_session("sess-abc-123").expect("Failed to delete session");
    assert!(deleted);
    let after_delete = db.get_session("sess-abc-123").expect("Query failed");
    assert!(after_delete.is_none());
}

#[test]
fn test_db_document_and_chunks() {
    let db = Database::open_in_memory().expect("Failed to open in-memory database");

    // Create session parent
    let session = DbSession {
        id: "sess-doc-1".to_string(),
        name: "Doc Session".to_string(),
        created_at: "2026-11-23T10:00:00Z".to_string(),
        updated_at: "2026-11-23T10:00:00Z".to_string(),
        provider: "gemini".to_string(),
        model: "gemini-1.5-flash".to_string(),
        total_tokens: 0,
    };
    db.insert_session(&session).unwrap();

    let doc = DbDocument {
        id: "doc-uuid-1".to_string(),
        session_id: "sess-doc-1".to_string(),
        file_path: "/docs/arsitektur.md".to_string(),
        file_type: "md".to_string(),
        file_size: 4096,
        file_hash: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string(),
        chunk_count: 2,
        created_at: "2026-11-23T10:00:00Z".to_string(),
    };

    let chunks = vec![
        DbChunk {
            id: 0,
            document_id: "doc-uuid-1".to_string(),
            chunk_index: 0,
            content: "Arsitektur Lontar CLI berbasis Rust.".to_string(),
            token_estimate: 6,
        },
        DbChunk {
            id: 0,
            document_id: "doc-uuid-1".to_string(),
            chunk_index: 1,
            content: "Integrasi dokumen gaya NotebookLM dan failover provider gratis.".to_string(),
            token_estimate: 8,
        },
    ];

    db.insert_document(&doc, &chunks).expect("Insert document failed");

    let docs = db.list_documents("sess-doc-1").expect("List docs failed");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].file_path, "/docs/arsitektur.md");

    let fetched_chunks = db.get_document_chunks("doc-uuid-1").expect("Get chunks failed");
    assert_eq!(fetched_chunks.len(), 2);
    assert_eq!(fetched_chunks[0].chunk_index, 0);
    assert!(fetched_chunks[1].content.contains("NotebookLM"));

    // Clear documents
    db.clear_session_documents("sess-doc-1").expect("Clear docs failed");
    let after_clear = db.list_documents("sess-doc-1").unwrap();
    assert_eq!(after_clear.len(), 0);
}

#[test]
fn test_db_test_logs() {
    let db = Database::open_in_memory().expect("Failed to open in-memory database");

    let log = DbTestLog {
        id: 0,
        session_id: "sess-test".to_string(),
        test_name: "test_cargo_coverage".to_string(),
        status: "PASS".to_string(),
        output: "All 15 tests passed with 100% success rate".to_string(),
        duration_ms: 125,
        timestamp: "2026-11-23T11:00:00Z".to_string(),
    };

    db.insert_test_log(&log).expect("Failed to insert test log");

    let logs = db.list_test_logs().expect("Failed to list test logs");
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].test_name, "test_cargo_coverage");
    assert_eq!(logs[0].status, "PASS");
}

#[test]
fn test_ensure_session_same_basename_ingest_and_empty_delete_guard() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("legacy.db");

    // Simulate pre-Modul-B SQLite table without `file_hash` column
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw legacy db");
        conn.execute_batch(
            r#"
            CREATE TABLE sessions (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                total_tokens INTEGER DEFAULT 0
            );
            CREATE TABLE documents (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_type TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                chunk_count INTEGER NOT NULL,
                created_at TEXT NOT NULL,
                FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE CASCADE
            );
            "#,
        )
        .expect("create legacy schema");
    }

    // Opening with Database::open migrates `file_hash` seamlessly
    let db = Database::open(db_path).expect("migrate legacy db");
    let sess = DbSession {
        id: "sess-loaded-json".to_string(),
        name: "Loaded Session".to_string(),
        created_at: "2026-12-08T00:00:00Z".to_string(),
        updated_at: "2026-12-08T00:00:00Z".to_string(),
        provider: "groq".to_string(),
        model: "llama-3.3-70b-versatile".to_string(),
        total_tokens: 0,
    };
    db.ensure_session(&sess).expect("first ensure_session");
    db.ensure_session(&sess).expect("idempotent ensure_session");

    // Two files sharing the same filename in distinct folders must both persist
    let dir_a = dir.path().join("mod_a");
    let dir_b = dir.path().join("mod_b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let file_a = dir_a.join("README.md");
    let file_b = dir_b.join("README.md");
    std::fs::write(&file_a, "Dokumen modul A").unwrap();
    std::fs::write(&file_b, "Dokumen modul B").unwrap();

    lontar::document::DocumentEngine::ingest_file(&db, &sess.id, file_a.to_str().unwrap())
        .expect("ingest dir_a/README.md");
    lontar::document::DocumentEngine::ingest_file(&db, &sess.id, file_b.to_str().unwrap())
        .expect("ingest dir_b/README.md");
    assert_eq!(db.list_documents(&sess.id).unwrap().len(), 2);

    // Empty delete needle must not delete any document
    assert!(!db.delete_document(&sess.id, "   ").unwrap());
    assert_eq!(db.list_documents(&sess.id).unwrap().len(), 2);

    // Deleting by exact path removes only the targeted file
    assert!(db.delete_document(&sess.id, file_a.to_str().unwrap()).unwrap());
    let remaining = db.list_documents(&sess.id).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].file_path, file_b.to_str().unwrap());
}

#[test]
fn test_token_usage_logs_aggregation() {
    let db = Database::open_in_memory().expect("open memory db");
    db.record_token_usage("s1", "groq", "llama-3.3-70b", 120, 80, 200, "2026-12-21T10:00:00Z")
        .expect("record 1");
    db.record_token_usage("s2", "groq", "llama-3.3-70b", 50, 50, 100, "2026-12-21T10:05:00Z")
        .expect("record 2");
    db.record_token_usage("s2", "gemini", "gemini-2.5-flash", 300, 150, 450, "2026-12-21T10:10:00Z")
        .expect("record 3");

    let summary = db.get_token_usage_summary().expect("summary");
    assert_eq!(summary.len(), 2);
    assert_eq!(summary[0].provider, "gemini");
    assert_eq!(summary[0].requests, 1);
    assert_eq!(summary[0].total_tokens, 450);
    assert_eq!(summary[1].provider, "groq");
    assert_eq!(summary[1].requests, 2);
    assert_eq!(summary[1].prompt_tokens, 170);
    assert_eq!(summary[1].completion_tokens, 130);
    assert_eq!(summary[1].total_tokens, 300);
}

#[test]
fn test_schema_v2_messages_and_fts5_search() {
    let db = Database::open_in_memory().expect("open memory db");
    assert_eq!(db.schema_version().expect("version"), 2);

    let sess = DbSession {
        id: "sess-fts".to_string(),
        name: "FTS Session".to_string(),
        created_at: "2026-12-21T12:00:00Z".to_string(),
        updated_at: "2026-12-21T12:00:00Z".to_string(),
        provider: "groq".to_string(),
        model: "llama-3.3-70b".to_string(),
        total_tokens: 0,
    };
    db.ensure_session(&sess).expect("session");
    db.append_message(&sess.id, "user", "Halo Lontar", "groq:llama", "chat", "2026-12-21T12:00:01Z")
        .expect("append user msg");
    let msgs = db.list_messages(&sess.id).expect("list msgs");
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].role, "user");
    assert_eq!(msgs[0].content, "Halo Lontar");

    let doc = DbDocument {
        id: "doc-fts".to_string(),
        session_id: sess.id.clone(),
        file_path: "/docs/panduan.md".to_string(),
        file_type: "md".to_string(),
        file_size: 120,
        file_hash: "abc".to_string(),
        chunk_count: 2,
        created_at: "2026-12-21T12:00:02Z".to_string(),
    };
    let chunks = vec![
        DbChunk {
            id: 0,
            document_id: doc.id.clone(),
            chunk_index: 0,
            content: "Arsitektur kriptografi PBKDF2 dan AES-256-GCM untuk sinkronisasi QR".to_string(),
            token_estimate: 10,
        },
        DbChunk {
            id: 0,
            document_id: doc.id.clone(),
            chunk_index: 1,
            content: "Pengujian unit otomatis dengan Gradle JUnit dan Node test runner".to_string(),
            token_estimate: 10,
        },
    ];
    db.insert_document(&doc, &chunks).expect("insert doc");
    let hits = db.search_chunks_fts(&sess.id, "kriptografi sinkronisasi", 2).expect("fts search");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].3.contains("AES-256-GCM"));
}
