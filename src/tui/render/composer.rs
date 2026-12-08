use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
    Frame,
};

use super::super::state::TuiApp;
use super::super::{
    BG_CANVAS, BG_CARD, BG_MODAL, BORDER_MODAL, HIGHLIGHT_PEACH, TEXT_DARK, TEXT_DIM, TEXT_MUTED,
    TEXT_PRIMARY,
};

pub(crate) fn render_media_attachment_strip(f: &mut Frame, app: &TuiApp, area: Rect) {
    if app.pending_media.is_empty() || area.height == 0 {
        return;
    }
    let mut spans = vec![Span::styled(
        format!(" 📎 Media ({}): ", app.pending_media.len()),
        Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
    )];
    for (idx, att) in app.pending_media.iter().take(4).enumerate() {
        let name = std::path::Path::new(&att.path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| att.path.clone());
        let extra = att
            .metadata
            .as_ref()
            .and_then(|m| {
                m.duration_secs
                    .map(|d| format!(" {:.1}s", d))
                    .or_else(|| match (m.width, m.height) {
                        (Some(w), Some(h)) => Some(format!(" {}x{}", w, h)),
                        _ => None,
                    })
            })
            .unwrap_or_default();
        if idx > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("[{} {}{}]", att.kind.icon(), name, extra),
            Style::default().fg(TEXT_PRIMARY).bg(BG_CARD),
        ));
    }
    if app.pending_media.len() > 4 {
        spans.push(Span::styled(
            format!(" +{} lagi", app.pending_media.len() - 4),
            Style::default().fg(TEXT_DIM),
        ));
    }
    spans.push(Span::styled("   ctrl+g preview", Style::default().fg(TEXT_DIM)));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

pub(crate) fn render_at_suggestions(f: &mut Frame, app: &TuiApp, card_area: Rect, matches: &[String]) {
    let max_visible = 6.min(matches.len());
    let popup_height = (max_visible + 2) as u16;
    if card_area.y < popup_height {
        return;
    }

    let popup_rect = Rect {
        x: card_area.x,
        y: card_area.y - popup_height,
        width: 76.min(card_area.width),
        height: popup_height,
    };

    f.render_widget(Clear, popup_rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(HIGHLIGHT_PEACH))
        .title(Span::styled(" @ /attach Pilih Berkas (↑/↓ · Tab/Enter sisipkan · Esc batal) ", Style::default().fg(TEXT_DIM)))
        .style(Style::default().bg(BG_MODAL));

    let inner = block.inner(popup_rect);
    f.render_widget(block, popup_rect);

    let sel = app.at_selected_index.min(matches.len().saturating_sub(1));
    let mut lines = Vec::new();
    for (idx, path) in matches.iter().take(max_visible).enumerate() {
        let is_sel = idx == sel;
        if is_sel {
            lines.push(Line::from(vec![
                Span::styled(" ▸ ", Style::default().fg(BG_CANVAS).bg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
                Span::styled(path.clone(), Style::default().fg(BG_CANVAS).bg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled("   ", Style::default().bg(BG_MODAL)),
                Span::styled(path.clone(), Style::default().fg(TEXT_PRIMARY).bg(BG_MODAL)),
            ]));
        }
    }
    f.render_widget(Paragraph::new(lines), inner);
}

// ── Floating Slash Command Suggestions Palette ───────────────────────────────
pub(crate) fn render_slash_suggestions(f: &mut Frame, app: &TuiApp, card_area: Rect) {
    let matches = app.get_matching_slash_commands();
    if matches.is_empty() {
        return;
    }

    let max_visible = 6.min(matches.len());
    let popup_height = (max_visible + 2) as u16;
    if card_area.y < popup_height {
        return;
    }

    let popup_y = card_area.y - popup_height;
    let popup_width = 72.min(card_area.width);
    let popup_rect = Rect {
        x: card_area.x,
        y: popup_y,
        width: popup_width,
        height: popup_height,
    };

    f.render_widget(Clear, popup_rect);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .title(Span::styled(" Commands (↑/↓ pilih · Tab/Enter lengkapi · Esc batal) ", Style::default().fg(TEXT_DIM)))
        .style(Style::default().bg(BG_MODAL));

    let inner = block.inner(popup_rect);
    f.render_widget(block, popup_rect);

    let sel = app.slash_selected_index.min(matches.len().saturating_sub(1));
    let start_idx = if sel >= max_visible {
        sel + 1 - max_visible
    } else {
        0
    };
    let end_idx = (start_idx + max_visible).min(matches.len());

    let mut lines = Vec::new();
    for (i, cmd) in matches[start_idx..end_idx].iter().enumerate() {
        let actual_idx = start_idx + i;
        let is_selected = actual_idx == sel;

        if is_selected {
            lines.push(Line::from(vec![
                Span::styled(" ▶ ", Style::default().fg(app.mode.color()).bg(BG_CARD).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{:<15}", cmd.name), Style::default().fg(Color::White).bg(BG_CARD).add_modifier(Modifier::BOLD)),
                Span::styled(format!(" {}", cmd.description), Style::default().fg(TEXT_PRIMARY).bg(BG_CARD)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled("   ", Style::default().bg(BG_MODAL)),
                Span::styled(format!("{:<15}", cmd.name), Style::default().fg(app.mode.color()).bg(BG_MODAL)),
                Span::styled(format!(" {}", cmd.description), Style::default().fg(TEXT_MUTED).bg(BG_MODAL)),
            ]));
        }
    }

    f.render_widget(Paragraph::new(lines), inner);
}

// ── Naskah Folio Framed Prompt Composer ───────────────────────────────────────
pub(crate) fn render_input_card(f: &mut Frame, app: &TuiApp, card_area: Rect) {
    let mode_color = app.mode.color();
    let perm = app.agent.effective_permission();

    f.render_widget(Clear, card_area);

    let title_label = if app.is_loading {
        format!(" Prompt [{}/{}] · Enter: antri · ^F: paksa ", app.mode.name(), perm.display_name())
    } else {
        format!(" Prompt [{} · {}] ", app.mode.name(), perm.display_name())
    };
    let composer_block = Block::default()
        .title(Span::styled(title_label, Style::default().fg(mode_color).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if app.is_loading { HIGHLIGHT_PEACH } else { mode_color }))
        .style(Style::default().bg(BG_CARD));

    let inner = composer_block.inner(card_area);
    f.render_widget(composer_block, card_area);
    if inner.height == 0 || inner.width < 8 {
        return;
    }

    let blink_on = (app.start_time.elapsed().as_millis() / 530) % 2 == 0;
    let prefix = " ❯ ";
    let prefix_w = 3usize;

    let (line_1, cursor_x) = if app.input.is_empty() {
        let placeholder = app.current_placeholder();
        let avail = (inner.width as usize).saturating_sub(prefix_w + 1);
        let ph_disp: String = placeholder.chars().take(avail).collect();
        let mut chars = ph_disp.chars();
        let first_char = chars.next().unwrap_or('K');
        let rest: String = chars.collect();

        let first_char_span = if blink_on {
            Span::styled(
                first_char.to_string(),
                Style::default().fg(BG_CANVAS).bg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                first_char.to_string(),
                Style::default().fg(TEXT_DIM).bg(BG_CARD),
            )
        };

        let spans = vec![
            Span::styled(prefix, Style::default().fg(HIGHLIGHT_PEACH).bg(BG_CARD).add_modifier(Modifier::BOLD)),
            first_char_span,
            Span::styled(rest, Style::default().fg(TEXT_DIM).bg(BG_CARD)),
        ];

        (Line::from(spans), inner.x + prefix_w as u16)
    } else {
        let display_input = if app.input.contains('\n') {
            app.input.replace('\n', " ↵ ")
        } else {
            app.input.clone()
        };

        let chars: Vec<char> = display_input.chars().collect();
        let newline_shift = app
            .input
            .chars()
            .take(app.cursor_position)
            .filter(|&c| c == '\n')
            .count()
            * 2;
        let cur_pos = (app.cursor_position + newline_shift).min(chars.len());
        let total_chars = chars.len();
        let avail_width = (inner.width as usize).saturating_sub(prefix_w + 2).max(10);

        let (view_start, view_end) = if total_chars <= avail_width {
            (0, total_chars)
        } else {
            let margin = 4.min(avail_width / 4);
            let start = if cur_pos < avail_width.saturating_sub(margin) {
                0
            } else {
                (cur_pos + margin + 1)
                    .saturating_sub(avail_width)
                    .min(total_chars.saturating_sub(avail_width))
            };
            let end = (start + avail_width).min(total_chars);
            (start, end)
        };

        let mut spans = vec![
            Span::styled(prefix, Style::default().fg(HIGHLIGHT_PEACH).bg(BG_CARD).add_modifier(Modifier::BOLD)),
        ];
        if view_start > 0 {
            spans.push(Span::styled("‹", Style::default().fg(TEXT_MUTED).bg(BG_CARD)));
        }

        let slice_chars = &chars[view_start..view_end];
        let slice_cur_pos = if cur_pos >= view_start && cur_pos <= view_end {
            cur_pos - view_start
        } else if cur_pos < view_start {
            0
        } else {
            slice_chars.len()
        };

        let before: String = slice_chars[..slice_cur_pos.min(slice_chars.len())].iter().collect();
        if !before.is_empty() {
            spans.push(Span::styled(before, Style::default().fg(TEXT_PRIMARY).bg(BG_CARD)));
        }

        if slice_cur_pos < slice_chars.len() {
            let under_cursor = slice_chars[slice_cur_pos].to_string();
            let cursor_span = if blink_on {
                Span::styled(
                    under_cursor,
                    Style::default().fg(BG_CANVAS).bg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(under_cursor, Style::default().fg(TEXT_PRIMARY).bg(BG_CARD))
            };
            spans.push(cursor_span);
            let after: String = slice_chars[slice_cur_pos + 1..].iter().collect();
            if !after.is_empty() {
                spans.push(Span::styled(after, Style::default().fg(TEXT_PRIMARY).bg(BG_CARD)));
            }
        } else {
            let cursor_span = if blink_on {
                Span::styled("█", Style::default().fg(HIGHLIGHT_PEACH).bg(BG_CARD))
            } else {
                Span::styled(" ", Style::default().bg(BG_CARD))
            };
            spans.push(cursor_span);
        }

        if view_end < total_chars {
            spans.push(Span::styled("›", Style::default().fg(TEXT_MUTED).bg(BG_CARD)));
        }

        let overflow_offset = if view_start > 0 { 1u16 } else { 0u16 };
        let cx = inner.x + prefix_w as u16 + overflow_offset + (slice_cur_pos as u16);
        (Line::from(spans), cx)
    };

    let mut lines = vec![line_1];
    if inner.height >= 2 {
        let (tier_badge, cost_badge) =
            super::super::provider_cost_badge(&app.active_provider, &app.active_model);
        let len_hint = format!(
            "{} chars  ·  {} [{}] ({} · {})",
            app.input.chars().count(),
            app.active_model,
            app.active_provider,
            tier_badge,
            cost_badge
        );
        lines.push(Line::from(Span::styled(format!("   {}", len_hint), Style::default().fg(TEXT_DARK).bg(BG_CARD))));
    }

    f.render_widget(Paragraph::new(lines).style(Style::default().bg(BG_CARD)), inner);
    if super::has_no_blocking_modal(app) {
        f.set_cursor_position((cursor_x.min(inner.x + inner.width.saturating_sub(1)), inner.y));
    }
}
