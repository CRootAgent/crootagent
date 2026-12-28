use super::workspace_ignore::GitignoreMatcher;
use super::Tool;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub struct RepoOutlineTool;

fn collect_code_files(
    dir: &Path,
    gitignore: &mut GitignoreMatcher,
    max_files: usize,
    out: &mut Vec<PathBuf>,
) {
    if out.len() >= max_files {
        return;
    }
    if dir.is_file() {
        out.push(dir.to_path_buf());
        return;
    }
    gitignore.load_dir(dir);
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();

    for p in paths {
        let is_dir = p.is_dir();
        if gitignore.is_ignored(&p, is_dir) {
            continue;
        }
        if is_dir {
            collect_code_files(&p, gitignore, max_files, out);
        } else if is_outline_supported(&p) {
            out.push(p);
        }
        if out.len() >= max_files {
            break;
        }
    }
}

fn is_outline_supported(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "vue"
            | "svelte"
            | "astro"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "dart"
            | "rb"
            | "php"
            | "cs"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "sql"
            | "html"
            | "css"
            | "scss"
            | "toml"
            | "yaml"
            | "yml"
            | "json"
            | "md"
    )
}

fn extract_symbols_from_text(ext: &str, content: &str, limit: usize) -> Vec<(usize, String)> {
    let mut symbols = Vec::new();
    for (idx, raw_line) in content.lines().enumerate() {
        if symbols.len() >= limit {
            break;
        }
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
        {
            continue;
        }

        let matched = match ext {
            "md" => {
                trimmed.starts_with("# ")
                    || trimmed.starts_with("## ")
                    || trimmed.starts_with("### ")
            }
            "rs" => {
                let s = trimmed
                    .strip_prefix("pub(crate) ")
                    .or_else(|| trimmed.strip_prefix("pub(super) "))
                    .or_else(|| trimmed.strip_prefix("pub "))
                    .unwrap_or(trimmed);
                s.starts_with("fn ")
                    || s.starts_with("async fn ")
                    || s.starts_with("unsafe fn ")
                    || s.starts_with("struct ")
                    || s.starts_with("enum ")
                    || s.starts_with("trait ")
                    || s.starts_with("mod ")
                    || s.starts_with("type ")
                    || s.starts_with("impl ")
                    || s.starts_with("impl<")
            }
            "py" => {
                trimmed.starts_with("def ")
                    || trimmed.starts_with("async def ")
                    || trimmed.starts_with("class ")
            }
            "go" => {
                trimmed.starts_with("func ")
                    || (trimmed.starts_with("type ")
                        && (trimmed.contains(" struct") || trimmed.contains(" interface")))
            }
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => {
                let s = trimmed.strip_prefix("export default ").unwrap_or(trimmed);
                let s = s.strip_prefix("export ").unwrap_or(s);
                s.starts_with("function ")
                    || s.starts_with("async function ")
                    || s.starts_with("class ")
                    || s.starts_with("interface ")
                    || s.starts_with("type ")
                    || s.starts_with("enum ")
                    || (s.starts_with("const ") && (s.contains("=>") || s.contains("function(")))
            }
            "java" | "kt" | "kts" | "swift" | "dart" | "cs" => {
                let is_type = ["class ", "interface ", "enum ", "struct ", "protocol ", "extension "]
                    .iter()
                    .any(|kw| trimmed.contains(kw) && !trimmed.contains(';'));
                let is_fn = ((ext == "kt" || ext == "kts") && trimmed.starts_with("fun "))
                    || (ext == "swift" && trimmed.contains("func "))
                    || (matches!(ext, "java" | "dart" | "cs")
                        && !trimmed.starts_with("if ")
                        && !trimmed.starts_with("for ")
                        && !trimmed.starts_with("while ")
                        && !trimmed.starts_with("switch ")
                        && !trimmed.starts_with("return ")
                        && trimmed.contains('(')
                        && (trimmed.ends_with('{') || trimmed.ends_with(") {")));
                is_type || is_fn
            }
            "c" | "cpp" | "h" | "hpp" => {
                let is_type = trimmed.starts_with("struct ")
                    || trimmed.starts_with("class ")
                    || trimmed.starts_with("enum ")
                    || trimmed.starts_with("typedef ")
                    || trimmed.starts_with("#define ");
                let is_fn = !trimmed.starts_with("if ")
                    && !trimmed.starts_with("for ")
                    && !trimmed.starts_with("while ")
                    && !trimmed.starts_with("switch ")
                    && trimmed.contains('(')
                    && (trimmed.ends_with('{') || trimmed.ends_with(");"));
                is_type || is_fn
            }
            "rb" => trimmed.starts_with("def ") || trimmed.starts_with("class ") || trimmed.starts_with("module "),
            "php" => trimmed.starts_with("function ") || trimmed.contains(" function ") || trimmed.starts_with("class "),
            "sql" => {
                let up = trimmed.to_ascii_uppercase();
                up.starts_with("CREATE TABLE") || up.starts_with("CREATE VIEW") || up.starts_with("CREATE INDEX")
            }
            _ => false,
        };

        if matched {
            let compact = trimmed
                .trim_end_matches('{')
                .trim_end()
                .chars()
                .take(110)
                .collect::<String>();
            symbols.push((line_no, compact));
        }
    }
    symbols
}

#[async_trait]
impl Tool for RepoOutlineTool {
    fn name(&self) -> &'static str {
        "repo_outline"
    }

    fn description(&self) -> &'static str {
        "Membuat peta simbol & struktur kode (.gitignore-aware) lengkap dengan nomor baris agar eksplorasi codebase hemat token."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "File atau direktori target (opsional, default: '.')"
                },
                "max_files": {
                    "type": "integer",
                    "description": "Maksimum berkas dipindai (opsional, default: 50, maks: 200)"
                },
                "offset": {
                    "type": "integer",
                    "description": "Lewati N berkas pertama untuk pagination (opsional, default: 0)"
                },
                "max_symbols": {
                    "type": "integer",
                    "description": "Maksimum total simbol ditampilkan (opsional, default: 400, maks: 2000)"
                }
            }
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let root_str = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let max_files = args
            .get("max_files")
            .and_then(|v| v.as_u64())
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        let offset = args
            .get("offset")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let max_symbols = args
            .get("max_symbols")
            .and_then(|v| v.as_u64())
            .unwrap_or(400)
            .clamp(10, 2000) as usize;

        let root = Path::new(root_str);
        if !root.exists() {
            anyhow::bail!("Path '{}' tidak ditemukan.", root_str);
        }

        let mut gitignore = GitignoreMatcher::from_root(root);
        let mut all_files = Vec::new();
        let fetch_limit = offset.saturating_add(max_files).saturating_add(1).min(5_000);
        collect_code_files(root, &mut gitignore, fetch_limit, &mut all_files);
        let has_more_files = all_files.len() > offset.saturating_add(max_files);
        let files: Vec<PathBuf> = all_files.into_iter().skip(offset).take(max_files).collect();
        if files.is_empty() {
            return Ok(format!(
                "Tidak ada berkas kode/Markdown yang didukung pada '{}' (offset {}).",
                root_str, offset
            ));
        }

        let mut sections = Vec::new();
        let mut remaining = max_symbols;
        let mut scanned = 0usize;
        let mut skipped_large = 0usize;
        let mut hit_symbol_cap = false;
        let mut truncated_files = 0usize;
        for file in &files {
            if remaining == 0 {
                hit_symbol_cap = true;
                break;
            }
            let Ok(meta) = fs::metadata(file) else {
                continue;
            };
            if meta.len() > 2_000_000 {
                skipped_large += 1;
                continue;
            }
            let Ok(text) = fs::read_to_string(file) else {
                continue;
            };
            scanned += 1;
            let ext = file
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            let per_file_cap = remaining.min(80);
            let syms = extract_symbols_from_text(&ext, &text, per_file_cap + 1);
            let file_was_capped = syms.len() > per_file_cap;
            if file_was_capped {
                truncated_files += 1;
            }
            let syms: Vec<(usize, String)> = syms.into_iter().take(per_file_cap).collect();
            if syms.is_empty() {
                continue;
            }
            remaining = remaining.saturating_sub(syms.len());
            let mut block = format!("## {}", file.display());
            for (line_no, sig) in syms {
                block.push_str(&format!("\n  L{}: {}", line_no, sig));
            }
            if file_was_capped {
                block.push_str("\n  ... (simbol file ini terpotong pada batas per-berkas)");
            }
            sections.push(block);
        }

        let mut notes = Vec::new();
        if has_more_files || hit_symbol_cap {
            notes.push(format!(
                "terpotong — lanjutkan dengan offset={}",
                offset + scanned + skipped_large
            ));
        }
        if truncated_files > 0 {
            notes.push(format!("{} berkas dipotong per-file cap (80 simbol)", truncated_files));
        }
        if skipped_large > 0 {
            notes.push(format!("{} berkas >2 MB dilewati", skipped_large));
        }
        let footer = if notes.is_empty() {
            String::new()
        } else {
            format!("\n\n... [{}]", notes.join(" | "))
        };

        if sections.is_empty() {
            Ok(format!(
                "Memindai {} berkas di '{}' (offset {}), tetapi tidak ditemukan deklarasi simbol utama.{}",
                scanned, root_str, offset, footer
            ))
        } else {
            Ok(format!(
                "Peta Simbol Repo ({} berkas dipindai, offset {}):\n\n{}{}",
                scanned,
                offset,
                sections.join("\n\n"),
                footer
            ))
        }
    }
}
