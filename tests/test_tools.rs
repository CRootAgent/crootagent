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
    assert!(!registry.is_destructive("repo_outline"));
    assert!(!registry.is_destructive("document_search"));
    assert!(registry.is_destructive("media_process"));
    assert!(registry.is_destructive("media_generate"));

    let defs = registry.definitions();
    assert_eq!(defs.len(), 14);
    let ro_defs = registry.read_only_definitions();
    assert_eq!(ro_defs.len(), 9);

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
        pinned: false,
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
        pinned: false,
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

#[tokio::test]
async fn test_read_file_tool_reads_docx_with_line_numbers() {
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    let tmp = tempfile::tempdir().unwrap();
    let docx_path = tmp.path().join("sample.docx");

    let doc_xml = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Bab 1: Ringkasan Dokumen</w:t></w:r></w:p>
    <w:p><w:r><w:t>Isi paragraf kedua tentang Lontar &amp; Arsitektur.</w:t></w:r></w:p>
  </w:body>
</w:document>"#;

    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(doc_xml).unwrap();
    let compressed = enc.finish().unwrap();

    let crc = {
        let mut c = 0xffff_ffffu32;
        for &b in doc_xml.iter() {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
            }
        }
        !c
    };

    let name = b"word/document.xml";
    let mut zip_bytes = Vec::new();
    let local_offset = zip_bytes.len() as u32;
    zip_bytes.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    zip_bytes.extend_from_slice(&20u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&8u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&crc.to_le_bytes());
    zip_bytes.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    zip_bytes.extend_from_slice(&(doc_xml.len() as u32).to_le_bytes());
    zip_bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(name);
    zip_bytes.extend_from_slice(&compressed);

    let cd_offset = zip_bytes.len() as u32;
    zip_bytes.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    zip_bytes.extend_from_slice(&20u16.to_le_bytes());
    zip_bytes.extend_from_slice(&20u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&8u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&crc.to_le_bytes());
    zip_bytes.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    zip_bytes.extend_from_slice(&(doc_xml.len() as u32).to_le_bytes());
    zip_bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u32.to_le_bytes());
    zip_bytes.extend_from_slice(&local_offset.to_le_bytes());
    zip_bytes.extend_from_slice(name);

    let cd_size = (zip_bytes.len() as u32) - cd_offset;
    zip_bytes.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());
    zip_bytes.extend_from_slice(&1u16.to_le_bytes());
    zip_bytes.extend_from_slice(&1u16.to_le_bytes());
    zip_bytes.extend_from_slice(&cd_size.to_le_bytes());
    zip_bytes.extend_from_slice(&cd_offset.to_le_bytes());
    zip_bytes.extend_from_slice(&0u16.to_le_bytes());

    std::fs::write(&docx_path, &zip_bytes).unwrap();

    let registry = ToolRegistry::new();
    let out = registry
        .execute("read_file", &serde_json::json!({ "path": docx_path.to_str().unwrap() }))
        .await
        .expect("read_file should read .docx without binary UTF-8 error");
    assert!(out.contains("Bab 1: Ringkasan Dokumen"));
    assert!(out.contains("Isi paragraf kedua tentang Lontar & Arsitektur."));
}

#[tokio::test]
async fn test_edit_file_ambiguity_guard_and_atomic_multihunk() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("app.rs");
    std::fs::write(&p, "let v = 1;\nlet v = 1;\nlet keep = 2;\n").unwrap();

    let edit = EditFileTool;
    let ambig = edit
        .execute(&json!({
            "path": p.to_str().unwrap(),
            "target": "let v = 1;",
            "replacement": "let v = 9;"
        }))
        .await;
    assert!(ambig.is_err(), "Ambiguous multiple match without replace_all must error");
    let err_txt = format!("{:#}", ambig.unwrap_err());
    assert!(err_txt.contains("1, 2"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "let v = 1;\nlet v = 1;\nlet keep = 2;\n");

    // Failed second hunk must NOT leave partial hunk #1 written to disk
    let atomic_fail = edit
        .execute(&json!({
            "path": p.to_str().unwrap(),
            "edits": [
                { "target": "let keep = 2;", "replacement": "let keep = 3;" },
                { "target": "DOES_NOT_EXIST", "replacement": "x" }
            ]
        }))
        .await;
    assert!(atomic_fail.is_err());
    assert!(std::fs::read_to_string(&p).unwrap().contains("let keep = 2;"));

    // replace_all + second hunk cleanly succeed
    let ok = edit
        .execute(&json!({
            "path": p.to_str().unwrap(),
            "edits": [
                { "target": "let v = 1;", "replacement": "let v = 9;", "replace_all": true },
                { "target": "let keep = 2;", "replacement": "let keep = 3;" }
            ]
        }))
        .await
        .unwrap();
    assert!(ok.contains("+let keep = 3;"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "let v = 9;\nlet v = 9;\nlet keep = 3;\n");
}

#[tokio::test]
async fn test_gitignore_grep_find_and_repo_outline() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "*.secret\nignored_dir/\n").unwrap();
    std::fs::create_dir(dir.path().join("ignored_dir")).unwrap();
    std::fs::write(dir.path().join("ignored_dir/leak.rs"), "pub fn hidden_token() {}\n").unwrap();
    std::fs::write(dir.path().join("key.secret"), "TOP_SECRET_NEEDLE\n").unwrap();
    std::fs::write(
        dir.path().join("lib.rs"),
        "pub struct Engine;\npub fn boot_engine() {\n    // TOP_SECRET_NEEDLE\n}\n",
    )
    .unwrap();

    let find = FindFilesTool;
    let found = find.execute(&json!({ "path": dir.path().to_str().unwrap() })).await.unwrap();
    assert!(found.contains("lib.rs"));
    assert!(!found.contains("key.secret"));
    assert!(!found.contains("leak.rs"));

    let grep = GrepSearchTool;
    let hits = grep
        .execute(&json!({
            "path": dir.path().to_str().unwrap(),
            "query": "TOP_SECRET_NEEDLE",
            "file_pattern": "*.rs",
            "context_lines": 1
        }))
        .await
        .unwrap();
    assert!(hits.contains("lib.rs"));
    assert!(!hits.contains("key.secret"));

    let outline = RepoOutlineTool;
    let map = outline.execute(&json!({ "path": dir.path().to_str().unwrap() })).await.unwrap();
    assert!(map.contains("L1: pub struct Engine"));
    assert!(map.contains("L2: pub fn boot_engine()"));
    assert!(!map.contains("hidden_token"));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn test_macos_seatbelt_sandbox_blocks_system_write() {
    let dir = tempdir().unwrap();
    let tool = RunCommandTool;
    let ok = tool
        .execute(&json!({
            "command": "echo sandbox_ok > ok.txt && cat ok.txt",
            "cwd": dir.path().to_str().unwrap(),
            "sandbox": true
        }))
        .await
        .unwrap();
    assert!(ok.contains("Exit Code: 0"));
    assert!(ok.contains("sandbox_ok"));

    let blocked = tool
        .execute(&json!({
            "command": "touch /usr/lontar_sandbox_deny_test",
            "cwd": dir.path().to_str().unwrap(),
            "sandbox": true
        }))
        .await
        .unwrap();
    assert!(!blocked.contains("Exit Code: 0"));
}

#[cfg(unix)]
#[tokio::test]
async fn test_stdio_mcp_client_discovery_and_execution() {
    use lontar::config::Config;
    use lontar::mcp::{discover_mcp_tools, McpServerConfig};

    let py_or_sh = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"demo","version":"1.0"}}}'
      ;;
    *'"method":"tools/list"'*)
      echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping","description":"Echo ping","inputSchema":{"type":"object","properties":{"msg":{"type":"string"}}}}]}}'
      ;;
    *'"method":"tools/call"'*)
      echo '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"pong-from-mcp"}]}}'
      ;;
  esac
done
"#;
    let mut cfg = Config::default_without_env();
    cfg.mcp_servers.insert(
        "demo".to_string(),
        McpServerConfig {
            command: "sh".to_string(),
            args: vec!["-c".to_string(), py_or_sh.to_string()],
            env: Default::default(),
            enabled: true,
        },
    );

    let (tools, statuses) = discover_mcp_tools(&cfg).await;
    assert_eq!(statuses.len(), 1);
    assert!(statuses[0].connected, "MCP error: {:?}", statuses[0].error);
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name(), "mcp__demo__ping");
    let out = tools[0].execute(&json!({ "msg": "hi" })).await.unwrap();
    assert!(out.contains("pong-from-mcp"));
}

#[tokio::test]
async fn test_deep_research_pagination_and_safe_caps() {
    use std::fs;
    let dir = tempdir().unwrap();

    // 1. read_file default 400-line cap + inverted range error (no panic)
    let big_file = dir.path().join("big.txt");
    let big_text: String = (1..=520).map(|i| format!("baris ke-{}\n", i)).collect();
    fs::write(&big_file, big_text).unwrap();

    let rf = ReadFileTool;
    let first_page = rf.execute(&json!({ "path": big_file.to_str().unwrap() })).await.unwrap();
    assert!(first_page.contains("baris 1-400 dari total 520"));
    assert!(first_page.contains("start_line=401"));

    let inv_err = rf
        .execute(&json!({ "path": big_file.to_str().unwrap(), "start_line": 20, "end_line": 10 }))
        .await;
    assert!(inv_err.is_err());

    // 2. list_dir keeps `.github/` visible while skipping `.git/`
    fs::create_dir_all(dir.path().join(".git")).unwrap();
    fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
    fs::write(dir.path().join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
    let ld = ListDirTool;
    let ld_out = ld.execute(&json!({ "path": dir.path().to_str().unwrap(), "max_depth": 2 })).await.unwrap();
    assert!(ld_out.contains(".github/"));
    assert!(!ld_out.contains("📁 .git/"));

    // 3. find_files pagination & explicit truncation notice
    for i in 0..5 {
        fs::write(dir.path().join(format!("mod_{}.rs", i)), format!("fn f_{}() {{}}\n", i)).unwrap();
    }
    let ff = FindFilesTool;
    let ff_p1 = ff
        .execute(&json!({ "path": dir.path().to_str().unwrap(), "pattern": ".rs", "max_results": 2, "offset": 0 }))
        .await
        .unwrap();
    assert!(ff_p1.contains("offset=2"));
    let ff_p2 = ff
        .execute(&json!({ "path": dir.path().to_str().unwrap(), "pattern": ".rs", "max_results": 2, "offset": 2 }))
        .await
        .unwrap();
    assert!(ff_p2.contains("offset=4"));

    // 4. grep_search pagination & explicit truncation notice
    let gs = GrepSearchTool;
    let gs_out = gs
        .execute(&json!({ "path": dir.path().to_str().unwrap(), "query": "fn f_", "max_results": 2, "offset": 0 }))
        .await
        .unwrap();
    assert!(gs_out.contains("offset=2"));

    // 5. repo_outline pagination & explicit truncation notice
    let ro = RepoOutlineTool;
    let ro_out = ro
        .execute(&json!({ "path": dir.path().to_str().unwrap(), "max_files": 2, "offset": 0 }))
        .await
        .unwrap();
    assert!(ro_out.contains("offset=2"));
}

#[tokio::test]
async fn test_edit_file_whitespace_tolerance_and_closest_line_hint() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("sample.rs");
    std::fs::write(
        &file_path,
        "fn compute(x: i32) -> i32 {\n    let base = x + 1;\n    let doubled = base * 2;\n    doubled\n}\n",
    )
    .unwrap();

    let edit = EditFileTool;
    // Indentation mismatch in target (0 spaces vs 4 spaces in file) should match uniquely & preserve 4-space indent
    let res = edit
        .execute(&json!({
            "path": file_path.to_str().unwrap(),
            "target": "let base = x + 1;\nlet doubled = base * 2;",
            "replacement": "let base = x + 10;\nlet doubled = base * 3;"
        }))
        .await
        .unwrap();
    assert!(res.contains("Berhasil mengganti 1 kemunculan"));
    let updated = std::fs::read_to_string(&file_path).unwrap();
    assert!(
        updated.contains("    let base = x + 10;\n    let doubled = base * 3;\n"),
        "expected original 4-space indentation to be preserved, got:\n{}",
        updated
    );

    // Non-matching edit should provide a closest-line hint so the model doesn't retry blindly
    let err = edit
        .execute(&json!({
            "path": file_path.to_str().unwrap(),
            "target": "let base = x + 999;\nlet unknown_line = 0;",
            "replacement": "let z = 1;"
        }))
        .await
        .unwrap_err();
    let err_str = format!("{:#}", err);
    assert!(
        err_str.contains("Kemungkinan lokasi terdekat"),
        "expected closest line hint in error, got: {}",
        err_str
    );
}

#[test]
fn test_contextual_tool_pruning_and_kv_cache_tool_output_cap() {
    let reg = ToolRegistry::new();
    let lean = reg.definitions_for_context(true, false, false);
    assert!(!lean.iter().any(|t| t.name == "document_search"));
    assert!(!lean.iter().any(|t| t.name.starts_with("media_")));
    assert!(lean.iter().any(|t| t.name == "read_file"));
    assert!(lean.iter().any(|t| t.name == "edit_file"));

    let full = reg.definitions_for_context(true, true, true);
    assert!(full.iter().any(|t| t.name == "document_search"));
    assert!(full.iter().any(|t| t.name == "media_inspect"));
    assert!(full.len() > lean.len());

    let huge = "abcde\n".repeat(4_000); // 24,000 chars
    let capped = lontar::agent::Agent::cap_tool_output_for_history("run_command", huge);
    assert!(capped.contains("dipangkas demi kecepatan & KV-cache"));
    assert!(capped.len() < 14_000);

    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"demo\"").unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    let snap = lontar::agent::Agent::build_workspace_snapshot(dir.path()).unwrap();
    assert!(snap.contains("src/"));
    assert!(snap.contains("Cargo.toml"));
}

#[tokio::test]
async fn test_write_file_append_and_line_word_counts() {
    use lontar::tools::write_file::WriteFileTool;

    let dir = tempdir().unwrap();
    let novel = dir.path().join("bab1.md");
    let writer = WriteFileTool;

    // 1. Initial write returns line & word counts
    let out1 = writer
        .execute(&json!({
            "path": novel.to_str().unwrap(),
            "content": "# Bab 1\nHujan turun di Bandung.\n"
        }))
        .await
        .unwrap();
    assert!(out1.contains("2 baris"), "got: {}", out1);
    assert!(out1.contains("7 kata"), "got: {}", out1);

    // 2. Append adds to end without overwriting and returns cumulative totals
    let out2 = writer
        .execute(&json!({
            "path": novel.to_str().unwrap(),
            "content": "Lampu jalan mulai menyala.\nLangkahnya berhenti.\n",
            "append": true
        }))
        .await
        .unwrap();
    assert!(out2.contains("4 baris"), "got: {}", out2);
    assert!(out2.contains("13 kata"), "got: {}", out2);

    let disk = std::fs::read_to_string(&novel).unwrap();
    assert_eq!(
        disk,
        "# Bab 1\nHujan turun di Bandung.\nLampu jalan mulai menyala.\nLangkahnya berhenti.\n"
    );

    // 3. Edit reports resulting line & word counts too
    let edit = EditFileTool;
    let out3 = edit
        .execute(&json!({
            "path": novel.to_str().unwrap(),
            "target": "Langkahnya berhenti.",
            "replacement": "Langkahnya berhenti di depan gerbang."
        }))
        .await
        .unwrap();
    assert!(out3.contains("4 baris"), "got: {}", out3);
    assert!(out3.contains("16 kata"), "got: {}", out3);

    // 4. Append auto-inserts newline if existing file had no trailing newline
    let no_nl = dir.path().join("no_nl.md");
    std::fs::write(&no_nl, "Baris satu").unwrap();
    writer
        .execute(&json!({
            "path": no_nl.to_str().unwrap(),
            "content": "Baris dua",
            "append": true
        }))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&no_nl).unwrap(), "Baris satu\nBaris dua");
}

#[tokio::test]
async fn test_read_file_non_utf8_binary_and_rule_protection() {
    use lontar::agent::Agent;
    use lontar::session::ChatMessage;
    use lontar::tools::read_file::ReadFileTool;

    let dir = tempdir().unwrap();
    let reader = ReadFileTool;

    // Non-UTF-8 (Latin-1 / CP-1252) text file must decode lossily without crashing
    let latin1_path = dir.path().join("notes_win.txt");
    std::fs::write(&latin1_path, b"Caf\xe9 Lontar\r\nBaris 2\r\n").unwrap();
    let out = reader
        .execute(&json!({ "path": latin1_path.to_str().unwrap() }))
        .await
        .unwrap();
    assert!(out.contains("Lontar") && out.contains("Baris 2"));

    // Binary file with NUL bytes returns a clear error instead of UTF-8 panic/gibberish
    let bin_path = dir.path().join("sample.bin");
    std::fs::write(&bin_path, b"\x7fELF\x00\x01\x02\x00binary").unwrap();
    let err = reader
        .execute(&json!({ "path": bin_path.to_str().unwrap() }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("berkas biner"), "got: {}", err);

    // RULES.md auto-loaded + head/tail preserved when >24k chars
    let big_rules = format!(
        "ATURAN_ATAS_WAJIB\n{}\nATURAN_BAWAH_WAJIB",
        "x".repeat(26_000)
    );
    std::fs::write(dir.path().join("RULES.md"), &big_rules).unwrap();
    let (fname, body) = Agent::load_project_instructions(dir.path()).unwrap();
    assert_eq!(fname, "RULES.md");
    assert!(body.contains("ATURAN_ATAS_WAJIB"));
    assert!(body.contains("ATURAN_BAWAH_WAJIB"));

    // prune_old_tool_outputs preserves read_file output of aturan/rules files while pruning normal outputs
    let mut msgs = vec![
        ChatMessage::tool_response(
            "t1".to_string(),
            format!(
                "--- Menampilkan baris 1-80 dari total 80 baris di 'aturan_novel.md' ---\n{}",
                "A".repeat(4_000)
            ),
        ),
        ChatMessage::tool_response(
            "t2".to_string(),
            format!(
                "--- Menampilkan baris 1-80 dari total 80 baris di 'build.log' ---\n{}",
                "B".repeat(4_000)
            ),
        ),
        ChatMessage::user("lanjut"),
    ];
    let pruned = Agent::prune_old_tool_outputs(&mut msgs, 1);
    assert_eq!(pruned, 1);
    assert!(msgs[0].content.as_deref().unwrap().len() > 4_000);
    assert!(msgs[1].content.as_deref().unwrap().contains("Output tool diringkas"));
}
