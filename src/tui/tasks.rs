use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use crate::agent::{Agent, ToolConfirmRequest};
use crate::config::{Config, SkillActivation};
use crate::db::{Database, DbTestLog};
use crate::document::DocumentEngine;
use crate::provider::{FailoverInfo, StreamDelta, TokenUsage};
use crate::session::{MediaAttachment, Session};
use crate::skills;
use crate::tools::{MediaGenerateTool, MediaProcessTool, Tool, ToolRegistry};

use super::state::{ChatMessageItem, QueuedPrompt, TuiApp};
use super::{mode_color_by_name, mode_name_normalized};

pub enum BgTaskOutput {
    Progress(String),
    StreamDelta { is_reasoning: bool, chunk: String },
    StreamReset,
    Chat { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, failover: Option<FailoverInfo> },
    StudyGuide { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, out_path: &'static str, failover: Option<FailoverInfo> },
    Prd { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, out_path: &'static str, failover: Option<FailoverInfo> },
    Tasklist { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, out_path: &'static str, failover: Option<FailoverInfo> },
    CompactDone { session: Session, message: String },
    McpSynced { message: String, tools: ToolRegistry },
    FetchedModels { provider: String, models: Vec<String> },
    SkillInstalled { source: String, outcomes: Vec<skills::SkillInstallOutcome>, skill_modes: std::collections::HashMap<String, SkillActivation> },
    MediaAction { summary: String, generated_path: Option<String> },
    TestResult { status: String, output: String, duration_ms: i64 },
    ConfirmTool { request: ToolConfirmRequest, responder: tokio::sync::oneshot::Sender<bool> },
    AgentError { error: String, session: Session, completed_steps: usize },
    Error(String),
}

pub(crate) fn spawn_agent_task(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    agent: Agent,
    sess: Session,
    prompt: String,
    mode: String,
    artifact_path: Option<&'static str>,
) -> tokio::task::JoinHandle<()> {
    spawn_agent_task_with_media(tx, agent, sess, prompt, Vec::new(), mode, artifact_path)
}

pub(crate) fn spawn_agent_task_with_media(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    mut agent: Agent,
    mut sess: Session,
    prompt: String,
    attachments: Vec<MediaAttachment>,
    mode: String,
    artifact_path: Option<&'static str>,
) -> tokio::task::JoinHandle<()> {
    let confirm_tx = tx.clone();
    agent.confirm_handler = Some(Arc::new(move |req| {
        let confirm_tx = confirm_tx.clone();
        Box::pin(async move {
            let (resp_tx, resp_rx) = tokio::sync::oneshot::channel();
            if confirm_tx
                .send(BgTaskOutput::ConfirmTool {
                    request: req,
                    responder: resp_tx,
                })
                .await
                .is_err()
            {
                return false;
            }
            resp_rx.await.unwrap_or(false)
        })
    }));

    let prog_tx = tx.clone();
    agent.progress_handler = Some(Arc::new(move |status| {
        let _ = prog_tx.try_send(BgTaskOutput::Progress(status));
    }));
    let stream_tx = tx.clone();
    agent.stream_handler = Some(Arc::new(move |delta| {
        let msg = match delta {
            StreamDelta::Reset => BgTaskOutput::StreamReset,
            StreamDelta::Text(chunk) => BgTaskOutput::StreamDelta {
                is_reasoning: false,
                chunk,
            },
            StreamDelta::Reasoning(chunk) => BgTaskOutput::StreamDelta {
                is_reasoning: true,
                chunk,
            },
        };
        let _ = stream_tx.try_send(msg);
    }));
    let (active_prov, active_mdl) = agent.provider.active_model_pair();
    agent.update_provider(&active_prov, Some(&active_mdl));

    let initial_msg_count = sess.messages.len();
    tokio::spawn(async move {
        if !agent.config.mcp_servers.is_empty()
            && !agent.tools.definitions().iter().any(|t| t.name.starts_with("mcp__"))
        {
            agent.sync_mcp_tools().await;
        }
        match agent.step_with_attachments(&mut sess, &prompt, attachments, &mode).await {
            Ok(outcome) => {
                if let Some(path) = artifact_path {
                    let _ = DocumentEngine::write_artifact_file(Path::new(path), &outcome.reply);
                }
                let msg = match artifact_path {
                    Some("STUDY_GUIDE.md") => BgTaskOutput::StudyGuide {
                        reply: outcome.reply,
                        reasoning: outcome.reasoning,
                        usage: outcome.usage,
                        session: sess,
                        out_path: "STUDY_GUIDE.md",
                        failover: outcome.failover,
                    },
                    Some("PRD.md") => BgTaskOutput::Prd {
                        reply: outcome.reply,
                        reasoning: outcome.reasoning,
                        usage: outcome.usage,
                        session: sess,
                        out_path: "PRD.md",
                        failover: outcome.failover,
                    },
                    Some("TASKLIST.md") => BgTaskOutput::Tasklist {
                        reply: outcome.reply,
                        reasoning: outcome.reasoning,
                        usage: outcome.usage,
                        session: sess,
                        out_path: "TASKLIST.md",
                        failover: outcome.failover,
                    },
                    _ => BgTaskOutput::Chat {
                        reply: outcome.reply,
                        reasoning: outcome.reasoning,
                        usage: outcome.usage,
                        session: sess,
                        failover: outcome.failover,
                    },
                };
                let _ = tx.send(msg).await;
            }
            Err(e) => {
                let start = initial_msg_count.min(sess.messages.len());
                let completed_steps = sess.messages[start..]
                    .iter()
                    .filter(|m| m.role == "tool")
                    .count();
                let _ = tx
                    .send(BgTaskOutput::AgentError {
                        error: e.to_string(),
                        session: sess,
                        completed_steps,
                    })
                    .await;
            }
        }
    })
}

pub(crate) fn spawn_install_skill_task(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    app: &mut TuiApp,
    source: &str,
    workspace_local: bool,
    mode: SkillActivation,
) -> tokio::task::JoinHandle<()> {
    let source_owned = source.trim().to_string();
    let mut cfg_clone = app.agent.config.clone();
    app.messages.push(ChatMessageItem {
        sender: "System".to_string(),
        text: format!(
            "📦 Menginstall skill dari `{}` (mode awal: **{}**, lokasi: {})...",
            source_owned,
            mode.display_name(),
            if workspace_local { ".lontar/skills/" } else { "global" }
        ),
        reasoning: None,
        tokens: None,
        mode_name: app.mode.name().to_string(),
        mode_color: app.mode.color(),
        model_info: format!("{} {}", app.active_model, app.active_provider),
    });
    app.scroll_to_bottom();
    app.is_loading = true;
    app.loading_started_at = Some(Instant::now());

    tokio::task::spawn_blocking(move || {
        match skills::install_skills_from_source(&source_owned, workspace_local, mode, &mut cfg_clone) {
            Ok(outcomes) => {
                let _ = tx.blocking_send(BgTaskOutput::SkillInstalled {
                    source: source_owned,
                    outcomes,
                    skill_modes: cfg_clone.skill_modes,
                });
            }
            Err(e) => {
                let _ = tx.blocking_send(BgTaskOutput::Error(format!(
                    "Gagal menginstall skill dari '{}': {:#}",
                    source_owned, e
                )));
            }
        }
    })
}

pub(crate) fn spawn_fetch_models_task(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    app: &mut TuiApp,
    target_provider: &str,
) -> tokio::task::JoinHandle<()> {
    let prov = Config::canonical_provider_name(target_provider);
    let base_url = app.agent.config.get_base_url(&prov);
    let api_key = app.agent.config.get_api_key(&prov);
    app.messages.push(ChatMessageItem {
        sender: "System".to_string(),
        text: format!("🔍 Mendeteksi & menyinkronkan daftar model dari endpoint '{}'...", prov),
        reasoning: None,
        tokens: None,
        mode_name: app.mode.name().to_string(),
        mode_color: app.mode.color(),
        model_info: format!("{} {}", app.active_model, app.active_provider),
    });
    app.scroll_to_bottom();
    app.is_loading = true;
    app.loading_started_at = Some(Instant::now());
    tokio::spawn(async move {
        match crate::provider::fetch_remote_models(&prov, base_url.as_deref(), api_key.as_deref()).await {
            Ok(models) => {
                let _ = tx.send(BgTaskOutput::FetchedModels { provider: prov, models }).await;
            }
            Err(e) => {
                let _ = tx.send(BgTaskOutput::Error(format!("Gagal fetch model dari '{}': {:#}", prov, e))).await;
            }
        }
    })
}

pub(crate) fn spawn_media_tool_task(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    app: &mut TuiApp,
    use_generate: bool,
    args: serde_json::Value,
    notice: String,
) -> tokio::task::JoinHandle<()> {
    app.messages.push(ChatMessageItem {
        sender: "System".to_string(),
        text: notice,
        reasoning: None,
        tokens: None,
        mode_name: app.mode.name().to_string(),
        mode_color: app.mode.color(),
        model_info: format!("{} {}", app.active_model, app.active_provider),
    });
    app.scroll_to_bottom();
    app.is_loading = true;
    app.loading_started_at = Some(Instant::now());

    tokio::spawn(async move {
        let res = if use_generate {
            MediaGenerateTool.execute(&args).await
        } else {
            MediaProcessTool.execute(&args).await
        };
        match res {
            Ok(summary) => {
                let generated_path = extract_backtick_path(&summary);
                let _ = tx
                    .send(BgTaskOutput::MediaAction {
                        summary,
                        generated_path,
                    })
                    .await;
            }
            Err(e) => {
                let _ = tx.send(BgTaskOutput::Error(format!("{:#}", e))).await;
            }
        }
    })
}

fn extract_backtick_path(text: &str) -> Option<String> {
    let start = text.find('`')?;
    let rest = &text[start + 1..];
    let end = rest.find('`')?;
    let candidate = &rest[..end];
    if std::path::Path::new(candidate).is_file() {
        Some(candidate.to_string())
    } else {
        None
    }
}

pub(crate) fn start_queued_task(
    app: &mut TuiApp,
    task_tx: &tokio::sync::mpsc::Sender<BgTaskOutput>,
    item: QueuedPrompt,
) -> tokio::task::JoinHandle<()> {
    let attachments = app.queued_media.pop_front().unwrap_or_default();
    start_prompt_task_with_media(app, task_tx, item, attachments)
}

pub(crate) fn start_prompt_task_with_media(
    app: &mut TuiApp,
    task_tx: &tokio::sync::mpsc::Sender<BgTaskOutput>,
    item: QueuedPrompt,
    attachments: Vec<MediaAttachment>,
) -> tokio::task::JoinHandle<()> {
    app.ensure_session_title_from_prompt(&item.display_text);
    let mode_color = mode_color_by_name(&item.mode);
    let mode_norm = mode_name_normalized(&item.mode).to_string();
    app.messages.push(ChatMessageItem {
        sender: "User".to_string(),
        text: item.display_text,
        reasoning: None,
        tokens: None,
        mode_name: mode_norm,
        mode_color,
        model_info: format!("{} {}", app.active_model, app.active_provider),
    });
    app.scroll_to_bottom();
    app.is_loading = true;
    app.loading_started_at = Some(Instant::now());
    app.progress_status = None;
    app.progress_history.clear();
    app.streaming_text.clear();
    app.streaming_reasoning.clear();
    app.interrupt_armed = false;
    app.armed_time = None;
    spawn_agent_task_with_media(
        task_tx.clone(),
        app.agent.clone(),
        app.session.clone(),
        item.prompt,
        attachments,
        item.mode,
        item.artifact_path,
    )
}

pub(crate) fn spawn_compact_task(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    app: &mut TuiApp,
) -> tokio::task::JoinHandle<()> {
    app.is_loading = true;
    app.loading_started_at = Some(Instant::now());
    app.progress_status = Some("Meringkas konteks sesi...".to_string());
    app.progress_history.clear();
    app.streaming_text.clear();
    app.streaming_reasoning.clear();
    let agent = app.agent.clone();
    let mut sess = app.session.clone();
    tokio::spawn(async move {
        match agent.compact_session(&mut sess, 6).await {
            Ok(outcome) => {
                let mode_tag = if outcome.used_llm_summary { "ringkasan AI" } else { "ekstraktif lokal" };
                let message = format!(
                    "✔ Konteks dikompak ({}): {} pesan diringkas (~{} -> ~{} tok).\n{}",
                    mode_tag,
                    outcome.removed_messages,
                    outcome.before_tokens,
                    outcome.after_tokens,
                    outcome.summary_preview
                );
                let _ = tx.send(BgTaskOutput::CompactDone { session: sess, message }).await;
            }
            Err(e) => {
                let _ = tx.send(BgTaskOutput::Error(format!("{:#}", e))).await;
            }
        }
    })
}

pub(crate) fn spawn_mcp_sync_task(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    app: &mut TuiApp,
) -> tokio::task::JoinHandle<()> {
    app.is_loading = true;
    app.loading_started_at = Some(Instant::now());
    app.progress_status = Some("Memeriksa server MCP stdio...".to_string());
    app.progress_history.clear();
    app.streaming_text.clear();
    app.streaming_reasoning.clear();
    let mut agent = app.agent.clone();
    tokio::spawn(async move {
        if agent.config.mcp_servers.is_empty() {
            let msg = "Belum ada MCP server di `config.toml`.\nTambahkan bagian berikut lalu jalankan `/mcp`:\n```toml\n[mcp_servers.filesystem]\ncommand = \"npx\"\nargs = [\"-y\", \"@modelcontextprotocol/server-filesystem\", \".\"]\n```".to_string();
            let _ = tx
                .send(BgTaskOutput::McpSynced {
                    message: msg,
                    tools: agent.tools,
                })
                .await;
            return;
        }
        let statuses = agent.sync_mcp_tools().await;
        let mut lines = vec![format!("### Status MCP Server ({})", statuses.len())];
        for s in statuses {
            if !s.enabled {
                lines.push(format!("- **{}**: [disabled]", s.name));
            } else if s.connected {
                lines.push(format!("- **{}**: ✔ terhubung ({} tools)", s.name, s.tool_count));
            } else {
                lines.push(format!(
                    "- **{}**: ✖ gagal ({})",
                    s.name,
                    s.error.unwrap_or_else(|| "unknown error".to_string())
                ));
            }
        }
        let _ = tx
            .send(BgTaskOutput::McpSynced {
                message: lines.join("\n"),
                tools: agent.tools,
            })
            .await;
    })
}

pub(crate) fn spawn_test_task(
    tx: tokio::sync::mpsc::Sender<BgTaskOutput>,
    session_id: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let res = tokio::task::spawn_blocking(move || {
            let start = Instant::now();
            let output = Command::new("cargo").arg("test").output();
            let duration_ms = start.elapsed().as_millis() as i64;
            match output {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
                    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
                    let status = if out.status.success() { "PASS" } else { "FAIL" }.to_string();
                    let summary_lines: Vec<&str> = stdout
                        .lines()
                        .filter(|l| l.contains("test result:") || l.contains("Running "))
                        .collect();
                    let combined = if summary_lines.is_empty() {
                        format!("{}\n{}", stdout, stderr)
                    } else {
                        summary_lines.join("\n")
                    };
                    if let Ok(db) = Database::open_default() {
                        let _ = db.insert_test_log(&DbTestLog {
                            id: 0,
                            session_id,
                            test_name: "cargo_test_tui".to_string(),
                            status: status.clone(),
                            output: format!("STDOUT:\n{}\nSTDERR:\n{}", stdout, stderr),
                            duration_ms,
                            timestamp: chrono::Utc::now().to_rfc3339(),
                        });
                    }
                    BgTaskOutput::TestResult {
                        status,
                        output: combined,
                        duration_ms,
                    }
                }
                Err(e) => BgTaskOutput::Error(format!("Gagal menjalankan cargo test: {}", e)),
            }
        })
        .await;

        match res {
            Ok(msg) => {
                let _ = tx.send(msg).await;
            }
            Err(e) => {
                let _ = tx.send(BgTaskOutput::Error(format!("Task test error: {}", e))).await;
            }
        }
    })
}
