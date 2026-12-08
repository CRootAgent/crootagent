use async_trait::async_trait;
use chrono::Utc;
use lontar::agent::{Agent, ToolConfirmRequest};
use lontar::config::Config;
use lontar::db::{Database, DbSession};
use lontar::diff::{DiffLineKind, DiffViewer};
use lontar::document::DocumentEngine;
use lontar::provider::{LlmProvider, ProviderResponse};
use lontar::session::{ChatMessage, Session, ToolCall};
use lontar::tools::{EditFileTool, ReadFileTool, Tool, ToolDefinition, ToolRegistry, WriteFileTool};
use lontar::tui::{mode_color_by_name, mode_name_normalized, provider_cost_badge, AppMode, TuiApp};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document as PdfDocument, Object, Stream};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

fn make_db_with_session(session_id: &str) -> Database {
    let db = Database::open_in_memory().expect("open in-memory db");
    db.insert_session(&DbSession {
        id: session_id.to_string(),
        name: "Modul B Test Session".to_string(),
        created_at: "2026-11-25T10:00:00Z".to_string(),
        updated_at: "2026-11-25T10:00:00Z".to_string(),
        provider: "lontar-free".to_string(),
        model: "openai-fast".to_string(),
        total_tokens: 0,
    })
    .expect("insert session");
    db
}

fn make_in_memory_session() -> Session {
    Session {
        id: "modul-b-sess".to_string(),
        name: "Modul B Session".to_string(),
        provider: "lontar-free".to_string(),
        model: "openai-fast".to_string(),
        pinned: false,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        messages: Vec::new(),
    }
}

/// Helper to create a valid multi-page PDF 1.5 document on disk using `lopdf`.
fn create_multipage_pdf(path: &Path, page_texts: &[&str]) {
    let mut doc = PdfDocument::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Courier",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });

    let mut kids = Vec::new();
    for text in page_texts {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 12.into()]),
                Operation::new("Td", vec![50.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(*text)]),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
        });
        kids.push(page_id.into());
    }

    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => kids,
        "Count" => page_texts.len() as i64,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.compress();
    doc.save(path).expect("save test pdf");
}

/// TC-06: Ekstraksi teks dokumen tebal (.md, .txt, .pdf multi-halaman), normalisasi karakter anomali,
/// perhitungan SHA-256 hash, serta operasi Update (re-index) dan Delete pada SQLite.
#[test]
fn tc06_document_extraction_sha256_and_crud_reindex() {
    let db = make_db_with_session("sess-tc06");
    let dir = tempdir().expect("tempdir");

    // 1. Multi-page PDF extraction via lopdf with [Halaman N] labels
    let pdf_path = dir.path().join("materi_proyek2.pdf");
    create_multipage_pdf(
        &pdf_path,
        &[
            "Bab Satu Arsitektur Lontar CLI Berbasis Rust",
            "Bab Dua Pengujian Code Coverage Empiris Delapan Puluh Persen",
        ],
    );
    let extracted_pdf = DocumentEngine::extract_text(&pdf_path, "pdf").expect("extract pdf");
    assert!(extracted_pdf.contains("[Halaman 1]"));
    assert!(extracted_pdf.contains("[Halaman 2]"));
    assert!(extracted_pdf.contains("Arsitektur Lontar CLI"));
    assert!(extracted_pdf.contains("Delapan Puluh Persen"));

    let pdf_doc = DocumentEngine::ingest_file(&db, "sess-tc06", pdf_path.to_str().unwrap())
        .expect("ingest pdf");
    assert_eq!(pdf_doc.file_type, "pdf");
    assert_eq!(pdf_doc.file_hash.len(), 64);

    // 1b. Fallback raw-stream PDF extraction when PDF header is non-standard
    let raw_pdf_path = dir.path().join("fallback.pdf");
    fs::write(&raw_pdf_path, b"%PDF-1.4\n(Teks Fallback Stream PDF)\n%%EOF").unwrap();
    let fallback_text = DocumentEngine::extract_text(&raw_pdf_path, "pdf").unwrap();
    assert!(fallback_text.contains("Teks Fallback Stream PDF"));

    // 2. Thick .txt document (> 1,600 words -> multiple overlapping 800-word chunks)
    let txt_path = dir.path().join("buku_ajar_tebal.txt");
    let thick_txt: String = (1..=1650)
        .map(|i| format!("kata_{}", i))
        .collect::<Vec<_>>()
        .join(" ");
    fs::write(&txt_path, &thick_txt).unwrap();
    let txt_doc = DocumentEngine::ingest_file(&db, "sess-tc06", txt_path.to_str().unwrap())
        .expect("ingest thick txt");
    assert_eq!(txt_doc.file_type, "txt");
    assert!(txt_doc.chunk_count >= 3, "Thick document must split into >= 3 chunks");

    // 3. Markdown & normalization of control anomalies + SHA-256 idempotency / re-index
    let md_path = dir.path().join("catatan.md");
    fs::write(&md_path, "# Judul\0\x07\n\n\n\nIsi materi   \r\n").unwrap();
    let doc1 = DocumentEngine::ingest_file(&db, "sess-tc06", md_path.to_str().unwrap())
        .expect("ingest md");
    assert_eq!(doc1.file_type, "md");
    assert_eq!(doc1.file_hash.len(), 64);

    // Re-ingesting unchanged file returns existing record without duplicating
    let doc1_again = DocumentEngine::ingest_file(&db, "sess-tc06", md_path.to_str().unwrap())
        .expect("re-ingest unchanged");
    assert_eq!(doc1_again.id, doc1.id);
    assert_eq!(db.list_documents("sess-tc06").unwrap().len(), 3); // pdf + txt + md

    // Modifying file triggers SHA-256 change detection and re-indexing
    fs::write(&md_path, "# Judul Baru\nKonten diperbarui untuk Proyek 2.").unwrap();
    let doc1_updated = DocumentEngine::ingest_file(&db, "sess-tc06", md_path.to_str().unwrap())
        .expect("re-ingest updated");
    assert_ne!(doc1_updated.file_hash, doc1.file_hash);
    assert_eq!(db.list_documents("sess-tc06").unwrap().len(), 3);

    // 4. Delete individual document & verify cleanup
    let deleted = db.delete_document("sess-tc06", "catatan.md").unwrap();
    assert!(deleted);
    assert_eq!(db.list_documents("sess-tc06").unwrap().len(), 2);
}

/// TC-07: Algoritma Chunking Engine (termasuk edge-case bounds) & Grounding Context Retrieval.
#[test]
fn tc07_chunking_engine_and_grounded_context_retrieval() {
    assert!(DocumentEngine::chunk_text("   ", 800, 100).is_empty());
    assert!(DocumentEngine::chunk_text("satu dua tiga", 0, 1).is_empty());
    let bounded = DocumentEngine::chunk_text("satu dua tiga empat", 2, 5);
    assert_eq!(bounded.len(), 3);
    assert_eq!(bounded[0], "satu dua");
    assert_eq!(bounded[1], "dua tiga");
    assert_eq!(bounded[2], "tiga empat");

    let db = make_db_with_session("sess-tc07");
    assert!(DocumentEngine::retrieve_context(&db, "sess-tc07", "rust", 4)
        .unwrap()
        .is_empty());

    let dir = tempdir().expect("tempdir");
    let doc_a = dir.path().join("jaringan.txt");
    let doc_b = dir.path().join("basis_data.md");
    fs::write(
        &doc_a,
        "Protokol TCP menjamin keandalan pengiriman paket data melalui mekanisme three-way handshake.",
    )
    .unwrap();
    fs::write(
        &doc_b,
        "SQLite mendukung kunci asing ON DELETE CASCADE dan transaksi ACID tersemat.",
    )
    .unwrap();

    DocumentEngine::ingest_file(&db, "sess-tc07", doc_a.to_str().unwrap()).unwrap();
    DocumentEngine::ingest_file(&db, "sess-tc07", doc_b.to_str().unwrap()).unwrap();

    let ctx = DocumentEngine::retrieve_context(&db, "sess-tc07", "Bagaimana handshake pada TCP?!", 2)
        .expect("retrieve context");
    assert!(ctx.contains("GROUNDED CONTEXT"));
    assert!(ctx.contains("Source #1: jaringan.txt"));
    assert!(ctx.contains("Chunk #1"));
    assert!(ctx.contains("handshake"));
}

struct MockArtifactProvider {
    seen_prompts: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl LlmProvider for MockArtifactProvider {
    fn name(&self) -> &'static str {
        "mock-artifact-llm"
    }
    fn model(&self) -> &str {
        "gemini-3.5-flash-lite"
    }
    async fn chat(
        &self,
        messages: &[ChatMessage],
        _tools: &[ToolDefinition],
    ) -> anyhow::Result<ProviderResponse> {
        let last_user = messages
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .and_then(|m| m.content.clone())
            .unwrap_or_default();
        self.seen_prompts.lock().unwrap().push(last_user.clone());

        let reply = if last_user.contains("IMPLEMENTATION TASKLIST & ROADMAP") {
            "# 📝 IMPLEMENTATION TASKLIST & ROADMAP\n- [x] Implementasi ekstraksi PDF\n- [ ] Uji code coverage >= 80%\n"
        } else if last_user.contains("STUDY GUIDE:") {
            "# 📚 STUDY GUIDE: Konkurensi Tokio\n\n## 1. Ikhtisar Eksekutif\nRingkasan materi async Rust."
        } else {
            "# 📋 PRODUCT REQUIREMENT DOCUMENT (PRD): Modul Ingesti\n\n## 4. Ruang Lingkup Fitur\n- [ ] Ingest PDF"
        };

        Ok(ProviderResponse {
            content: Some(reply.to_string()),
            reasoning: None,
            tool_calls: None,
            model_name: "gemini-3.5-flash-lite".to_string(),
            finish_reason: Some("stop".to_string()),
            usage: None,
            failover: None,
        })
    }
}

/// TC-08: End-to-End Generator Artefak Fisik (STUDY_GUIDE.md, PRD.md, TASKLIST.md) & sinkronisasi checklist.
#[tokio::test]
async fn tc08_end_to_end_artifact_generators_and_tasklist_sync() {
    let dir = tempdir().expect("tempdir");
    let db = make_db_with_session("sess-tc08");

    let materi_path = dir.path().join("tokio_async.md");
    fs::write(
        &materi_path,
        "# Konkurensi Tokio\nRuntime asynchronous work-stealing di Rust untuk I/O non-blocking.",
    )
    .unwrap();
    DocumentEngine::ingest_file(&db, "sess-tc08", materi_path.to_str().unwrap()).unwrap();

    let seen_prompts = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(MockArtifactProvider {
        seen_prompts: seen_prompts.clone(),
    });
    let mut agent = Agent::with_options(provider, ToolRegistry::new(), Config::default(), true, true);
    agent.persist_session = false;
    agent.db = Some(Arc::new(Mutex::new(db)));

    let mut session = Session {
        id: "sess-tc08".to_string(),
        name: "TC08 Session".to_string(),
        provider: "gemini".to_string(),
        model: "gemini-3.5-flash-lite".to_string(),
        pinned: false,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        messages: Vec::new(),
    };

    let sg_path = dir.path().join("STUDY_GUIDE.md");
    let prd_path = dir.path().join("PRD.md");
    let tl_path = dir.path().join("TASKLIST.md");

    assert!(DocumentEngine::write_artifact_file(&sg_path, "   ").is_err());

    // 1. Generate STUDY_GUIDE.md in study mode
    let sg_prompt = DocumentEngine::build_study_guide_prompt("Konkurensi Tokio", "work-stealing");
    let sg_out = agent
        .step_with_mode_detailed(&mut session, &sg_prompt, "study")
        .await
        .unwrap();
    DocumentEngine::write_artifact_file(&sg_path, &sg_out.reply).unwrap();
    assert!(fs::read_to_string(&sg_path).unwrap().contains("STUDY GUIDE: Konkurensi Tokio"));

    // 2. Generate PRD.md in plan mode
    let prd_prompt = DocumentEngine::build_prd_prompt("Modul Ingesti", "Konteks PDF");
    let prd_out = agent
        .step_with_mode_detailed(&mut session, &prd_prompt, "plan")
        .await
        .unwrap();
    DocumentEngine::write_artifact_file(&prd_path, &prd_out.reply).unwrap();
    assert!(fs::read_to_string(&prd_path).unwrap().contains("PRODUCT REQUIREMENT DOCUMENT"));

    // 3. Generate TASKLIST.md from PRD.md & parse checkboxes
    let prd_disk = fs::read_to_string(&prd_path).unwrap();
    let tl_prompt = DocumentEngine::build_tasklist_prompt(&prd_disk);
    let tl_out = agent
        .step_with_mode_detailed(&mut session, &tl_prompt, "plan")
        .await
        .unwrap();
    DocumentEngine::write_artifact_file(&tl_path, &tl_out.reply).unwrap();

    let tl_disk = fs::read_to_string(&tl_path).unwrap();
    let parsed = DocumentEngine::parse_tasklist_markdown(&tl_disk);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0], (true, "Implementasi ekstraksi PDF".to_string()));
    assert_eq!(parsed[1], (false, "Uji code coverage >= 80%".to_string()));

    let prompts = seen_prompts.lock().unwrap();
    assert!(prompts[0].contains("[MODE: STUDY"));
    assert!(prompts[0].contains("GROUNDED CONTEXT"));
    assert!(prompts[1].contains("[MODE: PLAN"));
}

/// TC-09: Antarmuka OpenCode TUI: lencana (Free)/Rp0, siklus mode, sintaks @doc (termasuk PDF & fallback SQLite),
/// perintah /context remove & /test.
#[test]
fn tc09_opencode_tui_badges_at_doc_and_test_command() {
    assert_eq!(provider_cost_badge("lontar-free", "openai-fast"), ("Free", "Rp0"));
    assert_eq!(provider_cost_badge("groq", "llama-3.3-70b-versatile"), ("Free", "Rp0"));
    assert_eq!(provider_cost_badge("gemini", "gemini-3.5-flash-lite"), ("Free", "Rp0"));
    assert_eq!(provider_cost_badge("openai", "gpt-4o-mini"), ("Paid", "BYOK"));
    assert_eq!(provider_cost_badge("deepseek", "deepseek-v4-pro"), ("Paid", "BYOK"));

    let m = AppMode::Build;
    assert_eq!(m.next(), AppMode::Plan);
    assert_eq!(m.next().next(), AppMode::Study);
    assert_eq!(m.next().next().next(), AppMode::Build);
    assert_eq!(mode_name_normalized("study"), "Study");
    let _ = mode_color_by_name("plan");

    let session = make_in_memory_session();
    let mut app = TuiApp::new(session, Config::default(), false).unwrap();

    app.input = "/te".to_string();
    assert!(app.get_matching_slash_commands().iter().any(|c| c.name == "/test"));
    app.input = "/context r".to_string();
    assert!(app
        .get_matching_slash_commands()
        .iter()
        .any(|c| c.name == "/context remove"));

    // Inline @doc mention with real PDF file & trailing punctuation
    let dir = tempdir().expect("tempdir");
    let pdf_path = dir.path().join("handout.pdf");
    create_multipage_pdf(&pdf_path, &["Ringkasan Materi Sistem Terdistribusi"]);
    let pdf_prompt = format!("Jelaskan isi @{}?", pdf_path.to_str().unwrap());
    let processed_pdf = Agent::process_inline_mentions(&pdf_prompt);
    assert!(processed_pdf.contains("Ringkasan Materi Sistem Terdistribusi"));

    // SQLite fallback when referenced by basename (@catatan_db.md) not present in CWD
    let db = make_db_with_session("sess-inline-db");
    let db_doc_path = dir.path().join("catatan_db.md");
    fs::write(&db_doc_path, "Indeks B-Tree mempercepat pencarian kueri SQLite.").unwrap();
    DocumentEngine::ingest_file(&db, "sess-inline-db", db_doc_path.to_str().unwrap()).unwrap();
    fs::remove_file(&db_doc_path).unwrap();

    let fallback_processed = Agent::process_inline_mentions_with_db(
        "Jelaskan @catatan_db.md!",
        Some(&db),
        Some("sess-inline-db"),
    );
    assert!(fallback_processed.contains("Konten Dokumen Tergrounding @catatan_db.md"));
    assert!(fallback_processed.contains("Indeks B-Tree"));
}

struct MockToolSequenceProvider {
    tool_name: String,
    tool_args: serde_json::Value,
    called_once: Mutex<bool>,
}

#[async_trait]
impl LlmProvider for MockToolSequenceProvider {
    fn name(&self) -> &'static str {
        "mock-provider"
    }
    fn model(&self) -> &str {
        "mock-model"
    }
    async fn chat(
        &self,
        _messages: &[ChatMessage],
        _tools: &[ToolDefinition],
    ) -> anyhow::Result<ProviderResponse> {
        let mut guard = self.called_once.lock().unwrap();
        if !*guard {
            *guard = true;
            return Ok(ProviderResponse {
                content: None,
                reasoning: None,
                tool_calls: Some(vec![ToolCall {
                    id: "call_tool_1".to_string(),
                    name: self.tool_name.clone(),
                    arguments: self.tool_args.to_string(),
                }]),
                model_name: "mock-model".to_string(),
                finish_reason: Some("tool_calls".to_string()),
                usage: None,
                failover: None,
            });
        }
        Ok(ProviderResponse {
            content: Some("Selesai memproses.".to_string()),
            reasoning: None,
            tool_calls: None,
            model_name: "mock-model".to_string(),
            finish_reason: Some("stop".to_string()),
            usage: None,
            failover: None,
        })
    }
}

/// TC-10: Perkakas lokal aman (read_file, write_file atomic, edit_file) & HITL Diff Preview
/// (memverifikasi skenario penolakan maupun persetujuan pengguna).
#[tokio::test]
async fn tc10_safe_tools_and_hitl_diff_preview_approve_and_reject() {
    let dir = tempdir().expect("tempdir");
    let target_file = dir.path().join("main.rs");
    let target_str = target_file.to_string_lossy().to_string();

    let write_tool = WriteFileTool;
    write_tool
        .execute(&json!({
            "path": target_str,
            "content": "fn main() {\n    let nilai = 10;\n    println!(\"{}\", nilai);\n}"
        }))
        .await
        .expect("atomic write");

    let no_overwrite = write_tool
        .execute(&json!({
            "path": target_str,
            "content": "timpa",
            "overwrite": false
        }))
        .await;
    assert!(no_overwrite.is_err(), "overwrite=false must protect existing file");

    let read_tool = ReadFileTool;
    assert!(read_tool
        .execute(&json!({ "path": target_str, "start_line": 99 }))
        .await
        .is_err());

    let edit_tool = EditFileTool;
    assert!(edit_tool
        .execute(&json!({
            "path": target_str,
            "target": "tidak_ada_di_file",
            "replacement": "baru"
        }))
        .await
        .is_err());

    // 2. HITL Rejection: destructive write_file must NOT alter disk file
    let captured_reject: Arc<Mutex<Option<ToolConfirmRequest>>> = Arc::new(Mutex::new(None));
    let cap_rej_clone = captured_reject.clone();
    let reject_provider = Arc::new(MockToolSequenceProvider {
        tool_name: "write_file".to_string(),
        tool_args: json!({
            "path": target_str,
            "content": "kode berbahaya"
        }),
        called_once: Mutex::new(false),
    });

    let mut reject_agent = Agent::with_options(
        reject_provider,
        ToolRegistry::new(),
        Config::default(),
        false,
        true,
    );
    reject_agent.persist_session = false;
    reject_agent.confirm_handler = Some(Arc::new(move |req| {
        let cap = cap_rej_clone.clone();
        Box::pin(async move {
            *cap.lock().unwrap() = Some(req);
            false
        })
    }));

    let mut sess1 = make_in_memory_session();
    let reply1 = reject_agent.step(&mut sess1, "Timpa main.rs").await.unwrap();
    assert_eq!(reply1, "Selesai memproses.");

    let req_rej = captured_reject.lock().unwrap().clone().expect("HITL request");
    assert_eq!(req_rej.tool_name, "write_file");
    assert!(req_rej.diff_lines.iter().any(|l| l.kind == DiffLineKind::Delete));
    assert!(req_rej.diff_lines.iter().any(|l| l.kind == DiffLineKind::Add));
    assert!(fs::read_to_string(&target_file).unwrap().contains("let nilai = 10;"));

    // 3. HITL Approval: surgical edit_file previews diff and applies change when approved
    let approve_provider = Arc::new(MockToolSequenceProvider {
        tool_name: "edit_file".to_string(),
        tool_args: json!({
            "path": target_str,
            "target": "let nilai = 10;",
            "replacement": "let nilai = 100;"
        }),
        called_once: Mutex::new(false),
    });

    let mut approve_agent = Agent::with_options(
        approve_provider,
        ToolRegistry::new(),
        Config::default(),
        false,
        true,
    );
    approve_agent.persist_session = false;
    approve_agent.confirm_handler = Some(Arc::new(|req| {
        Box::pin(async move {
            assert_eq!(req.tool_name, "edit_file");
            assert!(req
                .diff_lines
                .iter()
                .any(|d| d.kind == DiffLineKind::Add && d.text.contains("100")));
            true
        })
    }));

    let mut sess2 = make_in_memory_session();
    approve_agent.step(&mut sess2, "Ubah nilai ke 100").await.unwrap();
    let updated_content = fs::read_to_string(&target_file).unwrap();
    assert!(updated_content.contains("let nilai = 100;"));

    // 4. DiffViewer identical-content check
    let no_change_diff = DiffViewer::render_diff(Path::new("same.rs"), "abc\n", "abc\n");
    assert!(no_change_diff.contains("Tidak ada perubahan isi file"));
}
