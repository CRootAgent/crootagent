use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph},
    Frame,
};

use super::super::clipboard::truncate_text;
use super::super::state::TuiApp;
use super::super::{
    ACCENT_PURPLE, BG_CARD, BG_MODAL, BORDER_MODAL, BORDER_SUBTLE, COLOR_BUILD, COLOR_STUDY,
    ERROR_RED, HIGHLIGHT_PEACH, TEXT_DIM, TEXT_MUTED, TEXT_PRIMARY,
};

pub(crate) fn render_media_modal(f: &mut Frame, app: &TuiApp, area: Rect) {
    let modal_w = 88.min(area.width.saturating_sub(4)).max(52);
    let modal_h = 26.min(area.height.saturating_sub(2)).max(16);
    let x = (area.width.saturating_sub(modal_w)) / 2;
    let y = (area.height.saturating_sub(modal_h)) / 2;
    let modal_rect = Rect::new(x, y, modal_w, modal_h);

    f.render_widget(Clear, modal_rect);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_MODAL));
    let inner = block.inner(modal_rect);
    f.render_widget(block, modal_rect);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Length(1), // Spacer
            Constraint::Min(10),   // Split list + preview
            Constraint::Length(1), // Footer
        ])
        .split(inner);

    let header_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(75), Constraint::Percentage(25)])
        .split(rows[0]);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("Media Inspector & Preview ", Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)),
            Span::styled(format!("({} terlampir)", app.pending_media.len()), Style::default().fg(COLOR_STUDY)),
        ])),
        header_cols[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled("esc / ctrl+g", Style::default().fg(TEXT_DIM))))
            .alignment(Alignment::Right),
        header_cols[1],
    );

    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
        .split(rows[2]);

    let items = app.media_inspector_items();
    let list_block = Block::default()
        .title(Span::styled(" Aset Media ", Style::default().fg(ACCENT_PURPLE)))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_SUBTLE))
        .style(Style::default().bg(BG_CARD));

    let list_items: Vec<ListItem> = if items.is_empty() {
        vec![
            ListItem::new(Line::from(Span::styled("Belum ada media.", Style::default().fg(TEXT_DIM)))),
            ListItem::new(Line::from(Span::styled("Ketik @file.mp4 atau", Style::default().fg(TEXT_MUTED)))),
            ListItem::new(Line::from(Span::styled("/media attach <path>", Style::default().fg(HIGHLIGHT_PEACH)))),
        ]
    } else {
        let max_w = panes[0].width.saturating_sub(6) as usize;
        items
            .iter()
            .enumerate()
            .map(|(idx, (path, label, is_pending))| {
                let is_sel = idx == app.selected_media_index;
                let badge = if *is_pending { "● " } else { "○ " };
                let shown = truncate_text(&format!("{}{}", badge, label), max_w.max(10));
                let _ = path;
                if is_sel {
                    ListItem::new(Line::from(Span::styled(
                        format!(" {}", shown),
                        Style::default().bg(HIGHLIGHT_PEACH).fg(Color::Black).add_modifier(Modifier::BOLD),
                    )))
                } else {
                    let c = if *is_pending { COLOR_STUDY } else { TEXT_PRIMARY };
                    ListItem::new(Line::from(Span::styled(format!(" {}", shown), Style::default().fg(c))))
                }
            })
            .collect()
    };
    f.render_widget(List::new(list_items).block(list_block), panes[0]);

    let preview_block = Block::default()
        .title(Span::styled(" Preview & Metadata ", Style::default().fg(COLOR_BUILD)))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_SUBTLE))
        .style(Style::default().bg(BG_CARD));
    let preview_inner = preview_block.inner(panes[1]);
    f.render_widget(preview_block, panes[1]);

    let preview_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(4)])
        .split(preview_inner);

    let meta_lines = if let Some(ref meta) = app.media_preview_meta {
        vec![
            Line::from(Span::styled(
                truncate_text(&meta.summary_line(), preview_inner.width.saturating_sub(2) as usize),
                Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                truncate_text(&format!("MIME: {} | Path: {}", meta.mime_type, meta.file_path), preview_inner.width.saturating_sub(2) as usize),
                Style::default().fg(TEXT_DIM),
            )),
        ]
    } else {
        vec![Line::from(Span::styled(
            "Pilih file gambar, audio, atau video untuk melihat preview.",
            Style::default().fg(TEXT_DIM),
        ))]
    };
    f.render_widget(Paragraph::new(meta_lines), preview_chunks[0]);

    if !app.media_preview_lines.is_empty() {
        f.render_widget(Paragraph::new(app.media_preview_lines.clone()), preview_chunks[1]);
    } else if app.media_preview_path.is_some() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "(Preview visual tidak tersedia untuk berkas ini)",
                Style::default().fg(TEXT_DIM),
            ))),
            preview_chunks[1],
        );
    }

    let footer = Line::from(vec![
        Span::styled("enter ", Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD)),
        Span::styled("lampir/lepas  ", Style::default().fg(TEXT_DIM)),
        Span::styled("o ", Style::default().fg(COLOR_BUILD).add_modifier(Modifier::BOLD)),
        Span::styled("buka OS  ", Style::default().fg(TEXT_DIM)),
        Span::styled("f ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
        Span::styled("ekstrak frame  ", Style::default().fg(TEXT_DIM)),
        Span::styled("d ", Style::default().fg(ERROR_RED).add_modifier(Modifier::BOLD)),
        Span::styled("hapus  ", Style::default().fg(TEXT_DIM)),
        Span::styled("esc ", Style::default().fg(TEXT_PRIMARY)),
        Span::styled("tutup", Style::default().fg(TEXT_DIM)),
    ]);
    f.render_widget(Paragraph::new(footer), rows[3]);
}
