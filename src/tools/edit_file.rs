use super::Tool;
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use similar::{ChangeTag, TextDiff};
use std::fs;
use std::path::Path;

pub struct EditFileTool;

fn find_occurrence_lines(content: &str, target: &str) -> Vec<usize> {
    content
        .match_indices(target)
        .map(|(byte_idx, _)| content[..byte_idx].bytes().filter(|&b| b == b'\n').count() + 1)
        .collect()
}

fn split_lines_with_spans(content: &str) -> Vec<(&str, usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for part in content.split_inclusive('\n') {
        let end = start + part.len();
        let body = part.trim_end_matches(&['\r', '\n'][..]);
        out.push((body, start, end));
        start = end;
    }
    if start < content.len() {
        out.push((&content[start..], start, content.len()));
    }
    out
}

fn norm_line(s: &str, trim_leading: bool) -> &str {
    if trim_leading {
        s.trim()
    } else {
        s.trim_end()
    }
}

fn leading_ws(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut n = 0;
    while n < bytes.len() && (bytes[n] == b' ' || bytes[n] == b'\t') {
        n += 1;
    }
    &s[..n]
}

fn find_line_matches(
    content_lines: &[(&str, usize, usize)],
    target_lines: &[&str],
    trim_leading: bool,
) -> Vec<usize> {
    if target_lines.is_empty() || target_lines.len() > content_lines.len() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for i in 0..=(content_lines.len() - target_lines.len()) {
        let matched = target_lines
            .iter()
            .enumerate()
            .all(|(j, t)| norm_line(content_lines[i + j].0, trim_leading) == norm_line(t, trim_leading));
        if matched {
            hits.push(i);
        }
    }
    hits
}

fn reindent_replacement(
    file_first_non_empty: Option<&str>,
    target_first_non_empty: Option<&str>,
    replacement: &str,
) -> String {
    let file_indent = file_first_non_empty.map(leading_ws).unwrap_or("");
    let target_indent = target_first_non_empty.map(leading_ws).unwrap_or("");
    if file_indent == target_indent {
        return replacement.to_string();
    }
    let mut out = Vec::new();
    for line in replacement.split('\n') {
        let clean = line.trim_end_matches('\r');
        if clean.trim().is_empty() {
            out.push(String::new());
        } else if let Some(rest) = clean.strip_prefix(target_indent) {
            out.push(format!("{}{}", file_indent, rest));
        } else {
            out.push(format!("{}{}", file_indent, clean.trim_start()));
        }
    }
    out.join("\n")
}

fn closest_line_hint(content_lines: &[(&str, usize, usize)], target: &str) -> String {
    let anchor = target
        .lines()
        .map(str::trim)
        .find(|l| l.len() >= 4)
        .unwrap_or_else(|| target.trim());
    if anchor.is_empty() {
        return String::new();
    }
    let anchor_low = anchor.to_ascii_lowercase();
    let best = content_lines
        .iter()
        .enumerate()
        .filter_map(|(idx, (line, _, _))| {
            let l_trim = line.trim();
            if l_trim.is_empty() {
                return None;
            }
            let l_low = l_trim.to_ascii_lowercase();
            let score = if l_low == anchor_low {
                1000
            } else if l_low.contains(&anchor_low) || anchor_low.contains(&l_low) {
                500 + l_low.len().min(anchor_low.len())
            } else {
                let shared = anchor_low
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .filter(|tok| tok.len() >= 3 && l_low.contains(*tok))
                    .count();
                shared * 20
            };
            if score >= 40 {
                Some((score, idx))
            } else {
                None
            }
        })
        .max_by_key(|(score, _)| *score);

    let Some((_, best_idx)) = best else {
        return String::new();
    };
    let start = best_idx.saturating_sub(2);
    let end = (best_idx + 3).min(content_lines.len());
    let snippet: Vec<String> = (start..end)
        .map(|i| format!("{:4}: {}", i + 1, content_lines[i].0))
        .collect();
    format!(
        "\nKemungkinan lokasi terdekat (baris {}-{}):\n{}",
        start + 1,
        end,
        snippet.join("\n")
    )
}

fn apply_single_hunk(
    content: &str,
    target: &str,
    replacement: &str,
    replace_all: bool,
    hunk_label: &str,
) -> Result<(String, usize)> {
    if target.is_empty() {
        anyhow::bail!("{}: 'target' tidak boleh kosong.", hunk_label);
    }
    let lines = find_occurrence_lines(content, target);
    if !lines.is_empty() {
        if !replace_all && lines.len() > 1 {
            let joined: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            anyhow::bail!(
                "{}: teks target muncul {} kali (baris {}). Tambahkan konteks sekitar agar unik, atau set 'replace_all': true.",
                hunk_label,
                lines.len(),
                joined.join(", ")
            );
        }
        let new_content = if replace_all {
            content.replace(target, replacement)
        } else {
            content.replacen(target, replacement, 1)
        };
        return Ok((new_content, lines.len()));
    }

    // Tier 2 & 3 fallback: unique whitespace-tolerant line matching to eliminate brittle retry loops
    let content_lines = split_lines_with_spans(content);
    let had_trailing_nl = target.ends_with('\n');
    let target_clean = target.strip_suffix('\n').unwrap_or(target);
    let target_lines: Vec<&str> = target_clean
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .collect();

    let mut hits = find_line_matches(&content_lines, &target_lines, false);
    let mut used_indent_fallback = false;
    let non_empty_target_lines = target_lines.iter().filter(|l| !l.trim().is_empty()).count();
    if hits.is_empty() && non_empty_target_lines >= 2 {
        hits = find_line_matches(&content_lines, &target_lines, true);
        used_indent_fallback = true;
    }

    if hits.is_empty() {
        let hint = closest_line_hint(&content_lines, target);
        anyhow::bail!(
            "{}: teks target tidak ditemukan. Pastikan whitespace & baris cocok (baca ulang rentang dengan `read_file`).{}",
            hunk_label,
            hint
        );
    }
    if !replace_all && hits.len() > 1 {
        let joined: Vec<String> = hits.iter().map(|i| (i + 1).to_string()).collect();
        anyhow::bail!(
            "{}: teks target (toleransi whitespace) muncul {} kali (baris {}). Tambahkan konteks sekitar agar unik.",
            hunk_label,
            hits.len(),
            joined.join(", ")
        );
    }

    let line_ending = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let mut new_content = content.to_string();
    for &start_idx in hits.iter().rev() {
        let end_idx = start_idx + target_lines.len() - 1;
        let byte_start = content_lines[start_idx].1;
        let last_span = content_lines[end_idx];
        let matched_has_nl = content[last_span.1..last_span.2].ends_with('\n');
        let byte_end = last_span.2;

        let mut repl_body = if used_indent_fallback {
            let file_first = (start_idx..=end_idx)
                .map(|i| content_lines[i].0)
                .find(|l| !l.trim().is_empty());
            let target_first = target_lines.iter().copied().find(|l| !l.trim().is_empty());
            reindent_replacement(file_first, target_first, replacement)
        } else {
            replacement.to_string()
        };
        if line_ending == "\r\n" && !repl_body.contains("\r\n") {
            repl_body = repl_body.replace('\n', "\r\n");
        }
        if matched_has_nl && !repl_body.ends_with('\n') && (had_trailing_nl || !repl_body.is_empty()) {
            repl_body.push_str(line_ending);
        } else if !matched_has_nl && repl_body.ends_with('\n') && !had_trailing_nl {
            repl_body = repl_body.trim_end_matches(&['\r', '\n'][..]).to_string();
        }
        new_content.replace_range(byte_start..byte_end, &repl_body);
    }
    Ok((new_content, hits.len()))
}

/// Apply one or multiple atomic hunks to `original` using the exact semantics of `EditFileTool`.
pub fn compute_edited_content(original: &str, args: &Value) -> Result<(String, usize)> {
    if let Some(edits_arr) = args.get("edits").and_then(|v| v.as_array()) {
        if edits_arr.is_empty() {
            anyhow::bail!("Array 'edits' tidak boleh kosong.");
        }
        let mut current = original.to_string();
        let mut total_replacements = 0usize;
        for (idx, item) in edits_arr.iter().enumerate() {
            let target = item
                .get("target")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("edits[{}]: field 'target' wajib diisi", idx))?;
            let replacement = item
                .get("replacement")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("edits[{}]: field 'replacement' wajib diisi", idx))?;
            let replace_all = item
                .get("replace_all")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let (next, count) = apply_single_hunk(
                &current,
                target,
                replacement,
                replace_all,
                &format!("edits[{}]", idx),
            )?;
            current = next;
            total_replacements += count;
        }
        return Ok((current, total_replacements));
    }

    let target = args
        .get("target")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Argumen 'target' (atau array 'edits') wajib diisi"))?;
    let replacement = args
        .get("replacement")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Argumen 'replacement' wajib diisi"))?;
    let replace_all = args
        .get("replace_all")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    apply_single_hunk(original, target, replacement, replace_all, "edit")
}

fn compact_diff_preview(old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new);
    let mut lines = Vec::new();
    for change in diff.iter_all_changes() {
        let sign = match change.tag() {
            ChangeTag::Delete => "-",
            ChangeTag::Insert => "+",
            ChangeTag::Equal => continue,
        };
        lines.push(format!("{}{}", sign, change.value().trim_end_matches('\n')));
        if lines.len() >= 30 {
            lines.push("... (diff dipotong)".to_string());
            break;
        }
    }
    lines.join("\n")
}

#[async_trait]
impl Tool for EditFileTool {
    fn name(&self) -> &'static str {
        "edit_file"
    }

    fn description(&self) -> &'static str {
        "Melakukan surgical edit presisi pada file (1 hunk atau array multi-hunk atomik `edits`). Menolak target ambigu bila muncul >1 kali kecuali `replace_all: true`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path relatif atau absolut ke file yang ingin diedit"
                },
                "target": {
                    "type": "string",
                    "description": "Teks persis dan unik yang ingin diganti"
                },
                "replacement": {
                    "type": "string",
                    "description": "Teks pengganti baru"
                },
                "replace_all": {
                    "type": "boolean",
                    "description": "Ganti seluruh kemunculan target (opsional, default: false)"
                },
                "edits": {
                    "type": "array",
                    "description": "Daftar edit berurutan atomik [{target, replacement, replace_all?}]",
                    "items": {
                        "type": "object",
                        "properties": {
                            "target": { "type": "string" },
                            "replacement": { "type": "string" },
                            "replace_all": { "type": "boolean" }
                        },
                        "required": ["target", "replacement"]
                    }
                }
            },
            "required": ["path"]
        })
    }

    fn is_destructive(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let path_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Argumen 'path' wajib diisi"))?;

        let path = Path::new(path_str);
        if !path.exists() {
            anyhow::bail!("File '{}' tidak ditemukan.", path_str);
        }

        let content = fs::read_to_string(path)
            .with_context(|| format!("Gagal membaca file '{}'", path_str))?;

        let (new_content, occurrences) = compute_edited_content(&content, args)
            .with_context(|| format!("Gagal mengedit '{}'", path_str))?;

        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let tmp_path = parent.join(format!(".lontar_edit_tmp_{}", uuid::Uuid::new_v4().simple()));
        fs::write(&tmp_path, &new_content)
            .with_context(|| format!("Gagal menulis file sementara '{}'", tmp_path.display()))?;
        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e).with_context(|| format!("Gagal memindahkan perubahan atomik ke '{}'", path_str));
        }

        let total_lines = new_content.lines().count();
        let total_words = new_content.split_whitespace().count();
        let preview = compact_diff_preview(&content, &new_content);
        if preview.is_empty() {
            Ok(format!(
                "Berhasil mengganti {} kemunculan target pada '{}' (isi tidak berubah; {} baris, {} kata).",
                occurrences, path_str, total_lines, total_words
            ))
        } else {
            Ok(format!(
                "Berhasil mengganti {} kemunculan pada '{}' ({} baris, {} kata):\n```diff\n{}\n```",
                occurrences, path_str, total_lines, total_words, preview
            ))
        }
    }
}
