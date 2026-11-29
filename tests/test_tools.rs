use lontar::tools::*;
use serde_json::json;
use tempfile::tempdir;

#[tokio::test]
async fn test_write_and_read_file() {
    let dir = tempdir().expect("Failed to create tempdir");
    let file_path = dir.path().join("sample.txt");
    let file_path_str = file_path.to_str().unwrap();

    let write_tool = WriteFileTool;
    let write_args = json!({
        "path": file_path_str,
        "content": "Line 1\nLine 2\nLine 3\nLine 4\nLine 5"
    });

    let res = write_tool.execute(&write_args).await;
    assert!(res.is_ok(), "WriteFileTool failed: {:?}", res);

    let read_tool = ReadFileTool;
    let read_args = json!({
        "path": file_path_str,
        "start_line": 2,
        "end_line": 4
    });

    let read_res = read_tool.execute(&read_args).await.expect("ReadFileTool failed");
    assert!(read_res.contains("Line 2"));
    assert!(read_res.contains("Line 3"));
    assert!(read_res.contains("Line 4"));
    assert!(!read_res.contains("Line 1"));
    assert!(!read_res.contains("Line 5"));
}

#[tokio::test]
async fn test_edit_file() {
    let dir = tempdir().expect("Failed to create tempdir");
    let file_path = dir.path().join("code.rs");
    let file_path_str = file_path.to_str().unwrap();

    std::fs::write(&file_path, "fn main() {\n    let x = 10;\n}").unwrap();

    let edit_tool = EditFileTool;
    let edit_args = json!({
        "path": file_path_str,
        "target": "let x = 10;",
        "replacement": "let x = 42;"
    });

    let edit_res = edit_tool.execute(&edit_args).await;
    assert!(edit_res.is_ok());

    let content = std::fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("let x = 42;"));
    assert!(!content.contains("let x = 10;"));
}

#[tokio::test]
async fn test_list_dir() {
    let dir = tempdir().expect("Failed to create tempdir");
    std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();

    let tool = ListDirTool;
    let args = json!({
        "path": dir.path().to_str().unwrap(),
        "max_depth": 2
    });

    let res = tool.execute(&args).await.expect("ListDir failed");
    assert!(res.contains("a.txt"));
    assert!(res.contains("sub/"));
}

#[tokio::test]
async fn test_run_command() {
    let tool = RunCommandTool;
    let args = json!({
        "command": "echo 'Lontar CLI Rocks'"
    });

    let res = tool.execute(&args).await.expect("RunCommand failed");
    assert!(res.contains("Exit Code: 0"));
    assert!(res.contains("Lontar CLI Rocks"));
}

#[test]
fn test_tool_registry() {
    use lontar::config::PermissionMode;

    let registry = ToolRegistry::default();
    assert!(registry.is_destructive("run_command"));
    assert!(registry.is_destructive("write_file"));
    assert!(registry.is_destructive("edit_file"));
    assert!(!registry.is_destructive("read_file"));
    assert!(!registry.is_destructive("list_dir"));
    assert!(!registry.is_destructive("grep_search"));
    assert!(!registry.is_destructive("find_files"));
    assert!(!registry.is_destructive("web_search"));
    assert!(!registry.is_destructive("web_fetch"));
    assert!(!registry.is_destructive("media_inspect"));
    assert!(registry.is_destructive("media_process"));
    assert!(registry.is_destructive("media_generate"));

    let defs = registry.definitions();
    assert_eq!(defs.len(), 12);
    let ro_defs = registry.read_only_definitions();
    assert_eq!(ro_defs.len(), 7);

    // PermissionMode behavior matrix
    let safe_cmd = json!({"command": "cargo test"});
    let risky_cmd = json!({"command": "rm -rf ./tmp"});
    let rel_write = json!({"path": "notes.md", "content": "ok"});
    let abs_write = json!({"path": "/tmp/outside.md", "content": "ok"});

    assert!(registry.requires_approval("read_file", &json!({}), PermissionMode::RequestReview));
    assert!(!registry.requires_approval("read_file", &json!({}), PermissionMode::Default));
    assert!(registry.requires_approval("write_file", &rel_write, PermissionMode::Default));

    assert!(!registry.requires_approval("run_command", &safe_cmd, PermissionMode::Auto));
    assert!(registry.requires_approval("run_command", &risky_cmd, PermissionMode::Auto));
    assert!(!registry.requires_approval("write_file", &rel_write, PermissionMode::Auto));
    assert!(registry.requires_approval("write_file", &abs_write, PermissionMode::Auto));

    assert!(!registry.requires_approval("run_command", &risky_cmd, PermissionMode::Turbo));
    assert!(!registry.requires_approval("write_file", &abs_write, PermissionMode::Turbo));

    // Path traversal via media_process `extract_audio` `format` or Windows drive path must require approval in Auto mode
    let traversal_format = json!({
        "action": "extract_audio",
        "path": "clip.mp4",
        "format": "mp3/../../outside.mp3"
    });
    assert!(registry.requires_approval("media_process", &traversal_format, PermissionMode::Auto));
    let win_abs = json!({
        "action": "convert",
        "path": "clip.mp4",
        "output": "C:\\temp\\out.mp4"
    });
    assert!(registry.requires_approval("media_process", &win_abs, PermissionMode::Auto));
}

#[tokio::test]
async fn test_grep_search_and_find_files() {
    let dir = tempdir().unwrap();
    fs_setup(dir.path());

    let find = FindFilesTool;
    let found = find
        .execute(&json!({"path": dir.path().to_str().unwrap(), "pattern": "*.rs"}))
        .await
        .unwrap();
    assert!(found.contains("alpha.rs"));
    assert!(!found.contains("notes.md"));

    let grep = GrepSearchTool;
    let hits = grep
        .execute(&json!({"path": dir.path().to_str().unwrap(), "query": "hitung_saldo"}))
        .await
        .unwrap();
    assert!(hits.contains("alpha.rs"));
    assert!(hits.contains("hitung_saldo"));
}

fn fs_setup(root: &std::path::Path) {
    std::fs::write(root.join("alpha.rs"), "pub fn hitung_saldo() -> i64 { 42 }\n").unwrap();
    std::fs::write(root.join("notes.md"), "# Catatan Proyek\n").unwrap();
}

#[test]
fn test_web_examine_html_and_ddg_parsers() {
    use lontar::tools::web_examine::{
        html_to_readable_text, parse_brave_html_results, parse_ddg_html_results,
        parse_exa_search_json, parse_github_repos_json, parse_wikipedia_opensearch_json,
    };

    let html = r#"<html><head><script>secret()</script><style>body{}</style></head><body><h1>Judul Halaman</h1><p>Isi &amp; detail &quot;penting&quot;.</p></body></html>"#;
    let clean = html_to_readable_text(html, 4096);
    assert!(clean.contains("Judul Halaman"));
    assert!(clean.contains("Isi & detail \"penting\"."));
    assert!(!clean.contains("secret()"));

    let ddg_sample = r#"
        <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdoc.rust-lang.org%2Fbook%2F">The Rust Programming Language</a>
        <a class="result__snippet">Official Rust book guide.</a>
    "#;
    let results = parse_ddg_html_results(ddg_sample, 5);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, "The Rust Programming Language");
    assert_eq!(results[0].1, "https://doc.rust-lang.org/book/");
    assert!(results[0].2.contains("Official Rust book"));

    let brave_sample = r#"
        <div class="snippet" data-type="web">
            <a href="/go/v1/abc" class="l1">
                <cite class="snippet-url">https://rust-lang.org › learn</cite>
                <div class="title search-snippet-title">Learn Rust</div>
            </a>
            <div class="generic-snippet"><div class="content t-primary">Panduan resmi Rust.</div></div>
        </div>
    "#;
    let brave_hits = parse_brave_html_results(brave_sample, 5);
    assert_eq!(brave_hits.len(), 1);
    assert_eq!(brave_hits[0].title, "Learn Rust");
    assert_eq!(brave_hits[0].url, "https://rust-lang.org/learn");
    assert!(brave_hits[0].snippet.contains("Panduan resmi Rust"));

    let exa_json = json!({
        "results": [{
            "title": "CRootJS Docs",
            "url": "https://example.org/crootjs",
            "highlights": ["Framework JavaScript ringan untuk mahasiswa."]
        }]
    });
    let exa_hits = parse_exa_search_json(&exa_json, 5);
    assert_eq!(exa_hits.len(), 1);
    assert_eq!(exa_hits[0].source, "Exa AI");
    assert_eq!(exa_hits[0].url, "https://example.org/crootjs");

    let gh_json = json!({
        "items": [{
            "full_name": "CRootAgent/lontar",
            "html_url": "https://github.com/CRootAgent/lontar",
            "description": "AI Terminal Assistant",
            "language": "Rust",
            "stargazers_count": 12
        }]
    });
    let gh_hits = parse_github_repos_json(&gh_json, 4);
    assert_eq!(gh_hits.len(), 1);
    assert_eq!(gh_hits[0].title, "CRootAgent/lontar");
    assert!(gh_hits[0].snippet.contains("Rust"));

    let wiki_json = json!([
        "rust",
        ["Rust (programming language)"],
        ["General-purpose programming language."],
        ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
    ]);
    let wiki_hits = parse_wikipedia_opensearch_json(&wiki_json, 3);
    assert_eq!(wiki_hits.len(), 1);
    assert!(wiki_hits[0].title.contains("Wikipedia"));
}

#[tokio::test]
async fn test_agent_hitl_confirm_handler_approve_and_reject() {
    use async_trait::async_trait;
    use chrono::Utc;
    use lontar::agent::Agent;
    use lontar::config::Config;
    use lontar::diff::{DiffLineKind, DiffViewer};
    use lontar::provider::{LlmProvider, ProviderResponse};
    use lontar::session::{ChatMessage, Session, ToolCall};
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct MockToolProvider {
        target_path: String,
        turn: AtomicUsize,
    }

    #[async_trait]
    impl LlmProvider for MockToolProvider {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn model(&self) -> &str {
            "mock-model"
        }
        async fn chat(
            &self,
            _messages: &[ChatMessage],
            _tools: &[ToolDefinition],
        ) -> anyhow::Result<ProviderResponse> {
            let step = self.turn.fetch_add(1, Ordering::SeqCst);
            if step == 0 {
                let args = json!({
                    "path": self.target_path,
                    "content": "# PRD Aplikasi Keuangan\n- Transaksi\n- Anggaran\n"
                })
                .to_string();
                Ok(ProviderResponse {
                    content: None,
                    tool_calls: Some(vec![ToolCall {
                        id: "call_1".to_string(),
                        name: "write_file".to_string(),
                        arguments: args,
                    }]),
                    model_name: "mock-model".to_string(),
                    finish_reason: Some("tool_calls".to_string()),
                    usage: None,
                    reasoning: None,
                    failover: None,
                })
            } else {
                Ok(ProviderResponse {
                    content: Some("Selesai diproses.".to_string()),
                    tool_calls: None,
                    model_name: "mock-model".to_string(),
                    finish_reason: Some("stop".to_string()),
                    usage: None,
                    reasoning: None,
                    failover: None,
                })
            }
        }
    }

    let dir = tempdir().unwrap();
    let approved_path = dir.path().join("PRD.md");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_ref = captured.clone();

    let provider = Arc::new(MockToolProvider {
        target_path: approved_path.to_string_lossy().to_string(),
        turn: AtomicUsize::new(0),
    });
    let mut agent = Agent::with_options(provider, ToolRegistry::new(), Config::default(), false, true);
    agent.db = None;
    agent.persist_session = false;
    agent.confirm_handler = Some(Arc::new(move |req| {
        let cap = captured_ref.clone();
        Box::pin(async move {
            cap.lock().unwrap().push(req);
            true
        })
    }));

    let mut sess = Session {
        id: "hitl-test-approve".to_string(),
        name: "hitl".to_string(),
        provider: "mock".to_string(),
        model: "mock-model".to_string(),
        created_at: Utc::now(),
        updated_at: Utc::now(),
        messages: Vec::new(),
    };

    let outcome = agent
        .step_with_mode_detailed(&mut sess, "Buat prd aplikasi keuangan", "build")
        .await
        .unwrap();
    assert_eq!(outcome.reply, "Selesai diproses.");
    assert!(approved_path.exists(), "Approved write_file should create PRD.md");
    assert!(std::fs::read_to_string(&approved_path)
        .unwrap()
        .contains("PRD Aplikasi Keuangan"));

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].tool_name, "write_file");
    assert!(reqs[0]
        .diff_lines
        .iter()
        .any(|l| l.kind == DiffLineKind::Add && l.text.contains("# PRD Aplikasi Keuangan")));
    assert!(!reqs[0]
        .diff_lines
        .iter()
        .any(|l| l.text.contains("\x1b[")), "TUI diff lines must not contain raw ANSI escapes");

    // Verify rejection path prevents file creation
    let rejected_path = dir.path().join("TASKLIST.md");
    let provider_reject = Arc::new(MockToolProvider {
        target_path: rejected_path.to_string_lossy().to_string(),
        turn: AtomicUsize::new(0),
    });
    let mut agent_reject =
        Agent::with_options(provider_reject, ToolRegistry::new(), Config::default(), false, true);
    agent_reject.db = None;
    agent_reject.persist_session = false;
    agent_reject.confirm_handler = Some(Arc::new(|_req| Box::pin(async { false })));

    let mut sess_reject = Session {
        id: "hitl-test-reject".to_string(),
        name: "hitl-reject".to_string(),
        provider: "mock".to_string(),
        model: "mock-model".to_string(),
        created_at: Utc::now(),
        updated_at: Utc::now(),
        messages: Vec::new(),
    };
    let _ = agent_reject
        .step_with_mode_detailed(&mut sess_reject, "Buat tasklist", "build")
        .await
        .unwrap();
    assert!(!rejected_path.exists(), "Rejected write_file must not write TASKLIST.md");
    assert!(sess_reject
        .messages
        .iter()
        .any(|m| m.role == "tool" && m.content.as_deref().unwrap_or("").contains("dibatalkan")));

    // Sanity check structured diff builder handles edits
    let lines = DiffViewer::build_diff_lines(Path::new("PRD.md"), "a\n", "a\nb\n");
    assert!(lines.iter().any(|l| l.kind == DiffLineKind::Add && l.text == "+ b"));
}
