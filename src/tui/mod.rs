pub mod clipboard;
pub mod commands;
pub mod events;
pub mod guide;
pub mod markdown;
pub mod models;
pub mod notify;
pub mod render;
pub mod state;
pub mod tasks;

use ratatui::style::Color;

pub(crate) const BG_CANVAS: Color = Color::Rgb(17, 18, 21);
pub(crate) const BG_CARD: Color = Color::Rgb(24, 26, 31);
pub(crate) const BG_MODAL: Color = Color::Rgb(20, 22, 26);
pub(crate) const TEXT_PRIMARY: Color = Color::Rgb(245, 243, 238);
pub(crate) const TEXT_MUTED: Color = Color::Rgb(201, 203, 209);
pub(crate) const TEXT_DIM: Color = Color::Rgb(154, 160, 172);
pub(crate) const TEXT_DARK: Color = Color::Rgb(106, 112, 126);
pub(crate) const COLOR_BUILD: Color = Color::Rgb(56, 189, 248);
pub(crate) const COLOR_PLAN: Color = Color::Rgb(251, 191, 36);
pub(crate) const COLOR_STUDY: Color = Color::Rgb(74, 222, 128);
pub(crate) const ACCENT_ORANGE: Color = Color::Rgb(229, 199, 156);
pub(crate) const ACCENT_PURPLE: Color = Color::Rgb(242, 145, 123);
pub(crate) const HIGHLIGHT_PEACH: Color = Color::Rgb(249, 170, 151);
pub(crate) const BORDER_SUBTLE: Color = Color::Rgb(44, 48, 57);
pub(crate) const BORDER_MODAL: Color = Color::Rgb(77, 83, 97);
pub(crate) const ERROR_RED: Color = Color::Rgb(248, 113, 113);

pub(crate) const PLACEHOLDERS: &[&str] = &[
    "Ketik tugas, @file untuk lampiran, atau /command...",
    "Cari dokumentasi di web (web_search) atau bedah repo...",
    "Refactor fungsi, tambah unit test, atau susun PRD...",
    "Gunakan @ untuk pilih file • Enter antri • Ctrl+F paksa",
];

pub(crate) const TIPS: &[&str] = &[
    "Ketik @ untuk auto-complete berkas workspace ke prompt",
    "Klik langsung tautan biru untuk membuka di browser; drag teks di chat untuk salin otomatis",
    "Tekan Ctrl+Y atau ketik /copy (atau /copy all) untuk menyalin hasil & seluruh percakapan",
    "Tekan Tab untuk ganti mode: Build (Aksi), Plan (Riset/Rencana), Study (Dokumen)",
    "Saat AI sedang memproses: Enter = masuk antrean · Ctrl+F / Alt+Enter = paksa jalan",
    "Ctrl+O buka Local Permissions · Ctrl+U buka Monitor Endpoint & Token Usage",
];

pub fn mode_color_by_name(mode: &str) -> Color {
    match mode.to_lowercase().as_str() {
        "build" => COLOR_BUILD,
        "plan" | "chat" => COLOR_PLAN,
        "study" => COLOR_STUDY,
        _ => COLOR_BUILD,
    }
}

pub fn mode_name_normalized(mode: &str) -> &'static str {
    match mode.to_lowercase().as_str() {
        "plan" | "chat" => "Plan",
        "study" => "Study",
        _ => "Build",
    }
}

/// Returns tier label ("Free" or "Paid") and cost indicator ("Rp0" or "BYOK") for status badges.
pub fn provider_cost_badge(provider_id: &str, model_id: &str) -> (&'static str, &'static str) {
    let canon = crate::config::Config::canonical_provider_name(provider_id);
    let model_lower = model_id.to_lowercase();
    if canon == "openai" || canon == "anthropic" || model_lower == "deepseek-v4-pro" {
        ("Paid", "BYOK")
    } else {
        ("Free", "Rp0")
    }
}

pub use clipboard::{
    base64_encode, copy_to_clipboard, format_all_messages_for_copy, last_assistant_message_text,
    open_url_in_browser,
};
pub use commands::{PaletteItem, SlashCommandDef, PALETTE_ITEMS, SLASH_COMMANDS};
pub use events::{resolve_char_with_shift, run_tui, run_tui_with_media};
pub use guide::{format_api_error, get_provider_guide};
pub use markdown::{
    parse_inline_spans, parse_inline_spans_with_actions, render_assistant_markdown,
    render_assistant_markdown_rich, split_markdown_preserving_links,
};
pub use models::{ModelChoice, ModelChoiceItem, MODEL_CHOICES};
pub use render::{
    calculate_scanner_index, get_scanner_state, render_interrupt_status_spans,
    render_scanner_spans,
};
pub use state::{
    AppMode, ChatMessageItem, ClickAction, ClickTarget, ModelDeleteConfirm, PendingConfirmState,
    QueuedPrompt, RichSpan, SessionDeleteConfirm, TuiApp,
};
