use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use super::state::{ClickAction, RichSpan};
use super::{ACCENT_ORANGE, BORDER_SUBTLE, TEXT_DARK, TEXT_MUTED, TEXT_PRIMARY};

fn visible_len(s: &str) -> usize {
    let mut cleaned = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let mut j = i + 1;
            let mut label = String::new();
            while j < chars.len() && chars[j] != ']' && chars[j] != '\n' {
                label.push(chars[j]);
                j += 1;
            }
            if j + 1 < chars.len() && chars[j] == ']' && chars[j + 1] == '(' {
                let mut k = j + 2;
                while k < chars.len() && chars[k] != ')' && chars[k] != '\n' {
                    k += 1;
                }
                if k < chars.len() && chars[k] == ')' {
                    cleaned.push_str(&label);
                    i = k + 1;
                    continue;
                }
            }
        }
        cleaned.push(chars[i]);
        i += 1;
    }
    cleaned
        .replace("**", "")
        .replace("__", "")
        .replace("`", "")
        .replace("~~", "")
        .chars()
        .count()
}

/// Split text into whitespace-separated tokens while keeping `[label](url)` and `` `inline code` `` intact.
pub fn split_markdown_preserving_links(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut tokens = Vec::new();
    let mut cur = String::new();

    while i < len {
        if chars[i].is_whitespace() {
            if !cur.is_empty() {
                tokens.push(cur.clone());
                cur.clear();
            }
            while i < len && chars[i].is_whitespace() {
                i += 1;
            }
            continue;
        }

        // Keep `[label with spaces](url)` as an unbreakable token
        if chars[i] == '[' {
            let mut j = i + 1;
            while j < len && chars[j] != ']' && chars[j] != '\n' {
                j += 1;
            }
            if j + 1 < len && chars[j] == ']' && chars[j + 1] == '(' {
                let mut k = j + 2;
                while k < len && chars[k] != ')' && chars[k] != '\n' {
                    k += 1;
                }
                if k < len && chars[k] == ')' {
                    for c in &chars[i..=k] {
                        cur.push(*c);
                    }
                    i = k + 1;
                    continue;
                }
            }
        }

        // Keep `` `inline code` `` together unless huge
        if chars[i] == '`' {
            let mut k = i + 1;
            while k < len && chars[k] != '`' && chars[k] != '\n' {
                k += 1;
            }
            if k < len && chars[k] == '`' && (k - i) <= 42 {
                for c in &chars[i..=k] {
                    cur.push(*c);
                }
                i = k + 1;
                continue;
            }
        }

        cur.push(chars[i]);
        i += 1;
    }

    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

pub(crate) fn wrap_words(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![text.to_string()];
    }
    let words = split_markdown_preserving_links(text);
    if words.is_empty() {
        return vec![String::new()];
    }

    let mut lines = Vec::new();
    let mut current_line = String::new();
    let mut current_len = 0;

    for word in words {
        let word_vis_len = visible_len(&word);

        if current_line.is_empty() {
            current_line.push_str(&word);
            current_len = word_vis_len;
        } else if current_len + 1 + word_vis_len <= max_width {
            current_line.push(' ');
            current_line.push_str(&word);
            current_len += 1 + word_vis_len;
        } else {
            lines.push(current_line);
            current_line = word;
            current_len = word_vis_len;
        }
    }

    if !current_line.is_empty() {
        lines.push(current_line);
    }

    lines
}

pub fn parse_inline_spans_with_actions(
    input: &str,
    base_style: Style,
    _mode_color: Color,
) -> Vec<RichSpan> {
    let mut spans = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut current_text = String::new();

    let code_style = Style::default()
        .fg(Color::Rgb(250, 204, 21))
        .add_modifier(Modifier::BOLD);

    let bold_style = base_style
        .fg(TEXT_PRIMARY)
        .add_modifier(Modifier::BOLD);

    let italic_style = base_style.add_modifier(Modifier::ITALIC);

    let bold_italic_style = base_style
        .fg(TEXT_PRIMARY)
        .add_modifier(Modifier::BOLD | Modifier::ITALIC);

    let strike_style = base_style.add_modifier(Modifier::CROSSED_OUT);

    let link_style = Style::default()
        .fg(Color::Rgb(96, 165, 250))
        .add_modifier(Modifier::UNDERLINED);

    let flush = |spans: &mut Vec<RichSpan>, buf: &mut String, style: Style| {
        if !buf.is_empty() {
            spans.push(RichSpan {
                text: buf.clone(),
                style,
                action: None,
            });
            buf.clear();
        }
    };

    while i < len {
        // 1. Inline code: `code`
        if chars[i] == '`' {
            flush(&mut spans, &mut current_text, base_style);
            i += 1;
            let mut code_buf = String::new();
            while i < len && chars[i] != '`' {
                code_buf.push(chars[i]);
                i += 1;
            }
            if i < len && chars[i] == '`' {
                i += 1;
            }
            spans.push(RichSpan {
                text: code_buf,
                style: code_style,
                action: None,
            });
            continue;
        }

        // 2. Bold italic: ***text***
        if i + 2 < len && chars[i] == '*' && chars[i + 1] == '*' && chars[i + 2] == '*' {
            flush(&mut spans, &mut current_text, base_style);
            i += 3;
            let mut buf = String::new();
            while i + 2 < len && !(chars[i] == '*' && chars[i + 1] == '*' && chars[i + 2] == '*') {
                buf.push(chars[i]);
                i += 1;
            }
            if i + 2 < len {
                i += 3;
            }
            spans.push(RichSpan {
                text: buf,
                style: bold_italic_style,
                action: None,
            });
            continue;
        }

        // 3. Bold: **text** or __text__
        if (i + 1 < len && chars[i] == '*' && chars[i + 1] == '*')
            || (i + 1 < len && chars[i] == '_' && chars[i + 1] == '_')
        {
            let marker = chars[i];
            flush(&mut spans, &mut current_text, base_style);
            i += 2;
            let mut buf = String::new();
            while i + 1 < len && !(chars[i] == marker && chars[i + 1] == marker) {
                buf.push(chars[i]);
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            }
            spans.push(RichSpan {
                text: buf,
                style: bold_style,
                action: None,
            });
            continue;
        }

        // 4. Strikethrough: ~~text~~
        if i + 1 < len && chars[i] == '~' && chars[i + 1] == '~' {
            flush(&mut spans, &mut current_text, base_style);
            i += 2;
            let mut buf = String::new();
            while i + 1 < len && !(chars[i] == '~' && chars[i + 1] == '~') {
                buf.push(chars[i]);
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            }
            spans.push(RichSpan {
                text: buf,
                style: strike_style,
                action: None,
            });
            continue;
        }

        // 5. Italic: *text*
        if chars[i] == '*' && i + 1 < len && chars[i + 1] != ' ' {
            flush(&mut spans, &mut current_text, base_style);
            i += 1;
            let mut buf = String::new();
            while i < len && chars[i] != '*' && chars[i] != '\n' {
                buf.push(chars[i]);
                i += 1;
            }
            if i < len && chars[i] == '*' {
                i += 1;
            }
            spans.push(RichSpan {
                text: buf,
                style: italic_style,
                action: None,
            });
            continue;
        }

        // 6. Markdown links: [label](url)
        if chars[i] == '[' {
            let mut label = String::new();
            let mut j = i + 1;
            while j < len && chars[j] != ']' && chars[j] != '\n' {
                label.push(chars[j]);
                j += 1;
            }
            if j + 1 < len && chars[j] == ']' && chars[j + 1] == '(' {
                let mut k = j + 2;
                let mut url = String::new();
                while k < len && chars[k] != ')' && chars[k] != '\n' {
                    url.push(chars[k]);
                    k += 1;
                }
                if k < len && chars[k] == ')' {
                    flush(&mut spans, &mut current_text, base_style);
                    let clean_url = url.trim().to_string();
                    let action = if clean_url.starts_with("http://") || clean_url.starts_with("https://") {
                        Some(ClickAction::OpenUrl(clean_url))
                    } else {
                        None
                    };
                    spans.push(RichSpan {
                        text: label,
                        style: link_style,
                        action,
                    });
                    i = k + 1;
                    continue;
                }
            }
        }

        // 7. Bare URLs: https://... or http://...
        let rest_slice: String = chars[i..len.min(i + 8)].iter().collect();
        if (rest_slice.starts_with("https://") || rest_slice.starts_with("http://"))
            && (i == 0 || chars[i - 1].is_whitespace() || matches!(chars[i - 1], '(' | '<' | ':' | '"'))
        {
            flush(&mut spans, &mut current_text, base_style);
            let mut raw_url = String::new();
            let mut j = i;
            while j < len && !chars[j].is_whitespace() && !matches!(chars[j], '<' | '>' | '"') {
                raw_url.push(chars[j]);
                j += 1;
            }
            let trimmed_url = raw_url.trim_end_matches([',', '.', ';', ')', ']', '!']).to_string();
            let suffix_len = raw_url.chars().count().saturating_sub(trimmed_url.chars().count());
            spans.push(RichSpan {
                text: trimmed_url.clone(),
                style: link_style,
                action: Some(ClickAction::OpenUrl(trimmed_url)),
            });
            if suffix_len > 0 {
                let suffix: String = raw_url.chars().skip(raw_url.chars().count() - suffix_len).collect();
                current_text.push_str(&suffix);
            }
            i = j;
            continue;
        }

        current_text.push(chars[i]);
        i += 1;
    }

    flush(&mut spans, &mut current_text, base_style);
    spans
}

pub fn parse_inline_spans(input: &str, base_style: Style, mode_color: Color) -> Vec<Span<'static>> {
    parse_inline_spans_with_actions(input, base_style, mode_color)
        .into_iter()
        .map(|rs| Span::styled(rs.text, rs.style))
        .collect()
}

fn is_table_row(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.matches('|').count() >= 2
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !is_table_row(trimmed) {
        return false;
    }
    let content = trimmed.trim_matches('|');
    content.chars().all(|c| c == '-' || c == ':' || c == '|' || c == ' ')
}

fn parse_numbered_list(line: &str) -> Option<(&str, &str)> {
    if let Some(dot_idx) = line.find(". ") {
        let prefix = &line[..dot_idx];
        if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit()) {
            return Some((prefix, line[dot_idx + 2..].trim()));
        }
    }
    None
}

fn split_table_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let core = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let core = if core.ends_with('|') && !core.ends_with("\\|") {
        &core[..core.len() - 1]
    } else {
        core
    };
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut in_code = false;
    let mut chars = core.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push('|');
            continue;
        }
        if ch == '`' {
            in_code = !in_code;
            cur.push(ch);
            continue;
        }
        if ch == '|' && !in_code {
            cells.push(cur.trim().to_string());
            cur.clear();
            continue;
        }
        cur.push(ch);
    }
    cells.push(cur.trim().to_string());
    cells
}

fn char_display_width(ch: char) -> usize {
    let mut buf = [0u8; 4];
    let s: &str = ch.encode_utf8(&mut buf);
    Span::raw(s).width()
}

/// Wrap already-parsed styled spans to exact terminal cell width (handles bold/code across wraps,
/// wide Unicode/emoji, and hard-breaks unbreakable long paths/URLs so table borders never misalign).
fn wrap_styled_spans(spans: Vec<Span<'static>>, max_width: usize) -> Vec<(Vec<Span<'static>>, usize)> {
    let limit = max_width.max(1);
    let mut out: Vec<(Vec<Span<'static>>, usize)> = Vec::new();
    let mut cur_line: Vec<Span<'static>> = Vec::new();
    let mut cur_w: usize = 0;

    let push_styled = |line: &mut Vec<Span<'static>>, text: String, style: Style| {
        if text.is_empty() {
            return;
        }
        if let Some(last) = line.last_mut() {
            if last.style == style {
                last.content.to_mut().push_str(&text);
                return;
            }
        }
        line.push(Span::styled(text, style));
    };

    let mut pending_space: Option<Style> = None;

    for span in spans {
        let style = span.style;
        let text = span.content.into_owned();
        let mut chars = text.chars().peekable();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                while chars.peek().map(|ch| ch.is_whitespace()).unwrap_or(false) {
                    chars.next();
                }
                if cur_w > 0 {
                    pending_space = Some(style);
                }
                continue;
            }
            let mut word = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                word.push(ch);
                chars.next();
            }
            let word_w = Span::raw(word.as_str()).width();
            let space_w = if pending_space.is_some() && cur_w > 0 { 1 } else { 0 };

            if cur_w + space_w + word_w <= limit {
                if let Some(sp_style) = pending_space.take() {
                    if cur_w > 0 {
                        push_styled(&mut cur_line, " ".to_string(), sp_style);
                        cur_w += 1;
                    }
                }
                push_styled(&mut cur_line, word, style);
                cur_w += word_w;
            } else if word_w <= limit {
                pending_space = None;
                if !cur_line.is_empty() {
                    out.push((std::mem::take(&mut cur_line), cur_w));
                }
                push_styled(&mut cur_line, word, style);
                cur_w = word_w;
            } else {
                // Hard-break unbreakable token wider than column
                pending_space = None;
                if !cur_line.is_empty() {
                    out.push((std::mem::take(&mut cur_line), cur_w));
                    cur_w = 0;
                }
                let mut piece = String::new();
                let mut piece_w = 0usize;
                for ch in word.chars() {
                    let cw = char_display_width(ch);
                    if piece_w > 0 && piece_w + cw > limit {
                        push_styled(&mut cur_line, std::mem::take(&mut piece), style);
                        out.push((std::mem::take(&mut cur_line), piece_w));
                        piece_w = 0;
                    }
                    piece.push(ch);
                    piece_w += cw;
                }
                if !piece.is_empty() {
                    push_styled(&mut cur_line, piece, style);
                    cur_w = piece_w;
                }
            }
        }
    }

    if !cur_line.is_empty() || out.is_empty() {
        out.push((cur_line, cur_w));
    }
    out
}

fn render_table(table_lines: &[&str], mode_color: Color, max_width: usize) -> Vec<Line<'static>> {
    let mut lines_out = Vec::new();
    let mut parsed_rows: Vec<Vec<String>> = Vec::new();

    for t_line in table_lines {
        let trimmed = t_line.trim();
        if is_table_separator(trimmed) {
            continue;
        }
        let cells = split_table_cells(trimmed);
        if !cells.is_empty() && cells.iter().any(|c| !c.is_empty()) {
            parsed_rows.push(cells);
        }
    }

    if parsed_rows.is_empty() {
        return lines_out;
    }

    let num_cols = parsed_rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if num_cols == 0 {
        return lines_out;
    }
    for row in &mut parsed_rows {
        while row.len() < num_cols {
            row.push(String::new());
        }
    }

    // 3-space left indent + borders (`num_cols * 3 + 1`) must fit strictly inside `max_width`
    let avail_width = max_width.saturating_sub(3);
    let border_overhead = num_cols * 3 + 1;
    let min_col = 6usize;

    // If available width is too narrow or columns > 5, render as clean indented cards
    if avail_width < border_overhead + num_cols * min_col || num_cols > 5 {
        let headers = &parsed_rows[0];
        for row in parsed_rows.iter().skip(1) {
            let title = row.get(0).map(|s| s.as_str()).unwrap_or("Item");
            lines_out.push(Line::from(vec![
                Span::raw("   "),
                Span::styled("▪ ", Style::default().fg(mode_color)),
                Span::styled(format!("{}: ", headers.get(0).map(|s| s.as_str()).unwrap_or("")), Style::default().fg(TEXT_DARK)),
            ]));
            let mut title_spans = vec![Span::raw("     ")];
            title_spans.extend(parse_inline_spans(title, Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD), mode_color));
            lines_out.push(Line::from(title_spans));

            for c in 1..num_cols {
                if let Some(val) = row.get(c) {
                    let header_name = headers.get(c).map(|s| s.as_str()).unwrap_or("");
                    let prefix = format!("     {}: ", header_name);
                    let wrapped = wrap_styled_spans(
                        parse_inline_spans(val, Style::default().fg(TEXT_MUTED), mode_color),
                        avail_width.saturating_sub(prefix.chars().count() + 2).max(12),
                    );
                    for (w_idx, (w_spans, _)) in wrapped.into_iter().enumerate() {
                        let mut spans = Vec::new();
                        if w_idx == 0 {
                            spans.push(Span::styled(prefix.clone(), Style::default().fg(TEXT_DARK)));
                        } else {
                            spans.push(Span::raw(" ".repeat(prefix.chars().count())));
                        }
                        spans.extend(w_spans);
                        lines_out.push(Line::from(spans));
                    }
                }
            }
            lines_out.push(Line::from(""));
        }
        return lines_out;
    }

    // Normal width: Render Unicode Box-Drawing Table with exact cell-width alignment
    let usable_text_width = avail_width.saturating_sub(border_overhead);

    // Measure exact rendered display width per column (including Unicode/emoji width)
    let mut desired_widths = vec![3usize; num_cols];
    for row in &parsed_rows {
        for (c, cell) in row.iter().enumerate() {
            if c < num_cols {
                let w: usize = parse_inline_spans(cell, Style::default(), mode_color)
                    .iter()
                    .map(Span::width)
                    .sum();
                desired_widths[c] = desired_widths[c].max(w);
            }
        }
    }

    let total_desired: usize = desired_widths.iter().sum();
    let mut col_widths = vec![min_col; num_cols];

    if total_desired <= usable_text_width {
        col_widths = desired_widths;
    } else {
        for c in 0..num_cols {
            let proportion = (desired_widths[c] as f32 / total_desired.max(1) as f32) * usable_text_width as f32;
            col_widths[c] = (proportion.floor() as usize).max(min_col).min(desired_widths[c]);
        }
        // Shrink widest column iteratively if min_col clamping pushed total over budget
        while col_widths.iter().sum::<usize>() > usable_text_width {
            if let Some((idx, _)) = col_widths
                .iter()
                .enumerate()
                .filter(|&(_, &w)| w > min_col)
                .max_by_key(|&(_, &w)| w)
            {
                col_widths[idx] -= 1;
            } else {
                break;
            }
        }
        // Distribute any leftover width to columns that still need more room
        while col_widths.iter().sum::<usize>() < usable_text_width {
            if let Some((idx, _)) = col_widths
                .iter()
                .enumerate()
                .filter(|&(c, &w)| w < desired_widths[c])
                .max_by_key(|&(c, &w)| desired_widths[c] - w)
            {
                col_widths[idx] += 1;
            } else {
                break;
            }
        }
    }

    // Top border: ┌───────┬────────┬────────┐
    let mut top = String::from("   ┌");
    for (c, &w) in col_widths.iter().enumerate() {
        top.push_str(&"─".repeat(w + 2));
        if c + 1 < num_cols {
            top.push('┬');
        } else {
            top.push('┐');
        }
    }
    lines_out.push(Line::from(Span::styled(top, Style::default().fg(BORDER_SUBTLE))));

    // Header row (styled spans wrapped AFTER inline parsing)
    let header_style = Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD);
    let header_row = &parsed_rows[0];
    let mut header_sublines: Vec<Vec<(Vec<Span<'static>>, usize)>> = Vec::new();
    for c in 0..num_cols {
        let text = header_row.get(c).map(|s| s.as_str()).unwrap_or("");
        let parsed = parse_inline_spans(text, header_style, mode_color);
        header_sublines.push(wrap_styled_spans(parsed, col_widths[c]));
    }
    let header_height = header_sublines.iter().map(|v| v.len()).max().unwrap_or(1);
    for h in 0..header_height {
        let mut spans = vec![
            Span::raw("   "),
            Span::styled("│", Style::default().fg(BORDER_SUBTLE)),
        ];
        for c in 0..num_cols {
            spans.push(Span::raw(" "));
            if let Some((cell_spans, cell_w)) = header_sublines[c].get(h) {
                spans.extend(cell_spans.clone());
                let pad = col_widths[c].saturating_sub(*cell_w);
                if pad > 0 {
                    spans.push(Span::raw(" ".repeat(pad)));
                }
            } else {
                spans.push(Span::raw(" ".repeat(col_widths[c])));
            }
            spans.push(Span::raw(" "));
            spans.push(Span::styled("│", Style::default().fg(BORDER_SUBTLE)));
        }
        lines_out.push(Line::from(spans));
    }

    // Header separator: ├───────┼────────┼────────┤
    let mut sep = String::from("   ├");
    for (c, &w) in col_widths.iter().enumerate() {
        sep.push_str(&"─".repeat(w + 2));
        if c + 1 < num_cols {
            sep.push('┼');
        } else {
            sep.push('┤');
        }
    }
    lines_out.push(Line::from(Span::styled(sep, Style::default().fg(BORDER_SUBTLE))));

    // Data rows
    for row in parsed_rows.iter().skip(1) {
        let mut row_sublines: Vec<Vec<(Vec<Span<'static>>, usize)>> = Vec::new();
        for c in 0..num_cols {
            let text = row.get(c).map(|s| s.as_str()).unwrap_or("");
            let base_cell_style = if c == 0 {
                Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT_MUTED)
            };
            let parsed = parse_inline_spans(text, base_cell_style, mode_color);
            row_sublines.push(wrap_styled_spans(parsed, col_widths[c]));
        }
        let row_height = row_sublines.iter().map(|v| v.len()).max().unwrap_or(1);
        for h in 0..row_height {
            let mut spans = vec![
                Span::raw("   "),
                Span::styled("│", Style::default().fg(BORDER_SUBTLE)),
            ];
            for c in 0..num_cols {
                spans.push(Span::raw(" "));
                if let Some((cell_spans, cell_w)) = row_sublines[c].get(h) {
                    spans.extend(cell_spans.clone());
                    let pad = col_widths[c].saturating_sub(*cell_w);
                    if pad > 0 {
                        spans.push(Span::raw(" ".repeat(pad)));
                    }
                } else {
                    spans.push(Span::raw(" ".repeat(col_widths[c])));
                }
                spans.push(Span::raw(" "));
                spans.push(Span::styled("│", Style::default().fg(BORDER_SUBTLE)));
            }
            lines_out.push(Line::from(spans));
        }
    }

    // Bottom border: └───────┴────────┴────────┘
    let mut bot = String::from("   └");
    for (c, &w) in col_widths.iter().enumerate() {
        bot.push_str(&"─".repeat(w + 2));
        if c + 1 < num_cols {
            bot.push('┴');
        } else {
            bot.push('┘');
        }
    }
    lines_out.push(Line::from(Span::styled(bot, Style::default().fg(BORDER_SUBTLE))));
    lines_out.push(Line::from(""));

    lines_out
}

fn rich_line_plain(s: &str, style: Style) -> Vec<RichSpan> {
    vec![RichSpan {
        text: s.to_string(),
        style,
        action: None,
    }]
}

fn highlight_code_line(line: &str, lang: &str) -> Vec<RichSpan> {
    let l = lang.trim().to_ascii_lowercase();
    let plain_style = Style::default().fg(Color::Rgb(226, 230, 238));
    let kw_style = Style::default().fg(ACCENT_ORANGE).add_modifier(Modifier::BOLD);
    let str_style = Style::default().fg(Color::Rgb(134, 239, 172));
    let num_style = Style::default().fg(Color::Rgb(251, 191, 36));
    let com_style = Style::default().fg(Color::Rgb(138, 146, 162)).add_modifier(Modifier::ITALIC);
    let type_style = Style::default().fg(Color::Rgb(229, 199, 156));
    let fn_style = Style::default().fg(Color::Rgb(125, 211, 252));
    let attr_style = Style::default().fg(Color::Rgb(196, 181, 253));

    if l == "diff" || l == "patch" {
        let style = if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@") {
            fn_style.add_modifier(Modifier::BOLD)
        } else if line.starts_with('+') {
            Style::default().fg(Color::Rgb(74, 222, 128))
        } else if line.starts_with('-') {
            Style::default().fg(Color::Rgb(248, 113, 113))
        } else {
            plain_style
        };
        return vec![RichSpan {
            text: line.to_string(),
            style,
            action: None,
        }];
    }

    let is_hash_comment = matches!(
        l.as_str(),
        "python" | "py" | "bash" | "sh" | "zsh" | "shell" | "yaml" | "yml" | "toml" | "ruby" | "rb"
    );
    let is_sql = matches!(l.as_str(), "sql" | "postgres" | "sqlite" | "mysql");
    let is_json = matches!(l.as_str(), "json" | "jsonc");
    let is_rust = matches!(l.as_str(), "rust" | "rs");

    let push = |out: &mut Vec<RichSpan>, text: &str, style: Style| {
        if text.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last.style == style && last.action.is_none() {
                last.text.push_str(text);
                return;
            }
        }
        out.push(RichSpan {
            text: text.to_string(),
            style,
            action: None,
        });
    };

    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    let mut out: Vec<RichSpan> = Vec::new();
    let mut i = 0usize;

    while i < len {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        if (!is_hash_comment && !is_sql && ch == '/' && next == Some('/'))
            || (is_hash_comment && ch == '#')
            || (is_sql && ch == '-' && next == Some('-'))
        {
            let rest: String = chars[i..].iter().collect();
            push(&mut out, &rest, com_style);
            break;
        }

        if ch == '"' || ch == '\'' || (ch == '`' && !is_rust) {
            if is_rust && ch == '\'' && next.map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false) && chars.get(i + 2) != Some(&'\'') {
                let mut end = i + 2;
                while end < len && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let tok: String = chars[i..end].iter().collect();
                push(&mut out, &tok, type_style);
                i = end;
                continue;
            }
            let quote = ch;
            let mut end = i + 1;
            while end < len {
                if chars[end] == '\\' {
                    end = (end + 2).min(len);
                    continue;
                }
                if chars[end] == quote {
                    end += 1;
                    break;
                }
                end += 1;
            }
            let tok: String = chars[i..end].iter().collect();
            let style = if is_json && quote == '"' {
                let mut look = end;
                while look < len && chars[look].is_whitespace() {
                    look += 1;
                }
                if chars.get(look) == Some(&':') { attr_style } else { str_style }
            } else {
                str_style
            };
            push(&mut out, &tok, style);
            i = end;
            continue;
        }

        if ch == '@' && next.map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false) {
            let mut end = i + 2;
            while end < len && (chars[end].is_ascii_alphanumeric() || chars[end] == '_' || chars[end] == '.') {
                end += 1;
            }
            let tok: String = chars[i..end].iter().collect();
            push(&mut out, &tok, attr_style);
            i = end;
            continue;
        }

        if ch.is_ascii_digit()
            && (i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_'))
        {
            let mut end = i + 1;
            while end < len && (chars[end].is_ascii_hexdigit() || matches!(chars[end], '.' | '_' | 'x' | 'b' | 'X' | 'B')) {
                end += 1;
            }
            let tok: String = chars[i..end].iter().collect();
            push(&mut out, &tok, num_style);
            i = end;
            continue;
        }

        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut end = i + 1;
            while end < len && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            let word: String = chars[i..end].iter().collect();
            let is_kw = if is_json {
                matches!(word.as_str(), "true" | "false" | "null")
            } else if is_sql {
                matches!(
                    word.to_ascii_uppercase().as_str(),
                    "SELECT" | "FROM" | "WHERE" | "INSERT" | "INTO" | "VALUES" | "UPDATE" | "SET"
                        | "DELETE" | "CREATE" | "TABLE" | "JOIN" | "LEFT" | "RIGHT" | "INNER" | "ON"
                        | "AS" | "AND" | "OR" | "NOT" | "NULL" | "ORDER" | "BY" | "GROUP" | "LIMIT"
                )
            } else {
                matches!(
                    word.as_str(),
                    "fn" | "let" | "mut" | "pub" | "struct" | "enum" | "impl" | "trait" | "use"
                        | "mod" | "match" | "if" | "else" | "for" | "while" | "loop" | "return"
                        | "async" | "await" | "const" | "static" | "type" | "where" | "crate"
                        | "self" | "Self" | "true" | "false" | "None" | "Some" | "Ok" | "Err"
                        | "function" | "var" | "class" | "import" | "export" | "from" | "default"
                        | "try" | "catch" | "finally" | "throw" | "new" | "null" | "undefined"
                        | "def" | "elif" | "except" | "pass" | "with" | "yield" | "lambda" | "True"
                        | "False" | "fun" | "val" | "object" | "data" | "sealed" | "override"
                        | "suspend" | "when" | "package" | "public" | "private" | "protected"
                        | "void" | "int" | "bool" | "interface" | "extends" | "implements" | "in"
                )
            };

            if is_kw {
                push(&mut out, &word, kw_style);
            } else if is_rust && chars.get(end) == Some(&'!') {
                let mut macro_tok = word;
                macro_tok.push('!');
                push(&mut out, &macro_tok, fn_style);
                end += 1;
            } else if chars.get(end) == Some(&'(') {
                push(&mut out, &word, fn_style);
            } else if word.len() > 1 && word.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) {
                push(&mut out, &word, type_style);
            } else {
                push(&mut out, &word, plain_style);
            }
            i = end;
            continue;
        }

        let s = ch.to_string();
        push(&mut out, &s, plain_style);
        i += 1;
    }

    if out.is_empty() {
        out.push(RichSpan {
            text: String::new(),
            style: plain_style,
            action: None,
        });
    }
    out
}

pub fn render_assistant_markdown_rich(
    text: &str,
    mode_color: Color,
    max_width: usize,
) -> Vec<Vec<RichSpan>> {
    let mut lines_out: Vec<Vec<RichSpan>> = Vec::new();
    let raw_lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    let mut in_code_block = false;
    let mut code_lang = String::new();

    while i < raw_lines.len() {
        let line = raw_lines[i];
        let trimmed = line.trim();

        // 1. Code block toggles
        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            let lang = trimmed.trim_start_matches('`').trim();
            if in_code_block {
                code_lang = lang.to_string();
                let title = if lang.is_empty() { "code".to_string() } else { lang.to_string() };
                // Look ahead to collect the code block body so [Salin] copies only this block.
                let mut block_lines = Vec::new();
                let mut look = i + 1;
                while look < raw_lines.len() && !raw_lines[look].trim().starts_with("```") {
                    block_lines.push(raw_lines[look]);
                    look += 1;
                }
                let code_body = block_lines.join("\n");
                let bar_len = max_width.saturating_sub(title.chars().count() + 19).min(42).max(4);
                lines_out.push(vec![
                    RichSpan { text: "   ".to_string(), style: Style::default(), action: None },
                    RichSpan {
                        text: format!("┌─ {} {} ", title, "─".repeat(bar_len)),
                        style: Style::default().fg(BORDER_SUBTLE),
                        action: None,
                    },
                    RichSpan {
                        text: "[Salin]".to_string(),
                        style: Style::default().fg(ACCENT_ORANGE).add_modifier(Modifier::BOLD),
                        action: Some(ClickAction::CopyText(code_body, "Blok kode")),
                    },
                ]);
            } else {
                code_lang.clear();
                let bar_len = max_width.saturating_sub(6).min(56);
                lines_out.push(vec![
                    RichSpan { text: "   ".to_string(), style: Style::default(), action: None },
                    RichSpan {
                        text: format!("└{}", "─".repeat(bar_len)),
                        style: Style::default().fg(BORDER_SUBTLE),
                        action: None,
                    },
                ]);
                lines_out.push(Vec::new());
            }
            i += 1;
            continue;
        }

        if in_code_block {
            if code_lang.eq_ignore_ascii_case("qr") {
                lines_out.push(vec![
                    RichSpan { text: "   ".to_string(), style: Style::default(), action: None },
                    RichSpan {
                        text: line.to_string(),
                        style: Style::default().fg(Color::White).bg(Color::Black),
                        action: None,
                    },
                ]);
                i += 1;
                continue;
            }
            let mut row = vec![
                RichSpan { text: "   ".to_string(), style: Style::default(), action: None },
                RichSpan { text: "│ ".to_string(), style: Style::default().fg(BORDER_SUBTLE), action: None },
            ];
            row.extend(highlight_code_line(line, &code_lang));
            lines_out.push(row);
            i += 1;
            continue;
        }

        // 2. Empty line
        if trimmed.is_empty() {
            lines_out.push(Vec::new());
            i += 1;
            continue;
        }

        // 3. Markdown Table detection
        if is_table_row(trimmed) {
            let mut table_block = Vec::new();
            while i < raw_lines.len() && is_table_row(raw_lines[i].trim()) {
                table_block.push(raw_lines[i].trim());
                i += 1;
            }
            for tline in render_table(&table_block, mode_color, max_width) {
                let rspans = tline
                    .spans
                    .into_iter()
                    .map(|sp| RichSpan {
                        text: sp.content.into_owned(),
                        style: sp.style,
                        action: None,
                    })
                    .collect();
                lines_out.push(rspans);
            }
            continue;
        }

        // 4. Headings
        if trimmed.starts_with("# ") {
            let title = trimmed[2..].trim();
            lines_out.push(Vec::new());
            let mut spans = rich_line_plain("   ", Style::default());
            spans.extend(parse_inline_spans_with_actions(
                title,
                Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                mode_color,
            ));
            lines_out.push(spans);
            lines_out.push(Vec::new());
            i += 1;
            continue;
        }
        if trimmed.starts_with("## ") {
            let title = trimmed[3..].trim();
            lines_out.push(Vec::new());
            let mut spans = rich_line_plain("   ", Style::default());
            spans.extend(parse_inline_spans_with_actions(
                title,
                Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
                mode_color,
            ));
            lines_out.push(spans);
            i += 1;
            continue;
        }
        if trimmed.starts_with("### ") {
            let title = trimmed[4..].trim();
            let mut spans = rich_line_plain("   ", Style::default());
            spans.extend(parse_inline_spans_with_actions(
                title,
                Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                mode_color,
            ));
            lines_out.push(spans);
            i += 1;
            continue;
        }
        if trimmed.starts_with("#### ") {
            let title = trimmed[5..].trim();
            let mut spans = rich_line_plain("   ", Style::default());
            spans.extend(parse_inline_spans_with_actions(
                title,
                Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
                mode_color,
            ));
            lines_out.push(spans);
            i += 1;
            continue;
        }

        // 5. Horizontal divider
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            let line_len = max_width.saturating_sub(6).min(64);
            lines_out.push(vec![
                RichSpan { text: "   ".to_string(), style: Style::default(), action: None },
                RichSpan {
                    text: "─".repeat(line_len),
                    style: Style::default().fg(BORDER_SUBTLE),
                    action: None,
                },
            ]);
            i += 1;
            continue;
        }

        // 6. Blockquote (> ...)
        if trimmed.starts_with("> ") {
            let quote_text = &trimmed[2..];
            let wrapped = wrap_words(quote_text, max_width.saturating_sub(8));
            for q in wrapped {
                let mut spans = vec![
                    RichSpan { text: "   ".to_string(), style: Style::default(), action: None },
                    RichSpan { text: "│ ".to_string(), style: Style::default().fg(mode_color), action: None },
                ];
                spans.extend(parse_inline_spans_with_actions(
                    &q,
                    Style::default().fg(TEXT_MUTED).add_modifier(Modifier::ITALIC),
                    mode_color,
                ));
                lines_out.push(spans);
            }
            i += 1;
            continue;
        }

        // 7. Unordered list (- item, * item, + item, • item)
        let bullet_rest = if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
            Some(&trimmed[2..])
        } else {
            trimmed.strip_prefix("• ").map(str::trim_start)
        };
        if let Some(item_text) = bullet_rest {
            let indent_cols = line.len().saturating_sub(line.trim_start().len()).min(6);
            let lead = " ".repeat(3 + indent_cols);
            let cont = " ".repeat(5 + indent_cols);
            let wrapped = wrap_words(item_text, max_width.saturating_sub(8 + indent_cols).max(16));
            for (idx, w) in wrapped.iter().enumerate() {
                let mut spans = Vec::new();
                if idx == 0 {
                    spans.push(RichSpan { text: lead.clone(), style: Style::default(), action: None });
                    spans.push(RichSpan { text: "• ".to_string(), style: Style::default().fg(mode_color), action: None });
                } else {
                    spans.push(RichSpan { text: cont.clone(), style: Style::default(), action: None });
                }
                spans.extend(parse_inline_spans_with_actions(
                    w,
                    Style::default().fg(TEXT_MUTED),
                    mode_color,
                ));
                lines_out.push(spans);
            }
            i += 1;
            continue;
        }

        // 8. Ordered list (1. item, 2. item, etc.)
        if let Some((num_str, rest)) = parse_numbered_list(trimmed) {
            let prefix = format!("   {}. ", num_str);
            let continuation_spaces = " ".repeat(prefix.len());
            let wrapped = wrap_words(rest, max_width.saturating_sub(prefix.len() + 3).max(16));
            for (idx, w) in wrapped.iter().enumerate() {
                let mut spans = Vec::new();
                if idx == 0 {
                    spans.push(RichSpan {
                        text: prefix.clone(),
                        style: Style::default().fg(mode_color),
                        action: None,
                    });
                } else {
                    spans.push(RichSpan {
                        text: continuation_spaces.clone(),
                        style: Style::default(),
                        action: None,
                    });
                }
                spans.extend(parse_inline_spans_with_actions(
                    w,
                    Style::default().fg(TEXT_MUTED),
                    mode_color,
                ));
                lines_out.push(spans);
            }
            i += 1;
            continue;
        }

        // 9. Document grounding source citation tags
        if trimmed.contains("[Source:") || trimmed.contains("[Grounding:") || trimmed.contains("[Konten File") {
            lines_out.push(vec![
                RichSpan { text: "   ".to_string(), style: Style::default(), action: None },
                RichSpan { text: "📄 ".to_string(), style: Style::default().fg(ACCENT_ORANGE), action: None },
                RichSpan { text: trimmed.to_string(), style: Style::default().fg(ACCENT_ORANGE), action: None },
            ]);
            i += 1;
            continue;
        }

        // 10. Normal paragraph
        let wrapped = wrap_words(line, max_width.saturating_sub(6).max(16));
        for p in wrapped {
            let mut spans = rich_line_plain("   ", Style::default());
            spans.extend(parse_inline_spans_with_actions(
                &p,
                Style::default().fg(TEXT_MUTED),
                mode_color,
            ));
            lines_out.push(spans);
        }
        i += 1;
    }

    lines_out
}

pub fn render_assistant_markdown(text: &str, mode_color: Color, max_width: usize) -> Vec<Line<'static>> {
    render_assistant_markdown_rich(text, mode_color, max_width)
        .into_iter()
        .map(|row| {
            Line::from(
                row.into_iter()
                    .map(|rs| Span::styled(rs.text, rs.style))
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

pub(crate) fn wrap_rich_spans_to_width(spans: Vec<RichSpan>, max_width: usize) -> Vec<Vec<RichSpan>> {
    if spans.is_empty() || max_width == 0 {
        return vec![spans];
    }
    let mut rows: Vec<Vec<RichSpan>> = vec![Vec::new()];
    let mut cur_w = 0usize;

    for sp in spans {
        for ch in sp.text.chars() {
            if cur_w >= max_width {
                rows.push(Vec::new());
                cur_w = 0;
            }
            let cur_row = rows.last_mut().unwrap();
            if let Some(last) = cur_row.last_mut() {
                if last.style == sp.style && last.action == sp.action {
                    last.text.push(ch);
                } else {
                    cur_row.push(RichSpan {
                        text: ch.to_string(),
                        style: sp.style,
                        action: sp.action.clone(),
                    });
                }
            } else {
                cur_row.push(RichSpan {
                    text: ch.to_string(),
                    style: sp.style,
                    action: sp.action.clone(),
                });
            }
            cur_w += 1;
        }
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_highlight_syntax_and_expose_clickable_copy_action() {
        let md = "Contoh:\n```rust\npub fn main() {\n    println!(\"Halo\", 42);\n}\n```";
        let rows = render_assistant_markdown_rich(md, ACCENT_ORANGE, 80);

        let copy_action = rows.iter().flatten().find_map(|sp| sp.action.clone());
        assert_eq!(
            copy_action,
            Some(ClickAction::CopyText(
                "pub fn main() {\n    println!(\"Halo\", 42);\n}".to_string(),
                "Blok kode",
            ))
        );

        let highlighted = highlight_code_line("pub fn main() { let x = 42; // ok }", "rust");
        let joined: String = highlighted.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "pub fn main() { let x = 42; // ok }");
        assert!(highlighted.iter().any(|s| s.text == "pub" && s.style.fg == Some(ACCENT_ORANGE)));
        assert!(highlighted.iter().any(|s| s.text == "42" && s.style.fg == Some(Color::Rgb(251, 191, 36))));
        assert!(highlighted.iter().any(|s| s.text.contains("// ok")));
    }
}

