use colored::Colorize;
use similar::{ChangeTag, TextDiff};
use std::io::{self, Write};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLineKind {
    Header,
    Hunk,
    Add,
    Delete,
    Context,
    Info,
    Footer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffPreviewLine {
    pub kind: DiffLineKind,
    pub text: String,
}

pub struct DiffViewer;

impl DiffViewer {
    /// Build structured, ANSI-free diff lines reusable across both CLI stdout and TUI modals.
    pub fn build_diff_lines(file_path: &Path, old_text: &str, new_text: &str) -> Vec<DiffPreviewLine> {
        let diff = TextDiff::from_lines(old_text, new_text);
        let mut lines = Vec::new();

        lines.push(DiffPreviewLine {
            kind: DiffLineKind::Header,
            text: format!("📝 {}", file_path.display()),
        });

        let mut has_changes = false;
        for (idx, group) in diff.grouped_ops(3).iter().enumerate() {
            if idx > 0 {
                lines.push(DiffPreviewLine {
                    kind: DiffLineKind::Hunk,
                    text: "--- @@ ---".to_string(),
                });
            }
            for op in group {
                for change in diff.iter_changes(op) {
                    has_changes = true;
                    let line_clean = change.value().trim_end_matches(['\r', '\n']);
                    let (kind, prefix) = match change.tag() {
                        ChangeTag::Delete => (DiffLineKind::Delete, "-"),
                        ChangeTag::Insert => (DiffLineKind::Add, "+"),
                        ChangeTag::Equal => (DiffLineKind::Context, " "),
                    };
                    lines.push(DiffPreviewLine {
                        kind,
                        text: format!("{} {}", prefix, line_clean),
                    });
                }
            }
        }

        if !has_changes {
            lines.push(DiffPreviewLine {
                kind: DiffLineKind::Info,
                text: "(Tidak ada perubahan isi file)".to_string(),
            });
        }

        lines
    }

    /// Render a colorized unified diff between old_text and new_text
    pub fn render_diff(file_path: &Path, old_text: &str, new_text: &str) -> String {
        let structured = Self::build_diff_lines(file_path, old_text, new_text);
        let mut output = String::new();

        for line in structured {
            match line.kind {
                DiffLineKind::Header => {
                    let header = format!(
                        "╭── 📝 DIFF PREVIEW: {} ──────────────────────────────╮",
                        file_path.display()
                    );
                    output.push_str(&header.cyan().bold().to_string());
                    output.push('\n');
                }
                DiffLineKind::Hunk => {
                    output.push_str(&format!("{}\n", line.text.blue()));
                }
                DiffLineKind::Delete => {
                    let body = line.text.strip_prefix("- ").unwrap_or(&line.text);
                    output.push_str(&format!("{} {}\n", "-".red().bold(), body.red()));
                }
                DiffLineKind::Add => {
                    let body = line.text.strip_prefix("+ ").unwrap_or(&line.text);
                    output.push_str(&format!("{} {}\n", "+".green().bold(), body.green()));
                }
                DiffLineKind::Context => {
                    let body = line.text.strip_prefix("  ").unwrap_or(&line.text);
                    output.push_str(&format!("  {}\n", body.dimmed()));
                }
                DiffLineKind::Info => {
                    output.push_str(&format!("  {}\n", line.text.dimmed()));
                }
                DiffLineKind::Footer => {}
            }
        }

        output.push_str(&"╰─────────────────────────────────────────────────────────────╯".cyan().bold().to_string());
        output.push('\n');

        output
    }

    /// Prompt the human user in the loop with the color diff preview
    pub fn prompt_diff_confirmation(file_path: &Path, old_text: &str, new_text: &str, auto_confirm: bool) -> bool {
        if auto_confirm {
            return true;
        }

        if old_text == new_text {
            return true;
        }

        let diff_str = Self::render_diff(file_path, old_text, new_text);
        print!("{}", diff_str);

        print!("{} [Y/n]: ", "⚡ Terapkan perubahan berkas ini?".bold().yellow());
        let _ = io::stdout().flush();

        let mut input = String::new();
        if io::stdin().read_line(&mut input).is_ok() {
            let trimmed = input.trim().to_lowercase();
            trimmed.is_empty() || trimmed == "y" || trimmed == "yes"
        } else {
            false
        }
    }
}
