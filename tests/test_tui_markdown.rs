use lontar::tui::{
    base64_encode, format_all_messages_for_copy, last_assistant_message_text, parse_inline_spans,
    parse_inline_spans_with_actions, render_assistant_markdown, split_markdown_preserving_links,
    ChatMessageItem, ClickAction,
};
use ratatui::style::{Color, Modifier, Style};

#[test]
fn test_parse_inline_spans_bold_and_code() {
    let input = "**Core LLM** · `SentenceTransformer` & `OpenAI GPT-4` (fallback)";
    let spans = parse_inline_spans(input, Style::default(), Color::Cyan);

    // Ensure raw asterisks and backticks are concealed
    for span in &spans {
        assert!(!span.content.contains("**"), "Raw ** should be stripped");
        assert!(!span.content.contains('`'), "Raw ` should be stripped");
    }

    // Verify bold span exists
    let bold_span = spans.iter().find(|s| s.content == "Core LLM");
    assert!(bold_span.is_some(), "Core LLM should be parsed as a distinct span");
    assert!(bold_span.unwrap().style.add_modifier.contains(Modifier::BOLD));

    // Verify code span exists
    let code_span = spans.iter().find(|s| s.content == "SentenceTransformer");
    assert!(code_span.is_some(), "SentenceTransformer should be parsed as a code span");
}

#[test]
fn test_render_assistant_markdown_table() {
    let markdown_table = r#"### Model yang saya gunakan

| Komponen | Teknologi | Deskripsi Singkat |
|---|---|---|
| **Core LLM** | `SentenceTransformer` | Model dasar pemahaman teks. |
| **Tokenization** | `tiktoken` | Menghitung token model. |
"#;

    let lines = render_assistant_markdown(markdown_table, Color::Cyan, 80);
    assert!(!lines.is_empty());

    // Headings must strip ###
    let heading_line = lines.iter().find(|line| {
        line.spans.iter().any(|s| s.content.contains("Model yang saya gunakan"))
    });
    assert!(heading_line.is_some());
    for span in &heading_line.unwrap().spans {
        assert!(!span.content.contains("###"), "Heading should not contain raw ###");
    }

    // Table should render with Unicode box borders
    let has_top_border = lines.iter().any(|line| {
        line.spans.iter().any(|s| s.content.contains('┌') && s.content.contains('┬'))
    });
    assert!(has_top_border, "Table should have a clean Unicode top border");

    let has_separator = lines.iter().any(|line| {
        line.spans.iter().any(|s| s.content.contains('├') && s.content.contains('┼'))
    });
    assert!(has_separator, "Table should have a clean Unicode header separator");

    let has_bottom_border = lines.iter().any(|line| {
        line.spans.iter().any(|s| s.content.contains('└') && s.content.contains('┴'))
    });
    assert!(has_bottom_border, "Table should have a clean Unicode bottom border");
}

#[test]
fn test_render_assistant_markdown_lists_and_dividers() {
    let markdown = r#"
---
- First bullet item with **bold** text
- Second bullet item
1. Step one
2. Step two
"#;

    let lines = render_assistant_markdown(markdown, Color::Cyan, 80);

    // Divider check (─ instead of raw ---)
    let has_divider = lines.iter().any(|line| {
        line.spans.iter().any(|s| s.content.contains("────") && !s.content.contains("---"))
    });
    assert!(has_divider, "Divider should be rendered as a horizontal line");

    // Bullet items check
    let has_bullet = lines.iter().any(|line| {
        line.spans.iter().any(|s| s.content.contains("• "))
    });
    assert!(has_bullet, "List item should render with a bullet point");

    // Numbered item check
    let has_num = lines.iter().any(|line| {
        line.spans.iter().any(|s| s.content.contains("1. "))
    });
    assert!(has_num, "Numbered list should render with number prefix");
}

#[test]
fn test_clickable_links_atomic_wrapping_and_copy_helpers() {
    // 1. Atomic preservation of multi-word markdown link labels during split
    let tokens = split_markdown_preserving_links(
        "Baca [File System Access API MDN](https://developer.mozilla.org/docs) ya",
    );
    assert!(tokens.contains(&"[File System Access API MDN](https://developer.mozilla.org/docs)".to_string()));

    // 2. Both [label](url) and bare https:// URLs get ClickAction::OpenUrl
    let md_rich = parse_inline_spans_with_actions(
        "Link: [Docs](https://rust-lang.org) atau https://platform.deepseek.com/api_keys.",
        Style::default(),
        Color::Yellow,
    );
    let urls: Vec<String> = md_rich
        .iter()
        .filter_map(|rs| match &rs.action {
            Some(ClickAction::OpenUrl(u)) => Some(u.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        urls,
        vec![
            "https://rust-lang.org".to_string(),
            "https://platform.deepseek.com/api_keys".to_string(),
        ]
    );

    // 3. Copy all conversation & last reply helpers + base64 OSC 52 helper
    let msgs = vec![
        ChatMessageItem {
            sender: "User".to_string(),
            text: "Apa itu Rust?".to_string(),
            reasoning: None,
            tokens: None,
            mode_name: "Plan".to_string(),
            mode_color: Color::Yellow,
            model_info: "groq".to_string(),
        },
        ChatMessageItem {
            sender: "Lontar".to_string(),
            text: "Rust adalah bahasa pemrograman sistem.".to_string(),
            reasoning: None,
            tokens: Some(42),
            mode_name: "Plan".to_string(),
            mode_color: Color::Yellow,
            model_info: "groq".to_string(),
        },
    ];
    assert_eq!(
        last_assistant_message_text(&msgs).as_deref(),
        Some("Rust adalah bahasa pemrograman sistem.")
    );
    let all = format_all_messages_for_copy(&msgs);
    assert!(all.contains("### Anda [Plan]"));
    assert!(all.contains("Apa itu Rust?"));
    assert!(all.contains("### Lontar [groq]"));
    assert!(all.contains("Rust adalah bahasa pemrograman sistem."));

    assert_eq!(base64_encode(b"Lontar"), "TG9udGFy");
}

#[test]
fn test_render_table_exact_alignment_with_long_tokens_bold_wrap_emoji_and_pipes() {
    let md = r#"| Modul | Berkas Sumber | Status & Catatan |
|---|---|---|
| **Router Multi-LLM Panjang** | `src/provider/openai.rs` | ✅ Mendukung `a | b` dan `PBKDF2-HMAC-SHA256-AES256GCM` |
| **TUI Render** | `src/tui/render/active.rs` | Menangani \| pipe escaped dan **teks tebal sangat panjang sekali** |
"#;

    let max_width = 68usize;
    let lines = render_assistant_markdown(md, Color::Cyan, max_width);
    let table_lines: Vec<_> = lines
        .iter()
        .filter(|l| {
            let s: String = l.spans.iter().map(|sp| sp.content.as_ref()).collect();
            s.contains('┌') || s.contains('├') || s.contains('└') || s.contains('│')
        })
        .collect();
    assert!(table_lines.len() >= 5, "Expected box-drawing table lines");

    let expected_w = table_lines[0].width();
    assert!(
        expected_w <= max_width,
        "Table width {} exceeded max_width {}",
        expected_w,
        max_width
    );
    for (idx, line) in table_lines.iter().enumerate() {
        let rendered: String = line.spans.iter().map(|sp| sp.content.as_ref()).collect();
        assert_eq!(
            line.width(),
            expected_w,
            "Row {} misaligned (got width {}, expected {}): {:?}",
            idx,
            line.width(),
            expected_w,
            rendered
        );
        assert!(
            !rendered.contains("**"),
            "Wrapped bold cell leaked raw ** markers: {:?}",
            rendered
        );
    }
}
