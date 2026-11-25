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
    let registry = ToolRegistry::default();
    assert!(registry.is_destructive("run_command"));
    assert!(registry.is_destructive("write_file"));
    assert!(registry.is_destructive("edit_file"));
    assert!(!registry.is_destructive("read_file"));
    assert!(!registry.is_destructive("list_dir"));

    let defs = registry.definitions();
    assert_eq!(defs.len(), 5);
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
                    failover: None,
                })
            } else {
                Ok(ProviderResponse {
                    content: Some("Selesai diproses.".to_string()),
                    tool_calls: None,
                    model_name: "mock-model".to_string(),
                    finish_reason: Some("stop".to_string()),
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
