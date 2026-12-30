pub mod active;
pub mod composer;
pub mod home;
pub mod media;
pub mod modals;

use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};

use crate::i18n::{self, TextKey};

use super::clipboard::truncate_text;
use super::state::TuiApp;
use super::{
    ACCENT_ORANGE, BG_CANVAS, COLOR_PLAN, COLOR_STUDY, HIGHLIGHT_PEACH, TEXT_DIM, TEXT_MUTED,
    TEXT_PRIMARY,
};

use active::render_active_view;
use home::render_home_view;
use media::render_media_modal;
use modals::{
    render_commands_modal, render_confirm_modal, render_connect_modal, render_language_modal,
    render_models_modal, render_permissions_modal, render_sessions_modal, render_settings_modal,
    render_skills_modal, render_sources_modal, render_usage_modal,
};

#[allow(dead_code)]
const SCANNER_WIDTH: usize = 8;
#[allow(dead_code)]
const SCANNER_HOLD_END: usize = 9;
#[allow(dead_code)]
const SCANNER_HOLD_START: usize = 30;
#[allow(dead_code)]
const SCANNER_TRAIL_LENGTH: usize = 6;

#[allow(dead_code)]
pub fn get_scanner_state(frame_index: usize, width: usize) -> (usize, bool, usize, bool) {
    let forward_frames = width;
    let hold_end_frames = SCANNER_HOLD_END;
    let backward_frames = width.saturating_sub(1);
    let hold_start_frames = SCANNER_HOLD_START;
    let total_frames = forward_frames + hold_end_frames + backward_frames + hold_start_frames;

    let f = frame_index % total_frames;

    if f < forward_frames {
        (f, false, 0, true)
    } else if f < forward_frames + hold_end_frames {
        (width - 1, true, f - forward_frames, true)
    } else if f < forward_frames + hold_end_frames + backward_frames {
        let b_idx = f - forward_frames - hold_end_frames;
        (width - 2 - b_idx, false, 0, false)
    } else {
        (0, true, f - forward_frames - hold_end_frames - backward_frames, false)
    }
}

#[allow(dead_code)]
pub fn calculate_scanner_index(frame_index: usize, char_index: usize, width: usize, trail_length: usize) -> i32 {
    let (active_pos, is_holding, hold_progress, is_moving_forward) = get_scanner_state(frame_index, width);

    let directional_distance = if is_moving_forward {
        active_pos as isize - char_index as isize
    } else {
        char_index as isize - active_pos as isize
    };

    if is_holding {
        return if directional_distance >= 0 {
            (directional_distance + hold_progress as isize) as i32
        } else {
            -1
        };
    }

    if directional_distance > 0 && (directional_distance as usize) < trail_length {
        return directional_distance as i32;
    }

    if directional_distance == 0 {
        return 0;
    }

    -1
}

#[allow(dead_code)]
pub fn render_scanner_spans(frame_index: usize, mode_color: Color) -> Vec<Span<'static>> {
    let mut spans = Vec::with_capacity(SCANNER_WIDTH);
    for char_index in 0..SCANNER_WIDTH {
        let idx = calculate_scanner_index(frame_index, char_index, SCANNER_WIDTH, SCANNER_TRAIL_LENGTH);
        if idx >= 0 && (idx as usize) < SCANNER_TRAIL_LENGTH {
            if idx == 0 {
                spans.push(Span::styled("■", Style::default().fg(mode_color).add_modifier(Modifier::BOLD)));
            } else if idx == 1 {
                spans.push(Span::styled("■", Style::default().fg(mode_color)));
            } else {
                spans.push(Span::styled("■", Style::default().fg(Color::Rgb(100, 116, 139))));
            }
        } else {
            spans.push(Span::styled("⬝", Style::default().fg(Color::Rgb(71, 85, 105))));
        }
    }
    spans
}

#[allow(dead_code)]
pub fn render_interrupt_status_spans(armed: bool) -> Vec<Span<'static>> {
    render_interrupt_status_spans_lang(armed, crate::i18n::UiLang::Id)
}

pub fn render_interrupt_status_spans_lang(armed: bool, lang: crate::i18n::UiLang) -> Vec<Span<'static>> {
    if armed {
        vec![
            Span::styled("  esc ", Style::default().fg(Color::Rgb(251, 191, 36)).add_modifier(Modifier::BOLD)),
            Span::styled(i18n::tr(lang, TextKey::InterruptConfirm), Style::default().fg(Color::Rgb(251, 191, 36))),
        ]
    } else {
        vec![
            Span::styled("  esc ", Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)),
            Span::styled(i18n::tr(lang, TextKey::InterruptLabel), Style::default().fg(TEXT_MUTED)),
        ]
    }
}


pub(crate) fn ui(f: &mut Frame, app: &mut TuiApp) {
    let size = f.area();
    f.render_widget(Block::default().style(Style::default().bg(BG_CANVAS)), size);
    let is_home = app.messages.is_empty();

    if is_home {
        render_home_view(f, app, size);
    } else {
        render_active_view(f, app, size);
    }

    // Modal Overlays
    if app.show_commands_modal {
        render_commands_modal(f, app, size);
    }

    if app.show_models_modal {
        render_models_modal(f, app, size);
    }

    if app.show_sessions_modal {
        render_sessions_modal(f, app, size);
    }

    if app.show_sources_modal {
        render_sources_modal(f, app, size);
    }

    if app.show_connect_modal {
        render_connect_modal(f, app, size);
    }

    if app.show_permissions_modal {
        render_permissions_modal(f, app, size);
    }

    if app.show_usage_modal {
        render_usage_modal(f, app, size);
    }

    if app.show_skills_modal {
        render_skills_modal(f, app, size);
    }

    if app.show_media_modal {
        render_media_modal(f, app, size);
    }

    if app.show_language_modal {
        render_language_modal(f, app, size);
    }

    if app.show_settings_modal {
        render_settings_modal(f, app, size);
    }

    if app.pending_confirm.is_some() {
        render_confirm_modal(f, app, size);
    }
}

pub(crate) fn has_no_blocking_modal(app: &TuiApp) -> bool {
    !app.show_commands_modal
        && !app.show_models_modal
        && !app.show_sessions_modal
        && !app.show_sources_modal
        && !app.show_connect_modal
        && !app.show_permissions_modal
        && !app.show_usage_modal
        && !app.show_skills_modal
        && !app.show_media_modal
        && !app.show_language_modal
        && !app.show_settings_modal
        && app.pending_confirm.is_none()
}

pub(crate) fn render_composer_status_bar(f: &mut Frame, app: &TuiApp, area: Rect) {
    let lang = app.ui_lang();
    if app.is_loading {
        let elapsed = app
            .loading_started_at
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0);
        let glyphs = ["◐", "◓", "◑", "◒"];
        let g = glyphs[(app.spinner_frame / 3) % glyphs.len()];
        let queue_note = if app.prompt_queue.is_empty() {
            String::new()
        } else {
            format!(" · {}: {}", i18n::tr(lang, TextKey::QueueWord), app.prompt_queue.len())
        };
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(68), Constraint::Percentage(32)])
            .split(area);
        let interrupt_spans = render_interrupt_status_spans_lang(app.interrupt_armed, lang);
        let base_label = format!("{} ({:.1}s){}", i18n::tr(lang, TextKey::Processing), elapsed, queue_note);
        let interrupt_w: usize = interrupt_spans.iter().map(|s| s.content.chars().count()).sum();
        let avail_status = (cols[0].width as usize)
            .saturating_sub(2 + base_label.chars().count() + interrupt_w + 3);
        let status_detail = app
            .progress_status
            .as_deref()
            .filter(|_| avail_status >= 8)
            .map(|s| format!(" · {}", truncate_text(s, avail_status)))
            .unwrap_or_default();
        let mut left_spans = vec![
            Span::styled(format!("{} ", g), Style::default().fg(PALM_OR_MODE(app.mode.color())).add_modifier(Modifier::BOLD)),
            Span::styled(base_label, Style::default().fg(TEXT_MUTED)),
            Span::styled(status_detail, Style::default().fg(HIGHLIGHT_PEACH)),
        ];
        left_spans.extend(interrupt_spans);
        let right_spans = vec![
            Span::styled("enter ", Style::default().fg(TEXT_PRIMARY)),
            Span::styled(format!("{}  ", i18n::tr(lang, TextKey::QueueWord)), Style::default().fg(TEXT_DIM)),
            Span::styled("ctrl+f ", Style::default().fg(HIGHLIGHT_PEACH).add_modifier(Modifier::BOLD)),
            Span::styled(i18n::tr(lang, TextKey::ForceWord), Style::default().fg(TEXT_DIM)),
        ];
        f.render_widget(Paragraph::new(Line::from(left_spans)), cols[0]);
        f.render_widget(Paragraph::new(Line::from(right_spans)).alignment(Alignment::Right), cols[1]);
    } else if let Some((ref notice, _)) = app.clipboard_notice {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(65), Constraint::Percentage(35)])
            .split(area);
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                notice.clone(),
                Style::default().fg(COLOR_STUDY).add_modifier(Modifier::BOLD),
            ))),
            cols[0],
        );
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("^Y ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{}  ", i18n::tr(lang, TextKey::HintCtrlY)), Style::default().fg(TEXT_DIM)),
                Span::styled("^P ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(i18n::tr(lang, TextKey::HintCtrlP), Style::default().fg(TEXT_DIM)),
            ]))
            .alignment(Alignment::Right),
            cols[1],
        );
    } else {
        let queue_badge = if !app.prompt_queue.is_empty() {
            format!("{}:{} · ", i18n::tr(lang, TextKey::QueueWord), app.prompt_queue.len())
        } else {
            String::new()
        };
        let compact = area.width < 92;
        let left = if compact {
            vec![
                Span::styled(queue_badge, Style::default().fg(ACCENT_ORANGE)),
                Span::styled("@ ", Style::default().fg(HIGHLIGHT_PEACH)),
                Span::styled("file ", Style::default().fg(TEXT_DIM)),
                Span::styled("/ ", Style::default().fg(HIGHLIGHT_PEACH)),
                Span::styled("cmd ", Style::default().fg(TEXT_DIM)),
                Span::styled("tab ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(app.mode.name(), Style::default().fg(app.mode.color())),
            ]
        } else {
            vec![
                Span::styled(queue_badge, Style::default().fg(ACCENT_ORANGE)),
                Span::styled("@ ", Style::default().fg(HIGHLIGHT_PEACH)),
                Span::styled(format!("{}  ", i18n::tr(lang, TextKey::HintAtFile)), Style::default().fg(TEXT_DIM)),
                Span::styled("/ ", Style::default().fg(HIGHLIGHT_PEACH)),
                Span::styled(format!("{}  ", i18n::tr(lang, TextKey::HintSlashCmd)), Style::default().fg(TEXT_DIM)),
                Span::styled("tab ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{} ({})", i18n::tr(lang, TextKey::HintTabMode), app.mode.name()), Style::default().fg(app.mode.color())),
            ]
        };

        let mut right = if compact {
            vec![
                Span::styled("^G ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled("media ", Style::default().fg(TEXT_DIM)),
                Span::styled("^Y ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{} ", i18n::tr(lang, TextKey::HintCtrlY)), Style::default().fg(TEXT_DIM)),
                Span::styled("^O ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{} ", i18n::tr(lang, TextKey::HintCtrlO)), Style::default().fg(TEXT_DIM)),
                Span::styled("^U ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled("api ", Style::default().fg(TEXT_DIM)),
                Span::styled("^P ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{} ", i18n::tr(lang, TextKey::HintCtrlP)), Style::default().fg(TEXT_DIM)),
                Span::styled("^Xm ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled("mdl", Style::default().fg(TEXT_DIM)),
            ]
        } else {
            vec![
                Span::styled("^G ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled("media  ", Style::default().fg(TEXT_DIM)),
                Span::styled("^Y ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{}  ", i18n::tr(lang, TextKey::HintCtrlY)), Style::default().fg(TEXT_DIM)),
                Span::styled("^O ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{}  ", i18n::tr(lang, TextKey::HintCtrlO)), Style::default().fg(TEXT_DIM)),
                Span::styled("^U ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{}  ", i18n::tr(lang, TextKey::HintCtrlU)), Style::default().fg(TEXT_DIM)),
                Span::styled("^P ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled(format!("{}  ", i18n::tr(lang, TextKey::HintCtrlP)), Style::default().fg(TEXT_DIM)),
                Span::styled("^X m ", Style::default().fg(TEXT_PRIMARY)),
                Span::styled("model", Style::default().fg(TEXT_DIM)),
            ]
        };

        let left_w: usize = left.iter().map(|s| s.content.chars().count()).sum();
        let mut right_w: usize = right.iter().map(|s| s.content.chars().count()).sum();
        if left_w + right_w + 1 > area.width as usize && right.len() > 6 {
            right.truncate(right.len().saturating_sub(4));
            right_w = right.iter().map(|s| s.content.chars().count()).sum();
        }
        let right_alloc = (right_w as u16).min(area.width.saturating_sub((left_w as u16).min(area.width / 2)));
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(10), Constraint::Length(right_alloc)])
            .split(area);
        f.render_widget(Paragraph::new(Line::from(left)), cols[0]);
        f.render_widget(Paragraph::new(Line::from(right)).alignment(Alignment::Right), cols[1]);
    }
}

#[allow(non_snake_case)]
pub(crate) fn PALM_OR_MODE(c: Color) -> Color {
    if c == COLOR_PLAN { HIGHLIGHT_PEACH } else { c }
}

