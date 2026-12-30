use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph},
    Frame,
};
use std::path::Path;

use crate::config::{PermissionMode, SkillActivation};
use crate::diff::DiffLineKind;
use crate::i18n::{self, TextKey, UiLang};
use crate::router::SUPPORTED_PROVIDERS;
use crate::session::SessionStore;

use super::super::clipboard::truncate_text;
use super::super::state::TuiApp;
use super::super::{
    ACCENT_ORANGE, ACCENT_PURPLE, BG_CARD, BG_MODAL, BORDER_MODAL, BORDER_SUBTLE, COLOR_BUILD,
    COLOR_STUDY, ERROR_RED, HIGHLIGHT_PEACH, TEXT_DARK, TEXT_DIM, TEXT_MUTED, TEXT_PRIMARY,
};

pub(crate) fn render_commands_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_width = 58.min(area.width.saturating_sub(4));
    let modal_height = 20.min(area.height.saturating_sub(2));
    let modal_x = (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = (area.height.saturating_sub(modal_height)) / 2;

    let modal_rect = Rect {
        x: area.x + modal_x,
        y: area.y + modal_y,
        width: modal_width,
        height: modal_height,
    };

    f.render_widget(Clear, modal_rect);

    let modal_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_MODAL));

    let inner = modal_block.inner(modal_rect);
    f.render_widget(modal_block, modal_rect);

    let inner_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Length(1), // Spacer
            Constraint::Length(1), // Search
            Constraint::Length(1), // Spacer
            Constraint::Min(6),    // Scrollable List
        ])
        .split(inner);

    // Header: Commands | esc
    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(inner_chunks[0]);

    f.render_widget(Paragraph::new(Line::from(Span::styled("Commands", Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)))), header_chunks[0]);
    f.render_widget(Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM)))).alignment(Alignment::Right), header_chunks[1]);

    // Search bar with cursor
    let search_line = if app.command_search.is_empty() {
        Line::from(vec![
            Span::styled("S", Style::default().fg(Color::Black).bg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("earch", Style::default().fg(TEXT_DIM)),
        ])
    } else {
        Line::from(Span::styled(&app.command_search, Style::default().fg(TEXT_PRIMARY)))
    };
    f.render_widget(Paragraph::new(search_line), inner_chunks[2]);

    // Scrollable items
    let filtered = app.get_filtered_palette();
    let visible_window_size = 7;
    let start_idx = app.palette_scroll_offset;
    let end_idx = (start_idx + visible_window_size).min(filtered.len());

    let mut list_items = Vec::new();
    let mut current_group = "";

    for (idx, item) in filtered.iter().enumerate().skip(start_idx).take(end_idx - start_idx) {
        if item.group != current_group {
            current_group = item.group;
            list_items.push(ListItem::new(Line::from(Span::styled(current_group, Style::default().fg(ACCENT_PURPLE)))));
        }

        let is_selected = idx == app.selected_command_index;
        let item_width = inner_chunks[4].width as usize;
        let label = item.name;
        let shortcut = item.shortcut;
        let label_len = label.chars().count();
        let shortcut_len = shortcut.chars().count();
        let pad = item_width.saturating_sub(label_len + shortcut_len + 3);

        if is_selected {
            let full_row = format!(
                " {:<label_w$}{:>shortcut_w$} ",
                label,
                shortcut,
                label_w = item_width.saturating_sub(shortcut_len + 3),
                shortcut_w = shortcut_len
            );
            list_items.push(ListItem::new(Line::from(Span::styled(
                full_row,
                Style::default().bg(HIGHLIGHT_PEACH).fg(Color::Black).add_modifier(Modifier::BOLD),
            ))));
        } else {
            list_items.push(ListItem::new(Line::from(vec![
                Span::raw(" "),
                Span::styled(label, Style::default().fg(TEXT_PRIMARY)),
                Span::raw(" ".repeat(pad)),
                Span::styled(shortcut, Style::default().fg(TEXT_DIM)),
                Span::raw(" "),
            ])));
        }
    }

    f.render_widget(List::new(list_items), inner_chunks[4]);
}

// ── 4. Dedicated Select Model Modal (Point 4 - Image 4 Replica) ─────────────
pub(crate) fn render_models_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_width = 66.min(area.width.saturating_sub(4));
    let modal_height = 21.min(area.height.saturating_sub(2));
    let modal_x = (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = (area.height.saturating_sub(modal_height)) / 2;

    let modal_rect = Rect {
        x: area.x + modal_x,
        y: area.y + modal_y,
        width: modal_width,
        height: modal_height,
    };

    f.render_widget(Clear, modal_rect);

    let modal_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_MODAL));

    let inner = modal_block.inner(modal_rect);
    f.render_widget(modal_block, modal_rect);

    let inner_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Length(1), // Spacer
            Constraint::Length(1), // Search
            Constraint::Length(1), // Spacer
            Constraint::Min(8),    // Models list
            Constraint::Length(1), // Footer actions
        ])
        .split(inner);

    // Header: Select model | esc
    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(inner_chunks[0]);

    f.render_widget(Paragraph::new(Line::from(Span::styled("Select model", Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)))), header_chunks[0]);
    f.render_widget(Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM)))).alignment(Alignment::Right), header_chunks[1]);

    // Search bar with cursor
    let search_line = if app.model_search.is_empty() {
        Line::from(vec![
            Span::styled("S", Style::default().fg(Color::Black).bg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("earch", Style::default().fg(TEXT_DIM)),
        ])
    } else {
        Line::from(Span::styled(&app.model_search, Style::default().fg(TEXT_PRIMARY)))
    };
    f.render_widget(Paragraph::new(search_line), inner_chunks[2]);

    // Scrollable models
    let filtered = app.get_filtered_models();
    let visible_window_size = 8;
    let start_idx = app.model_scroll_offset;
    let end_idx = (start_idx + visible_window_size).min(filtered.len());

    let mut list_items = Vec::new();
    let mut current_group = "";

    for (idx, item) in filtered.iter().enumerate().skip(start_idx).take(end_idx - start_idx) {
        if item.group.as_str() != current_group {
            current_group = item.group.as_str();
            list_items.push(ListItem::new(Line::from(Span::styled(current_group, Style::default().fg(ACCENT_PURPLE)))));
        }

        let is_selected = idx == app.selected_model_index;
        let item_width = inner_chunks[4].width as usize;
        let tag = item.tag.as_str();
        let tag_chars = tag.chars().count();
        let max_label_w = item_width.saturating_sub(tag_chars + 4);
        let name_label_full = format!("{} {}", item.name, item.provider_id);
        let name_label_chars = name_label_full.chars().count();
        let name_label = if name_label_chars > max_label_w && max_label_w > 1 {
            let mut s: String = name_label_full.chars().take(max_label_w - 1).collect();
            s.push('…');
            s
        } else {
            name_label_full
        };
        let label_chars = name_label.chars().count();
        let pad = max_label_w.saturating_sub(label_chars) + 1;
        let tag_color = if tag == "● Active" || tag == "● Ready" {
            COLOR_STUDY
        } else if tag == "⚠ Habis" || tag == "⚠ Gangguan" {
            ACCENT_ORANGE
        } else if tag == "✖ 404" || tag == "✖ Key" {
            ERROR_RED
        } else {
            TEXT_DIM
        };

        if is_selected {
            let row = format!(" {}{}{} ", name_label, " ".repeat(pad), tag);
            list_items.push(ListItem::new(Line::from(Span::styled(
                row,
                Style::default().bg(HIGHLIGHT_PEACH).fg(Color::Black).add_modifier(Modifier::BOLD),
            ))));
        } else {
            let mut line_spans = vec![Span::raw(" ")];
            if name_label_chars <= max_label_w || max_label_w <= 1 {
                line_spans.push(Span::styled(&item.name, Style::default().fg(TEXT_PRIMARY)));
                line_spans.push(Span::raw(" "));
                line_spans.push(Span::styled(&item.provider_id, Style::default().fg(TEXT_DIM)));
            } else {
                let primary_len = item.name.chars().count().min(label_chars);
                let primary_part: String = name_label.chars().take(primary_len).collect();
                let rest_part: String = name_label.chars().skip(primary_len).collect();
                line_spans.push(Span::styled(primary_part, Style::default().fg(TEXT_PRIMARY)));
                line_spans.push(Span::styled(rest_part, Style::default().fg(TEXT_DIM)));
            }
            line_spans.push(Span::raw(" ".repeat(pad)));
            line_spans.push(Span::styled(tag, Style::default().fg(tag_color)));
            line_spans.push(Span::raw(" "));
            list_items.push(ListItem::new(Line::from(line_spans)));
        }
    }

    f.render_widget(List::new(list_items), inner_chunks[4]);

    // Footer actions
    let footer_line = Line::from(vec![
        Span::styled("Connect ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled("ctrl+a   ", Style::default().fg(TEXT_DIM)),
        Span::styled("Sync ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled("ctrl+r   ", Style::default().fg(TEXT_DIM)),
        Span::styled("Hapus Koneksi/Model ", Style::default().fg(ERROR_RED)),
        Span::styled("ctrl+d / del", Style::default().fg(TEXT_DIM)),
    ]);
    f.render_widget(Paragraph::new(footer_line), inner_chunks[5]);

    if let Some(ref confirm) = app.pending_model_delete {
        let cw = 62.min(area.width.saturating_sub(6)).max(38);
        let ch = 9.min(area.height.saturating_sub(4));
        let cx = area.x + (area.width.saturating_sub(cw)) / 2;
        let cy = area.y + (area.height.saturating_sub(ch)) / 2;
        let c_rect = Rect::new(cx, cy, cw, ch);

        f.render_widget(Clear, c_rect);
        let title = if confirm.delete_connection {
            " Konfirmasi Hapus Koneksi API "
        } else {
            " Konfirmasi Hapus Model AI "
        };
        let c_block = Block::default()
            .title(Span::styled(
                title,
                Style::default().fg(ERROR_RED).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(ERROR_RED))
            .style(Style::default().bg(BG_MODAL));
        let c_inner = c_block.inner(c_rect);
        f.render_widget(c_block, c_rect);

        let max_w = (cw as usize).saturating_sub(6).max(16);
        let mut c_lines: Vec<Line<'static>> = vec![Line::from("")];
        if confirm.delete_connection {
            c_lines.push(Line::from(vec![
                Span::styled(" Hapus koneksi API: ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(
                    truncate_text(&confirm.provider_id, max_w),
                    Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                ),
            ]));
            c_lines.push(Line::from(Span::styled(
                " Menghapus API key, custom URL & cache model provider ini.",
                Style::default().fg(TEXT_DIM),
            )));
        } else {
            c_lines.push(Line::from(vec![
                Span::styled(" Hapus model: ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(
                    truncate_text(&format!("{} ({})", confirm.model_id, confirm.provider_id), max_w),
                    Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                ),
            ]));
            c_lines.push(Line::from(Span::styled(
                " Menghapus model dari daftar/recent (API key tetap tersimpan).",
                Style::default().fg(TEXT_DIM),
            )));
        }
        c_lines.push(Line::from(""));
        c_lines.push(Line::from(vec![
            Span::styled(" [y/Enter] ", Style::default().fg(ERROR_RED).add_modifier(Modifier::BOLD)),
            Span::styled("Hapus  ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled("[Tab] ", Style::default().fg(COLOR_BUILD).add_modifier(Modifier::BOLD)),
            Span::styled(
                if confirm.delete_connection { "Mode: Model  " } else { "Mode: Koneksi  " },
                Style::default().fg(TEXT_MUTED),
            ),
            Span::styled("[n/Esc] ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
            Span::styled("Batal", Style::default().fg(TEXT_PRIMARY)),
        ]));
        f.render_widget(Paragraph::new(c_lines), c_inner);
    }
}

// ── 5. Dedicated Sessions Modal (Switch + Batch Checkbox + Single/Batch Delete Confirm) ──
pub(crate) fn render_sessions_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_width = 76.min(area.width.saturating_sub(4)).max(44);
    let modal_height = 22.min(area.height.saturating_sub(2)).max(14);
    let modal_x = (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = (area.height.saturating_sub(modal_height)) / 2;

    let modal_rect = Rect {
        x: area.x + modal_x,
        y: area.y + modal_y,
        width: modal_width,
        height: modal_height,
    };

    f.render_widget(Clear, modal_rect);

    let modal_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_MODAL));

    let inner = modal_block.inner(modal_rect);
    f.render_widget(modal_block, modal_rect);

    let inner_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Length(1), // Spacer
            Constraint::Length(1), // Search
            Constraint::Length(1), // Spacer
            Constraint::Min(8),    // Sessions list
            Constraint::Length(1), // Footer actions
        ])
        .split(inner);

    // Header: Sessions (+ batch count) | esc
    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(75), Constraint::Percentage(25)])
        .split(inner_chunks[0]);

    let batch_count = app.batch_selected_session_ids.len();
    let mut title_spans = vec![Span::styled(
        "Sessions",
        Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
    )];
    if batch_count > 0 {
        title_spans.push(Span::styled(
            format!("  · {} dipilih", batch_count),
            Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
        ));
    }
    f.render_widget(Paragraph::new(Line::from(title_spans)), header_chunks[0]);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM)))).alignment(Alignment::Right),
        header_chunks[1],
    );

    // Search bar
    let search_line = if app.session_search.is_empty() {
        Line::from(vec![
            Span::styled("S", Style::default().fg(Color::Black).bg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("earch", Style::default().fg(TEXT_DIM)),
        ])
    } else {
        Line::from(Span::styled(&app.session_search, Style::default().fg(TEXT_PRIMARY)))
    };
    f.render_widget(Paragraph::new(search_line), inner_chunks[2]);

    // Scrollable sessions
    let filtered = app.get_filtered_sessions();
    let visible_window_size = 8;
    let start_idx = app.session_scroll_offset;
    let end_idx = (start_idx + visible_window_size).min(filtered.len());

    let mut list_items = Vec::new();
    let now = chrono::Utc::now();

    if filtered.is_empty() {
        list_items.push(ListItem::new(Line::from(Span::styled(
            "Tidak ada sesi yang cocok.",
            Style::default().fg(TEXT_DIM),
        ))));
    } else {
        list_items.push(ListItem::new(Line::from(Span::styled(
            "Daftar Sesi (Space = pilih batch)",
            Style::default().fg(ACCENT_PURPLE),
        ))));

        for (idx, sess) in filtered.iter().enumerate().skip(start_idx).take(end_idx - start_idx) {
            let is_cursor = idx == app.selected_session_index;
            let is_active = sess.id == app.session.id;
            let is_checked = app.batch_selected_session_ids.contains(&sess.id);

            let check_mark = if is_checked { "[✓] " } else { "[ ] " };
            let bullet = if is_active { "● " } else { "  " };
            let pin_tag = if sess.pinned { "[PIN] " } else { "" };
            let display_title = format!("{}{}", pin_tag, SessionStore::display_name(&sess.name));
            let is_placeholder = SessionStore::is_unnamed_or_code(&sess.name);

            let time_str = if sess.updated_at.date_naive() == now.date_naive() {
                sess.updated_at.format("%H:%M").to_string()
            } else {
                sess.updated_at.format("%Y-%m-%d").to_string()
            };

            let item_width = inner_chunks[4].width as usize;
            let right_meta = format!("{} ({} msg)", time_str, sess.message_count);
            let right_chars = right_meta.chars().count();
            let prefix_chars = check_mark.chars().count() + bullet.chars().count();
            let max_title_w = item_width.saturating_sub(prefix_chars + right_chars + 4);
            let shown_title = truncate_text(&display_title, max_title_w.max(8));
            let title_chars = shown_title.chars().count();
            let pad = item_width.saturating_sub(prefix_chars + title_chars + right_chars + 2);

            if is_cursor {
                let row = format!(" {}{}{}{}{} ", check_mark, bullet, shown_title, " ".repeat(pad), right_meta);
                list_items.push(ListItem::new(Line::from(Span::styled(
                    row,
                    Style::default().bg(HIGHLIGHT_PEACH).fg(Color::Black).add_modifier(Modifier::BOLD),
                ))));
            } else {
                let check_color = if is_checked { COLOR_STUDY } else { TEXT_DIM };
                let title_color = if is_placeholder { TEXT_DIM } else { TEXT_PRIMARY };
                list_items.push(ListItem::new(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(check_mark, Style::default().fg(check_color)),
                    Span::styled(bullet, Style::default().fg(COLOR_BUILD)),
                    Span::styled(shown_title, Style::default().fg(title_color)),
                    Span::raw(" ".repeat(pad)),
                    Span::styled(right_meta, Style::default().fg(TEXT_DIM)),
                    Span::raw(" "),
                ])));
            }
        }
    }

    f.render_widget(List::new(list_items), inner_chunks[4]);

    let footer_line = Line::from(vec![
        Span::styled("space ", Style::default().fg(HIGHLIGHT_PEACH)),
        Span::styled("pilih   ", Style::default().fg(TEXT_DIM)),
        Span::styled("ctrl+a ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled("semua   ", Style::default().fg(TEXT_DIM)),
        Span::styled("ctrl+d / del ", Style::default().fg(ERROR_RED)),
        Span::styled("hapus   ", Style::default().fg(TEXT_DIM)),
        Span::styled("enter ", Style::default().fg(COLOR_STUDY)),
        Span::styled("buka   ", Style::default().fg(TEXT_DIM)),
        Span::styled("ctrl+n ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled("baru", Style::default().fg(TEXT_DIM)),
    ]);
    f.render_widget(Paragraph::new(footer_line), inner_chunks[5]);

    // Confirmation dialog overlay for single OR batch deletion
    if let Some(ref confirm) = app.pending_session_delete {
        let cw = 58.min(area.width.saturating_sub(6)).max(34);
        let ch = if confirm.is_batch { 10 } else { 8 }.min(area.height.saturating_sub(4));
        let cx = area.x + (area.width.saturating_sub(cw)) / 2;
        let cy = area.y + (area.height.saturating_sub(ch)) / 2;
        let c_rect = Rect::new(cx, cy, cw, ch);

        f.render_widget(Clear, c_rect);
        let c_block = Block::default()
            .title(Span::styled(
                if confirm.is_batch { " Konfirmasi Hapus Batch " } else { " Konfirmasi Hapus Sesi " },
                Style::default().fg(ERROR_RED).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(ERROR_RED))
            .style(Style::default().bg(BG_MODAL));
        let c_inner = c_block.inner(c_rect);
        f.render_widget(c_block, c_rect);

        let mut c_lines: Vec<Line<'static>> = Vec::new();
        c_lines.push(Line::from(""));
        if confirm.is_batch {
            c_lines.push(Line::from(vec![
                Span::styled(
                    format!(" Hapus {} sesi terpilih secara permanen?", confirm.ids.len()),
                    Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                ),
            ]));
            for preview_name in confirm.names.iter().take(3) {
                c_lines.push(Line::from(vec![
                    Span::styled("  • ", Style::default().fg(HIGHLIGHT_PEACH)),
                    Span::styled(truncate_text(preview_name, (cw as usize).saturating_sub(8)), Style::default().fg(TEXT_MUTED)),
                ]));
            }
            if confirm.names.len() > 3 {
                c_lines.push(Line::from(Span::styled(
                    format!("  ... dan {} sesi lainnya", confirm.names.len() - 3),
                    Style::default().fg(TEXT_DIM),
                )));
            }
        } else {
            let single_name = confirm.names.first().map(|s| s.as_str()).unwrap_or("(Sesi)");
            c_lines.push(Line::from(vec![
                Span::styled(" Hapus sesi: ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(
                    truncate_text(single_name, (cw as usize).saturating_sub(16)),
                    Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
                ),
                Span::styled("?", Style::default().fg(TEXT_PRIMARY)),
            ]));
            c_lines.push(Line::from(Span::styled(
                " Tindakan ini tidak bisa dibatalkan.",
                Style::default().fg(TEXT_DIM),
            )));
        }
        c_lines.push(Line::from(""));
        c_lines.push(Line::from(vec![
            Span::styled(" [y / Enter] ", Style::default().fg(ERROR_RED).add_modifier(Modifier::BOLD)),
            Span::styled("Ya, Hapus    ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled("[n / Esc] ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
            Span::styled("Batal", Style::default().fg(TEXT_PRIMARY)),
        ]));

        f.render_widget(Paragraph::new(c_lines), c_inner);
    }
}

// ── 6. Sources & Tasks Modal (Ctrl+T) ───────────────────────────────────────
pub(crate) fn render_sources_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_width = 64.min(area.width.saturating_sub(4));
    let modal_height = 20.min(area.height.saturating_sub(2));
    let modal_x = (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = (area.height.saturating_sub(modal_height)) / 2;

    let modal_rect = Rect {
        x: area.x + modal_x,
        y: area.y + modal_y,
        width: modal_width,
        height: modal_height,
    };

    f.render_widget(Clear, modal_rect);

    let modal_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_MODAL));

    let inner = modal_block.inner(modal_rect);
    f.render_widget(modal_block, modal_rect);

    let inner_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Length(1), // Spacer
            Constraint::Length(7), // Grounded Sources
            Constraint::Length(1), // Divider
            Constraint::Min(6),    // Tasks
        ])
        .split(inner);

    // Header
    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(inner_chunks[0]);

    f.render_widget(Paragraph::new(Line::from(Span::styled("Grounded Sources & Tasklist", Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)))), header_chunks[0]);
    f.render_widget(Paragraph::new(Line::from(Span::styled("esc / ctrl+t", Style::default().fg(TEXT_DIM)))).alignment(Alignment::Right), header_chunks[1]);

    // Grounded Documents List
    let doc_items: Vec<ListItem> = if app.grounded_docs.is_empty() {
        vec![
            ListItem::new(Line::from(Span::styled("Belum ada dokumen yang di-ingest.", Style::default().fg(TEXT_DIM)))),
            ListItem::new(Line::from(Span::styled("Gunakan: /context add <path_file>", Style::default().fg(COLOR_STUDY)))),
        ]
    } else {
        app.grounded_docs.iter().map(|(path, _ftype, chunks)| {
            let name = Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
            ListItem::new(Line::from(vec![
                Span::styled("📄 ", Style::default().fg(TEXT_DIM)),
                Span::styled(name, Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!(" ({} chunks)", chunks), Style::default().fg(TEXT_DIM)),
            ]))
        }).collect()
    };
    f.render_widget(List::new(doc_items).block(Block::default().title(" 📚 NotebookLM Documents ").borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(BORDER_SUBTLE))), inner_chunks[2]);

    // Task Checklist
    let task_items: Vec<ListItem> = app.tasklist.iter().map(|(done, text)| {
        let icon = if *done { "✔ " } else { "○ " };
        let style = if *done { Style::default().fg(COLOR_STUDY) } else { Style::default().fg(TEXT_DIM) };
        ListItem::new(Line::from(vec![
            Span::styled(icon, style),
            Span::styled(text.clone(), if *done { Style::default().fg(TEXT_DIM) } else { Style::default().fg(TEXT_PRIMARY) }),
        ]))
    }).collect();
    f.render_widget(List::new(task_items).block(Block::default().title(" 📋 Kiro Task Roadmap ").borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(BORDER_SUBTLE))), inner_chunks[4]);
}

// ── 6B. Connect Provider Modal (OpenCode DialogIntegration parity) ─────────
pub(crate) fn render_connect_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_width = 62.min(area.width.saturating_sub(4));
    let modal_height = 10.min(area.height.saturating_sub(2));
    let modal_x = (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = (area.height.saturating_sub(modal_height)) / 2;

    let modal_rect = Rect {
        x: area.x + modal_x,
        y: area.y + modal_y,
        width: modal_width,
        height: modal_height,
    };

    f.render_widget(Clear, modal_rect);

    let modal_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_MODAL));

    let inner = modal_block.inner(modal_rect);
    f.render_widget(modal_block, modal_rect);

    let inner_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Title
            Constraint::Length(1), // Subtitle
            Constraint::Length(3), // Input box
            Constraint::Length(1), // Hint
            Constraint::Length(1), // Footer actions
        ])
        .split(inner);

    // Title: Connect <Provider>
    let title = Line::from(vec![
        Span::styled(format!("Connect Provider: {}", app.connect_provider_id.to_uppercase()), Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)),
    ]);
    f.render_widget(Paragraph::new(title), inner_chunks[0]);

    // Subtitle
    let model_display = if !app.connect_model_id.is_empty() {
        format!("Model: {} • 1 API Key berlaku untuk semua model {}", app.connect_model_id, app.connect_provider_id)
    } else {
        format!("1 API Key berlaku untuk seluruh model provider {}", app.connect_provider_id)
    };
    let subtitle = Line::from(vec![
        Span::styled(model_display, Style::default().fg(COLOR_STUDY)),
    ]);
    f.render_widget(Paragraph::new(subtitle), inner_chunks[1]);

    // Input Box (Card style)
    let masked_len = app.connect_api_key_input.chars().count();
    let display_key = if masked_len == 0 {
        "Paste or type API Key (sk-...)...".to_string()
    } else if masked_len <= 8 {
        "*".repeat(masked_len)
    } else {
        let head: String = app.connect_api_key_input.chars().take(4).collect();
        format!("{}...{}", head, "*".repeat(masked_len.saturating_sub(4)))
    };

    let input_para = Paragraph::new(Line::from(vec![
        Span::styled("  ", Style::default()),
        Span::styled(display_key, if masked_len == 0 { Style::default().fg(TEXT_DARK) } else { Style::default().fg(COLOR_BUILD) }),
    ]))
    .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(BORDER_SUBTLE)).style(Style::default().bg(BG_CARD)));
    f.render_widget(input_para, inner_chunks[2]);

    // Hint / Tip
    let hint_line = Line::from(vec![
        Span::styled("💡 Tip: ", Style::default().fg(HIGHLIGHT_PEACH)),
        Span::styled("Gunakan /models fetch untuk auto-detect model terbaru dari API", Style::default().fg(TEXT_DIM)),
    ]);
    f.render_widget(Paragraph::new(hint_line), inner_chunks[3]);

    // Footer actions
    let footer_line = Line::from(vec![
        Span::styled("enter ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled("connect    ", Style::default().fg(TEXT_DIM)),
        Span::styled("esc ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled("cancel", Style::default().fg(TEXT_DIM)),
    ]);
    f.render_widget(Paragraph::new(footer_line).alignment(Alignment::Right), inner_chunks[4]);
}

fn wrap_diff_line(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 || text.is_empty() {
        return vec![text.to_string()];
    }
    let chars: Vec<char> = text.chars().collect();
    chars
        .chunks(max_width)
        .map(|chunk| chunk.iter().collect::<String>())
        .collect()
}

// ── 6C. HITL Confirmation & Diff Preview Modal ───────────────────────────────
pub(crate) fn render_confirm_modal(f: &mut Frame, app: &mut TuiApp, area: Rect) {
    let Some(confirm) = app.pending_confirm.as_mut() else {
        return;
    };

    let modal_width = 90.min(area.width.saturating_sub(4));
    let modal_height = 24.min(area.height.saturating_sub(4));
    if modal_width < 20 || modal_height < 10 {
        return;
    }
    let modal_x = (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = (area.height.saturating_sub(modal_height)) / 2;

    let modal_rect = Rect {
        x: area.x + modal_x,
        y: area.y + modal_y,
        width: modal_width,
        height: modal_height,
    };

    f.render_widget(Clear, modal_rect);

    let modal_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(HIGHLIGHT_PEACH))
        .style(Style::default().bg(BG_MODAL));

    let inner = modal_block.inner(modal_rect);
    f.render_widget(modal_block, modal_rect);

    let inner_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Length(1), // Summary
            Constraint::Min(4),    // Diff / Preview Box
            Constraint::Length(1), // Footer controls
        ])
        .split(inner);

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(70), Constraint::Percentage(30)])
        .split(inner_chunks[0]);

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "⚡ Konfirmasi Perubahan (HITL)",
            Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
        ))),
        header_chunks[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("[Y/n]  esc tolak", Style::default().fg(TEXT_DIM))))
            .alignment(Alignment::Right),
        header_chunks[1],
    );

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!("{} ", confirm.request.tool_name),
                Style::default().fg(COLOR_BUILD).add_modifier(Modifier::BOLD),
            ),
            Span::styled(&confirm.request.summary, Style::default().fg(TEXT_PRIMARY)),
        ])),
        inner_chunks[1],
    );

    let preview_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_SUBTLE))
        .style(Style::default().bg(BG_CARD));
    let preview_inner = preview_block.inner(inner_chunks[2]);
    f.render_widget(preview_block, inner_chunks[2]);

    let wrap_width = (preview_inner.width as usize).saturating_sub(2).max(12);
    let mut rendered_lines: Vec<Line<'static>> = Vec::new();
    for entry in &confirm.request.diff_lines {
        let style = match entry.kind {
            DiffLineKind::Header | DiffLineKind::Hunk | DiffLineKind::Footer => {
                Style::default().fg(COLOR_BUILD).add_modifier(Modifier::BOLD)
            }
            DiffLineKind::Add => Style::default().fg(COLOR_STUDY),
            DiffLineKind::Delete => Style::default().fg(Color::Rgb(248, 113, 113)),
            DiffLineKind::Context => Style::default().fg(TEXT_DIM),
            DiffLineKind::Info => Style::default().fg(TEXT_PRIMARY),
        };
        for chunk in wrap_diff_line(&entry.text, wrap_width) {
            rendered_lines.push(Line::from(vec![
                Span::raw(" "),
                Span::styled(chunk, style),
            ]));
        }
    }
    if rendered_lines.is_empty() {
        rendered_lines.push(Line::from(Span::styled(
            " (Tidak ada preview tambahan)",
            Style::default().fg(TEXT_DIM),
        )));
    }

    let visible_h = preview_inner.height as usize;
    confirm.max_scroll = rendered_lines.len().saturating_sub(visible_h);
    confirm.scroll_offset = confirm.scroll_offset.min(confirm.max_scroll);

    let visible_slice: Vec<Line<'static>> = rendered_lines
        .into_iter()
        .skip(confirm.scroll_offset)
        .take(visible_h)
        .collect();
    f.render_widget(Paragraph::new(visible_slice), preview_inner);

    let footer_line = Line::from(vec![
        Span::styled("y / enter ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
        Span::styled("Terapkan    ", Style::default().fg(TEXT_DIM)),
        Span::styled("n / esc ", Style::default().fg(Color::Rgb(248, 113, 113)).add_modifier(Modifier::BOLD)),
        Span::styled("Batalkan    ", Style::default().fg(TEXT_DIM)),
        Span::styled("↑/↓ ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled(
            format!("Scroll ({}/{})", confirm.scroll_offset + 1, confirm.max_scroll + 1),
            Style::default().fg(TEXT_DIM),
        ),
    ]);
    f.render_widget(Paragraph::new(footer_line).alignment(Alignment::Right), inner_chunks[3]);
}

pub(crate) fn render_permissions_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_w = 68.min(area.width.saturating_sub(4)).max(36);
    let modal_h = 18.min(area.height.saturating_sub(4)).max(12);
    let x = (area.width.saturating_sub(modal_w)) / 2;
    let y = (area.height.saturating_sub(modal_h)) / 2;
    let modal_area = Rect::new(x, y, modal_w, modal_h);

    f.render_widget(Clear, modal_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(HIGHLIGHT_PEACH))
        .style(Style::default().bg(BG_MODAL));
    let inner = block.inner(modal_area);
    f.render_widget(block, modal_area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .margin(1)
        .split(inner);

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(20), Constraint::Length(6)])
        .split(chunks[0]);

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Local Permissions",
            Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
        ))),
        header_chunks[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM)))).alignment(Alignment::Right),
        header_chunks[1],
    );

    let active_perm = app.agent.effective_permission();
    let all_perms = PermissionMode::all();
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (idx, perm) in all_perms.iter().enumerate() {
        let is_selected = idx == app.selected_permission_index;
        let is_active = *perm == active_perm;

        let icon = match perm {
            PermissionMode::RequestReview => "◎",
            PermissionMode::Default => "◈",
            PermissionMode::Auto => "◆",
            PermissionMode::Turbo => "⚡",
        };

        let title_style = if is_selected {
            Style::default().bg(HIGHLIGHT_PEACH).fg(Color::Black).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)
        };

        let mut row1 = vec![
            Span::styled(format!(" {} {} ", icon, perm.display_name()), title_style),
        ];
        if *perm == PermissionMode::Default {
            row1.push(Span::styled(" [Default]", Style::default().fg(TEXT_DIM)));
        }
        if is_active {
            row1.push(Span::styled("   ✔ Aktif", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)));
        }
        lines.push(Line::from(row1));
        lines.push(Line::from(vec![
            Span::raw("   "),
            Span::styled(perm.description(), Style::default().fg(TEXT_MUTED)),
        ]));
        if idx + 1 < all_perms.len() {
            lines.push(Line::from(""));
        }
    }

    f.render_widget(Paragraph::new(lines), chunks[2]);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("↑/↓ ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("pilih   ", Style::default().fg(TEXT_DIM)),
            Span::styled("enter ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
            Span::styled("simpan ke config.toml   ", Style::default().fg(TEXT_DIM)),
            Span::styled("esc ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled("tutup", Style::default().fg(TEXT_DIM)),
        ])),
        chunks[3],
    );
}


pub(crate) fn render_usage_modal(f: &mut Frame, app: &mut TuiApp, area: Rect) {
    let modal_w = 88.min(area.width.saturating_sub(4)).max(44);
    let modal_h = 26.min(area.height.saturating_sub(4)).max(14);
    let x = (area.width.saturating_sub(modal_w)) / 2;
    let y = (area.height.saturating_sub(modal_h)) / 2;
    let modal_area = Rect::new(x, y, modal_w, modal_h);

    f.render_widget(Clear, modal_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(COLOR_STUDY))
        .style(Style::default().bg(BG_MODAL));
    let inner = block.inner(modal_area);
    f.render_widget(block, modal_area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .margin(1)
        .split(inner);

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(24), Constraint::Length(6)])
        .split(chunks[0]);

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Endpoints & Token Usage Monitor",
            Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
        ))),
        header_chunks[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM)))).alignment(Alignment::Right),
        header_chunks[1],
    );

    let health_guard = app.health.lock().ok();
    let health_totals = health_guard.as_ref().map(|h| h.totals()).unwrap_or_default();
    let prompt_tok = app.session_usage.prompt_tokens.max(health_totals.prompt_tokens);
    let comp_tok = app.session_usage.completion_tokens.max(health_totals.completion_tokens);
    let total_tok = app.session_usage.total_tokens.max(health_totals.total_tokens);

    let content_w = chunks[2].width as usize;
    let marker_w = 2usize;
    let prov_w = if content_w >= 68 { 12 } else { 10 };
    let badge_w = if content_w >= 58 { 15 } else { 13 };
    let rem_w = content_w.saturating_sub(marker_w + prov_w + badge_w);
    let model_w = ((rem_w * 52) / 100).max(14).min(rem_w.saturating_sub(8).max(10));
    let url_w = rem_w.saturating_sub(model_w);

    let active_label = format!("{} [{}]", app.active_model, app.active_provider);
    let perm_label = app.agent.effective_permission().display_name();
    let label_prefix_w = 17usize;
    let web_examine_text = if app.agent.config.exa_api_key.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
        ("Exa AI API (Aktif) + Multi-Engine Fallback", COLOR_STUDY)
    } else if content_w >= 74 {
        ("Multi-Engine Gratis (Brave + GitHub + Wiki + Jina Reader)", TEXT_PRIMARY)
    } else {
        ("Multi-Engine Gratis (Brave + GitHub + Wiki + Jina)", TEXT_PRIMARY)
    };

    let mut lines: Vec<Line<'static>> = vec![
        Line::from(vec![
            Span::styled("Ringkasan Sesi: ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled(
                truncate_text(
                    &format!("Total {} tok  (Prompt: {} | Output: {})", total_tok, prompt_tok, comp_tok),
                    content_w.saturating_sub(16),
                ),
                Style::default().fg(TEXT_PRIMARY),
            ),
        ]),
    ];

    let one_line_active_w = label_prefix_w + active_label.chars().count() + 19 + perm_label.chars().count();
    if one_line_active_w <= content_w {
        lines.push(Line::from(vec![
            Span::styled("Active Model   : ", Style::default().fg(TEXT_DIM)),
            Span::styled(active_label, Style::default().fg(COLOR_STUDY)),
            Span::styled("   |   Permission: ", Style::default().fg(TEXT_DIM)),
            Span::styled(perm_label, Style::default().fg(HIGHLIGHT_PEACH)),
        ]));
    } else {
        lines.push(Line::from(vec![
            Span::styled("Active Model   : ", Style::default().fg(TEXT_DIM)),
            Span::styled(truncate_text(&active_label, content_w.saturating_sub(label_prefix_w)), Style::default().fg(COLOR_STUDY)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("Permission     : ", Style::default().fg(TEXT_DIM)),
            Span::styled(truncate_text(perm_label, content_w.saturating_sub(label_prefix_w)), Style::default().fg(HIGHLIGHT_PEACH)),
        ]));
    }

    lines.push(Line::from(vec![
        Span::styled("Web Examine    : ", Style::default().fg(TEXT_DIM)),
        Span::styled(
            truncate_text(web_examine_text.0, content_w.saturating_sub(label_prefix_w)),
            Style::default().fg(web_examine_text.1),
        ),
    ]));
    lines.push(Line::from(Span::styled(
        "─".repeat(content_w.clamp(20, 82)),
        Style::default().fg(BORDER_SUBTLE),
    )));
    lines.push(Line::from(Span::styled(
        "Status Endpoint & Model Terkonfigurasi:",
        Style::default().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD),
    )));

    for spec in SUPPORTED_PROVIDERS {
        let model = app.agent.config.get_model(spec.id);
        let configured = app.agent.config.has_configured_provider(spec.id);
        let live_state = health_guard.as_ref().and_then(|h| h.status_for(spec.id, &model));

        let (badge, badge_color) = match live_state {
            Some(ref s) => {
                let c = match s {
                    crate::router::EndpointHealthState::Ready => COLOR_STUDY,
                    crate::router::EndpointHealthState::QuotaExhausted | crate::router::EndpointHealthState::NetworkError => ACCENT_ORANGE,
                    crate::router::EndpointHealthState::Unavailable | crate::router::EndpointHealthState::AuthError => ERROR_RED,
                };
                (s.short_label(), c)
            }
            None => {
                if configured {
                    ("● Tersedia", COLOR_STUDY)
                } else {
                    ("○ Belum Diset", TEXT_DIM)
                }
            }
        };

        let active_marker = if spec.id == app.active_provider { "▸ " } else { "  " };
        lines.push(Line::from(vec![
            Span::styled(active_marker, Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled(
                format!("{:<width$}", truncate_text(spec.id, prov_w.saturating_sub(1)), width = prov_w),
                Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<width$}", truncate_text(&model, model_w.saturating_sub(1)), width = model_w),
                Style::default().fg(TEXT_MUTED),
            ),
            Span::styled(
                format!("{:<width$}", truncate_text(badge, badge_w.saturating_sub(1)), width = badge_w),
                Style::default().fg(badge_color),
            ),
            Span::styled(truncate_text(spec.base_url, url_w), Style::default().fg(TEXT_DIM)),
        ]));
    }

    for (cid, cp) in &app.agent.config.custom_providers {
        let live_state = health_guard.as_ref().and_then(|h| h.status_for(cid, &cp.model));
        let (badge, badge_color) = match live_state {
            Some(ref s) => {
                let c = match s {
                    crate::router::EndpointHealthState::Ready => COLOR_STUDY,
                    crate::router::EndpointHealthState::QuotaExhausted | crate::router::EndpointHealthState::NetworkError => ACCENT_ORANGE,
                    crate::router::EndpointHealthState::Unavailable | crate::router::EndpointHealthState::AuthError => ERROR_RED,
                };
                (s.short_label(), c)
            }
            None => ("● Tersedia", COLOR_STUDY),
        };
        let active_marker = if cid == &app.active_provider { "▸ " } else { "  " };
        lines.push(Line::from(vec![
            Span::styled(active_marker, Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled(
                format!("{:<width$}", truncate_text(cid, prov_w.saturating_sub(1)), width = prov_w),
                Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<width$}", truncate_text(&cp.model, model_w.saturating_sub(1)), width = model_w),
                Style::default().fg(TEXT_MUTED),
            ),
            Span::styled(
                format!("{:<width$}", truncate_text(badge, badge_w.saturating_sub(1)), width = badge_w),
                Style::default().fg(badge_color),
            ),
            Span::styled(truncate_text(&cp.base_url, url_w), Style::default().fg(TEXT_DIM)),
        ]));
    }

    if let Some(ref h) = health_guard {
        let snapshot = h.snapshot();
        if !snapshot.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "Telemetry Request & Token per Model:",
                Style::default().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD),
            )));
            for entry in snapshot {
                let c = match entry.state {
                    crate::router::EndpointHealthState::Ready => COLOR_STUDY,
                    crate::router::EndpointHealthState::QuotaExhausted | crate::router::EndpointHealthState::NetworkError => ACCENT_ORANGE,
                    crate::router::EndpointHealthState::Unavailable | crate::router::EndpointHealthState::AuthError => ERROR_RED,
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("  {} [{}] ", entry.model, entry.provider), Style::default().fg(TEXT_PRIMARY)),
                    Span::styled(format!("{} ", entry.state.short_label()), Style::default().fg(c)),
                    Span::styled(
                        format!("req:{} tok:{} (in:{} out:{})", entry.requests, entry.total_tokens, entry.prompt_tokens, entry.completion_tokens),
                        Style::default().fg(TEXT_DIM),
                    ),
                ]));
            }
        }
    }
    drop(health_guard);

    let visible_h = chunks[2].height as usize;
    let max_scroll = lines.len().saturating_sub(visible_h);
    app.usage_scroll_offset = app.usage_scroll_offset.min(max_scroll);

    let slice: Vec<Line<'static>> = lines
        .into_iter()
        .skip(app.usage_scroll_offset)
        .take(visible_h)
        .collect();
    f.render_widget(Paragraph::new(slice), chunks[2]);

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("↑/↓ ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("scroll   ", Style::default().fg(TEXT_DIM)),
            Span::styled("ctrl+r ", Style::default().fg(COLOR_STUDY)),
            Span::styled("di menu model untuk sync /models   ", Style::default().fg(TEXT_DIM)),
            Span::styled("esc ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled("tutup", Style::default().fg(TEXT_DIM)),
        ])),
        chunks[3],
    );
}

pub(crate) fn render_skills_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_w = 78.min(area.width.saturating_sub(4)).max(46);
    let modal_h = 24.min(area.height.saturating_sub(4)).max(14);
    let x = (area.width.saturating_sub(modal_w)) / 2;
    let y = (area.height.saturating_sub(modal_h)) / 2;
    let modal_area = Rect::new(x, y, modal_w, modal_h);

    f.render_widget(Clear, modal_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(HIGHLIGHT_PEACH))
        .style(Style::default().bg(BG_MODAL));
    let inner = block.inner(modal_area);
    f.render_widget(block, modal_area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Length(1), // Subtitle
            Constraint::Min(8),    // Skill list
            Constraint::Length(1), // Footer shortcuts
        ])
        .margin(1)
        .split(inner);

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(26), Constraint::Length(6)])
        .split(chunks[0]);

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("Agent Skills Manager ", Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)),
            Span::styled(format!("({})", app.skills_list.len()), Style::default().fg(TEXT_DIM)),
        ])),
        header_chunks[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM)))).alignment(Alignment::Right),
        header_chunks[1],
    );

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Auto = aktif otomatis bila prompt relevan  |  Manual = aktif lewat `/<nama>`",
            Style::default().fg(TEXT_MUTED),
        ))),
        chunks[1],
    );

    let visible_n = 8usize;
    let start_idx = app.skills_scroll_offset;
    let end_idx = (start_idx + visible_n).min(app.skills_list.len());
    let mut items = Vec::new();
    let item_w = chunks[2].width as usize;

    for (idx, sk) in app.skills_list.iter().enumerate().skip(start_idx).take(end_idx - start_idx) {
        let is_sel = idx == app.selected_skill_index;
        let mode = app.agent.config.get_skill_mode(&sk.name);
        let badge = format!("[{}]", mode.display_name());
        let src_tag = format!("({})", sk.source);
        let max_desc = item_w.saturating_sub(36);
        let desc_short = truncate_text(&sk.description, max_desc);

        if is_sel {
            let row = format!(
                " ▸ {:<18} {:<8} {:<10} {} ",
                truncate_text(&sk.name, 18),
                badge,
                src_tag,
                desc_short
            );
            items.push(ListItem::new(Line::from(Span::styled(
                truncate_text(&row, item_w),
                Style::default().bg(HIGHLIGHT_PEACH).fg(Color::Black).add_modifier(Modifier::BOLD),
            ))));
        } else {
            let badge_color = match mode {
                SkillActivation::Auto => COLOR_STUDY,
                SkillActivation::Manual => ACCENT_ORANGE,
            };
            items.push(ListItem::new(Line::from(vec![
                Span::raw("   "),
                Span::styled(format!("{:<18} ", truncate_text(&sk.name, 18)), Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{:<9}", badge), Style::default().fg(badge_color).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{:<11}", src_tag), Style::default().fg(TEXT_DIM)),
                Span::styled(desc_short, Style::default().fg(TEXT_MUTED)),
            ])));
        }
    }

    f.render_widget(List::new(items), chunks[2]);

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("space/enter ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
            Span::styled("toggle Auto/Manual   ", Style::default().fg(TEXT_DIM)),
            Span::styled("r ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("jalankan `/<skill>`   ", Style::default().fg(TEXT_DIM)),
            Span::styled("i ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled("install   ", Style::default().fg(TEXT_DIM)),
        Span::styled("del ", Style::default().fg(ERROR_RED)),
        Span::styled("hapus", Style::default().fg(TEXT_DIM)),
    ])),
    chunks[3],
    );
}

pub(crate) fn render_language_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let lang = app.ui_lang();
    let modal_w = 64.min(area.width.saturating_sub(4)).max(38);
    let modal_h = 20.min(area.height.saturating_sub(2)).max(12);
    let x = (area.width.saturating_sub(modal_w)) / 2;
    let y = (area.height.saturating_sub(modal_h)) / 2;
    let modal_area = Rect::new(x, y, modal_w, modal_h);

    f.render_widget(Clear, modal_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(HIGHLIGHT_PEACH))
        .style(Style::default().bg(BG_MODAL));
    let inner = block.inner(modal_area);
    f.render_widget(block, modal_area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .margin(1)
        .split(inner);

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(20), Constraint::Length(6)])
        .split(chunks[0]);

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            i18n::tr(lang, TextKey::LanguageModalTitle),
            Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
        ))),
        header_chunks[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM))))
            .alignment(Alignment::Right),
        header_chunks[1],
    );

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate_text(i18n::tr(lang, TextKey::LanguageModalSubtitle), chunks[1].width as usize),
            Style::default().fg(TEXT_MUTED),
        ))),
        chunks[1],
    );

    let all_langs = UiLang::all();
    let visible_n = (chunks[2].height as usize).max(1);
    let start_idx = if app.selected_language_index >= visible_n {
        app.selected_language_index + 1 - visible_n
    } else {
        0
    };
    let end_idx = (start_idx + visible_n).min(all_langs.len());
    let row_w = chunks[2].width as usize;

    let mut items = Vec::new();
    for (idx, item) in all_langs.iter().enumerate().skip(start_idx).take(end_idx - start_idx) {
        let is_selected = idx == app.selected_language_index;
        let is_active = *item == lang;
        let num = format!("{:>2}.", idx + 1);
        let code_tag = format!("[{}]", item.code());
        let active_tag = if is_active { "  ✔" } else { "" };

        if is_selected {
            let row = format!(
                " {} {:<28} {:<5}{} ",
                num,
                item.menu_label(),
                code_tag,
                active_tag
            );
            items.push(ListItem::new(Line::from(Span::styled(
                truncate_text(&row, row_w),
                Style::default()
                    .bg(HIGHLIGHT_PEACH)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ))));
        } else {
            let mut spans = vec![
                Span::styled(format!(" {} ", num), Style::default().fg(TEXT_DIM)),
                Span::styled(
                    format!("{:<28} ", item.menu_label()),
                    Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                ),
                Span::styled(code_tag, Style::default().fg(TEXT_MUTED)),
            ];
            if is_active {
                spans.push(Span::styled(
                    "   ✔ Active",
                    Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD),
                ));
            }
            items.push(ListItem::new(Line::from(spans)));
        }
    }

    f.render_widget(List::new(items), chunks[2]);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("↑/↓ ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("select  ", Style::default().fg(TEXT_DIM)),
            Span::styled("enter ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{}  ", i18n::tr(lang, TextKey::LanguageFooterSave)), Style::default().fg(TEXT_DIM)),
            Span::styled("esc ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled(i18n::tr(lang, TextKey::LanguageFooterClose), Style::default().fg(TEXT_DIM)),
        ])),
        chunks[3],
    );
}

pub(crate) fn render_settings_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let cfg = &app.agent.config;
    let modal_w = 72.min(area.width.saturating_sub(4)).max(44);
    let modal_h = 19.min(area.height.saturating_sub(2)).max(13);
    let x = (area.width.saturating_sub(modal_w)) / 2;
    let y = (area.height.saturating_sub(modal_h)) / 2;
    let modal_area = Rect::new(x, y, modal_w, modal_h);

    f.render_widget(Clear, modal_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(HIGHLIGHT_PEACH))
        .style(Style::default().bg(BG_MODAL));
    let inner = block.inner(modal_area);
    f.render_widget(block, modal_area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(9),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .margin(1)
        .split(inner);

    let header_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(20), Constraint::Length(6)])
        .split(chunks[0]);

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Pengaturan Lontar (Settings)",
            Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
        ))),
        header_chunks[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("esc", Style::default().fg(TEXT_DIM))))
            .alignment(Alignment::Right),
        header_chunks[1],
    );

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate_text(
                "Tersimpan langsung ke config.toml; berlaku di giliran berikutnya.",
                chunks[1].width as usize,
            ),
            Style::default().fg(TEXT_MUTED),
        ))),
        chunks[1],
    );

    let reasoning_val = cfg.normalized_reasoning_effort().unwrap_or("off").to_string();
    let temp_val = cfg
        .temperature
        .map(|t| format!("{:.2}", t))
        .unwrap_or_else(|| "default".to_string());
    let orch_val = if cfg.orchestrator_enabled { "ON" } else { "OFF" }.to_string();
    let failover_val = if cfg.auto_failover { "ON" } else { "OFF" }.to_string();
    let notify_val = if cfg.notify_on_complete { "ON" } else { "OFF" }.to_string();
    let iter_val = cfg.max_iterations.to_string();
    let ctx_val = cfg
        .context_window
        .map(|n| n.to_string())
        .unwrap_or_else(|| "auto".to_string());
    let perm_val = cfg.permission_mode.as_str().to_string();
    let lang_val = format!("{} [{}]", app.ui_lang().menu_label(), app.ui_lang().code());

    let rows: [(&str, String, &str); TuiApp::SETTINGS_ROW_COUNT] = [
        (
            "Reasoning Effort",
            reasoning_val,
            "Kedalaman berpikir: off / low (1k) / medium (4k) / high (8k) / xhigh (16k).",
        ),
        (
            "Temperature",
            temp_val,
            "Acak jawaban (0.0 ketat untuk kode/audit; diabaikan model reasoning o1/o3/o4).",
        ),
        (
            "Orchestrator Mode",
            orch_val,
            "Susun rencana internal & verifikasi hasil sebelum jawaban akhir.",
        ),
        (
            "Auto-Failover",
            failover_val,
            "Pindah provider otomatis saat HTTP 429/timeout. Matikan agar model tidak turun kelas.",
        ),
        (
            "Notifikasi Audio/OS",
            notify_val,
            "Bunyi & banner kustom saat selesai, failover, atau error.",
        ),
        (
            "Max Iterations",
            iter_val,
            "Batas langkah tool-call per tugas (25 / 50 / 100 / 150).",
        ),
        (
            "Context Window",
            ctx_val,
            "Batas token manual untuk API 32k (auto / 32768 / 65536 / 131072).",
        ),
        (
            "Permission Mode",
            perm_val,
            "Tingkat konfirmasi HITL sebelum edit/perintah shell.",
        ),
        (
            "Bahasa / Language",
            lang_val,
            "Tekan Enter untuk membuka daftar bahasa antarmuka & balasan AI.",
        ),
    ];

    let row_w = chunks[2].width as usize;
    let mut items = Vec::with_capacity(rows.len());
    for (idx, (label, val, _desc)) in rows.iter().enumerate() {
        let is_selected = idx == app.selected_settings_index;
        let val_display = if idx == 8 {
            format!("{}  >", val)
        } else {
            format!("< {} >", val)
        };
        let pad = row_w.saturating_sub(label.chars().count() + val_display.chars().count() + 4);
        if is_selected {
            let line = format!(" {} {}{} ", label, " ".repeat(pad), val_display);
            items.push(ListItem::new(Line::from(Span::styled(
                truncate_text(&line, row_w),
                Style::default()
                    .bg(HIGHLIGHT_PEACH)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ))));
        } else {
            let val_color = match val.as_str() {
                "ON" => COLOR_STUDY,
                "OFF" => TEXT_MUTED,
                _ => ACCENT_ORANGE,
            };
            items.push(ListItem::new(Line::from(vec![
                Span::styled(format!(" {} ", label), Style::default().fg(TEXT_PRIMARY)),
                Span::raw(" ".repeat(pad)),
                Span::styled(format!("{} ", val_display), Style::default().fg(val_color)),
            ])));
        }
    }

    f.render_widget(List::new(items), chunks[2]);

    let active_desc = rows
        .get(app.selected_settings_index)
        .map(|r| r.2)
        .unwrap_or("");
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate_text(active_desc, chunks[3].width as usize),
            Style::default().fg(TEXT_MUTED),
        ))),
        chunks[3],
    );

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("↑/↓ ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled("pilih  ", Style::default().fg(TEXT_DIM)),
            Span::styled("←/→ / enter ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
            Span::styled("ubah  ", Style::default().fg(TEXT_DIM)),
            Span::styled("esc ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled("tutup", Style::default().fg(TEXT_DIM)),
        ])),
        chunks[4],
    );
}
