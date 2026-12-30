use anyhow::Result;
use crossterm::{
    event::{
        self, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        KeyboardEnhancementFlags, MouseButton, MouseEventKind, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{enable_raw_mode, EnterAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use crate::config::{Config, PermissionMode, SkillActivation};
use crate::db::Database;
use crate::document::DocumentEngine;
use crate::i18n::UiLang;
use crate::media::{MediaEngine, MediaKind};
use crate::session::{Session, SessionStore};
use crate::skills;
use crate::sync::{export_compact_qr_bundle, render_qr_html_card, render_qr_unicode};

use super::clipboard::{copy_to_clipboard, open_url_in_browser, read_clipboard_image_to_temp, truncate_text};
use super::guide::{format_api_error, get_provider_guide};
use super::render::ui;
use super::state::{
    ChatMessageItem, ClickAction, ModelDeleteConfirm, PendingConfirmState, QueuedPrompt,
    TerminalGuard, TuiApp,
};
use super::tasks::{
    spawn_agent_task, spawn_agent_task_with_media, spawn_compact_task, spawn_fetch_models_task,
    spawn_install_skill_task, spawn_mcp_sync_task, spawn_media_tool_task, spawn_test_task,
    start_prompt_task_with_media, start_queued_task, BgTaskOutput,
};
use super::notify::{
    send_completion_notification, send_error_notification, send_failover_notification,
};
use super::{COLOR_PLAN, COLOR_STUDY};

pub fn resolve_char_with_shift(code: KeyCode, modifiers: KeyModifiers) -> Option<char> {
    if modifiers.contains(KeyModifiers::CONTROL) {
        return None;
    }
    match code {
        KeyCode::Char(c) => {
            if modifiers.contains(KeyModifiers::SHIFT) {
                if c.is_ascii_lowercase() {
                    Some(c.to_ascii_uppercase())
                } else {
                    let mapped = match c {
                        '/' => '?',
                        '1' => '!',
                        '2' => '@',
                        '3' => '#',
                        '4' => '$',
                        '5' => '%',
                        '6' => '^',
                        '7' => '&',
                        '8' => '*',
                        '9' => '(',
                        '0' => ')',
                        '-' => '_',
                        '=' => '+',
                        '[' => '{',
                        ']' => '}',
                        '\\' => '|',
                        ';' => ':',
                        '\'' => '"',
                        ',' => '<',
                        '.' => '>',
                        '`' => '~',
                        other => other,
                    };
                    Some(mapped)
                }
            } else {
                Some(c)
            }
        }
        _ => None,
    }
}

pub async fn run_tui(session: Session, config: Config, cli_yes: bool) -> Result<()> {
    run_tui_with_media(session, config, cli_yes, &[]).await
}

pub async fn run_tui_with_media(
    session: Session,
    config: Config,
    cli_yes: bool,
    initial_media: &[String],
) -> Result<()> {
    let mut app = TuiApp::new(session, config, cli_yes)?;
    for err in app.attach_media_paths(initial_media) {
        let mode_name = app.mode.name().to_string();
        let mode_color = app.mode.color();
        let model_info = format!("{} {}", app.active_model, app.active_provider);
        app.messages.push(ChatMessageItem {
            sender: "System".to_string(),
            text: err,
            reasoning: None,
            tokens: None,
            mode_name,
            mode_color,
            model_info,
        });
    }

    enable_raw_mode()?;
    let _guard = TerminalGuard;

    let mut stdout = io::stdout();
    let _ = execute!(
        stdout,
        EnterAlternateScreen,
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
        crossterm::cursor::MoveTo(0, 0),
        EnableMouseCapture,
        EnableBracketedPaste,
        PushKeyboardEnhancementFlags(
            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        )
    );
    // Disable terminal alternate scroll keys (?1007l) & scrollbar arrows/bar (?30l)
    let _ = stdout.write_all(b"\x1b[?1007l\x1b[?30l");
    let _ = stdout.flush();

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let (task_tx, mut task_rx) = tokio::sync::mpsc::channel::<BgTaskOutput>(512);
    let mut active_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut needs_redraw = true;
    let mut has_pending_stream_delta = false;
    let mut last_draw_at = Instant::now();
    let mut last_home_rot_bucket = 0u64;
    let mut last_error_msg_count = app.messages.iter().filter(|m| m.sender == "Error").count();
    let mut last_api_error = app.api_error.clone();
    let mut last_failover_notified: Option<String> = None;

    loop {
        // Auto-disarm interrupt after 3 seconds without second Esc press
        if let Some(t) = app.armed_time {
            if t.elapsed().as_secs() >= 3 {
                app.interrupt_armed = false;
                app.armed_time = None;
                needs_redraw = true;
            }
        }
        // Auto-clear clipboard notice after 3 seconds
        if let Some((_, t)) = &app.clipboard_notice {
            if t.elapsed().as_secs() >= 3 {
                app.clipboard_notice = None;
                needs_redraw = true;
            }
        }

        // Check if background task emitted a confirmation request, progress, or finished
        while let Ok(output) = task_rx.try_recv() {
            match output {
                BgTaskOutput::Progress(status) => {
                    if (status.starts_with("Failover (") || status.starts_with("↻ Failover"))
                        && last_failover_notified.as_deref() != Some(status.as_str())
                    {
                        last_failover_notified = Some(status.clone());
                        if app.agent.config.notify_on_complete {
                            send_failover_notification("Failover Provider", &status);
                        }
                    }
                    app.progress_status = Some(status.clone());
                    if app.progress_history.last() != Some(&status) {
                        app.progress_history.push(status);
                        if app.progress_history.len() > 4 {
                            app.progress_history.remove(0);
                        }
                    }
                    needs_redraw = true;
                }
                BgTaskOutput::StreamReset => {
                    app.streaming_text.clear();
                    app.streaming_reasoning.clear();
                    app.stream_render_cache = None;
                    has_pending_stream_delta = false;
                    needs_redraw = true;
                }
                BgTaskOutput::StreamDelta { is_reasoning, chunk } => {
                    if is_reasoning {
                        app.streaming_reasoning.push_str(&chunk);
                    } else {
                        app.streaming_text.push_str(&chunk);
                    }
                    if app.scroll_offset_from_bottom <= 2 {
                        app.scroll_to_bottom();
                    }
                    has_pending_stream_delta = true;
                }
                BgTaskOutput::ConfirmTool { request, responder } => {
                    app.pending_confirm = Some(PendingConfirmState {
                        request,
                        responder,
                        scroll_offset: 0,
                        max_scroll: 0,
                    });
                    needs_redraw = true;
                }
                completed => {
                    active_task = None;
                    app.is_loading = false;
                    app.loading_started_at = None;
                    app.progress_status = None;
                    app.progress_history.clear();
                    app.streaming_text.clear();
                    app.streaming_reasoning.clear();
                    app.stream_render_cache = None;
                    has_pending_stream_delta = false;
                    app.interrupt_armed = false;
                    app.armed_time = None;
                    app.pending_confirm = None;
                    needs_redraw = true;

                    let failover_already_notified = last_failover_notified.take().is_some();
                    let should_auto_dequeue;

                    match completed {
                        BgTaskOutput::Chat { reply, reasoning, usage, session, failover } => {
                            if !failover_already_notified {
                                if let Some(ref info) = failover {
                                    if app.agent.config.notify_on_complete {
                                        send_failover_notification(
                                            "Failover Provider",
                                            &format!(
                                                "{} ({}) -> {} ({}): {}",
                                                info.from_model, info.from_provider, info.to_model, info.to_provider, info.reason
                                            ),
                                        );
                                    }
                                }
                            }
                            app.session = session;
                            if let Some(ref u) = usage {
                                app.session_usage.prompt_tokens += u.prompt_tokens;
                                app.session_usage.completion_tokens += u.completion_tokens;
                                app.session_usage.total_tokens += u.total_tokens;
                            }
                            let current_mode_name = app.mode.name().to_string();
                            let current_mode_color = app.mode.color();
                            let current_model_info = app.apply_failover(failover);
                            app.record_active_model_used(true);
                            app.messages.push(ChatMessageItem {
                                sender: "Lontar".to_string(),
                                text: reply,
                                reasoning,
                                tokens: usage.map(|u| u.total_tokens),
                                mode_name: current_mode_name,
                                mode_color: current_mode_color,
                                model_info: current_model_info,
                            });
                            app.refresh_docs();
                            app.scroll_to_bottom();
                            if app.agent.config.notify_on_complete {
                                send_completion_notification(
                                    "Lontar CLI selesai",
                                    "Respons selesai dihasilkan.",
                                );
                            }
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::StudyGuide { reply, reasoning, usage, session, out_path, failover } => {
                            if !failover_already_notified {
                                if let Some(ref info) = failover {
                                    if app.agent.config.notify_on_complete {
                                        send_failover_notification(
                                            "Failover Provider",
                                            &format!(
                                                "{} ({}) -> {} ({}): {}",
                                                info.from_model, info.from_provider, info.to_model, info.to_provider, info.reason
                                            ),
                                        );
                                    }
                                }
                            }
                            app.session = session;
                            if let Some(ref u) = usage {
                                app.session_usage.prompt_tokens += u.prompt_tokens;
                                app.session_usage.completion_tokens += u.completion_tokens;
                                app.session_usage.total_tokens += u.total_tokens;
                            }
                            let model_info = app.apply_failover(failover);
                            app.messages.push(ChatMessageItem {
                                sender: "Lontar".to_string(),
                                text: format!("✔ Tersimpan ke `{}`:\n\n{}", out_path, reply),
                                reasoning,
                                tokens: usage.map(|u| u.total_tokens),
                                mode_name: "Study".to_string(),
                                mode_color: COLOR_STUDY,
                                model_info,
                            });
                            app.refresh_docs();
                            app.scroll_to_bottom();
                            if app.agent.config.notify_on_complete {
                                send_completion_notification(
                                    "Lontar CLI selesai",
                                    "Respons selesai dihasilkan.",
                                );
                            }
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::Prd { reply, reasoning, usage, session, out_path, failover } => {
                            if !failover_already_notified {
                                if let Some(ref info) = failover {
                                    if app.agent.config.notify_on_complete {
                                        send_failover_notification(
                                            "Failover Provider",
                                            &format!(
                                                "{} ({}) -> {} ({}): {}",
                                                info.from_model, info.from_provider, info.to_model, info.to_provider, info.reason
                                            ),
                                        );
                                    }
                                }
                            }
                            app.session = session;
                            if let Some(ref u) = usage {
                                app.session_usage.prompt_tokens += u.prompt_tokens;
                                app.session_usage.completion_tokens += u.completion_tokens;
                                app.session_usage.total_tokens += u.total_tokens;
                            }
                            let model_info = app.apply_failover(failover);
                            app.messages.push(ChatMessageItem {
                                sender: "Lontar".to_string(),
                                text: format!("✔ Tersimpan ke `{}`:\n\n{}", out_path, reply),
                                reasoning,
                                tokens: usage.map(|u| u.total_tokens),
                                mode_name: "Plan".to_string(),
                                mode_color: COLOR_PLAN,
                                model_info,
                            });
                            app.refresh_docs();
                            app.scroll_to_bottom();
                            if app.agent.config.notify_on_complete {
                                send_completion_notification(
                                    "Lontar CLI selesai",
                                    "Respons selesai dihasilkan.",
                                );
                            }
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::Tasklist { reply, reasoning, usage, session, out_path, failover } => {
                            if !failover_already_notified {
                                if let Some(ref info) = failover {
                                    if app.agent.config.notify_on_complete {
                                        send_failover_notification(
                                            "Failover Provider",
                                            &format!(
                                                "{} ({}) -> {} ({}): {}",
                                                info.from_model, info.from_provider, info.to_model, info.to_provider, info.reason
                                            ),
                                        );
                                    }
                                }
                            }
                            app.session = session;
                            if let Some(ref u) = usage {
                                app.session_usage.prompt_tokens += u.prompt_tokens;
                                app.session_usage.completion_tokens += u.completion_tokens;
                                app.session_usage.total_tokens += u.total_tokens;
                            }
                            let model_info = app.apply_failover(failover);
                            app.refresh_tasklist_from_file();
                            app.messages.push(ChatMessageItem {
                                sender: "Lontar".to_string(),
                                text: format!("✔ Tersimpan ke `{}`:\n\n{}", out_path, reply),
                                reasoning,
                                tokens: usage.map(|u| u.total_tokens),
                                mode_name: "Plan".to_string(),
                                mode_color: COLOR_PLAN,
                                model_info,
                            });
                            app.refresh_docs();
                            app.scroll_to_bottom();
                            if app.agent.config.notify_on_complete {
                                send_completion_notification(
                                    "Lontar CLI selesai",
                                    "Respons selesai dihasilkan.",
                                );
                            }
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::FetchedModels { provider, models } => {
                            let text = app.apply_fetched_models_with_save(&provider, &models, true);
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text,
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::SkillInstalled { source, outcomes, skill_modes } => {
                            app.agent.config.skill_modes = skill_modes;
                            app.skills_list = skills::load_all_skills();
                            let mut lines = vec![format!(
                                "✔ Berhasil menginstall **{}** skill dari `{}`:",
                                outcomes.len(),
                                source
                            )];
                            for o in &outcomes {
                                let script_note = if o.has_scripts { " · +scripts" } else { "" };
                                lines.push(format!(
                                    "- **{}** [Mode: **{}**{}] -> `{}`\n  Jalankan manual: `/{} <tugas>` · Ubah mode: `/skill mode {} manual` (atau `/skills`)",
                                    o.name,
                                    o.mode.display_name(),
                                    script_note,
                                    o.install_dir.display(),
                                    o.name,
                                    o.name
                                ));
                            }
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: lines.join("\n"),
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::MediaAction { summary, generated_path } => {
                            if let Some(ref p) = generated_path {
                                let _ = app.attach_media_path(Path::new(p));
                            }
                            app.refresh_media();
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: summary,
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::CompactDone { session, message } => {
                            app.session = session;
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: message,
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::McpSynced { message, tools } => {
                            app.agent.tools = tools;
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: message,
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::TestResult { status, output, duration_ms } => {
                            let badge = if status == "PASS" { "✔ PASS" } else { "✖ FAIL" };
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: format!(
                                    "🧪 **Hasil Pengujian (`cargo test`) — {} ({} ms)**\n```\n{}\n```\n✔ Log pengujian tersimpan di SQLite tabel `test_logs`.",
                                    badge, duration_ms, output.trim()
                                ),
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                reasoning: None,
                                tokens: None,
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = false;
                        }
                        BgTaskOutput::AgentError { error, session, completed_steps } => {
                            let formatted = format_api_error(&error);
                            app.api_error = Some(formatted.clone());
                            let text = if completed_steps > 0 {
                                app.session = session;
                                let _ = SessionStore::save(&app.session);
                                app.refresh_docs();
                                format!(
                                    "{}\n\n✔ Progres {} langkah tool sebelum error tetap tersimpan (perubahan file tidak hilang).\nKetik `/retry` untuk melanjutkan langsung dari titik terakhir tanpa mengulang dari awal.",
                                    formatted, completed_steps
                                )
                            } else {
                                format!(
                                    "{}\n\nKetik `/retry` untuk mengulangi prompt terakhir.",
                                    formatted
                                )
                            };
                            app.messages.push(ChatMessageItem {
                                sender: "Error".to_string(),
                                text,
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = completed_steps == 0;
                        }
                        BgTaskOutput::Error(err_msg) => {
                            let formatted = format_api_error(&err_msg);
                            app.api_error = Some(formatted.clone());
                            app.messages.push(ChatMessageItem {
                                sender: "Error".to_string(),
                                text: format!("{}\n\nKetik `/retry` untuk mengulangi prompt terakhir.", formatted),
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                            should_auto_dequeue = true;
                        }
                        BgTaskOutput::Progress(_)
                        | BgTaskOutput::StreamDelta { .. }
                        | BgTaskOutput::StreamReset
                        | BgTaskOutput::ConfirmTool { .. } => unreachable!(),
                    }

                    if should_auto_dequeue {
                        if let Some(next_item) = app.prompt_queue.pop_front() {
                            active_task = Some(start_queued_task(&mut app, &task_tx, next_item));
                        }
                    }
                }
            }
        }

        // Watchdog: if the background task panicked or exited without sending a result,
        // recover loading state immediately so the TUI timer cannot hang indefinitely.
        if app.is_loading && task_rx.is_empty() {
            if active_task.as_ref().is_some_and(|h| h.is_finished()) {
                let err_detail = match active_task.take() {
                    Some(h) => match h.await {
                        Ok(()) => "Tugas latar selesai tanpa mengirim balasan.".to_string(),
                        Err(join_err) => format!("Tugas latar berhenti tak terduga: {}", join_err),
                    },
                    None => "Tugas latar berhenti tak terduga.".to_string(),
                };
                app.is_loading = false;
                app.loading_started_at = None;
                app.progress_status = None;
                app.progress_history.clear();
                app.streaming_text.clear();
                app.streaming_reasoning.clear();
                app.interrupt_armed = false;
                app.armed_time = None;
                app.pending_confirm = None;
                app.messages.push(ChatMessageItem {
                    sender: "Error".to_string(),
                    text: format!(
                        "{}\n\nKetik `/retry` untuk mengulangi prompt terakhir.",
                        err_detail
                    ),
                    reasoning: None,
                    tokens: None,
                    mode_name: app.mode.name().to_string(),
                    mode_color: app.mode.color(),
                    model_info: format!("{} {}", app.active_model, app.active_provider),
                });
                app.scroll_to_bottom();
                needs_redraw = true;
            }
        }

        // Trigger distinct alert notification whenever ANY new red error message or api_error appears
        let cur_error_msg_count = app.messages.iter().filter(|m| m.sender == "Error").count();
        let has_new_error_msg = cur_error_msg_count > last_error_msg_count;
        let has_new_api_error = app.api_error.is_some() && app.api_error != last_api_error;
        if (has_new_error_msg || has_new_api_error) && app.agent.config.notify_on_complete {
            let err_summary = if has_new_error_msg {
                app.messages
                    .iter()
                    .rev()
                    .find(|m| m.sender == "Error")
                    .map(|m| m.text.lines().next().unwrap_or("Terjadi error pada Lontar CLI"))
                    .unwrap_or("Terjadi error pada Lontar CLI")
            } else {
                app.api_error
                    .as_deref()
                    .unwrap_or("Terjadi error pada Lontar CLI")
            };
            send_error_notification("Terjadi Error", err_summary);
        }
        last_error_msg_count = cur_error_msg_count;
        last_api_error = app.api_error.clone();

        // Throttle streaming & loading spinner redraws (smooth ~10-20 FPS active, ~0% CPU when idle)
        if has_pending_stream_delta && last_draw_at.elapsed() >= std::time::Duration::from_millis(50) {
            needs_redraw = true;
        }
        if app.is_loading && last_draw_at.elapsed() >= std::time::Duration::from_millis(100) {
            app.spinner_frame = app.spinner_frame.wrapping_add(1);
            needs_redraw = true;
        }
        if app.messages.is_empty() && !app.is_loading {
            let rot = app.start_time.elapsed().as_secs() / 4;
            if rot != last_home_rot_bucket {
                last_home_rot_bucket = rot;
                needs_redraw = true;
            }
        }

        if needs_redraw {
            terminal.draw(|f| ui(f, &mut app))?;
            last_draw_at = Instant::now();
            needs_redraw = false;
            has_pending_stream_delta = false;
        }

        let poll_ms = if app.is_loading || has_pending_stream_delta {
            35
        } else if app.armed_time.is_some() || app.clipboard_notice.is_some() {
            120
        } else {
            250
        };

        if event::poll(std::time::Duration::from_millis(poll_ms))? {
            let ev = event::read()?;
            let is_passive_mouse_move = matches!(
                ev,
                Event::Mouse(m) if matches!(m.kind, MouseEventKind::Moved)
            );
            if !is_passive_mouse_move {
                needs_redraw = true;
            }
            match ev {
                Event::Mouse(mouse) => {
                    match mouse.kind {
                        MouseEventKind::Down(MouseButton::Left) => {
                            let area = app.rendered_chat_area;
                            if area.width > 0
                                && area.height > 0
                                && mouse.column >= area.x
                                && mouse.column < area.x + area.width
                                && mouse.row >= area.y
                                && mouse.row < area.y + area.height
                            {
                                let vis_row = app.rendered_chat_scroll_y + (mouse.row - area.y) as usize;
                                let rel_col = (mouse.column - area.x) as usize;
                                app.selection_anchor = Some((vis_row, rel_col));
                                app.selection_cursor = Some((vis_row, rel_col));
                                app.is_dragging_selection = true;
                            } else {
                                app.clear_selection();
                            }
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            if app.is_dragging_selection {
                                let area = app.rendered_chat_area;
                                if area.width > 0 && area.height > 0 {
                                    if mouse.row < area.y {
                                        app.scroll_up(1);
                                    } else if mouse.row >= area.y + area.height {
                                        app.scroll_down(1);
                                    }
                                    let clamped_row = mouse.row.clamp(area.y, area.y + area.height - 1);
                                    let clamped_col = mouse.column.clamp(area.x, area.x + area.width - 1);
                                    let vis_row = app.rendered_chat_scroll_y + (clamped_row - area.y) as usize;
                                    let rel_col = (clamped_col - area.x) as usize;
                                    app.selection_cursor = Some((vis_row, rel_col));
                                }
                            }
                        }
                        MouseEventKind::Up(MouseButton::Left) => {
                            let was_single_click = !app.is_dragging_selection
                                || app.selection_anchor == app.selection_cursor;
                            app.is_dragging_selection = false;

                            if was_single_click {
                                app.clear_selection();
                                let hit = app
                                    .rendered_click_targets
                                    .iter()
                                    .find(|t| {
                                        t.row == mouse.row
                                            && mouse.column >= t.start_col
                                            && mouse.column < t.end_col
                                    })
                                    .map(|t| t.action.clone());

                                if let Some(action) = hit {
                                    match action {
                                        ClickAction::OpenUrl(url) => {
                                            if open_url_in_browser(&url).is_ok() {
                                                app.set_clipboard_notice(format!("🔗 Membuka {}", truncate_text(&url, 44)));
                                            } else {
                                                app.set_clipboard_notice(format!("✖ Gagal membuka URL: {}", truncate_text(&url, 36)));
                                            }
                                        }
                                        ClickAction::CopyText(payload, label) => {
                                            if copy_to_clipboard(&payload).is_ok() {
                                                app.set_clipboard_notice(format!(
                                                    "✔ {} disalin ({} karakter)",
                                                    label,
                                                    payload.chars().count()
                                                ));
                                            } else {
                                                app.set_clipboard_notice("✖ Gagal menyalin ke clipboard OS");
                                            }
                                        }
                                        ClickAction::CopyAllMessages => {
                                            app.copy_all_conversation();
                                        }
                                    }
                                }
                            } else {
                                let selected = app.extract_selected_chat_text();
                                if !selected.is_empty() && copy_to_clipboard(&selected).is_ok() {
                                    app.set_clipboard_notice(format!(
                                        "✔ Teks terpilih disalin ({} karakter)",
                                        selected.chars().count()
                                    ));
                                }
                            }
                        }
                        MouseEventKind::ScrollUp => {
                            if let Some(ref mut confirm) = app.pending_confirm {
                                confirm.scroll_offset = confirm.scroll_offset.saturating_sub(3);
                            } else if app.show_commands_modal {
                                app.selected_command_index = app.selected_command_index.saturating_sub(1);
                                if app.selected_command_index < app.palette_scroll_offset {
                                    app.palette_scroll_offset = app.selected_command_index;
                                }
                            } else if app.show_models_modal {
                                app.selected_model_index = app.selected_model_index.saturating_sub(1);
                                if app.selected_model_index < app.model_scroll_offset {
                                    app.model_scroll_offset = app.selected_model_index;
                                }
                            } else if app.show_sessions_modal {
                                app.selected_session_index = app.selected_session_index.saturating_sub(1);
                                if app.selected_session_index < app.session_scroll_offset {
                                    app.session_scroll_offset = app.selected_session_index;
                                }
                            } else if app.show_usage_modal {
                                app.usage_scroll_offset = app.usage_scroll_offset.saturating_sub(1);
                            } else {
                                app.scroll_up(3);
                            }
                        }
                        MouseEventKind::ScrollDown => {
                            if let Some(ref mut confirm) = app.pending_confirm {
                                confirm.scroll_offset = (confirm.scroll_offset + 3).min(confirm.max_scroll);
                            } else if app.show_usage_modal {
                                app.usage_scroll_offset = app.usage_scroll_offset.saturating_add(1);
                            } else if app.show_commands_modal {
                                let filtered = app.get_filtered_palette();
                                if !filtered.is_empty() {
                                    let max_idx = filtered.len().saturating_sub(1);
                                    app.selected_command_index = (app.selected_command_index + 1).min(max_idx);
                                    if app.selected_command_index >= app.palette_scroll_offset + 7 {
                                        app.palette_scroll_offset = app.selected_command_index + 1 - 7;
                                    }
                                }
                            } else if app.show_models_modal {
                                let filtered = app.get_filtered_models();
                                if !filtered.is_empty() {
                                    let max_idx = filtered.len().saturating_sub(1);
                                    app.selected_model_index = (app.selected_model_index + 1).min(max_idx);
                                    if app.selected_model_index >= app.model_scroll_offset + 8 {
                                        app.model_scroll_offset = app.selected_model_index + 1 - 8;
                                    }
                                }
                            } else if app.show_sessions_modal {
                                let filtered = app.get_filtered_sessions();
                                if !filtered.is_empty() {
                                    let max_idx = filtered.len().saturating_sub(1);
                                    app.selected_session_index = (app.selected_session_index + 1).min(max_idx);
                                    if app.selected_session_index >= app.session_scroll_offset + 8 {
                                        app.session_scroll_offset = app.selected_session_index + 1 - 8;
                                    }
                                }
                            } else {
                                app.scroll_down(3);
                            }
                        }
                        _ => {}
                    }
                }
                Event::Key(key) => {
                    if key.kind == KeyEventKind::Release {
                        continue;
                    }
                // Modal 0: HITL Tool Confirmation Modal (must take priority over loading guard)
                if let Some(mut confirm) = app.pending_confirm.take() {
                    let target_desc = confirm
                        .request
                        .target_path
                        .clone()
                        .unwrap_or_else(|| confirm.request.summary.clone());
                    match (key.modifiers, key.code) {
                        (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
                            drop(confirm);
                            if let Some(h) = active_task.take() {
                                h.abort();
                            }
                            let recovered = app.sync_session_progress_from_disk();
                            app.reset_active_generation_state();
                            app.messages.push(ChatMessageItem {
                                sender: "Lontar".to_string(),
                                text: if recovered > 0 {
                                    format!("· interrupted (progres {} langkah tool tersimpan; kirim 'lanjutkan' bila ingin meneruskan)", recovered)
                                } else {
                                    "· interrupted".to_string()
                                },
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                            });
                            app.scroll_to_bottom();
                        }
                        (_, KeyCode::Char('y')) | (_, KeyCode::Char('Y')) | (_, KeyCode::Enter) => {
                            let tool_name = confirm.request.tool_name.clone();
                            let _ = confirm.responder.send(true);
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: format!("✔ Disetujui ({}): {}", tool_name, target_desc),
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                            });
                            app.scroll_to_bottom();
                        }
                        (_, KeyCode::Char('n')) | (_, KeyCode::Char('N')) | (_, KeyCode::Esc) => {
                            let tool_name = confirm.request.tool_name.clone();
                            let _ = confirm.responder.send(false);
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: format!("✖ Dibatalkan ({}): {}", tool_name, target_desc),
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                            });
                            app.scroll_to_bottom();
                        }
                        (_, KeyCode::Up) | (_, KeyCode::Char('k')) => {
                            confirm.scroll_offset = confirm.scroll_offset.saturating_sub(1);
                            app.pending_confirm = Some(confirm);
                        }
                        (_, KeyCode::Down) | (_, KeyCode::Char('j')) => {
                            confirm.scroll_offset = (confirm.scroll_offset + 1).min(confirm.max_scroll);
                            app.pending_confirm = Some(confirm);
                        }
                        (_, KeyCode::PageUp) => {
                            confirm.scroll_offset = confirm.scroll_offset.saturating_sub(8);
                            app.pending_confirm = Some(confirm);
                        }
                        (_, KeyCode::PageDown) => {
                            confirm.scroll_offset = (confirm.scroll_offset + 8).min(confirm.max_scroll);
                            app.pending_confirm = Some(confirm);
                        }
                        _ => {
                            app.pending_confirm = Some(confirm);
                        }
                    }
                    continue;
                }
                // Loading State: allow read-only/settings modals while generating,
                // keep Interrupt (Esc Esc / Ctrl+C), Force Run (Ctrl+F / Alt+Enter), and Prompt Queue active when no modal is open.
                let any_modal_open = app.show_commands_modal
                    || app.show_models_modal
                    || app.show_sessions_modal
                    || app.show_sources_modal
                    || app.show_skills_modal
                    || app.show_permissions_modal
                    || app.show_usage_modal
                    || app.show_media_modal
                    || app.show_language_modal
                    || app.show_settings_modal;
                if app.is_loading && !any_modal_open {
                    match (key.modifiers, key.code) {
                        (KeyModifiers::CONTROL, KeyCode::Char('p')) => {
                            app.show_commands_modal = true;
                            app.command_search.clear();
                            app.selected_command_index = 0;
                            app.palette_scroll_offset = 0;
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('o')) => {
                            app.open_permissions_modal();
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                            app.open_usage_modal();
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('t')) => {
                            app.show_sources_modal = !app.show_sources_modal;
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('g')) => {
                            app.open_media_modal();
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('y')) => {
                            let sel = app.extract_selected_chat_text();
                            if !sel.is_empty() {
                                if copy_to_clipboard(&sel).is_ok() {
                                    let n = sel.chars().count();
                                    app.set_clipboard_notice(format!("✔ Teks terpilih disalin ({} karakter)", n));
                                }
                            } else {
                                app.copy_last_assistant_reply();
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('x'))
                        | (KeyModifiers::CONTROL, KeyCode::Char('n'))
                        | (KeyModifiers::CONTROL, KeyCode::Char('l')) => {
                            app.set_clipboard_notice(
                                "Model/sesi terkunci saat generasi berjalan. Tekan Esc 2x untuk menghentikan.",
                            );
                        }
                        (_, KeyCode::Esc) => {
                            let (_, at_matches) = app.get_matching_at_files();
                            if !at_matches.is_empty() || !app.input.is_empty() {
                                app.input.clear();
                                app.cursor_position = 0;
                                app.slash_selected_index = 0;
                                app.at_selected_index = 0;
                            } else if !app.interrupt_armed {
                                app.interrupt_armed = true;
                                app.armed_time = Some(Instant::now());
                            } else {
                                if let Some(h) = active_task.take() {
                                    h.abort();
                                }
                                let recovered = app.sync_session_progress_from_disk();
                                app.reset_active_generation_state();
                                app.messages.push(ChatMessageItem {
                                    sender: "Lontar".to_string(),
                                    text: if recovered > 0 {
                                        format!("· interrupted (progres {} langkah tool tersimpan; kirim 'lanjutkan' bila ingin meneruskan)", recovered)
                                    } else {
                                        "· interrupted".to_string()
                                    },
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                    reasoning: None,
                                    tokens: None,
                                });
                                app.scroll_to_bottom();
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
                            if let Some(h) = active_task.take() {
                                h.abort();
                            }
                            let recovered = app.sync_session_progress_from_disk();
                            app.reset_active_generation_state();
                            app.messages.push(ChatMessageItem {
                                sender: "Lontar".to_string(),
                                text: if recovered > 0 {
                                    format!("· interrupted (progres {} langkah tool tersimpan; kirim 'lanjutkan' bila ingin meneruskan)", recovered)
                                } else {
                                    "· interrupted".to_string()
                                },
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                reasoning: None,
                                tokens: None,
                            });
                            app.scroll_to_bottom();
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('r'))
                        | (KeyModifiers::ALT, KeyCode::Up) => {
                            if let Some(item) = app.pop_last_queued_for_edit() {
                                app.set_clipboard_notice(&format!(
                                    "✎ Antrean dimuat ke input untuk diedit ({} tersisa): {}",
                                    app.prompt_queue.len(),
                                    item.display_text.chars().take(40).collect::<String>()
                                ));
                            } else {
                                app.set_clipboard_notice("Antrean prompt kosong.");
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('k')) => {
                            let dropped = app.clear_prompt_queue();
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: format!("🗑 {} prompt dalam antrean dibersihkan.", dropped),
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('f'))
                        | (KeyModifiers::ALT, KeyCode::Enter) => {
                            let trimmed = app.input.trim().to_string();
                            let forced = if !trimmed.is_empty() {
                                app.input.clear();
                                app.cursor_position = 0;
                                app.slash_selected_index = 0;
                                app.at_selected_index = 0;
                                let forced_media = std::mem::take(&mut app.pending_media);
                                Some((
                                    QueuedPrompt {
                                        prompt: trimmed.clone(),
                                        mode: app.mode.name().to_string(),
                                        artifact_path: None,
                                        display_text: trimmed,
                                    },
                                    Some(forced_media),
                                ))
                            } else {
                                app.prompt_queue.pop_front().map(|item| (item, None))
                            };

                            if let Some((item, explicit_media)) = forced {
                                if let Some(h) = active_task.take() {
                                    h.abort();
                                }
                                app.pending_confirm = None;
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: "⚡ Paksa aktif: generasi sebelumnya dihentikan, menjalankan prompt baru.".to_string(),
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                active_task = Some(match explicit_media {
                                    Some(media) => start_prompt_task_with_media(&mut app, &task_tx, item, media),
                                    None => start_queued_task(&mut app, &task_tx, item),
                                });
                            }
                        }
                        (_, KeyCode::Tab) => {
                            let (_, at_matches) = app.get_matching_at_files();
                            if !at_matches.is_empty() {
                                let sel = app.at_selected_index.min(at_matches.len().saturating_sub(1));
                                let chosen = at_matches[sel].clone();
                                app.complete_at_file(&chosen);
                            } else {
                                app.set_clipboard_notice(
                                    "Mode terkunci saat generasi berjalan. Tekan Esc 2x untuk menghentikan.",
                                );
                            }
                        }
                        (_, KeyCode::Up) => {
                            let (_, at_matches) = app.get_matching_at_files();
                            if !at_matches.is_empty() {
                                app.at_selected_index = if app.at_selected_index > 0 {
                                    app.at_selected_index - 1
                                } else {
                                    at_matches.len() - 1
                                };
                            } else {
                                app.scroll_up(2);
                            }
                        }
                        (_, KeyCode::Down) => {
                            let (_, at_matches) = app.get_matching_at_files();
                            if !at_matches.is_empty() {
                                app.at_selected_index = (app.at_selected_index + 1) % at_matches.len();
                            } else {
                                app.scroll_down(2);
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('a')) => {
                            app.cursor_position = 0;
                            if !app.input.is_empty() {
                                app.input_select_all_armed = true;
                                if app.input.chars().count() >= 40 {
                                    app.set_clipboard_notice(
                                        "Seluruh input dipilih · tekan Backspace/Delete untuk hapus semua",
                                    );
                                }
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('e')) => {
                            app.input_select_all_armed = false;
                            app.cursor_position = app.input_char_len();
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('w')) => {
                            if app.input_select_all_armed {
                                app.clear_input();
                            } else {
                                app.delete_word_before_cursor();
                            }
                        }
                        (KeyModifiers::ALT, KeyCode::Left) => {
                            app.input_select_all_armed = false;
                            app.move_cursor_word_left();
                        }
                        (KeyModifiers::ALT, KeyCode::Right) => {
                            app.input_select_all_armed = false;
                            app.move_cursor_word_right();
                        }
                        (_, KeyCode::Left) => {
                            app.input_select_all_armed = false;
                            if app.cursor_position > 0 {
                                app.cursor_position -= 1;
                            }
                        }
                        (_, KeyCode::Right) => {
                            app.input_select_all_armed = false;
                            if app.cursor_position < app.input_char_len() {
                                app.cursor_position += 1;
                            }
                        }
                        (KeyModifiers::ALT, KeyCode::Backspace)
                        | (KeyModifiers::CONTROL, KeyCode::Backspace) => {
                            app.clear_input();
                        }
                        (_, KeyCode::Backspace) => {
                            if app.input_select_all_armed {
                                app.clear_input();
                            } else {
                                app.delete_char_before_cursor();
                            }
                        }
                        (_, KeyCode::Delete) => {
                            if app.input_select_all_armed {
                                app.clear_input();
                            } else {
                                app.delete_char_at_cursor();
                            }
                        }
                        (_, KeyCode::Enter) => {
                            let (_, at_matches) = app.get_matching_at_files();
                            if !at_matches.is_empty() {
                                let sel = app.at_selected_index.min(at_matches.len().saturating_sub(1));
                                let chosen = at_matches[sel].clone();
                                app.complete_at_file(&chosen);
                                continue;
                            }
                            let trimmed = app.input.trim().to_string();
                            if !trimmed.is_empty() {
                                app.input.clear();
                                app.cursor_position = 0;
                                app.at_selected_index = 0;
                                if trimmed == "/queue" || trimmed.starts_with("/queue ") {
                                    app.handle_queue_command(&trimmed);
                                } else {
                                    let q_media = std::mem::take(&mut app.pending_media);
                                    app.queued_media.push_back(q_media);
                                    app.prompt_queue.push_back(QueuedPrompt {
                                        prompt: trimmed.clone(),
                                        mode: app.mode.name().to_string(),
                                        artifact_path: None,
                                        display_text: trimmed.clone(),
                                    });
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: format!(
                                            "⏳ Masuk antrean (#{}): {}  (Ctrl+R atau `/queue edit` untuk ubah)",
                                            app.prompt_queue.len(),
                                            trimmed
                                        ),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                    app.scroll_to_bottom();
                                }
                            }
                        }
                        (_, KeyCode::Char(c)) => {
                            app.input_select_all_armed = false;
                            if let Some(ch) = resolve_char_with_shift(KeyCode::Char(c), key.modifiers) {
                                let mut buf = [0u8; 4];
                                let s = ch.encode_utf8(&mut buf);
                                app.insert_text_at_cursor(s);
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                // Pending Ctrl+X key chords (e.g. ctrl+x m -> select model, ctrl+x l -> sessions)
                if app.pending_ctrl_x {
                    app.pending_ctrl_x = false;
                    match key.code {
                        KeyCode::Char('m') => {
                            app.open_models_modal();
                            continue;
                        }
                        KeyCode::Char('l') => {
                            app.open_sessions_modal();
                            continue;
                        }
                        KeyCode::Char('n') => {
                            let _ = app.start_new_session();
                            continue;
                        }
                        KeyCode::Char('v') => {
                            app.open_media_modal();
                            continue;
                        }
                        _ => {}
                    }
                }

                // Modal 1: Command Palette
                if app.show_commands_modal {
                    let filtered = app.get_filtered_palette();
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_commands_modal = false;
                            app.command_search.clear();
                        }
                        (_, KeyCode::Up) => {
                            app.selected_command_index = app.selected_command_index.saturating_sub(1);
                            if app.selected_command_index < app.palette_scroll_offset {
                                app.palette_scroll_offset = app.selected_command_index;
                            }
                        }
                        (_, KeyCode::Down) => {
                            if !filtered.is_empty() {
                                let max_idx = filtered.len().saturating_sub(1);
                                app.selected_command_index = (app.selected_command_index + 1).min(max_idx);
                                if app.selected_command_index >= app.palette_scroll_offset + 7 {
                                    app.palette_scroll_offset = app.selected_command_index + 1 - 7;
                                }
                            }
                        }
                        (_, KeyCode::Enter) => {
                            if !filtered.is_empty() && app.selected_command_index < filtered.len() {
                                let item = filtered[app.selected_command_index];
                                app.show_commands_modal = false;
                                app.command_search.clear();

                                if app.is_loading
                                    && matches!(
                                        item.action,
                                        "new_session"
                                            | "model_ui"
                                            | "session_ui"
                                            | "mode"
                                            | "compact_ctx"
                                            | "mcp_sync"
                                            | "clear"
                                            | "undo_file"
                                            | "edit_last"
                                            | "retry_last"
                                    )
                                {
                                    app.set_clipboard_notice(
                                        "Model, mode, dan sesi terkunci saat generasi berjalan. Tekan Esc 2x untuk menghentikan.",
                                    );
                                    continue;
                                }

                                match item.action {
                                    "new_session" => {
                                        let _ = app.start_new_session();
                                    }
                                    "model_ui" => {
                                        app.open_models_modal();
                                    }
                                    "session_ui" => {
                                        app.open_sessions_modal();
                                    }
                                    "permissions_ui" => {
                                        app.open_permissions_modal();
                                    }
                                    "language_ui" => {
                                        app.open_language_modal();
                                    }
                                    "settings_ui" => {
                                        app.open_settings_modal();
                                    }
                                    "compact_ctx" => {
                                        active_task = Some(spawn_compact_task(task_tx.clone(), &mut app));
                                    }
                                    "undo_file" => {
                                        let txt = match app.agent.undo_last_checkpoint() {
                                            Ok(msg) => msg,
                                            Err(e) => format!("✖ {}", e),
                                        };
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: txt,
                                            reasoning: None,
                                            tokens: None,
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                        });
                                        app.scroll_to_bottom();
                                    }
                                    "mcp_sync" => {
                                        active_task = Some(spawn_mcp_sync_task(task_tx.clone(), &mut app));
                                    }
                                    "usage_ui" => {
                                        app.open_usage_modal();
                                    }
                                    "skills_list" => {
                                        app.open_skills_modal();
                                    }
                                    "mode" => {
                                        app.mode = app.mode.next();
                                    }
                                    "sources" => {
                                        app.show_sources_modal = true;
                                    }
                                    "media_ui" => {
                                        app.open_media_modal();
                                    }
                                    "media_attach" => {
                                        app.input = "/media attach ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "unified_attach" => {
                                        app.input = "/attach ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "clear" => {
                                        app.clear_conversation_history();
                                    }
                                    "retry_last" => {
                                        app.input = "/retry".to_string();
                                        app.cursor_position = app.input_char_len();
                                    }
                                    "edit_last" => {
                                        if app.prepare_edit_last_user_prompt().is_none() {
                                            app.set_clipboard_notice("Belum ada prompt user sebelumnya untuk diedit.");
                                        }
                                    }
                                    "exit" => {
                                        app.should_quit = true;
                                    }
                                    "diff" => {
                                        app.input = "/diff".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "context_add" => {
                                        app.input = "/context add ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "study_guide" => {
                                        app.input = "/study-guide ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "prd" => {
                                        app.input = "/prd ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "tasklist" => {
                                        app.input = "/tasklist ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "guide" => {
                                        let guide_text = get_provider_guide(None);
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: guide_text,
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                        app.scroll_to_bottom();
                                    }
                                    "custom_provider" => {
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: get_provider_guide(Some("url")),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                            reasoning: None,
                                            tokens: None,
                                        });
                                        app.scroll_to_bottom();
                                        app.input = "/custom ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "export_keys_hint" => {
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: "Sinkronisasi API & QR Code tanpa login antar CLI, Web Lontar, & Android:\n• Buka kartu QR 260px berisi semua provider & salin token: `/qr <pin_min_4>`\n• Ekspor ke file: `/export-keys <pin_min_4> [keys.lontar]`\n• Impor paket dari perangkat lain: `/import-keys <teks_atau_file> <pin> [--replace]`\nAtau dari terminal: `lontar qr`".to_string(),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                            reasoning: None,
                                            tokens: None,
                                        });
                                        app.scroll_to_bottom();
                                        app.input = "/qr ".to_string();
                                        app.cursor_position = app.input.len();
                                    }
                                    "fetch_models" => {
                                        let prov = app.active_provider.clone();
                                        active_task = Some(spawn_fetch_models_task(task_tx.clone(), &mut app, &prov));
                                    }
                                    "run_tests" => {
                                        if app.is_loading {
                                            app.set_clipboard_notice("Sedang memproses tugas lain; tunggu selesai atau tekan Esc 2x.");
                                        } else {
                                            app.is_loading = true;
                                            app.loading_started_at = Some(Instant::now());
                                            app.interrupt_armed = false;
                                            app.armed_time = None;
                                            active_task = Some(spawn_test_task(task_tx.clone(), app.session.id.clone()));
                                        }
                                    }
                                    "paste_image" => {
                                        match read_clipboard_image_to_temp() {
                                            Ok(img_path) => match app.attach_media_path(&img_path) {
                                                Ok(att) => app.set_clipboard_notice(format!("✔ Screenshot clipboard: {}", att.path)),
                                                Err(e) => app.set_clipboard_notice(format!("Gagal lampirkan screenshot: {}", e)),
                                            },
                                            Err(e) => app.set_clipboard_notice(format!("{}", e)),
                                        }
                                    }
                                    "pin_session" => {
                                        app.session.pinned = !app.session.pinned;
                                        let _ = SessionStore::save(&app.session);
                                        let label = if app.session.pinned { "Sesi dipin ke atas" } else { "Pin sesi dilepas" };
                                        app.set_clipboard_notice(format!("✔ {}", label));
                                    }
                                    "export_session" => {
                                        match SessionStore::export_markdown(&app.session, None) {
                                            Ok(path) => app.set_clipboard_notice(format!("✔ Sesi diekspor ke {}", path.display())),
                                            Err(e) => app.set_clipboard_notice(format!("Gagal ekspor sesi: {}", e)),
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        (_, KeyCode::Backspace) => {
                            app.command_search.pop();
                            app.selected_command_index = 0;
                            app.palette_scroll_offset = 0;
                        }
                        (_, KeyCode::Char(c)) => {
                            app.input_select_all_armed = false;
                            if let Some(ch) = resolve_char_with_shift(KeyCode::Char(c), key.modifiers) {
                                app.command_search.push(ch);
                                app.selected_command_index = 0;
                                app.palette_scroll_offset = 0;
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 2: Select Model Modal (Image 4 Dedicated UI)
                if app.show_models_modal {
                    if let Some(mut confirm) = app.pending_model_delete.clone() {
                        match (key.modifiers, key.code) {
                            (_, KeyCode::Esc) | (_, KeyCode::Char('n')) | (_, KeyCode::Char('N')) => {
                                app.pending_model_delete = None;
                            }
                            (_, KeyCode::Tab) => {
                                confirm.delete_connection = !confirm.delete_connection;
                                app.pending_model_delete = Some(confirm);
                            }
                            (_, KeyCode::Enter) | (_, KeyCode::Char('y')) | (_, KeyCode::Char('Y')) => {
                                app.pending_model_delete = None;
                                let res = if confirm.delete_connection {
                                    app.disconnect_provider_connection_with_save(&confirm.provider_id, true)
                                } else {
                                    app.remove_ai_model_with_save(&confirm.provider_id, &confirm.model_id, true)
                                };
                                let (sender, text) = match res {
                                    Ok(msg) => ("System".to_string(), msg),
                                    Err(e) => ("Error".to_string(), format!("Gagal menghapus: {:#}", e)),
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            }
                            _ => {}
                        }
                        continue;
                    }

                    let filtered = app.get_filtered_models();
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_models_modal = false;
                            app.pending_model_delete = None;
                            app.model_search.clear();
                        }
                        (_, KeyCode::Up) => {
                            app.selected_model_index = app.selected_model_index.saturating_sub(1);
                            if app.selected_model_index < app.model_scroll_offset {
                                app.model_scroll_offset = app.selected_model_index;
                            }
                        }
                        (_, KeyCode::Down) => {
                            if !filtered.is_empty() {
                                let max_idx = filtered.len().saturating_sub(1);
                                app.selected_model_index = (app.selected_model_index + 1).min(max_idx);
                                if app.selected_model_index >= app.model_scroll_offset + 8 {
                                    app.model_scroll_offset = app.selected_model_index + 1 - 8;
                                }
                            }
                        }
                        (_, KeyCode::Enter) => {
                            if !filtered.is_empty() && app.selected_model_index < filtered.len() {
                                let choice = filtered[app.selected_model_index].clone();
                                let has_key = app.agent.config.has_configured_provider(&choice.provider_id);

                                if has_key {
                                    app.persist_active_provider(&choice.provider_id, Some(&choice.model_id));
                                    app.show_models_modal = false;
                                    app.model_search.clear();
                                } else {
                                    // Open In-TUI Connect Modal! (Exact OpenCode DialogIntegration Parity)
                                    app.show_models_modal = false;
                                    app.model_search.clear();
                                    app.show_connect_modal = true;
                                    app.connect_provider_id = choice.provider_id;
                                    app.connect_model_id = choice.model_id;
                                    app.connect_api_key_input.clear();
                                    app.connect_cursor_position = 0;
                                }
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('r')) => {
                            let target_prov = if !filtered.is_empty() && app.selected_model_index < filtered.len() {
                                filtered[app.selected_model_index].provider_id.clone()
                            } else {
                                app.active_provider.clone()
                            };
                            app.show_models_modal = false;
                            app.model_search.clear();
                            active_task = Some(spawn_fetch_models_task(task_tx.clone(), &mut app, &target_prov));
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('a')) => {
                            if !filtered.is_empty() && app.selected_model_index < filtered.len() {
                                let choice = &filtered[app.selected_model_index];
                                app.show_models_modal = false;
                                app.input = format!("/config set {}_api_key ", choice.provider_id);
                                app.cursor_position = app.input.len();
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
                            if !filtered.is_empty() && app.selected_model_index < filtered.len() {
                                let choice = &filtered[app.selected_model_index];
                                let has_conn = app.agent.config.has_configured_provider(&choice.provider_id);
                                app.pending_model_delete = Some(ModelDeleteConfirm {
                                    provider_id: choice.provider_id.clone(),
                                    model_id: choice.model_id.clone(),
                                    delete_connection: has_conn,
                                });
                            }
                        }
                        (_, KeyCode::Delete) | (KeyModifiers::ALT, KeyCode::Backspace) => {
                            if !filtered.is_empty() && app.selected_model_index < filtered.len() {
                                let choice = &filtered[app.selected_model_index];
                                app.pending_model_delete = Some(ModelDeleteConfirm {
                                    provider_id: choice.provider_id.clone(),
                                    model_id: choice.model_id.clone(),
                                    delete_connection: false,
                                });
                            }
                        }
                        (_, KeyCode::Backspace) => {
                            app.model_search.pop();
                            app.selected_model_index = 0;
                            app.model_scroll_offset = 0;
                        }
                        (_, KeyCode::Char(c)) => {
                            app.input_select_all_armed = false;
                            if let Some(ch) = resolve_char_with_shift(KeyCode::Char(c), key.modifiers) {
                                app.model_search.push(ch);
                                app.selected_model_index = 0;
                                app.model_scroll_offset = 0;
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 3: Sessions Modal (Switch + Batch Checkbox + Single/Batch Delete Confirm)
                if app.show_sessions_modal {
                    if app.pending_session_delete.is_some() {
                        match (key.modifiers, key.code) {
                            (_, KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter) => {
                                let _ = app.confirm_delete_sessions();
                            }
                            (_, KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc) => {
                                app.cancel_delete_sessions();
                            }
                            _ => {}
                        }
                        continue;
                    }

                    let filtered = app.get_filtered_sessions();
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_sessions_modal = false;
                            app.session_search.clear();
                            app.batch_selected_session_ids.clear();
                            app.pending_session_delete = None;
                        }
                        (_, KeyCode::Up) => {
                            app.selected_session_index = app.selected_session_index.saturating_sub(1);
                            if app.selected_session_index < app.session_scroll_offset {
                                app.session_scroll_offset = app.selected_session_index;
                            }
                        }
                        (_, KeyCode::Down) => {
                            if !filtered.is_empty() {
                                let max_idx = filtered.len().saturating_sub(1);
                                app.selected_session_index = (app.selected_session_index + 1).min(max_idx);
                                if app.selected_session_index >= app.session_scroll_offset + 8 {
                                    app.session_scroll_offset = app.selected_session_index + 1 - 8;
                                }
                            }
                        }
                        (_, KeyCode::Char(' ')) => {
                            if let Some(sess_header) = filtered.get(app.selected_session_index) {
                                let sess_id = sess_header.id.clone();
                                app.toggle_batch_select_session(&sess_id);
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('a')) => {
                            app.toggle_batch_select_all_visible();
                        }
                        (_, KeyCode::Enter) => {
                            if !filtered.is_empty() && app.selected_session_index < filtered.len() {
                                let sess_header = filtered[app.selected_session_index];
                                let sess_id = sess_header.id.clone();
                                let _ = app.load_selected_session(&sess_id);
                            }
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('n')) => {
                            let _ = app.start_new_session();
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('d')) | (_, KeyCode::Delete) => {
                            app.request_delete_sessions_confirmation();
                        }
                        (_, KeyCode::Backspace) => {
                            app.session_search.pop();
                            app.selected_session_index = 0;
                            app.session_scroll_offset = 0;
                        }
                        (_, KeyCode::Char(c)) => {
                            app.input_select_all_armed = false;
                            if let Some(ch) = resolve_char_with_shift(KeyCode::Char(c), key.modifiers) {
                                app.session_search.push(ch);
                                app.selected_session_index = 0;
                                app.session_scroll_offset = 0;
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 4: Sources & Tasks Modal (Ctrl+T)
                if app.show_sources_modal {
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) | (KeyModifiers::CONTROL, KeyCode::Char('t')) => {
                            app.show_sources_modal = false;
                        }
                        (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
                            app.should_quit = true;
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 5: Connect Provider Modal (OpenCode DialogIntegration parity)
                if app.show_connect_modal {
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_connect_modal = false;
                            app.connect_api_key_input.clear();
                        }
                        (_, KeyCode::Enter) => {
                            let key_val = app.connect_api_key_input.trim().to_string();
                            if !key_val.is_empty() {
                                let canonical_prov = Config::canonical_provider_name(&app.connect_provider_id);
                                let target_model = if !app.connect_model_id.trim().is_empty() {
                                    app.connect_model_id.clone()
                                } else {
                                    app.agent.config.get_model(&canonical_prov)
                                };

                                if canonical_prov == "z.ai" {
                                    let base_url = app
                                        .agent
                                        .config
                                        .get_base_url("z.ai")
                                        .unwrap_or_else(|| "https://api.z.ai/api/paas/v4".to_string());
                                    let _ = app.agent.config.set_custom_provider(
                                        "z.ai",
                                        &base_url,
                                        Some(&key_val),
                                        &target_model,
                                    );
                                } else if !Config::is_builtin_provider(&canonical_prov) {
                                    let base_url = app
                                        .agent
                                        .config
                                        .get_base_url(&canonical_prov)
                                        .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
                                    let _ = app.agent.config.set_custom_provider(
                                        &canonical_prov,
                                        &base_url,
                                        Some(&key_val),
                                        &target_model,
                                    );
                                } else {
                                    let key_name = if canonical_prov == "github" {
                                        "github_token".to_string()
                                    } else {
                                        format!("{}_api_key", canonical_prov)
                                    };
                                    let _ = app.agent.config.set_value(&key_name, &key_val);
                                    app.agent.config.custom_providers.remove(&canonical_prov);
                                }

                                app.persist_active_provider(&canonical_prov, Some(&target_model));
                                app.show_connect_modal = false;
                                app.connect_api_key_input.clear();
                                app.connect_cursor_position = 0;
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: format!(
                                        "✔ Berhasil menghubungkan provider '{}' dengan model '{}' (tersimpan permanen ke config.toml)!\n💡 1 API key ini otomatis berlaku untuk semua model dari provider '{}'.",
                                        canonical_prov, app.active_model, canonical_prov
                                    ),
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                });
                            }
                        }
                        (_, KeyCode::Backspace) => {
                            if app.connect_cursor_position > 0 {
                                let end_b = super::state::char_to_byte_idx(
                                    &app.connect_api_key_input,
                                    app.connect_cursor_position,
                                );
                                let start_b = super::state::char_to_byte_idx(
                                    &app.connect_api_key_input,
                                    app.connect_cursor_position - 1,
                                );
                                app.connect_api_key_input.replace_range(start_b..end_b, "");
                                app.connect_cursor_position -= 1;
                            }
                        }
                        (_, KeyCode::Char(c)) => {
                            app.input_select_all_armed = false;
                            if let Some(ch) = resolve_char_with_shift(KeyCode::Char(c), key.modifiers) {
                                let byte_idx = super::state::char_to_byte_idx(
                                    &app.connect_api_key_input,
                                    app.connect_cursor_position,
                                );
                                let mut buf = [0u8; 4];
                                app.connect_api_key_input.insert_str(byte_idx, ch.encode_utf8(&mut buf));
                                app.connect_cursor_position += 1;
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 6: Local Permissions Modal (Ctrl+O / /permissions)
                if app.show_permissions_modal {
                    let all_perms = PermissionMode::all();
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_permissions_modal = false;
                        }
                        (_, KeyCode::Up) | (_, KeyCode::Char('k')) => {
                            app.selected_permission_index = app.selected_permission_index.saturating_sub(1);
                        }
                        (_, KeyCode::Down) | (_, KeyCode::Char('j')) => {
                            app.selected_permission_index = (app.selected_permission_index + 1).min(all_perms.len() - 1);
                        }
                        (_, KeyCode::Enter) => {
                            let chosen = all_perms[app.selected_permission_index.min(all_perms.len() - 1)];
                            let _ = app.agent.config.set_value("permission_mode", chosen.as_str());
                            app.agent.auto_confirm = chosen == PermissionMode::Turbo;
                            app.show_permissions_modal = false;
                            app.messages.push(ChatMessageItem {
                                sender: "System".to_string(),
                                text: format!("✔ Local Permission diubah ke **{}**: {}", chosen.display_name(), chosen.description()),
                                reasoning: None,
                                tokens: None,
                                mode_name: app.mode.name().to_string(),
                                mode_color: app.mode.color(),
                                model_info: format!("{} {}", app.active_model, app.active_provider),
                            });
                            app.scroll_to_bottom();
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 7: Endpoints & Token Usage Modal (Ctrl+U / /usage)
                if app.show_usage_modal {
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) | (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                            app.show_usage_modal = false;
                        }
                        (_, KeyCode::Up) => {
                            app.usage_scroll_offset = app.usage_scroll_offset.saturating_sub(1);
                        }
                        (_, KeyCode::Down) => {
                            app.usage_scroll_offset = app.usage_scroll_offset.saturating_add(1);
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 8: Skills Manager Modal (/skills -> Auto/Manual toggle, run `/<skill>`, install, remove)
                if app.show_skills_modal {
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_skills_modal = false;
                        }
                        (_, KeyCode::Up) | (_, KeyCode::Char('k')) => {
                            app.selected_skill_index = app.selected_skill_index.saturating_sub(1);
                            if app.selected_skill_index < app.skills_scroll_offset {
                                app.skills_scroll_offset = app.selected_skill_index;
                            }
                        }
                        (_, KeyCode::Down) | (_, KeyCode::Char('j')) => {
                            if !app.skills_list.is_empty() {
                                let max_idx = app.skills_list.len().saturating_sub(1);
                                app.selected_skill_index = (app.selected_skill_index + 1).min(max_idx);
                                if app.selected_skill_index >= app.skills_scroll_offset + 8 {
                                    app.skills_scroll_offset = app.selected_skill_index + 1 - 8;
                                }
                            }
                        }
                        (_, KeyCode::Char(' ')) | (_, KeyCode::Enter) | (_, KeyCode::Char('m')) => {
                            if let Some((name, new_mode)) = app.toggle_selected_skill_mode() {
                                app.set_clipboard_notice(format!(
                                    "✔ Mode skill '{}' diubah ke {}",
                                    name,
                                    new_mode.display_name()
                                ));
                            }
                        }
                        (_, KeyCode::Char('r')) => {
                            if let Some(sk) = app.skills_list.get(app.selected_skill_index).cloned() {
                                app.show_skills_modal = false;
                                app.input = format!("/{} ", sk.name);
                                app.cursor_position = app.input.len();
                            }
                        }
                        (_, KeyCode::Char('i')) => {
                            app.show_skills_modal = false;
                            app.input = "/skill install ".to_string();
                            app.cursor_position = app.input.len();
                        }
                        (_, KeyCode::Delete) | (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
                            match app.remove_selected_skill() {
                                Ok(removed_name) => {
                                    app.set_clipboard_notice(format!("✔ Skill '{}' dihapus", removed_name));
                                }
                                Err(e) => {
                                    app.set_clipboard_notice(format!("✖ {}", e));
                                }
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 9: Media Inspector & Preview Modal (Ctrl+G / Ctrl+X v / /media preview)
                if app.show_media_modal {
                    let items_len = app.media_inspector_items().len();
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) | (KeyModifiers::CONTROL, KeyCode::Char('g')) => {
                            app.show_media_modal = false;
                        }
                        (_, KeyCode::Up) | (_, KeyCode::Char('k')) => {
                            app.selected_media_index = app.selected_media_index.saturating_sub(1);
                            app.refresh_media_preview();
                        }
                        (_, KeyCode::Down) | (_, KeyCode::Char('j')) => {
                            if items_len > 0 {
                                app.selected_media_index = (app.selected_media_index + 1).min(items_len - 1);
                                app.refresh_media_preview();
                            }
                        }
                        (_, KeyCode::Enter) | (_, KeyCode::Char(' ')) => {
                            app.toggle_selected_media_attachment();
                        }
                        (_, KeyCode::Char('o')) => {
                            if app.open_selected_media_in_os().is_ok() {
                                app.set_clipboard_notice("▶ Membuka media di aplikasi OS");
                            } else {
                                app.set_clipboard_notice("✖ Gagal membuka media di OS");
                            }
                        }
                        (_, KeyCode::Char('f')) => {
                            if let Some(ref p) = app.media_preview_path.clone() {
                                let path_obj = Path::new(p);
                                if MediaEngine::detect_kind(path_obj) == Some(MediaKind::Video) {
                                    app.show_media_modal = false;
                                    active_task = Some(spawn_media_tool_task(
                                        task_tx.clone(),
                                        &mut app,
                                        false,
                                        serde_json::json!({
                                            "action": "extract_frames",
                                            "path": p,
                                            "count": 4
                                        }),
                                        format!("🎬 Mengekstrak 4 keyframe dari `{}`...", p),
                                    ));
                                } else {
                                    app.set_clipboard_notice("Ekstrak frame hanya berlaku untuk file video");
                                }
                            }
                        }
                        (_, KeyCode::Char('d')) | (_, KeyCode::Delete) => {
                            app.remove_selected_media();
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 10: Language & Settings Modal (/language | /settings)
                if app.show_language_modal {
                    let langs = UiLang::all();
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_language_modal = false;
                        }
                        (_, KeyCode::Up) | (_, KeyCode::Char('k')) => {
                            app.selected_language_index = app.selected_language_index.saturating_sub(1);
                        }
                        (_, KeyCode::Down) | (_, KeyCode::Char('j')) => {
                            if !langs.is_empty() {
                                app.selected_language_index =
                                    (app.selected_language_index + 1).min(langs.len() - 1);
                            }
                        }
                        (_, KeyCode::Char(c @ '1'..='9')) => {
                            let idx = (c as usize) - ('1' as usize);
                            if idx < langs.len() {
                                app.selected_language_index = idx;
                            }
                        }
                        (_, KeyCode::Enter) => {
                            let chosen = UiLang::from_index(app.selected_language_index);
                            app.show_language_modal = false;
                            app.apply_language_selection(chosen, true);
                        }
                        _ => {}
                    }
                    continue;
                }

                // Modal 11: Settings Modal (/settings)
                if app.show_settings_modal {
                    match (key.modifiers, key.code) {
                        (_, KeyCode::Esc) => {
                            app.show_settings_modal = false;
                        }
                        (_, KeyCode::Up) | (_, KeyCode::Char('k')) => {
                            app.selected_settings_index =
                                app.selected_settings_index.saturating_sub(1);
                        }
                        (_, KeyCode::Down) | (_, KeyCode::Char('j')) => {
                            app.selected_settings_index = (app.selected_settings_index + 1)
                                .min(TuiApp::SETTINGS_ROW_COUNT - 1);
                        }
                        (_, KeyCode::Left) | (_, KeyCode::Char('h')) => {
                            app.cycle_settings_row(-1);
                        }
                        (_, KeyCode::Right)
                        | (_, KeyCode::Char('l'))
                        | (_, KeyCode::Enter)
                        | (_, KeyCode::Char(' ')) => {
                            app.cycle_settings_row(1);
                        }
                        _ => {}
                    }
                    continue;
                }

                // Normal Mode Key Handling
                match (key.modifiers, key.code) {
                    // Only Ctrl+C quits! Esc does NOT quit!
                    (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
                        app.should_quit = true;
                    }
                    (_, KeyCode::Esc) => {
                        if !app.input.is_empty() {
                            app.input.clear();
                            app.cursor_position = 0;
                            app.slash_selected_index = 0;
                            app.at_selected_index = 0;
                        }
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('p')) => {
                        app.show_commands_modal = true;
                        app.command_search.clear();
                        app.selected_command_index = 0;
                        app.palette_scroll_offset = 0;
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('o')) => {
                        app.open_permissions_modal();
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                        app.open_usage_modal();
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('x')) => {
                        app.pending_ctrl_x = true;
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('n')) => {
                        let _ = app.start_new_session();
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('t')) => {
                        app.show_sources_modal = !app.show_sources_modal;
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('g')) => {
                        app.open_media_modal();
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('l')) => {
                        app.clear_conversation_history();
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('a')) => {
                        app.cursor_position = 0;
                        if !app.input.is_empty() {
                            app.input_select_all_armed = true;
                            if app.input.chars().count() >= 40 {
                                app.set_clipboard_notice(
                                    "Seluruh input dipilih · tekan Backspace/Delete untuk hapus semua",
                                );
                            }
                        }
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('e')) => {
                        app.input_select_all_armed = false;
                        app.cursor_position = app.input_char_len();
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('w')) => {
                        if app.input_select_all_armed {
                            app.clear_input();
                        } else {
                            app.delete_word_before_cursor();
                        }
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('y')) => {
                        let sel = app.extract_selected_chat_text();
                        if !sel.is_empty() {
                            if copy_to_clipboard(&sel).is_ok() {
                                let n = sel.chars().count();
                                app.set_clipboard_notice(format!("✔ Teks terpilih disalin ({} karakter)", n));
                            }
                        } else {
                            app.copy_last_assistant_reply();
                        }
                    }
                    (KeyModifiers::CONTROL, KeyCode::Char('v')) => {
                        match read_clipboard_image_to_temp() {
                            Ok(img_path) => match app.attach_media_path(&img_path) {
                                Ok(att) => app.set_clipboard_notice(format!("✔ Screenshot clipboard dilampirkan ({})", att.path)),
                                Err(e) => app.set_clipboard_notice(format!("Gagal lampirkan screenshot: {}", e)),
                            },
                            Err(e) => app.set_clipboard_notice(format!("{}", e)),
                        }
                    }
                    // Tab autocompletes @file, /command, or switches MODE
                    (_, KeyCode::Tab) => {
                        let (_, at_matches) = app.get_matching_at_files();
                        let slash_matches = app.get_matching_slash_commands();
                        if !at_matches.is_empty() {
                            let sel = app.at_selected_index.min(at_matches.len().saturating_sub(1));
                            let chosen = at_matches[sel].clone();
                            app.complete_at_file(&chosen);
                        } else if !slash_matches.is_empty() {
                            let sel = app.slash_selected_index.min(slash_matches.len().saturating_sub(1));
                            let chosen = slash_matches[sel];
                            app.input = format!("{} ", chosen.name);
                            app.cursor_position = app.input.len();
                            app.slash_selected_index = 0;
                        } else {
                            app.mode = app.mode.next();
                        }
                    }
                    // Multi-line input support:
                    // 1. Shift+Enter
                    // 2. Alt/Option+Enter
                    // 3. Ctrl+Enter
                    // 4. Ctrl+J (universal ASCII 10 Linefeed)
                    // 5. Explicit '\n' character
                    (KeyModifiers::SHIFT, KeyCode::Enter)
                    | (KeyModifiers::ALT, KeyCode::Enter)
                    | (KeyModifiers::CONTROL, KeyCode::Enter)
                    | (KeyModifiers::CONTROL, KeyCode::Char('j'))
                    | (_, KeyCode::Char('\n')) => {
                        app.insert_text_at_cursor("\n");
                    }
                    (_, KeyCode::Up) => {
                        let (_, at_matches) = app.get_matching_at_files();
                        let slash_matches = app.get_matching_slash_commands();
                        if !at_matches.is_empty() {
                            app.at_selected_index = if app.at_selected_index > 0 {
                                app.at_selected_index - 1
                            } else {
                                at_matches.len() - 1
                            };
                        } else if !slash_matches.is_empty() {
                            if app.slash_selected_index > 0 {
                                app.slash_selected_index -= 1;
                            } else {
                                app.slash_selected_index = slash_matches.len() - 1;
                            }
                        } else if !app.history_prev() && app.input.is_empty() {
                            app.scroll_up(2);
                        }
                    }
                    (_, KeyCode::Down) => {
                        let (_, at_matches) = app.get_matching_at_files();
                        let slash_matches = app.get_matching_slash_commands();
                        if !at_matches.is_empty() {
                            app.at_selected_index = (app.at_selected_index + 1) % at_matches.len();
                        } else if !slash_matches.is_empty() {
                            app.slash_selected_index = (app.slash_selected_index + 1) % slash_matches.len();
                        } else if !app.history_next() && app.input.is_empty() {
                            app.scroll_down(2);
                        }
                    }
                    (_, KeyCode::PageUp) => {
                        app.scroll_up(8);
                    }
                    (_, KeyCode::PageDown) => {
                        app.scroll_down(8);
                    }
                    (KeyModifiers::ALT, KeyCode::Left) => {
                        app.input_select_all_armed = false;
                        app.move_cursor_word_left();
                    }
                    (KeyModifiers::ALT, KeyCode::Right) => {
                        app.input_select_all_armed = false;
                        app.move_cursor_word_right();
                    }
                    (_, KeyCode::Left) => {
                        app.input_select_all_armed = false;
                        if app.cursor_position > 0 {
                            app.cursor_position -= 1;
                        }
                    }
                    (_, KeyCode::Right) => {
                        app.input_select_all_armed = false;
                        if app.cursor_position < app.input_char_len() {
                            app.cursor_position += 1;
                        }
                    }
                    (_, KeyCode::Home) => {
                        app.input_select_all_armed = false;
                        app.cursor_position = 0;
                    }
                    (_, KeyCode::End) => {
                        app.input_select_all_armed = false;
                        app.cursor_position = app.input_char_len();
                    }
                    (KeyModifiers::ALT, KeyCode::Backspace)
                    | (KeyModifiers::CONTROL, KeyCode::Backspace) => {
                        app.clear_input();
                    }
                    (_, KeyCode::Backspace) => {
                        if app.input_select_all_armed {
                            app.clear_input();
                        } else {
                            app.delete_char_before_cursor();
                        }
                    }
                    (_, KeyCode::Delete) => {
                        if app.input_select_all_armed {
                            app.clear_input();
                        } else {
                            app.delete_char_at_cursor();
                        }
                    }
                    // Enter submits prompt (with @file completion, slash completion, & '\' line continuation)
                    (_, KeyCode::Enter) => {
                        if app.input.ends_with('\\') {
                            app.input.pop();
                            let max_c = app.input_char_len();
                            if app.cursor_position > max_c {
                                app.cursor_position = max_c;
                            }
                            app.insert_text_at_cursor("\n");
                            continue;
                        }

                        let (_, at_matches) = app.get_matching_at_files();
                        if !at_matches.is_empty() {
                            let sel = app.at_selected_index.min(at_matches.len().saturating_sub(1));
                            let chosen = at_matches[sel].clone();
                            app.complete_at_file(&chosen);
                            continue;
                        }

                        let matches = app.get_matching_slash_commands();
                        let trimmed_input = app.input.trim().to_string();

                        // If user pressed Enter on a partially typed slash command, autocomplete it first
                        if !matches.is_empty() && trimmed_input.starts_with('/') {
                            let sel = app.slash_selected_index.min(matches.len().saturating_sub(1));
                            let chosen = matches[sel];
                            if trimmed_input != chosen.name && !trimmed_input.starts_with(&format!("{} ", chosen.name)) {
                                app.input = format!("{} ", chosen.name);
                                app.cursor_position = app.input.len();
                                app.slash_selected_index = 0;
                                continue;
                            }
                        }

                        let trimmed = trimmed_input;
                        if !trimmed.is_empty() {
                            app.input.clear();
                            app.cursor_position = 0;
                            app.slash_selected_index = 0;
                            app.at_selected_index = 0;
                            app.scroll_to_bottom();
                            app.api_error = None;

                            if trimmed == "/exit" || trimmed == "/quit" {
                                app.should_quit = true;
                            } else if trimmed == "/clear" {
                                app.clear_conversation_history();
                            } else if trimmed == "/retry" || trimmed == "/regenerate" {
                                if let Some((retry_prompt, retry_media)) = app.prepare_retry_or_regenerate() {
                                    app.last_submitted_prompt = Some((retry_prompt.clone(), retry_media.clone()));
                                    let current_mode_name = app.mode.name().to_string();
                                    let current_mode_color = app.mode.color();
                                    let current_model_info = format!("{} {}", app.active_model, app.active_provider);
                                    app.messages.push(ChatMessageItem {
                                        sender: "User".to_string(),
                                        text: retry_prompt.clone(),
                                        mode_name: current_mode_name,
                                        mode_color: current_mode_color,
                                        model_info: current_model_info,
                                        reasoning: None,
                                        tokens: None,
                                    });
                                    app.scroll_to_bottom();
                                    app.is_loading = true;
                                    app.loading_started_at = Some(Instant::now());
                                    app.interrupt_armed = false;
                                    app.armed_time = None;
                                    active_task = Some(spawn_agent_task_with_media(
                                        task_tx.clone(),
                                        app.agent.clone(),
                                        app.session.clone(),
                                        retry_prompt,
                                        retry_media,
                                        app.mode.name().to_string(),
                                        None,
                                    ));
                                } else {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "Belum ada percakapan terakhir untuk diulang.".to_string(),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                }
                            } else if trimmed == "/edit" {
                                if app.prepare_edit_last_user_prompt().is_some() {
                                    app.set_clipboard_notice("Prompt terakhir dimuat ke input untuk diedit.");
                                } else {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "Belum ada prompt user terakhir untuk diedit.".to_string(),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                }
                            } else if trimmed == "/compact" {
                                active_task = Some(spawn_compact_task(task_tx.clone(), &mut app));
                            } else if trimmed == "/undo" {
                                let txt = match app.agent.undo_last_checkpoint() {
                                    Ok(msg) => msg,
                                    Err(e) => format!("✖ {}", e),
                                };
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: txt,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                            } else if trimmed == "/mcp" || trimmed.starts_with("/mcp ") {
                                active_task = Some(spawn_mcp_sync_task(task_tx.clone(), &mut app));
                            } else if trimmed == "/settings" {
                                app.open_settings_modal();
                            } else if trimmed == "/language"
                                || trimmed.starts_with("/language ")
                                || trimmed == "/bahasa"
                                || trimmed.starts_with("/bahasa ")
                                || trimmed == "/lang"
                                || trimmed.starts_with("/lang ")
                            {
                                let arg = trimmed
                                    .strip_prefix("/language")
                                    .or_else(|| trimmed.strip_prefix("/bahasa"))
                                    .or_else(|| trimmed.strip_prefix("/lang"))
                                    .unwrap_or("")
                                    .trim();
                                if arg.is_empty() {
                                    app.open_language_modal();
                                } else if let Some(chosen) = UiLang::from_code(arg) {
                                    app.apply_language_selection(chosen, true);
                                } else {
                                    let codes: Vec<&str> = UiLang::all().iter().map(|l| l.code()).collect();
                                    app.messages.push(ChatMessageItem {
                                        sender: "Error".to_string(),
                                        text: format!(
                                            "Kode bahasa '{}' tidak dikenal. Pilihan: {}",
                                            arg,
                                            codes.join(", ")
                                        ),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                }
                            } else if trimmed == "/permissions" || trimmed.starts_with("/permissions ") {
                                let arg = trimmed.trim_start_matches("/permissions").trim();
                                if arg.is_empty() {
                                    app.open_permissions_modal();
                                } else if let Some(perm) = PermissionMode::from_str_loose(arg) {
                                    let _ = app.agent.config.set_value("permission_mode", perm.as_str());
                                    app.agent.auto_confirm = perm == PermissionMode::Turbo;
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: format!("✔ Local Permission diubah ke **{}**: {}", perm.display_name(), perm.description()),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                } else {
                                    app.messages.push(ChatMessageItem {
                                        sender: "Error".to_string(),
                                        text: format!("Mode permission '{}' tidak dikenal. Pilih: request_review, default, auto, atau turbo.", arg),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                }
                            } else if trimmed == "/usage" || trimmed == "/endpoints" {
                                app.open_usage_modal();
                            } else if trimmed == "/queue" || trimmed.starts_with("/queue ") {
                                app.handle_queue_command(&trimmed);
                            } else if trimmed == "/skills" || trimmed == "/skill ui" {
                                app.open_skills_modal();
                            } else if trimmed == "/skill" || trimmed.starts_with("/skill ") {
                                let rest = trimmed.trim_start_matches("/skill").trim();
                                if rest.is_empty() || rest == "list" {
                                    let all = skills::load_all_skills();
                                    let list: Vec<String> = all
                                        .iter()
                                        .map(|s| {
                                            let m = app.agent.config.get_skill_mode(&s.name).display_name();
                                            format!("- **{}** [{} | {}]: {} (`/{} <tugas>`)", s.name, m, s.source, s.description, s.name)
                                        })
                                        .collect();
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: format!(
                                            "### Daftar Skill Agent ({})\n\n{}\n\n**Cara Pakai:**\n- Panggil manual lewat command skill langsung: `/<nama_skill> <tugas>` atau `/skill <nama> <tugas>`\n- Install skill third-party (GitHub / lokal): `/skill install <git_url_atau_path> [--manual|--auto] [--local]`\n- Ubah Auto/Manual: `/skill mode <nama> auto|manual` atau buka `/skills`",
                                            all.len(),
                                            list.join("\n")
                                        ),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                } else if rest == "install" || rest.starts_with("install ") {
                                    let args_str = rest.trim_start_matches("install").trim();
                                    let tokens: Vec<&str> = args_str.split_whitespace().collect();
                                    let mut source: Option<&str> = None;
                                    let mut install_mode = SkillActivation::Auto;
                                    let mut workspace_local = false;
                                    for tok in tokens {
                                        match tok {
                                            "--manual" => install_mode = SkillActivation::Manual,
                                            "--auto" => install_mode = SkillActivation::Auto,
                                            "--local" => workspace_local = true,
                                            _ if source.is_none() => source = Some(tok),
                                            _ => {}
                                        }
                                    }
                                    if let Some(src) = source {
                                        active_task = Some(spawn_install_skill_task(
                                            task_tx.clone(),
                                            &mut app,
                                            src,
                                            workspace_local,
                                            install_mode,
                                        ));
                                    } else {
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: "Format install skill third-party:\n- `/skill install https://github.com/nextlevelbuilder/ui-ux-pro-max-skill.git`\n- Tambah `--manual` agar hanya aktif saat dipanggil lewat `/ui-ux-pro-max`, atau `--auto` agar aktif otomatis saat relevan.\n- Tambah `--local` untuk install khusus workspace ini (`.lontar/skills/`).".to_string(),
                                            reasoning: None,
                                            tokens: None,
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                        });
                                    }
                                } else if rest.starts_with("mode ") || rest.starts_with("auto ") || rest.starts_with("manual ") {
                                    let (skill_name_arg, mode_opt) = if let Some(s) = rest.strip_prefix("auto ") {
                                        (s.trim(), Some(SkillActivation::Auto))
                                    } else if let Some(s) = rest.strip_prefix("manual ") {
                                        (s.trim(), Some(SkillActivation::Manual))
                                    } else {
                                        let mrest = rest.trim_start_matches("mode").trim();
                                        let mut sp = mrest.split_whitespace();
                                        let nm = sp.next().unwrap_or("");
                                        let md = sp.next().and_then(SkillActivation::from_str_loose);
                                        (nm, md)
                                    };
                                    if let Some(chosen_mode) = mode_opt {
                                        if let Some(sk) = skills::find_skill(skill_name_arg) {
                                            let _ = app.agent.config.set_skill_mode_and_save(&sk.name, chosen_mode);
                                            app.skills_list = skills::load_all_skills();
                                            app.messages.push(ChatMessageItem {
                                                sender: "System".to_string(),
                                                text: format!(
                                                    "✔ Mode aktivasi skill **{}** diatur ke **{}** (disimpan ke config.toml).",
                                                    sk.name,
                                                    chosen_mode.display_name()
                                                ),
                                                reasoning: None,
                                                tokens: None,
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                            });
                                        } else {
                                            app.messages.push(ChatMessageItem {
                                                sender: "Error".to_string(),
                                                text: format!("Skill '{}' tidak ditemukan.", skill_name_arg),
                                                reasoning: None,
                                                tokens: None,
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                            });
                                        }
                                    } else {
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: "Format: `/skill mode <nama_skill> auto|manual` (atau `/skill auto <nama>` / `/skill manual <nama>`).".to_string(),
                                            reasoning: None,
                                            tokens: None,
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                        });
                                    }
                                } else if rest.starts_with("remove ") || rest.starts_with("uninstall ") {
                                    let target = rest
                                        .trim_start_matches("uninstall")
                                        .trim_start_matches("remove")
                                        .trim();
                                    match skills::remove_installed_skill(target, &mut app.agent.config) {
                                        Ok(removed) => {
                                            app.skills_list = skills::load_all_skills();
                                            app.messages.push(ChatMessageItem {
                                                sender: "System".to_string(),
                                                text: format!("✔ Skill `{}` dihapus ({} folder).", target, removed.len()),
                                                reasoning: None,
                                                tokens: None,
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                            });
                                        }
                                        Err(e) => {
                                            app.messages.push(ChatMessageItem {
                                                sender: "Error".to_string(),
                                                text: format!("{}", e),
                                                reasoning: None,
                                                tokens: None,
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                            });
                                        }
                                    }
                                } else {
                                    let mut parts = rest.splitn(2, ' ');
                                    let skill_name = parts.next().unwrap_or("");
                                    let task_text = parts.next().unwrap_or("").trim();
                                    if let Some(sk) = skills::find_skill(skill_name) {
                                        if task_text.is_empty() {
                                            let mode_lbl = app.agent.config.get_skill_mode(&sk.name).display_name();
                                            app.messages.push(ChatMessageItem {
                                                sender: "System".to_string(),
                                                text: format!("### Skill: {} [{} | {}]\n\n{}\n\nContoh pakai: `/{} <tugasmu>`", sk.name, mode_lbl, sk.source, sk.instructions, sk.name),
                                                reasoning: None,
                                                tokens: None,
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                            });
                                        } else {
                                            let full_prompt = skills::build_skill_prompt_payload(&sk, task_text);
                                            let queued_mode = app.mode.name().to_string();
                                            active_task = Some(start_queued_task(
                                                &mut app,
                                                &task_tx,
                                                QueuedPrompt {
                                                    prompt: full_prompt,
                                                    mode: queued_mode,
                                                    artifact_path: None,
                                                    display_text: format!("/skill {} {}", sk.name, task_text),
                                                },
                                            ));
                                        }
                                    } else {
                                        app.messages.push(ChatMessageItem {
                                            sender: "Error".to_string(),
                                            text: format!("Skill '{}' tidak ditemukan. Ketik `/skills` atau `/skill` untuk daftar skill.", skill_name),
                                            reasoning: None,
                                            tokens: None,
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                        });
                                    }
                                }
                            } else if trimmed == "/" || trimmed == "/help" {
                                app.show_commands_modal = true;
                                app.command_search.clear();
                                app.selected_command_index = 0;
                                app.palette_scroll_offset = 0;
                            } else if trimmed == "/new" {
                                let _ = app.start_new_session();
                            } else if trimmed == "/model" {
                                app.open_models_modal();
                            } else if trimmed == "/session" {
                                app.open_sessions_modal();
                            } else if trimmed == "/models fetch"
                                || trimmed == "/model fetch"
                                || trimmed.starts_with("/models fetch ")
                                || trimmed.starts_with("/model fetch ")
                            {
                                let arg = trimmed
                                    .trim_start_matches("/models fetch")
                                    .trim_start_matches("/model fetch")
                                    .trim();
                                let prov = if arg.is_empty() {
                                    app.active_provider.clone()
                                } else {
                                    Config::canonical_provider_name(arg)
                                };
                                active_task = Some(spawn_fetch_models_task(task_tx.clone(), &mut app, &prov));
                            } else if trimmed == "/guide" || trimmed.starts_with("/guide ") {
                                let prov_opt = if trimmed.starts_with("/guide ") {
                                    Some(trimmed.trim_start_matches("/guide ").trim())
                                } else {
                                    None
                                };
                                let guide_text = get_provider_guide(prov_opt);
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: guide_text,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                    reasoning: None,
                                    tokens: None,
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/copy"
                                || trimmed == "/salin"
                                || trimmed == "/copy all"
                                || trimmed == "/salin semua"
                            {
                                if trimmed.contains("all") || trimmed.contains("semua") {
                                    app.copy_all_conversation();
                                } else {
                                    app.copy_last_assistant_reply();
                                }
                            } else if trimmed == "/custom" || trimmed.starts_with("/custom ") {
                                let rest = trimmed.trim_start_matches("/custom").trim();
                                let parts: Vec<&str> = rest.split_whitespace().collect();
                                if parts.is_empty() {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: get_provider_guide(Some("url")),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                        reasoning: None,
                                        tokens: None,
                                    });
                                } else if parts.len() == 2 && !parts[1].starts_with("http://") && !parts[1].starts_with("https://") {
                                    // User entered: `/custom <preset> <key>`
                                    let api_key = parts[1];
                                    if let Some(preset) = Config::preset_provider(parts[0]) {
                                        let canonical_name = preset.id;
                                        let base_url = preset.base_url;
                                        let model = preset.default_model;

                                        if Config::is_builtin_provider(canonical_name) {
                                            let key_name = if canonical_name == "github" {
                                                "github_token".to_string()
                                            } else {
                                                format!("{}_api_key", canonical_name)
                                            };
                                            let _ = app.agent.config.set_value(&key_name, api_key);
                                            app.agent.config.custom_providers.remove(canonical_name);
                                        } else {
                                            let _ = app.agent.config.set_custom_provider(canonical_name, base_url, Some(api_key), model);
                                        }
                                        app.persist_active_provider(canonical_name, Some(model));
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: format!(
                                                "✔ Provider '{}' berhasil diaktifkan & disimpan permanen!\n• Model: {}\n• Base URL (otomatis): {}\n💡 Jalankan `/models fetch {}` untuk mengambil daftar model live lainnya.",
                                                canonical_name, model, base_url, canonical_name
                                            ),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                            reasoning: None,
                                            tokens: None,
                                        });
                                    } else {
                                        let other = Config::canonical_provider_name(parts[0]);
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: format!(
                                                "Provider '{}' belum ada di preset otomatis.\n\n• Untuk preset tanpa cari URL, pakai nama yang didukung (`huggingface`, `bytez`, `deepseek`, `groq`, `openrouter`, `z.ai`, `cerebras`, `together`, `nvidia`, `fireworks`, `siliconflow`, `deepinfra`, `hyperbolic`, `moonshot`, `xai`).\n• Atau cari `base_url` di menu **Docs -> OpenAI SDK** provider tersebut (bukan link halaman dashboard ambil API key!), lalu ketik:\n`/custom {} https://api.contoh.com/v1 {} <model_id>`\n• Ketik `/guide url` untuk bantuan lengkap.",
                                                other, other, api_key
                                            ),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                            reasoning: None,
                                            tokens: None,
                                        });
                                        app.scroll_to_bottom();
                                        continue;
                                    }
                                } else if parts.len() >= 2 {
                                    let name = Config::canonical_provider_name(parts[0]);
                                    let base_url = Config::normalize_custom_base_url(parts[1]);
                                    let api_key = if parts.len() > 2 && parts[2] != "none" { Some(parts[2].to_string()) } else { None };
                                    let model = if parts.len() > 3 {
                                        parts[3].to_string()
                                    } else if let Some(preset) = Config::preset_provider(&name) {
                                        preset.default_model.to_string()
                                    } else {
                                        "default".to_string()
                                    };

                                    let mut warn_note = String::new();
                                    if Config::looks_like_dashboard_url(&base_url) {
                                        if let Some(preset) = Config::preset_provider(&name) {
                                            warn_note = format!(
                                                "\n⚠️ '{}' tampak seperti URL halaman web/dashboard, bukan API Base URL.\nUntuk '{}', Base URL resminya adalah `{}` — cukup pakai `/custom {} <api_key>`!",
                                                base_url, name, preset.base_url, name
                                            );
                                        } else {
                                            warn_note = format!(
                                                "\n⚠️ '{}' tampak seperti URL halaman web/dashboard untuk membuat API key, bukan API Base URL. Ambil nilai `base_url` dari **Docs -> OpenAI SDK / cURL** provider tersebut.",
                                                base_url
                                            );
                                        }
                                    } else if model == "default" {
                                        warn_note = format!(
                                            "\n💡 Jalankan `/models fetch {}` (atau set model ID dengan `/model {} <model_id>`) karena sebagian besar endpoint OpenAI-compatible menolak nama model `default`.",
                                            name, name
                                        );
                                    }

                                    let _ = app.agent.config.set_custom_provider(&name, &base_url, api_key.as_deref(), &model);
                                    app.persist_active_provider(&name, Some(&model));
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: format!(
                                            "✔ Provider kustom '{}' berhasil didaftarkan & disimpan permanen!\n• Base URL: {}\n• Model: {}\n• Status API Key: {}{}",
                                            name,
                                            base_url,
                                            model,
                                            if api_key.is_some() { "Tersimpan" } else { "None" },
                                            warn_note
                                        ),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                        reasoning: None,
                                        tokens: None,
                                    });
                                } else {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "Format:\n• Preset instan (tanpa URL): `/custom <preset> <api_key>` (mis. `/custom huggingface hf_...` atau `/custom bytez <key>`)\n• Manual: `/custom <nama> <base_url> [api_key] [model]`\nKetik `/guide url` untuk cara mencari Base URL.".to_string(),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                        reasoning: None,
                                        tokens: None,
                                    });
                                }
                                app.scroll_to_bottom();
                            } else if trimmed == "/notify" || trimmed.starts_with("/notify ") {
                                let arg = trimmed.trim_start_matches("/notify").trim().to_ascii_lowercase();
                                if arg == "test" || arg.starts_with("test ") {
                                    let sub = arg.strip_prefix("test").unwrap_or("").trim();
                                    let label = match sub {
                                        "failover" => {
                                            send_failover_notification(
                                                "Uji Failover",
                                                "Nada pivot Lontar ↻ aktif saat perpindahan provider.",
                                            );
                                            "↻ Memutar nada failover kustom Lontar dan mengirim notifikasi uji."
                                        }
                                        "error" => {
                                            send_error_notification(
                                                "Uji Error",
                                                "Nada peringatan Lontar ✖ aktif saat terjadi error / teks merah.",
                                            );
                                            "✖ Memutar nada error kustom Lontar dan mengirim notifikasi uji."
                                        }
                                        _ => {
                                            send_completion_notification(
                                                "Uji Notifikasi",
                                                "Chime pentatonik Lontar ✦ aktif (coba juga `/notify test failover` & `/notify test error`).",
                                            );
                                            "✦ Memutar chime selesai kustom Lontar (coba juga `/notify test failover` atau `/notify test error`)."
                                        }
                                    };
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: label.to_string(),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                        reasoning: None,
                                        tokens: None,
                                    });
                                    app.scroll_to_bottom();
                                    continue;
                                }
                                let next_val = match arg.as_str() {
                                    "on" | "true" | "1" | "yes" => true,
                                    "off" | "false" | "0" | "no" => false,
                                    _ => !app.agent.config.notify_on_complete,
                                };
                                app.agent.config.notify_on_complete = next_val;
                                let _ = app.agent.config.save();
                                let status = if next_val { "AKTIF" } else { "NONAKTIF" };
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: format!("✦ Notifikasi kustom Lontar (selesai, failover, error): **{}** (gunakan `/notify on`, `/notify off`, `/notify test [failover|error]`).", status),
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                    reasoning: None,
                                    tokens: None,
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/failover" || trimmed.starts_with("/failover ") {
                                let arg = trimmed.trim_start_matches("/failover").trim().to_ascii_lowercase();
                                let next_val = match arg.as_str() {
                                    "on" | "true" | "1" | "yes" => true,
                                    "off" | "false" | "0" | "no" => false,
                                    _ => !app.agent.config.auto_failover,
                                };
                                app.agent.config.auto_failover = next_val;
                                let _ = app.agent.config.save();
                                let active_p = app.active_provider.clone();
                                let active_m = app.active_model.clone();
                                app.agent.update_provider(&active_p, Some(&active_m));
                                let status = if next_val { "AKTIF" } else { "NONAKTIF (kunci di provider aktif)" };
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: format!(
                                        "↻ Auto-failover: **{}** (gunakan `/failover on` atau `/failover off`).",
                                        status
                                    ),
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                    reasoning: None,
                                    tokens: None,
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/remember" || trimmed.starts_with("/remember ") {
                                let fact = trimmed.trim_start_matches("/remember").trim();
                                let mem_path = Config::config_dir().join("memory.md");
                                let msg = if fact.is_empty() {
                                    let existing = fs::read_to_string(&mem_path).unwrap_or_default();
                                    if existing.trim().is_empty() {
                                        format!("Memori persisten masih kosong (`{}`).\nGunakan `/remember <preferensi atau fakta proyek>` untuk menyimpan memori lintas sesi.", mem_path.display())
                                    } else {
                                        format!("Memori persisten aktif (`{}`):\n\n{}", mem_path.display(), existing.trim())
                                    }
                                } else {
                                    let _ = fs::create_dir_all(Config::config_dir());
                                    let mut existing = fs::read_to_string(&mem_path).unwrap_or_default();
                                    if !existing.is_empty() && !existing.ends_with('\n') {
                                        existing.push('\n');
                                    }
                                    existing.push_str(&format!("- {}\n", fact));
                                    match fs::write(&mem_path, existing) {
                                        Ok(_) => format!("✔ Disimpan ke memori persisten (`{}`): {}", mem_path.display(), fact),
                                        Err(e) => format!("✖ Gagal menyimpan memori: {}", e),
                                    }
                                };
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: msg,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                    reasoning: None,
                                    tokens: None,
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/export-keys"
                                || trimmed.starts_with("/export-keys ")
                                || trimmed == "/qr"
                                || trimmed.starts_with("/qr ")
                            {
                                let rest = if trimmed.starts_with("/qr") {
                                    trimmed.trim_start_matches("/qr").trim()
                                } else {
                                    trimmed.trim_start_matches("/export-keys").trim()
                                };
                                let parts: Vec<&str> = rest.split_whitespace().collect();
                                let (sender, text) = if parts.is_empty() {
                                    (
                                        "System".to_string(),
                                        "Format: `/qr <pin_min_4>` atau `/export-keys <pin_min_4> [path_file.lontar]`\nContoh: `/qr 2468` (langsung mengekspor semua provider & membuka kartu QR 260px di browser).".to_string(),
                                    )
                                } else {
                                    let pin = parts[0];
                                    let only_active = parts.get(1).map(|s| s.eq_ignore_ascii_case("active") || *s == "--active").unwrap_or(false);
                                    let out_path = if only_active { None } else { parts.get(1).map(std::path::Path::new) };
                                    let export_res = if out_path.is_some() {
                                        app.export_keys_bundle(pin, out_path, true).and_then(|full| {
                                            let qr = export_compact_qr_bundle(&app.agent.config, pin, "tui", only_active)?;
                                            Ok((full, qr))
                                        })
                                    } else {
                                        export_compact_qr_bundle(&app.agent.config, pin, "tui", only_active)
                                            .map(|compact| (compact.clone(), compact))
                                    };
                                    match export_res {
                                        Ok((bundle, qr_payload)) => {
                                            let _ = copy_to_clipboard(&bundle);
                                            let file_note = out_path
                                                .map(|p| format!("\n• Tersimpan di file: `{}`", p.display()))
                                                .unwrap_or_default();
                                            let scope_note = if only_active { "hanya provider aktif" } else { "semua provider · lontar1z." };
                                            let mut browser_note = String::new();
                                            if let Ok(html) = render_qr_html_card(
                                                &qr_payload,
                                                "Pindai QR ini dari kamera Lontar Android (Impor -> Pindai QR) lalu masukkan PIN yang sama.",
                                            ) {
                                                let html_path = std::env::temp_dir().join("lontar-sync-qr.html");
                                                if fs::write(&html_path, html).is_ok() {
                                                    #[cfg(unix)]
                                                    {
                                                        use std::os::unix::fs::PermissionsExt;
                                                        let _ = fs::set_permissions(
                                                            &html_path,
                                                            fs::Permissions::from_mode(0o600),
                                                        );
                                                    }
                                                    let file_url = format!("file://{}", html_path.display());
                                                    let opened = open_url_in_browser(&file_url).is_ok();
                                                    if opened {
                                                        browser_note = "\n• Kartu QR **260×260 px** sudah dibuka otomatis di browser (siap scan tanpa resize terminal).".to_string();
                                                    } else {
                                                        browser_note = format!("\n• Kartu QR tersimpan di `{}` (buka di browser untuk pindai).", html_path.display());
                                                    }
                                                }
                                            }
                                            let qr_block = match render_qr_unicode(&qr_payload) {
                                                Ok(qr) => format!(
                                                    "\n\n**QR Code ({}):**\n```qr\n{}\n```",
                                                    scope_note, qr
                                                ),
                                                Err(_) => "\n• (Paket terlalu panjang untuk QR teks; gunakan kartu QR di browser atau file `.lontar`.)".to_string(),
                                            };
                                            (
                                                "System".to_string(),
                                                format!(
                                                    "✔ Paket kunci berhasil dibuat & disalin ke clipboard!{}{}\n\n`{}`{}\n\n💡 Pindai kartu QR 260×260 px dari Lontar Android + masukkan PIN yang sama.",
                                                    file_note, browser_note, bundle, qr_block
                                                ),
                                            )
                                        }
                                        Err(e) => ("Error".to_string(), format!("Gagal ekspor paket kunci: {:#}", e)),
                                    }
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/pin" {
                                app.session.pinned = !app.session.pinned;
                                let _ = SessionStore::save(&app.session);
                                let status_txt = if app.session.pinned {
                                    "✔ Sesi aktif berhasil dipin ke paling atas daftar sesi."
                                } else {
                                    "✔ Pin pada sesi aktif dilepas."
                                };
                                app.messages.push(ChatMessageItem {
                                    sender: "System".to_string(),
                                    text: status_txt.to_string(),
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/rename" || trimmed.starts_with("/rename ") {
                                let new_name = trimmed.trim_start_matches("/rename").trim();
                                let (sender, msg_text) = if new_name.is_empty() {
                                    ("System".to_string(), "Format: `/rename <judul_sesi_baru>`".to_string())
                                } else {
                                    app.session.name = new_name.to_string();
                                    let _ = SessionStore::save(&app.session);
                                    ("System".to_string(), format!("✔ Judul sesi diubah menjadi **{}**.", new_name))
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text: msg_text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/export" || trimmed.starts_with("/export ") {
                                let out_arg = trimmed.trim_start_matches("/export").trim();
                                let opt_out = if out_arg.is_empty() { None } else { Some(out_arg.to_string()) };
                                let (sender, msg_text) = match SessionStore::export_markdown(&app.session, opt_out) {
                                    Ok(path) => ("System".to_string(), format!("✔ Sesi berhasil diekspor ke `{}`.", path.display())),
                                    Err(e) => ("Error".to_string(), format!("Gagal mengekspor sesi: {:#}", e)),
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text: msg_text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/paste-image" || trimmed == "/paste" {
                                let (sender, msg_text) = match read_clipboard_image_to_temp() {
                                    Ok(img_path) => match app.attach_media_path(&img_path) {
                                        Ok(att) => ("System".to_string(), format!("✔ Screenshot clipboard dilampirkan: {}", att.path)),
                                        Err(e) => ("Error".to_string(), format!("Gagal melampirkan screenshot: {}", e)),
                                    },
                                    Err(e) => ("Error".to_string(), format!("{}", e)),
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text: msg_text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/import-keys" || trimmed.starts_with("/import-keys ") {
                                let rest = trimmed.trim_start_matches("/import-keys").trim();
                                let raw_parts: Vec<&str> = rest.split_whitespace().collect();
                                let replace = raw_parts.iter().any(|p| *p == "--replace");
                                let args: Vec<&str> = raw_parts
                                    .into_iter()
                                    .filter(|p| *p != "--replace")
                                    .collect();
                                let (sender, text) = if args.len() < 2 {
                                    (
                                        "System".to_string(),
                                        "Format: `/import-keys <string_lontar1_atau_path_file> <pin> [--replace]`\nContoh: `/import-keys keys.lontar 2468`".to_string(),
                                    )
                                } else {
                                    let pin = args[args.len() - 1];
                                    let source = args[..args.len() - 1].join(" ");
                                    match app.import_keys_bundle_with_save(&source, pin, replace, true) {
                                        Ok(ok_msg) => ("System".to_string(), ok_msg),
                                        Err(e) => ("Error".to_string(), format!("Gagal impor paket kunci: {:#}", e)),
                                    }
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed == "/disconnect"
                                || trimmed.starts_with("/disconnect ")
                                || trimmed.starts_with("/auth logout ")
                                || trimmed.starts_with("/custom remove ")
                                || trimmed.starts_with("/custom delete ")
                            {
                                let target = trimmed
                                    .trim_start_matches("/disconnect")
                                    .trim_start_matches("/auth logout")
                                    .trim_start_matches("/custom remove")
                                    .trim_start_matches("/custom delete")
                                    .trim();
                                let prov = if target.is_empty() {
                                    app.active_provider.clone()
                                } else {
                                    target.to_string()
                                };
                                let (sender, text) = match app.disconnect_provider_connection_with_save(&prov, true) {
                                    Ok(msg) => ("System".to_string(), msg),
                                    Err(e) => ("Error".to_string(), format!("Gagal menghapus koneksi: {:#}", e)),
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed.starts_with("/model remove ") || trimmed.starts_with("/model delete ") {
                                let rest = trimmed
                                    .trim_start_matches("/model remove")
                                    .trim_start_matches("/model delete")
                                    .trim();
                                let parts: Vec<&str> = rest.split_whitespace().collect();
                                let (sender, text) = if parts.len() >= 2 {
                                    match app.remove_ai_model_with_save(parts[0], parts[1], true) {
                                        Ok(msg) => ("System".to_string(), msg),
                                        Err(e) => ("Error".to_string(), format!("Gagal menghapus model: {:#}", e)),
                                    }
                                } else if parts.len() == 1 {
                                    let active_p = app.active_provider.clone();
                                    match app.remove_ai_model_with_save(&active_p, parts[0], true) {
                                        Ok(msg) => ("System".to_string(), msg),
                                        Err(e) => ("Error".to_string(), format!("Gagal menghapus model: {:#}", e)),
                                    }
                                } else {
                                    ("System".to_string(), "Format: `/model remove <provider> <model>` atau `/model remove <model>`".to_string())
                                };
                                app.messages.push(ChatMessageItem {
                                    sender,
                                    text,
                                    reasoning: None,
                                    tokens: None,
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                });
                                app.scroll_to_bottom();
                            } else if trimmed.starts_with("/model ") {
                                let arg = trimmed.trim_start_matches("/model ").trim();
                                let parts: Vec<&str> = arg.split_whitespace().collect();
                                if parts.len() == 2 {
                                    let prov = Config::canonical_provider_name(parts[0]);
                                    let mdl = parts[1];
                                    if Config::is_builtin_provider(&prov) || app.agent.config.custom_providers.contains_key(&prov) {
                                        app.persist_active_provider(&prov, Some(mdl));
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: format!("✔ Provider aktif: {} | Model aktif diubah & disimpan permanen ke: `{}`", prov, mdl),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    } else {
                                        app.messages.push(ChatMessageItem {
                                            sender: "Error".to_string(),
                                            text: format!("Provider '{}' belum terdaftar. Gunakan `/custom` atau `/model` untuk melihat daftar provider.", prov),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    }
                                } else if parts.len() == 1 {
                                    let val = parts[0];
                                    let val_lower = val.to_lowercase();
                                    let canonical = Config::canonical_provider_name(val);
                                    let is_known_provider = Config::is_builtin_provider(&canonical)
                                        || app.agent.config.custom_providers.contains_key(&canonical);

                                    if is_known_provider {
                                        if app.agent.config.has_configured_provider(&canonical) {
                                            app.persist_active_provider(&canonical, None);
                                        } else {
                                            app.active_provider = canonical.clone();
                                            app.active_model = app.agent.config.get_model(&canonical);
                                            app.agent.update_provider(&canonical, None);
                                            app.api_error = Some(format!(
                                                "✖ API key '{}' belum diset. Jalankan `/config set {}_api_key <KEY>`.",
                                                canonical, canonical
                                            ));
                                        }
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: format!("✔ Provider aktif: {} ({})", app.active_provider, app.active_model),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    } else {
                                        let mut prov = app.active_provider.clone();
                                        if val_lower.starts_with("deepseek-") {
                                            prov = "deepseek".to_string();
                                        } else if val_lower.starts_with("gemini-") {
                                            prov = "gemini".to_string();
                                        } else if val_lower.starts_with("glm-") {
                                            prov = "z.ai".to_string();
                                        }
                                        app.persist_active_provider(&prov, Some(val));
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: format!("✔ Model aktif untuk provider '{}' diubah & disimpan permanen ke: `{}`", prov, val),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    }
                                }
                            } else if trimmed.starts_with("/config set ") {
                                let rest = trimmed.trim_start_matches("/config set ").trim();
                                let parts: Vec<&str> = rest.splitn(2, ' ').collect();
                                if parts.len() == 2 {
                                    let key = parts[0];
                                    let val = parts[1];
                                    if let Err(e) = app.agent.config.set_value(key, val) {
                                        app.messages.push(ChatMessageItem {
                                            sender: "Error".to_string(),
                                            text: format!("Gagal set config: {:#}", e),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    } else {
                                        let mut extra_note = String::new();
                                        if key == "default_provider" {
                                            app.persist_active_provider(val, None);
                                        } else if let Some(prefix) = key.strip_suffix("_api_key").or_else(|| key.strip_suffix("_token")) {
                                            let target_prov = Config::canonical_provider_name(prefix);
                                            if Config::is_builtin_provider(&target_prov) {
                                                app.agent.config.custom_providers.remove(&target_prov);
                                                let _ = app.agent.config.save();
                                            }
                                            if !val.trim().is_empty()
                                                && (!app.agent.config.has_configured_provider(&app.active_provider)
                                                    || app.active_provider == target_prov)
                                            {
                                                app.persist_active_provider(&target_prov, None);
                                                extra_note = format!(" (provider '{}' otomatis diaktifkan & disimpan permanen)", target_prov);
                                            } else {
                                                let active_prov = app.active_provider.clone();
                                                app.agent.update_provider(&active_prov, None);
                                                extra_note = format!(" (tersimpan permanen; gunakan `/model {}` untuk memakai)", target_prov);
                                            }
                                        } else if let Some(prefix) = key.strip_suffix("_model") {
                                            let target_prov = Config::canonical_provider_name(prefix);
                                            if app.active_provider == target_prov {
                                                app.persist_active_provider(&target_prov, Some(val));
                                            }
                                        } else if matches!(key.to_lowercase().as_str(), "language" | "lang" | "bahasa") {
                                            let lang = app.ui_lang();
                                            app.selected_language_index = lang.index();
                                            let active_prov = app.active_provider.clone();
                                            let active_mdl = app.active_model.clone();
                                            app.agent.update_provider(&active_prov, Some(&active_mdl));
                                            if let Some(first) = app.session.messages.first_mut() {
                                                if first.role == "system" {
                                                    let sys = app
                                                        .agent
                                                        .config
                                                        .system_prompt
                                                        .clone()
                                                        .unwrap_or_else(|| crate::agent::Agent::system_prompt_for_config(&app.agent.config));
                                                    first.content = Some(sys);
                                                }
                                            }
                                        } else {
                                            let active_prov = app.active_provider.clone();
                                            app.agent.update_provider(&active_prov, None);
                                        }
                                        app.api_error = None;
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: format!("✔ Berhasil menyetel {} = {}{}", key, val, extra_note),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    }
                                }
                            } else if trimmed == "/media" || trimmed.starts_with("/media ") {
                                let rest = trimmed.trim_start_matches("/media").trim();
                                if rest.is_empty() || rest == "preview" {
                                    app.open_media_modal();
                                } else if let Some(arg) = rest.strip_prefix("preview ") {
                                    let (p, _) = DocumentEngine::parse_path_and_prompt(arg.trim());
                                    if p.exists() && app.attach_media_path(&p).is_ok() {
                                        app.selected_media_index = 0;
                                    }
                                    app.open_media_modal();
                                } else if rest == "clear" {
                                    let count = app.pending_media.len();
                                    app.pending_media.clear();
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: format!("🗑 {} lampiran media dibersihkan dari prompt.", count),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                } else if rest == "list" {
                                    app.refresh_media();
                                    let mut lines = vec![format!(
                                        "🎞 Lampiran aktif: {} | Aset sesi: {}",
                                        app.pending_media.len(),
                                        app.session_media.len()
                                    )];
                                    for m in &app.pending_media {
                                        lines.push(format!("• [Attached] `{}` ({})", m.path, m.mime_type));
                                    }
                                    for a in &app.session_media {
                                        lines.push(format!("• [Session] `{}` ({}, {} byte)", a.file_path, a.media_kind, a.file_size));
                                    }
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: lines.join("\n"),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                } else if let Some(arg) = rest.strip_prefix("attach ") {
                                    let (p, prompt_opt) = DocumentEngine::parse_path_and_prompt(arg.trim());
                                    match app.attach_media_path(&p) {
                                        Ok(att) => {
                                            let summary = att
                                                .metadata
                                                .as_ref()
                                                .map(|m| m.summary_line())
                                                .unwrap_or_else(|| att.path.clone());
                                            app.messages.push(ChatMessageItem {
                                                sender: "System".to_string(),
                                                text: format!("✔ Media dilampirkan: {} (tekan `Ctrl+G` untuk preview)", summary),
                                                reasoning: None,
                                                tokens: None,
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                            });
                                            if let Some(user_prompt) = prompt_opt {
                                                if !user_prompt.trim().is_empty() {
                                                    let attachments = std::mem::take(&mut app.pending_media);
                                                    app.ensure_session_title_from_prompt(&user_prompt);
                                                    app.messages.push(ChatMessageItem {
                                                        sender: "User".to_string(),
                                                        text: format!("[Media: {}] {}", summary, user_prompt),
                                                        reasoning: None,
                                                        tokens: None,
                                                        mode_name: app.mode.name().to_string(),
                                                        mode_color: app.mode.color(),
                                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                                    });
                                                    app.scroll_to_bottom();
                                                    app.is_loading = true;
                                                    app.loading_started_at = Some(Instant::now());
                                                    active_task = Some(spawn_agent_task_with_media(
                                                        task_tx.clone(),
                                                        app.agent.clone(),
                                                        app.session.clone(),
                                                        user_prompt,
                                                        attachments,
                                                        app.mode.name().to_string(),
                                                        None,
                                                    ));
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            app.messages.push(ChatMessageItem {
                                                sender: "Error".to_string(),
                                                text: format!("Gagal melampirkan media: {:#}", e),
                                                reasoning: None,
                                                tokens: None,
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                                            });
                                        }
                                    }
                                } else if let Some(arg) = rest.strip_prefix("frames ") {
                                    let (p, extra) = DocumentEngine::parse_path_and_prompt(arg.trim());
                                    let count: u64 = extra
                                        .as_deref()
                                        .and_then(|s| s.split_whitespace().next())
                                        .and_then(|n| n.parse().ok())
                                        .unwrap_or(4);
                                    active_task = Some(spawn_media_tool_task(
                                        task_tx.clone(),
                                        &mut app,
                                        false,
                                        serde_json::json!({
                                            "action": "extract_frames",
                                            "path": p.to_string_lossy().to_string(),
                                            "count": count
                                        }),
                                        format!("🎬 Mengekstrak {} keyframe dari `{}`...", count, p.display()),
                                    ));
                                } else if let Some(arg) = rest.strip_prefix("audio ") {
                                    let (p, _) = DocumentEngine::parse_path_and_prompt(arg.trim());
                                    active_task = Some(spawn_media_tool_task(
                                        task_tx.clone(),
                                        &mut app,
                                        false,
                                        serde_json::json!({
                                            "action": "extract_audio",
                                            "path": p.to_string_lossy().to_string(),
                                            "format": "mp3"
                                        }),
                                        format!("🎵 Mengekstrak audio MP3 dari `{}`...", p.display()),
                                    ));
                                } else if let Some(arg) = rest.strip_prefix("generate ") {
                                    let mut parts = arg.trim().splitn(2, char::is_whitespace);
                                    let kind = parts.next().unwrap_or("image").to_lowercase();
                                    let prompt_text = parts.next().unwrap_or("").trim();
                                    if prompt_text.is_empty() {
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: "Format: `/media generate <image|video|audio> <prompt>`".to_string(),
                                            reasoning: None,
                                            tokens: None,
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                        });
                                    } else {
                                        active_task = Some(spawn_media_tool_task(
                                            task_tx.clone(),
                                            &mut app,
                                            true,
                                            serde_json::json!({
                                                "kind": kind,
                                                "prompt": prompt_text
                                            }),
                                            format!("✨ Membuat {} via AI: `{}`...", kind, truncate_text(prompt_text, 48)),
                                        ));
                                    }
                                } else {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "Perintah `/media`:\n• `/media attach <path>`\n• `/media preview` (`Ctrl+G`)\n• `/media list` | `/media clear`\n• `/media frames <video> [jumlah]`\n• `/media audio <video>`\n• `/media generate <image|video|audio> <prompt>`".to_string(),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                }
                            } else if trimmed == "/context list" {
                                app.refresh_docs();
                                if app.grounded_docs.is_empty() {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "Belum ada dokumen dalam context sesi ini.\nGunakan: `/context add <path_file>` untuk menambahkan PDF, Markdown, atau Source Code.".to_string(),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                    });
                                } else {
                                    let mut list_str = format!("📚 Dokumen Grounded Aktif ({} file):\n", app.grounded_docs.len());
                                    for (i, (path, ftype, chunks)) in app.grounded_docs.iter().enumerate() {
                                        list_str.push_str(&format!("{}. `{}` ({}, {} chunks)\n", i + 1, path, ftype, chunks));
                                    }
                                    list_str.push_str("\n💡 Dokumen di atas otomatis digunakan sebagai grounded context saat Anda bertanya.");
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: list_str,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                    });
                                }
                            } else if trimmed == "/context remove" || trimmed.starts_with("/context remove ") {
                                let target = trimmed.trim_start_matches("/context remove").trim();
                                if target.is_empty() {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "Gunakan: `/context remove <nama_file/id>` untuk menghapus satu dokumen dari konteks sesi.".to_string(),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                        reasoning: None,
                                        tokens: None,
                                    });
                                } else if let Ok(db) = Database::open_default() {
                                    let removed = db.delete_document(&app.session.id, target).unwrap_or(false);
                                    app.refresh_docs();
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: if removed {
                                            format!("✔ Dokumen '{}' berhasil dihapus dari konteks sesi.", target)
                                        } else {
                                            format!("⚠ Dokumen '{}' tidak ditemukan di sesi ini.", target)
                                        },
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                        reasoning: None,
                                        tokens: None,
                                    });
                                }
                            } else if trimmed == "/test" {
                                if app.is_loading {
                                    app.set_clipboard_notice("Sedang memproses tugas lain; tunggu selesai atau tekan Esc 2x.");
                                } else {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "🧪 Menjalankan `cargo test` di workspace...".to_string(),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                        reasoning: None,
                                        tokens: None,
                                    });
                                    app.scroll_to_bottom();
                                    app.is_loading = true;
                                    app.loading_started_at = Some(Instant::now());
                                    app.interrupt_armed = false;
                                    app.armed_time = None;
                                    active_task = Some(spawn_test_task(task_tx.clone(), app.session.id.clone()));
                                }
                            } else if trimmed == "/attach"
                                || trimmed.starts_with("/attach ")
                                || trimmed == "/context add"
                                || trimmed.starts_with("/context add ")
                                || trimmed == "/context"
                                || trimmed.starts_with("/context ")
                            {
                                let rest = if trimmed.starts_with("/attach ") {
                                    trimmed.trim_start_matches("/attach ").trim()
                                } else if trimmed.starts_with("/context add ") {
                                    trimmed.trim_start_matches("/context add ").trim()
                                } else if trimmed.starts_with("/context ") {
                                    let after = trimmed.trim_start_matches("/context").trim();
                                    if after.starts_with("add ") {
                                        after.trim_start_matches("add ").trim()
                                    } else if after == "add" {
                                        ""
                                    } else {
                                        after
                                    }
                                } else {
                                    ""
                                };

                                if rest.is_empty() {
                                    app.messages.push(ChatMessageItem {
                                        sender: "System".to_string(),
                                        text: "Cara menambah context dokumen (NotebookLM):\n• Perintah: `/context add <path_file> [pertanyaan]`\n• Tips: Drag & drop file PDF, Markdown, atau Source Code langsung dari Finder/Explorer ke terminal.\n• Contoh: `/context add ~/Downloads/dokumen.pdf tolong ringkas ini`".to_string(),
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                    });
                                } else {
                                    let (file_path_buf, prompt_opt) = DocumentEngine::parse_path_and_prompt(rest);
                                    let path_str = file_path_buf.to_string_lossy().to_string();
                                    let file_name = file_path_buf
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| path_str.clone());

                                    if path_str.is_empty() || !file_path_buf.exists() {
                                        app.messages.push(ChatMessageItem {
                                            sender: "Error".to_string(),
                                            text: format!("File {:?} tidak ditemukan di disk. Pastikan path file benar.", file_path_buf.display()),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    } else if MediaEngine::detect_kind(&file_path_buf).is_some() {
                                        match app.attach_media_path(&file_path_buf) {
                                            Ok(att) => {
                                                let summary = att
                                                    .metadata
                                                    .as_ref()
                                                    .map(|m| m.summary_line())
                                                    .unwrap_or_else(|| att.path.clone());
                                                app.messages.push(ChatMessageItem {
                                                    sender: "System".to_string(),
                                                    text: format!("✔ Media terdaftar & dilampirkan: {} (tekan `Ctrl+G` untuk preview)", summary),
                                                    mode_name: app.mode.name().to_string(),
                                                    mode_color: app.mode.color(),
                                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                                    reasoning: None,
                                                    tokens: None,
                                                });
                                                if let Some(user_prompt) = prompt_opt {
                                                    if !user_prompt.trim().is_empty() {
                                                        let attachments = std::mem::take(&mut app.pending_media);
                                                        app.ensure_session_title_from_prompt(&user_prompt);
                                                        app.messages.push(ChatMessageItem {
                                                            sender: "User".to_string(),
                                                            text: format!("[Media: {}] {}", file_name, user_prompt),
                                                            mode_name: app.mode.name().to_string(),
                                                            mode_color: app.mode.color(),
                                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                                            reasoning: None,
                                                            tokens: None,
                                                        });
                                                        app.scroll_to_bottom();
                                                        app.is_loading = true;
                                                        app.loading_started_at = Some(Instant::now());
                                                        app.interrupt_armed = false;
                                                        app.armed_time = None;
                                                        active_task = Some(spawn_agent_task_with_media(
                                                            task_tx.clone(),
                                                            app.agent.clone(),
                                                            app.session.clone(),
                                                            user_prompt,
                                                            attachments,
                                                            app.mode.name().to_string(),
                                                            None,
                                                        ));
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                app.messages.push(ChatMessageItem {
                                                    sender: "Error".to_string(),
                                                    text: format!("Gagal membaca media: {:#}", e),
                                                    mode_name: app.mode.name().to_string(),
                                                    mode_color: app.mode.color(),
                                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                                                    reasoning: None,
                                                    tokens: None,
                                                });
                                            }
                                        }
                                    } else if let Ok(db) = Database::open_default() {
                                        match DocumentEngine::ingest_file(&db, &app.session.id, &path_str) {
                                            Ok(doc) => {
                                                app.refresh_docs();
                                                app.messages.push(ChatMessageItem {
                                                    sender: "System".to_string(),
                                                    text: format!("✔ Dokumen '{}' ter-ingest ({} chunk, {} byte) ke context grounding.", file_name, doc.chunk_count, doc.file_size),
                                                    mode_name: app.mode.name().to_string(),
                                                    mode_color: app.mode.color(),
                                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                                });

                                                if let Some(user_prompt) = prompt_opt {
                                                    if !user_prompt.trim().is_empty() {
                                                        app.ensure_session_title_from_prompt(&user_prompt);
                                                        let current_mode_name = app.mode.name().to_string();
                                                        let current_mode_color = app.mode.color();
                                                        let current_model_info = format!("{} {}", app.active_model, app.active_provider);

                                                        app.messages.push(ChatMessageItem {
                                                            sender: "User".to_string(),
                                                            text: format!("[Konteks: {}] {}", file_name, user_prompt),
                                                            mode_name: current_mode_name,
                                                            mode_color: current_mode_color,
                                                            model_info: current_model_info,
                        reasoning: None,
                        tokens: None,
                                                        });
                                                        app.scroll_to_bottom();
                                                        app.is_loading = true;
                                                        app.loading_started_at = Some(Instant::now());
                                                        app.interrupt_armed = false;
                                                        app.armed_time = None;

                                                        active_task = Some(spawn_agent_task(
                                                            task_tx.clone(),
                                                            app.agent.clone(),
                                                            app.session.clone(),
                                                            user_prompt,
                                                            app.mode.name().to_string(),
                                                            None,
                                                        ));
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                app.messages.push(ChatMessageItem {
                                                    sender: "Error".to_string(),
                                                    text: format!("Gagal ingest: {:#}", e),
                                                    mode_name: app.mode.name().to_string(),
                                                    mode_color: app.mode.color(),
                                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                                });
                                            }
                                        }
                                    }
                                }
                            } else if trimmed.starts_with("/study-guide") {
                                let topic = trimmed.trim_start_matches("/study-guide").trim();
                                let topic = if topic.is_empty() { "Ringkasan Dokumen Grounded" } else { topic };
                                app.ensure_session_title_from_prompt(&format!("Study Guide {}", topic));
                                let prompt = if let Ok(db) = Database::open_default() {
                                    let ctx = DocumentEngine::retrieve_context(&db, &app.session.id, topic, 6).unwrap_or_default();
                                    DocumentEngine::build_study_guide_prompt(topic, &ctx)
                                } else {
                                    format!("Buat study guide untuk: {}", topic)
                                };
                                app.messages.push(ChatMessageItem {
                                    sender: "User".to_string(),
                                    text: format!("Synthesize Study Guide untuk topik: '{}'", topic),
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                });
                                app.scroll_to_bottom();
                                app.is_loading = true;
                                app.loading_started_at = Some(Instant::now());
                                app.interrupt_armed = false;
                                app.armed_time = None;

                                active_task = Some(spawn_agent_task(
                                    task_tx.clone(),
                                    app.agent.clone(),
                                    app.session.clone(),
                                    prompt,
                                    "study".to_string(),
                                    Some("STUDY_GUIDE.md"),
                                ));
                            } else if trimmed.starts_with("/prd") {
                                let idea = trimmed.trim_start_matches("/prd").trim();
                                let idea = if idea.is_empty() { "Fitur Baru Lontar CLI" } else { idea };
                                app.ensure_session_title_from_prompt(&format!("PRD {}", idea));
                                let prompt = if let Ok(db) = Database::open_default() {
                                    let ctx = DocumentEngine::retrieve_context(&db, &app.session.id, idea, 6).unwrap_or_default();
                                    DocumentEngine::build_prd_prompt(idea, &ctx)
                                } else {
                                    format!("Buat PRD untuk: {}", idea)
                                };
                                app.messages.push(ChatMessageItem {
                                    sender: "User".to_string(),
                                    text: format!("Synthesize PRD untuk: '{}'", idea),
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                });
                                app.scroll_to_bottom();
                                app.is_loading = true;
                                app.loading_started_at = Some(Instant::now());
                                app.interrupt_armed = false;
                                app.armed_time = None;

                                active_task = Some(spawn_agent_task(
                                    task_tx.clone(),
                                    app.agent.clone(),
                                    app.session.clone(),
                                    prompt,
                                    "plan".to_string(),
                                    Some("PRD.md"),
                                ));
                            } else if trimmed.starts_with("/tasklist") {
                                let source = trimmed.trim_start_matches("/tasklist").trim();
                                app.ensure_session_title_from_prompt(&format!("Tasklist {}", source));
                                let content = if Path::new(source).exists() {
                                    fs::read_to_string(source).unwrap_or_else(|_| source.to_string())
                                } else if Path::new("PRD.md").exists() {
                                    fs::read_to_string("PRD.md").unwrap_or_else(|_| source.to_string())
                                } else {
                                    source.to_string()
                                };
                                let prompt = DocumentEngine::build_tasklist_prompt(&content);
                                app.messages.push(ChatMessageItem {
                                    sender: "User".to_string(),
                                    text: "Synthesize Technical Tasklist".to_string(),
                                    mode_name: app.mode.name().to_string(),
                                    mode_color: app.mode.color(),
                                    model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                });
                                app.scroll_to_bottom();
                                app.is_loading = true;
                                app.loading_started_at = Some(Instant::now());
                                app.interrupt_armed = false;
                                app.armed_time = None;

                                active_task = Some(spawn_agent_task(
                                    task_tx.clone(),
                                    app.agent.clone(),
                                    app.session.clone(),
                                    prompt,
                                    "plan".to_string(),
                                    Some("TASKLIST.md"),
                                ));
                            } else if trimmed == "/diff" {
                                match Command::new("git").args(["diff", "--stat"]).output() {
                                    Ok(out) => {
                                        let diff_stat = String::from_utf8_lossy(&out.stdout).to_string();
                                        if diff_stat.trim().is_empty() {
                                            app.messages.push(ChatMessageItem {
                                                sender: "System".to_string(),
                                                text: "Tidak ada perubahan git diff.".to_string(),
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                            });
                                        } else {
                                            app.messages.push(ChatMessageItem {
                                                sender: "System".to_string(),
                                                text: format!("Status Git Diff:\n```\n{}\n```", diff_stat.trim()),
                                                mode_name: app.mode.name().to_string(),
                                                mode_color: app.mode.color(),
                                                model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                            });
                                        }
                                    }
                                    Err(e) => {
                                        app.messages.push(ChatMessageItem {
                                            sender: "Error".to_string(),
                                            text: format!("Gagal menjalankan git diff: {:#}", e),
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                    reasoning: None,
                    tokens: None,
                                        });
                                    }
                                }
                            } else if trimmed.starts_with('/') {
                                // Direct skill invocation via `/<skill-name> [task]` (e.g. `/ui-ux-pro-max ...`)
                                let without_slash = &trimmed[1..];
                                let mut parts = without_slash.splitn(2, char::is_whitespace);
                                let cmd_name = parts.next().unwrap_or("").trim();
                                let task_text = parts.next().unwrap_or("").trim();
                                if let Some(sk) = skills::find_skill(cmd_name) {
                                    if task_text.is_empty() {
                                        let mode_lbl = app.agent.config.get_skill_mode(&sk.name).display_name();
                                        app.messages.push(ChatMessageItem {
                                            sender: "System".to_string(),
                                            text: format!("### Skill: {} [{} | {}]\n\n{}\n\nJalankan manual dengan tugas: `/{} <tugasmu>`", sk.name, mode_lbl, sk.source, sk.instructions, sk.name),
                                            reasoning: None,
                                            tokens: None,
                                            mode_name: app.mode.name().to_string(),
                                            mode_color: app.mode.color(),
                                            model_info: format!("{} {}", app.active_model, app.active_provider),
                                        });
                                    } else {
                                        let full_prompt = skills::build_skill_prompt_payload(&sk, task_text);
                                        let queued_mode = app.mode.name().to_string();
                                        active_task = Some(start_queued_task(
                                            &mut app,
                                            &task_tx,
                                            QueuedPrompt {
                                                prompt: full_prompt,
                                                mode: queued_mode,
                                                artifact_path: None,
                                                display_text: format!("/{} {}", sk.name, task_text),
                                            },
                                        ));
                                    }
                                } else {
                                    app.messages.push(ChatMessageItem {
                                        sender: "Error".to_string(),
                                        text: format!("Perintah `/{}` tidak dikenali. Ketik `/` untuk daftar perintah atau `/skills` untuk daftar skill.", cmd_name),
                                        reasoning: None,
                                        tokens: None,
                                        mode_name: app.mode.name().to_string(),
                                        mode_color: app.mode.color(),
                                        model_info: format!("{} {}", app.active_model, app.active_provider),
                                    });
                                }
                            } else {
                                // Normal User Message (Preserves exact mode & pending media attachments)
                                let pending_attachments = std::mem::take(&mut app.pending_media);
                                app.record_prompt_history(&trimmed);
                                app.last_submitted_prompt = Some((trimmed.clone(), pending_attachments.clone()));
                                app.ensure_session_title_from_prompt(&trimmed);
                                let current_mode_name = app.mode.name().to_string();
                                let current_mode_color = app.mode.color();
                                let current_model_info = format!("{} {}", app.active_model, app.active_provider);

                                let display_text = if pending_attachments.is_empty() {
                                    trimmed.clone()
                                } else {
                                    let tags: Vec<String> = pending_attachments
                                        .iter()
                                        .map(|m| {
                                            let bn = Path::new(&m.path)
                                                .file_name()
                                                .map(|n| n.to_string_lossy().to_string())
                                                .unwrap_or_else(|| m.path.clone());
                                            format!("{} {}", m.kind.icon(), bn)
                                        })
                                        .collect();
                                    format!("[{}] {}", tags.join(", "), trimmed)
                                };

                                app.messages.push(ChatMessageItem {
                                    sender: "User".to_string(),
                                    text: display_text,
                                    mode_name: current_mode_name,
                                    mode_color: current_mode_color,
                                    model_info: current_model_info,
                                    reasoning: None,
                                    tokens: None,
                                });
                                app.scroll_to_bottom();
                                app.is_loading = true;
                                app.loading_started_at = Some(Instant::now());
                                app.interrupt_armed = false;
                                app.armed_time = None;

                                active_task = Some(spawn_agent_task_with_media(
                                    task_tx.clone(),
                                    app.agent.clone(),
                                    app.session.clone(),
                                    trimmed,
                                    pending_attachments,
                                    app.mode.name().to_string(),
                                    None,
                                ));
                            }
                        }
                    }
                    (_, KeyCode::Char(c)) => {
                        if let Some(ch) = resolve_char_with_shift(KeyCode::Char(c), key.modifiers) {
                            let mut buf = [0u8; 4];
                            let s = ch.encode_utf8(&mut buf);
                            app.insert_text_at_cursor(s);
                        }
                    }
                    _ => {}
                }
            }
            Event::Paste(raw) => {
                if app.pending_confirm.is_some() {
                    continue;
                }
                if app.show_connect_modal {
                    let clean = raw.trim();
                    let byte_idx = app
                        .connect_api_key_input
                        .char_indices()
                        .nth(app.connect_cursor_position)
                        .map(|(i, _)| i)
                        .unwrap_or(app.connect_api_key_input.len());
                    app.connect_api_key_input.insert_str(byte_idx, clean);
                    app.connect_cursor_position += clean.chars().count();
                } else if app.show_commands_modal {
                    app.command_search.push_str(raw.trim());
                    app.selected_command_index = 0;
                    app.palette_scroll_offset = 0;
                } else if app.show_models_modal {
                    app.model_search.push_str(raw.trim());
                    app.selected_model_index = 0;
                    app.model_scroll_offset = 0;
                } else if app.show_sessions_modal && app.pending_session_delete.is_none() {
                    app.session_search.push_str(raw.trim());
                    app.selected_session_index = 0;
                    app.session_scroll_offset = 0;
                } else if !app.show_sources_modal
                    && !app.show_permissions_modal
                    && !app.show_usage_modal
                    && !app.show_skills_modal
                    && !app.show_media_modal
                    && !app.show_language_modal
                    && !app.show_settings_modal
                {
                    app.handle_pasted_input(&raw);
                }
            }
            _ => {}
        }
    }

        if app.should_quit {
            if let Some(h) = active_task.take() {
                h.abort();
            }
            break;
        }
    }

    Ok(())
}
