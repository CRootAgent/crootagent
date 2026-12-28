use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
    Frame,
};

use crate::i18n::{self, TextKey};
use crate::session::SessionStore;

use super::super::clipboard::truncate_text;
use super::super::state::TuiApp;
use super::super::{
    ACCENT_ORANGE, ACCENT_PURPLE, BG_CANVAS, BG_CARD, BORDER_MODAL, BORDER_SUBTLE, COLOR_STUDY,
    ERROR_RED, HIGHLIGHT_PEACH, TEXT_DARK, TEXT_DIM, TEXT_MUTED, TEXT_PRIMARY,
};
use super::composer::{
    render_at_suggestions, render_input_card, render_media_attachment_strip,
    render_slash_suggestions,
};
use super::{has_no_blocking_modal, render_composer_status_bar};

pub(crate) fn render_home_view(f: &mut Frame, app: &TuiApp, area: Rect) {
    let folio_w = 96.min(area.width.saturating_sub(2));
    let folio_x = (area.width.saturating_sub(folio_w)) / 2;
    let folio_area = Rect {
        x: area.x + folio_x,
        y: area.y,
        width: folio_w,
        height: area.height,
    };

    let has_error = app.api_error.is_some();
    let usable_w = (folio_w as usize).max(20);
    let error_height: u16 = match &app.api_error {
        Some(msg) => ((msg.chars().count().saturating_add(usable_w - 1)) / usable_w).clamp(1, 2) as u16,
        None => 0,
    };
    let tip_text = app.current_tip();
    let tip_len = 2 + tip_text.chars().count();
    let tip_height: u16 = ((tip_len.saturating_add(usable_w - 1)) / usable_w).clamp(1, 2) as u16;
    let queue_height = if app.prompt_queue.is_empty() { 0 } else { 1 };
    let media_height = if app.pending_media.is_empty() { 0 } else { 1 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),            // Top Folio Title Bar
            Constraint::Min(10),              // Manuscript Sheet Body
            Constraint::Length(queue_height), // Optional Queue Preview
            Constraint::Length(media_height), // Optional Pending Media Strip
            Constraint::Length(5),            // Framed Bottom Composer
            Constraint::Length(1),            // Contextual Shortcuts Bar
            Constraint::Length(error_height), // Error Notice if present (wrapped cleanly)
            Constraint::Length(tip_height),   // Bottom Tip Line (wrapped cleanly)
        ])
        .split(folio_area);

    // 1A. Top Folio Bar (responsive width, never clips mid-char)
    let lang = app.ui_lang();
    let cwd = app.cached_cwd_name();
    let branch = app.cached_git_branch();
    let perm = app.agent.effective_permission();
    let top_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MODAL))
        .style(Style::default().bg(BG_CARD));
    let top_inner = top_block.inner(chunks[0]);
    f.render_widget(top_block, chunks[0]);

    let left_prefix_w = format!(" ✦ LONTAR v{} · Naskah Folio  ", env!("CARGO_PKG_VERSION")).chars().count();
    let left_loc = match branch {
        Some(ref b) => format!("~/{} ({})", cwd, b),
        None => format!("~/{}", cwd),
    };
    let max_model_w = (top_inner.width as usize / 3).max(14);
    let shown_model = truncate_text(&app.active_model, max_model_w);
    let perm_word = i18n::tr(lang, TextKey::PermLabel);
    let right_full_len = format!("{} · {}: {} · {} ", app.mode.name(), perm_word, perm.display_name(), shown_model)
        .chars()
        .count() as u16;
    let right_col_w = right_full_len.min(top_inner.width.saturating_sub(24));
    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(20), Constraint::Length(right_col_w)])
        .split(top_inner);
    let avail_loc = (top_cols[0].width as usize).saturating_sub(left_prefix_w).max(6);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" ✦ LONTAR ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled(format!("v{} ", env!("CARGO_PKG_VERSION")), Style::default().fg(TEXT_DIM)),
            Span::styled("· Naskah Folio  ", Style::default().fg(TEXT_MUTED)),
            Span::styled(truncate_text(&left_loc, avail_loc), Style::default().fg(TEXT_DIM)),
        ])),
        top_cols[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{} ", app.mode.name()), Style::default().fg(app.mode.color()).add_modifier(Modifier::BOLD)),
            Span::styled("· ", Style::default().fg(TEXT_DARK)),
            Span::styled(format!("{}: {} ", perm_word, perm.display_name()), Style::default().fg(TEXT_MUTED)),
            Span::styled("· ", Style::default().fg(TEXT_DARK)),
            Span::styled(format!("{} ", shown_model), Style::default().fg(TEXT_PRIMARY)),
        ]))
        .alignment(Alignment::Right),
        top_cols[1],
    );

    // 1B. Manuscript Folio Welcome Body
    let body_block = Block::default()
        .title(Span::styled(
            format!(" {} ", i18n::tr(lang, TextKey::WorkspaceTitle)),
            Style::default().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_SUBTLE))
        .style(Style::default().bg(BG_CANVAS));
    let body_inner = body_block.inner(chunks[1]);
    f.render_widget(body_block, chunks[1]);

    let key_ok = app.agent.config.has_configured_provider(&app.active_provider);
    let prov_status = if key_ok {
        (i18n::tr(lang, TextKey::KeyAvailable), COLOR_STUDY)
    } else {
        (i18n::tr(lang, TextKey::KeyMissing), ERROR_RED)
    };
    let div_len = (body_inner.width as usize).saturating_sub(4).clamp(16, 76);

    let mut sheet_lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  LONTAR CLI ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled(format!(": {}", i18n::tr(lang, TextKey::Tagline)), Style::default().fg(TEXT_PRIMARY)),
        ]),
        Line::from(Span::styled(
            format!("  {}", "─".repeat(div_len)),
            Style::default().fg(BORDER_SUBTLE),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(format!("  {:<15}: ", i18n::tr(lang, TextKey::ActiveSessionLabel)), Style::default().fg(TEXT_DIM)),
            Span::styled(
                SessionStore::display_name(&app.session.name),
                Style::default().fg(if SessionStore::is_unnamed_or_code(&app.session.name) {
                    TEXT_MUTED
                } else {
                    TEXT_PRIMARY
                }),
            ),
        ]),
        Line::from(vec![
            Span::styled(format!("  {:<15}: ", i18n::tr(lang, TextKey::ModelApiLabel)), Style::default().fg(TEXT_DIM)),
            Span::styled(format!("{} [{}]  ", app.active_model, app.active_provider), Style::default().fg(TEXT_PRIMARY)),
            Span::styled(prov_status.0, Style::default().fg(prov_status.1)),
        ]),
        Line::from(vec![
            Span::styled(format!("  {:<15}: ", i18n::tr(lang, TextKey::ModePermLabel)), Style::default().fg(TEXT_DIM)),
            Span::styled(app.mode.name(), Style::default().fg(app.mode.color()).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  |  {}: {}", perm_word, perm.display_name()), Style::default().fg(TEXT_MUTED)),
        ]),
        Line::from(vec![
            Span::styled(format!("  {:<15}: ", i18n::tr(lang, TextKey::ContextWebLabel)), Style::default().fg(TEXT_DIM)),
            Span::styled(format!("{} docs", app.grounded_docs.len()), Style::default().fg(TEXT_PRIMARY)),
            Span::styled(
                format!(
                    "  |  Tokens: {}  |  Lang: {} [{}]",
                    app.session_usage.total_tokens,
                    lang.native_name(),
                    lang.code()
                ),
                Style::default().fg(TEXT_MUTED),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            format!("  {}", i18n::tr(lang, TextKey::QuickCommandsLabel)),
            Style::default().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("  • @<file>         ", Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled("Pilih & lampirkan kode/PDF ke prompt", Style::default().fg(TEXT_MUTED)),
        ]),
        Line::from(vec![
            Span::styled("  • /skill          ", Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled("Jalankan skill khusus (web-examine, code-architect, bug-investigator, prd-synthesis)", Style::default().fg(TEXT_MUTED)),
        ]),
        Line::from(vec![
            Span::styled("  • /permissions    ", Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled("Atur Request Review / Default / Auto / Turbo (shortcut: ctrl+o)", Style::default().fg(TEXT_MUTED)),
        ]),
        Line::from(vec![
            Span::styled("  • /usage          ", Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled("Pantau endpoint, model tersedia/habis & token usage (shortcut: ctrl+u)", Style::default().fg(TEXT_MUTED)),
        ]),
        Line::from(vec![
            Span::styled("  • /context add    ", Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled("Ingest dokumen PDF/DOCX/Markdown ke memori NotebookLM", Style::default().fg(TEXT_MUTED)),
        ]),
        Line::from(vec![
            Span::styled("  • /language       ", Style::default().fg(HIGHLIGHT_PEACH)),
            Span::styled("Ubah bahasa antarmuka & respons AI (12 bahasa populer)", Style::default().fg(TEXT_MUTED)),
        ]),
    ];
    if !key_ok {
        sheet_lines.push(Line::from(""));
        sheet_lines.push(Line::from(vec![
            Span::styled("  ! Catatan: ", Style::default().fg(ERROR_RED).add_modifier(Modifier::BOLD)),
            Span::styled("Hubungkan API key lewat `/custom <provider> <key>` atau tekan `ctrl+x m` -> `ctrl+a`.", Style::default().fg(TEXT_PRIMARY)),
        ]));
    }
    f.render_widget(Paragraph::new(sheet_lines).wrap(Wrap { trim: false }), body_inner);

    // 1C. Queue strip if any
    if queue_height > 0 {
        if let Some(next_q) = app.prompt_queue.front() {
            let q_line = Line::from(vec![
                Span::styled(format!(" ⏳ Antrean ({}): ", app.prompt_queue.len()), Style::default().fg(ACCENT_ORANGE).add_modifier(Modifier::BOLD)),
                Span::styled(next_q.display_text.chars().take(55).collect::<String>(), Style::default().fg(TEXT_PRIMARY)),
                Span::styled("   [ctrl+r edit · ctrl+f paksa · ctrl+k hapus]", Style::default().fg(TEXT_DIM)),
            ]);
            f.render_widget(Paragraph::new(q_line), chunks[2]);
        }
    }

    // 1C-2. Pending Media Attachment Strip
    if media_height > 0 {
        render_media_attachment_strip(f, app, chunks[3]);
    }

    // 1D. Framed Composer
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

    // 1E. Contextual Shortcuts
    render_composer_status_bar(f, app, chunks[5]);

    // 1F. Error Notice (wrapped cleanly)
    if has_error {
        if let Some(err_msg) = &app.api_error {
            f.render_widget(
                Paragraph::new(Line::from(Span::styled(err_msg, Style::default().fg(ERROR_RED))))
                    .wrap(Wrap { trim: true }),
                chunks[6],
            );
        }
    }

    // 1G. Bottom Tip Line (wrapped cleanly)
    let tip_line = Line::from(vec![
        Span::styled("✦ ", Style::default().fg(ACCENT_ORANGE)),
        Span::styled(tip_text, Style::default().fg(TEXT_DIM)),
    ]);
    f.render_widget(Paragraph::new(tip_line).wrap(Wrap { trim: true }), chunks[7]);
}
