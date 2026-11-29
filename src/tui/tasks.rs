use std::fs;
use std::sync::Arc;
use std::time::Instant;

use crate::agent::{Agent, ToolConfirmRequest};
use crate::config::{Config, SkillActivation};
use crate::provider::{FailoverInfo, TokenUsage};
use crate::session::{MediaAttachment, Session};
use crate::skills;
use crate::tools::{MediaGenerateTool, MediaProcessTool, Tool};

use super::state::{ChatMessageItem, QueuedPrompt, TuiApp};
use super::{mode_color_by_name, mode_name_normalized};

pub enum BgTaskOutput {
    Chat { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, failover: Option<FailoverInfo> },
    StudyGuide { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, out_path: &'static str, failover: Option<FailoverInfo> },
    Prd { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, out_path: &'static str, failover: Option<FailoverInfo> },
    Tasklist { reply: String, reasoning: Option<String>, usage: Option<TokenUsage>, session: Session, out_path: &'static str, failover: Option<FailoverInfo> },
    FetchedModels { provider: String, models: Vec<String> },
    SkillInstalled { source: String, outcomes: Vec<skills::SkillInstallOutcome>, skill_modes: std::collections::HashMap<String, SkillActivation> },
    MediaAction { summary: String, generated_path: Option<String> },
    ConfirmTool { request: ToolConfirmRequest, responder: tokio::sync::oneshot::Sender<bool> },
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

    tokio::spawn(async move {
        match agent.step_with_attachments(&mut sess, &prompt, attachments, &mode).await {
            Ok(outcome) => {
                if let Some(path) = artifact_path {
                    let _ = fs::write(path, &outcome.reply);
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
                let _ = tx.send(BgTaskOutput::Error(e.to_string())).await;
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
