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
            | "py"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "dart"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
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
            "java" | "kt" | "kts" | "swift" | "dart" => {
                let is_type = ["class ", "interface ", "enum ", "struct ", "protocol ", "extension "]
                    .iter()
                    .any(|kw| trimmed.contains(kw) && !trimmed.contains(';'));
                let is_fn = (ext == "kt" || ext == "kts") && trimmed.starts_with("fun ")
                    || (ext == "swift" && trimmed.contains("func "));
                is_type || is_fn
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
                    "description": "Maksimum berkas dipindai (opsional, default: 35)"
                },
                "max_symbols": {
                    "type": "integer",
                    "description": "Maksimum total simbol ditampilkan (opsional, default: 250)"
                }
            }
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let root_str = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let max_files = args
            .get("max_files")
            .and_then(|v| v.as_u64())
            .unwrap_or(35)
            .clamp(1, 120) as usize;
        let max_symbols = args
            .get("max_symbols")
            .and_then(|v| v.as_u64())
            .unwrap_or(250)
            .clamp(10, 1000) as usize;

        let root = Path::new(root_str);
        if !root.exists() {
            anyhow::bail!("Path '{}' tidak ditemukan.", root_str);
        }

        let mut gitignore = GitignoreMatcher::from_root(root);
        let mut files = Vec::new();
        collect_code_files(root, &mut gitignore, max_files, &mut files);
        if files.is_empty() {
            return Ok(format!(
                "Tidak ada berkas kode/Markdown yang didukung pada '{}'.",
                root_str
            ));
        }

        let mut sections = Vec::new();
        let mut remaining = max_symbols;
        for file in &files {
            if remaining == 0 {
                break;
            }
            let Ok(meta) = fs::metadata(file) else {
                continue;
            };
            if meta.len() > 1_000_000 {
                continue;
            }
            let Ok(text) = fs::read_to_string(file) else {
                continue;
            };
            let ext = file
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            let syms = extract_symbols_from_text(&ext, &text, remaining.min(40));
            if syms.is_empty() {
                continue;
            }
            remaining = remaining.saturating_sub(syms.len());
            let mut block = format!("## {}", file.display());
            for (line_no, sig) in syms {
                block.push_str(&format!("\n  L{}: {}", line_no, sig));
            }
            sections.push(block);
        }

        if sections.is_empty() {
            Ok(format!(
                "Memindai {} berkas di '{}', tetapi tidak ditemukan deklarasi simbol utama.",
                files.len(),
                root_str
            ))
        } else {
            Ok(format!(
                "Peta Simbol Repo ({} berkas dipindai):\n\n{}",
                files.len(),
                sections.join("\n\n")
            ))
        }
    }
}
