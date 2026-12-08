use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
    Frame,
};

use crate::agent::Agent;
use crate::i18n::{self, TextKey};
use crate::session::SessionStore;

use super::super::clipboard::{format_all_messages_for_copy, truncate_text};
use super::super::markdown::{
    parse_inline_spans_with_actions, render_assistant_markdown_rich, wrap_rich_spans_to_width,
    wrap_words,
};
use super::super::state::{ClickAction, ClickTarget, RichSpan, TuiApp};
use super::super::{
    ACCENT_ORANGE, ACCENT_PURPLE, BG_CANVAS, BG_CARD, BORDER_MODAL, BORDER_SUBTLE, COLOR_STUDY,
    ERROR_RED, HIGHLIGHT_PEACH, TEXT_DARK, TEXT_DIM, TEXT_MUTED, TEXT_PRIMARY,
};
use super::composer::{
    render_at_suggestions, render_input_card, render_media_attachment_strip,
    render_slash_suggestions,
};
use super::{has_no_blocking_modal, render_composer_status_bar};

pub(crate) fn render_active_view(f: &mut Frame, app: &mut TuiApp, area: Rect) {
    let content_width = area.width.saturating_sub(2).min(104);
    let content_x = (area.width.saturating_sub(content_width)) / 2;
    let folio_area = Rect {
        x: area.x + content_x,
        y: area.y,
        width: content_width,
        height: area.height,
    };

    let has_error = app.api_error.is_some();
    let usable_w = (content_width as usize).max(20);
    let error_height: u16 = match &app.api_error {
        Some(msg) => ((msg.chars().count().saturating_add(usable_w - 1)) / usable_w).clamp(1, 2) as u16,
        None => 0,
    };
    let queue_height = if app.prompt_queue.is_empty() { 0 } else { 1 };
    let media_height = if app.pending_media.is_empty() { 0 } else { 1 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),            // Top Framed Header Bar
            Constraint::Min(6),               // Framed Chat Stream
            Constraint::Length(queue_height), // Optional Queue Banner
            Constraint::Length(media_height), // Optional Pending Media Strip
            Constraint::Length(5),            // Docked Framed Composer
            Constraint::Length(1),            // Keybinds / Progress Bar
            Constraint::Length(error_height), // Optional Error Notice
        ])
        .split(folio_area);

    // 2A. Framed Top Folio Bar (responsive width, never overlaps)
    let lang = app.ui_lang();
    let cwd = TuiApp::cwd_name();
    let branch = TuiApp::git_branch();
    let perm = app.agent.effective_permission();

    let header_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_CARD));
    let header_inner = header_block.inner(chunks[0]);
    f.render_widget(header_block, chunks[0]);

    let ctx_est = Agent::estimate_session_tokens(&app.session.messages);
    let ctx_tag = if ctx_est >= 1000 {
        format!(" ~{:.1}k ctx", ctx_est as f32 / 1000.0)
    } else if ctx_est > 0 {
        format!(" ~{} ctx", ctx_est)
    } else {
        String::new()
    };
    let tok_label = if app.session_usage.total_tokens > 0 {
        format!(" · {} tok{}", app.session_usage.total_tokens, ctx_tag)
    } else if !ctx_tag.is_empty() {
        format!(" ·{}", ctx_tag)
    } else {
        String::new()
    };
    let max_model_w = (header_inner.width as usize / 3).max(12);
    let raw_right = format!(
        "{} [{}]{} ",
        truncate_text(&app.active_model, max_model_w),
        app.active_provider,
        tok_label
    );
    let max_right_cols = ((header_inner.width as usize) * 2 / 5).max(14);
    let right_txt = truncate_text(&raw_right, max_right_cols);
    let right_col_w = (right_txt.chars().count() as u16).min(header_inner.width.saturating_sub(24));

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(16), Constraint::Length(right_col_w)])
        .split(header_inner);

    let mode_tag = format!("{} ", app.mode.name());
    let perm_tag = format!("[{}]", perm.display_name());
    let brand = " ✦ LONTAR ";
    let sep = "· ";
    let fixed_left_w = brand.chars().count() + sep.chars().count() + mode_tag.chars().count() + perm_tag.chars().count() + 1;
    let avail_loc = (header_chunks[0].width as usize).saturating_sub(fixed_left_w).max(6);
    let raw_loc = match branch {
        Some(ref b) => format!("~/{} ({})", cwd, b),
        None => format!("~/{}", cwd),
    };
    let loc_txt = truncate_text(&raw_loc, avail_loc);

    let header_line = Line::from(vec![
        Span::styled(brand, Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{} ", loc_txt), Style::default().fg(TEXT_DIM)),
        Span::styled(sep, Style::default().fg(TEXT_DARK)),
        Span::styled(mode_tag, Style::default().fg(app.mode.color()).add_modifier(Modifier::BOLD)),
        Span::styled(perm_tag, Style::default().fg(TEXT_MUTED)),
    ]);

    let right_header = Line::from(vec![Span::styled(right_txt, Style::default().fg(TEXT_MUTED))]);

    f.render_widget(Paragraph::new(header_line), header_chunks[0]);
    f.render_widget(Paragraph::new(right_header).alignment(Alignment::Right), header_chunks[1]);

    // 2B. Framed Conversation Canvas + Clickable Copy-All Action Pill
    app.rendered_click_targets.clear();
    let pill = format!("[{}] ", i18n::tr(lang, TextKey::CopyAllLabel));
    let pill_w = pill.chars().count() as u16;
    let max_title_w = (chunks[1].width as usize).saturating_sub(pill_w as usize + 5).max(16);
    let raw_stream_title = format!(
        " {} · {}: {} ",
        i18n::tr(lang, TextKey::ConversationTitle),
        i18n::tr(lang, TextKey::SessionWord),
        SessionStore::display_name(&app.session.name)
    );
    let stream_title = format!("{} ", truncate_text(raw_stream_title.trim_end(), max_title_w));
    let mut stream_block = Block::default()
        .title(Span::styled(stream_title, Style::default().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_SUBTLE))
        .style(Style::default().bg(BG_CANVAS));

    if !app.messages.is_empty() && chunks[1].width > 36 {
        let all_payload = format_all_messages_for_copy(&app.messages);
        if !all_payload.is_empty() {
            let pill_start = chunks[1].x + chunks[1].width.saturating_sub(pill_w + 1);
            app.rendered_click_targets.push(ClickTarget {
                row: chunks[1].y,
                start_col: pill_start,
                end_col: pill_start + pill_w,
                action: ClickAction::CopyText(all_payload, "All messages"),
            });
            stream_block = stream_block.title_top(
                Line::from(Span::styled(
                    pill,
                    Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                ))
                .alignment(Alignment::Right),
            );
        }
    }

    let chat_inner = stream_block.inner(chunks[1]);
    f.render_widget(stream_block, chunks[1]);
    render_chat_stream(f, app, chat_inner);

    // 2C. Queue Strip
    if queue_height > 0 {
        if let Some(next_q) = app.prompt_queue.front() {
            let q_line = Line::from(vec![
                Span::styled(format!(" ⏳ Antrean ({}): ", app.prompt_queue.len()), Style::default().fg(ACCENT_ORANGE).add_modifier(Modifier::BOLD)),
                Span::styled(next_q.display_text.chars().take(60).collect::<String>(), Style::default().fg(TEXT_PRIMARY)),
                Span::styled("   [ctrl+f paksa · ctrl+k kosongkan]", Style::default().fg(TEXT_DIM)),
            ]);
            f.render_widget(Paragraph::new(q_line), chunks[2]);
        }
    }

    // 2C-2. Pending Media Attachment Strip
    if media_height > 0 {
        render_media_attachment_strip(f, app, chunks[3]);
    }

    // 2D. Docked Framed Composer
    let card_area = chunks[4];
    render_input_card(f, app, card_area);
    if has_no_blocking_modal(app) {
        let (_, at_matches) = app.get_matching_at_files();
        if !at_matches.is_empty() {
            render_at_suggestions(f, app, card_area, &at_matches);
        } else {
            render_slash_suggestions(f, app, card_area);
        }
    }

    // 2E. Contextual Shortcuts / Manuscript Progress Bar
    render_composer_status_bar(f, app, chunks[5]);

    // 2F. Error Notice (wrapped cleanly)
    if has_error {
        if let Some(err_msg) = &app.api_error {
            let err_line = Line::from(vec![
                Span::styled(err_msg, Style::default().fg(ERROR_RED)),
            ]);
            f.render_widget(Paragraph::new(err_line).wrap(Wrap { trim: true }), chunks[6]);
        }
    }
}

pub(crate) fn render_chat_stream(f: &mut Frame, app: &mut TuiApp, area: Rect) {
    let mut raw_rich_lines: Vec<Vec<RichSpan>> = Vec::new();
    let width = area.width.max(12) as usize;
    let divider_w = width.saturating_sub(6).min(76).max(20);
    let folio_divider = "─".repeat(divider_w);

    for msg in &app.messages {
        match msg.sender.as_str() {
            "User" => {
                raw_rich_lines.push(vec![
                    RichSpan {
                        text: "  ▸ Anda ".to_string(),
                        style: Style::default().fg(msg.mode_color).add_modifier(Modifier::BOLD),
                        action: None,
                    },
                    RichSpan {
                        text: format!("[{}] ", msg.mode_name),
                        style: Style::default().fg(msg.mode_color),
                        action: None,
                    },
                    RichSpan {
                        text: format!("· {}", msg.model_info),
                        style: Style::default().fg(TEXT_DIM),
                        action: None,
                    },
                ]);
                let user_max_w = width.saturating_sub(6);
                for u_line in msg.text.lines() {
                    let wrapped = wrap_words(u_line, user_max_w);
                    for w in wrapped {
                        raw_rich_lines.push(vec![
                            RichSpan { text: "    ".to_string(), style: Style::default(), action: None },
                            RichSpan {
                                text: w,
                                style: Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                                action: None,
                            },
                        ]);
                    }
                }
                raw_rich_lines.push(Vec::new());
            }
            "Lontar" => {
                let mut header_spans = vec![
                    RichSpan {
                        text: "  ◆ Lontar ".to_string(),
                        style: Style::default().fg(msg.mode_color).add_modifier(Modifier::BOLD),
                        action: None,
                    },
                    RichSpan {
                        text: format!("[{}]", msg.model_info),
                        style: Style::default().fg(TEXT_DIM),
                        action: None,
                    },
                ];
                if let Some(tok) = msg.tokens {
                    header_spans.push(RichSpan {
                        text: format!("  [~{} tok]", tok),
                        style: Style::default().fg(COLOR_STUDY),
                        action: None,
                    });
                }
                if !msg.text.trim().is_empty() && msg.text.trim() != "· interrupted" {
                    header_spans.push(RichSpan { text: "  ".to_string(), style: Style::default(), action: None });
                    header_spans.push(RichSpan {
                        text: "[Salin]".to_string(),
                        style: Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                        action: Some(ClickAction::CopyText(msg.text.clone(), "Jawaban Lontar")),
                    });
                }
                raw_rich_lines.push(header_spans);

                if let Some(ref reasoning) = msg.reasoning {
                    let trimmed = reasoning.trim();
                    if !trimmed.is_empty() {
                        raw_rich_lines.push(vec![RichSpan {
                            text: "    ◇ Penalaran:".to_string(),
                            style: Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
                            action: None,
                        }]);
                        let max_w = width.saturating_sub(10).max(16);
                        for r_line in trimmed.lines().take(18) {
                            for w in wrap_words(r_line, max_w) {
                                raw_rich_lines.push(vec![
                                    RichSpan { text: "      │ ".to_string(), style: Style::default().fg(BORDER_SUBTLE), action: None },
                                    RichSpan { text: w, style: Style::default().fg(TEXT_DIM), action: None },
                                ]);
                            }
                        }
                    }
                }

                let assistant_lines = render_assistant_markdown_rich(&msg.text, msg.mode_color, width);
                raw_rich_lines.extend(assistant_lines);
                raw_rich_lines.push(vec![
                    RichSpan { text: "  ".to_string(), style: Style::default(), action: None },
                    RichSpan { text: folio_divider.clone(), style: Style::default().fg(BORDER_SUBTLE), action: None },
                ]);
                raw_rich_lines.push(Vec::new());
            }
            "Tool" => {
                raw_rich_lines.push(vec![RichSpan {
                    text: "    ⚙ Alat Dijalankan".to_string(),
                    style: Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                    action: None,
                }]);
                let tool_max_w = width.saturating_sub(10).max(16);
                for line in msg.text.lines() {
                    for w in wrap_words(line, tool_max_w) {
                        let mut spans = vec![RichSpan {
                            text: "      │ ".to_string(),
                            style: Style::default().fg(BORDER_SUBTLE),
                            action: None,
                        }];
                        spans.extend(parse_inline_spans_with_actions(&w, Style::default().fg(TEXT_MUTED), HIGHLIGHT_PEACH));
                        raw_rich_lines.push(spans);
                    }
                }
                raw_rich_lines.push(Vec::new());
            }
            "Error" => {
                let err_max_w = width.saturating_sub(12).max(16);
                for (i, line) in msg.text.lines().enumerate() {
                    for (j, w) in wrap_words(line, err_max_w).iter().enumerate() {
                        let prefix = if i == 0 && j == 0 { "  ✖ Error: " } else { "           " };
                        raw_rich_lines.push(vec![RichSpan {
                            text: format!("{}{}", prefix, w),
                            style: Style::default().fg(ERROR_RED).add_modifier(Modifier::BOLD),
                            action: None,
                        }]);
                    }
                }
                raw_rich_lines.push(Vec::new());
            }
            _ => {
                let is_rich_system = msg.text.contains('\n')
                    || msg.text.contains("### ")
                    || msg.text.contains("**")
                    || msg.text.contains("https://")
                    || msg.text.contains("http://");
                if is_rich_system && msg.text.lines().count() > 2 {
                    raw_rich_lines.push(vec![RichSpan {
                        text: "  ℹ Panduan & Informasi".to_string(),
                        style: Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                        action: None,
                    }]);
                    let md_lines = render_assistant_markdown_rich(&msg.text, HIGHLIGHT_PEACH, width);
                    raw_rich_lines.extend(md_lines);
                    raw_rich_lines.push(vec![
                        RichSpan { text: "  ".to_string(), style: Style::default(), action: None },
                        RichSpan { text: folio_divider.clone(), style: Style::default().fg(BORDER_SUBTLE), action: None },
                    ]);
                    raw_rich_lines.push(Vec::new());
                } else {
                    let sys_max_w = width.saturating_sub(7).max(16);
                    for (i, line) in msg.text.lines().enumerate() {
                        for (j, w) in wrap_words(line, sys_max_w).iter().enumerate() {
                            let prefix = if i == 0 && j == 0 { "  ℹ " } else { "    " };
                            let mut spans = vec![RichSpan {
                                text: prefix.to_string(),
                                style: Style::default().fg(HIGHLIGHT_PEACH),
                                action: None,
                            }];
                            spans.extend(parse_inline_spans_with_actions(w, Style::default().fg(TEXT_MUTED), HIGHLIGHT_PEACH));
                            raw_rich_lines.push(spans);
                        }
                    }
                    raw_rich_lines.push(Vec::new());
                }
            }
        }
    }

    if app.is_loading {
        let lang = app.ui_lang();
        let elapsed_secs = app
            .loading_started_at
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0);
        let spinner_chars = ["◐", "◓", "◑", "◒"];
        let spin = spinner_chars[(app.spinner_frame / 2) % spinner_chars.len()];
        let hist_limit = app
            .progress_history
            .len()
            .saturating_sub(if app.progress_status.is_some() { 1 } else { 0 });
        let hist_start = hist_limit.saturating_sub(3);
        for step in &app.progress_history[hist_start..hist_limit] {
            raw_rich_lines.push(vec![
                RichSpan {
                    text: "    ↳ ".to_string(),
                    style: Style::default().fg(TEXT_DIM),
                    action: None,
                },
                RichSpan {
                    text: truncate_text(step, width.saturating_sub(8).max(16)),
                    style: Style::default().fg(TEXT_MUTED),
                    action: None,
                },
            ]);
        }
        let live_status = app
            .progress_status
            .as_deref()
            .unwrap_or_else(|| i18n::tr(lang, TextKey::WorkingDefault));
        raw_rich_lines.push(vec![
            RichSpan {
                text: "  ◆ Lontar ".to_string(),
                style: Style::default().fg(app.mode.color()).add_modifier(Modifier::BOLD),
                action: None,
            },
            RichSpan {
                text: format!("{} {} ({:.1}s)", spin, live_status, elapsed_secs),
                style: Style::default().fg(HIGHLIGHT_PEACH),
                action: None,
            },
        ]);
        if !app.streaming_reasoning.trim().is_empty() {
            raw_rich_lines.push(vec![RichSpan {
                text: "    ◇ Penalaran (live):".to_string(),
                style: Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
                action: None,
            }]);
            let max_w = width.saturating_sub(10).max(16);
            let lines_vec: Vec<&str> = app.streaming_reasoning.trim().lines().collect();
            let start = lines_vec.len().saturating_sub(6);
            for r_line in &lines_vec[start..] {
                for w in wrap_words(r_line, max_w) {
                    raw_rich_lines.push(vec![
                        RichSpan {
                            text: "      │ ".to_string(),
                            style: Style::default().fg(BORDER_SUBTLE),
                            action: None,
                        },
                        RichSpan {
                            text: w,
                            style: Style::default().fg(TEXT_DIM),
                            action: None,
                        },
                    ]);
                }
            }
        }
        if !app.streaming_text.trim().is_empty() {
            raw_rich_lines.extend(render_assistant_markdown_rich(
                &app.streaming_text,
                app.mode.color(),
                width,
            ));
        }
        raw_rich_lines.push(Vec::new());
    }

    // Pre-wrap every RichSpan line cleanly so visual row index === terminal row
    let mut visual_rows: Vec<Vec<RichSpan>> = Vec::new();
    for rline in raw_rich_lines {
        visual_rows.extend(wrap_rich_spans_to_width(rline, width));
    }

    let total_visual_lines = visual_rows.len();
    let viewport_height = area.height as usize;
    let max_scroll = total_visual_lines.saturating_sub(viewport_height);
    app.max_scroll = max_scroll;

    let scroll_y = max_scroll.saturating_sub(app.scroll_offset_from_bottom);
    app.rendered_chat_area = area;
    app.rendered_chat_scroll_y = scroll_y;
    app.rendered_visual_lines = visual_rows
        .iter()
        .map(|row| row.iter().map(|s| s.text.as_str()).collect::<String>())
        .collect();

    let norm_sel = match (app.selection_anchor, app.selection_cursor) {
        (Some(a), Some(b)) if a != b => Some(if a <= b { (a, b) } else { (b, a) }),
        _ => None,
    };

    let mut visible_lines: Vec<Line<'static>> = Vec::with_capacity(viewport_height);
    for (rel_y, row_spans) in visual_rows
        .iter()
        .enumerate()
        .skip(scroll_y)
        .take(viewport_height)
    {
        let screen_y = area.y + (rel_y - scroll_y) as u16;
        let mut col = 0usize;
        let mut out_spans: Vec<Span<'static>> = Vec::new();

        for rs in row_spans {
            let char_count = rs.text.chars().count();
            if let Some(ref action) = rs.action {
                app.rendered_click_targets.push(ClickTarget {
                    row: screen_y,
                    start_col: area.x + col as u16,
                    end_col: area.x + (col + char_count) as u16,
                    action: action.clone(),
                });
            }

            if let Some((s_start, s_end)) = norm_sel {
                for ch in rs.text.chars() {
                    let pos = (rel_y, col);
                    let in_sel = pos >= s_start && pos <= s_end;
                    let st = if in_sel {
                        Style::default().bg(HIGHLIGHT_PEACH).fg(Color::Black)
                    } else {
                        rs.style
                    };
                    out_spans.push(Span::styled(ch.to_string(), st));
                    col += 1;
                }
            } else {
                out_spans.push(Span::styled(rs.text.clone(), rs.style));
                col += char_count;
            }
        }

        visible_lines.push(Line::from(out_spans));
    }

    f.render_widget(Paragraph::new(visible_lines), area);
}
