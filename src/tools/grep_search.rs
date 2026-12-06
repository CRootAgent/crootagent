use super::workspace_ignore::{glob_matches, GitignoreMatcher};
use super::Tool;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub struct GrepSearchTool;

fn file_matches_glob(path: &Path, file_pattern: Option<&str>) -> bool {
    let Some(pat) = file_pattern.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let pat_lower = pat.to_lowercase();
    let name_lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    let path_lower = path.to_string_lossy().replace('\\', "/").to_lowercase();
    glob_matches(&pat_lower, &name_lower) || glob_matches(&pat_lower, &path_lower)
}

#[allow(clippy::too_many_arguments)]
fn search_path(
    path: &Path,
    query: &str,
    case_sensitive: bool,
    file_pattern: Option<&str>,
    context_lines: usize,
    respect_gitignore: bool,
    gitignore: &mut GitignoreMatcher,
    max_results: usize,
    hits: &mut Vec<String>,
) {
    if hits.len() >= max_results {
        return;
    }

    if path.is_dir() {
        if respect_gitignore {
            gitignore.load_dir(path);
        }
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        let mut sorted: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        sorted.sort();
        for entry in sorted {
            let is_dir = entry.is_dir();
            if respect_gitignore && gitignore.is_ignored(&entry, is_dir) {
                continue;
            }
            search_path(
                &entry,
                query,
                case_sensitive,
                file_pattern,
                context_lines,
                respect_gitignore,
                gitignore,
                max_results,
                hits,
            );
            if hits.len() >= max_results {
                break;
            }
        }
        return;
    }

    if !file_matches_glob(path, file_pattern) {
        return;
    }

    let Ok(bytes) = fs::read(path) else {
        return;
    };
    if bytes.len() > 1_500_000 || bytes.iter().take(512).any(|&b| b == 0) {
        return;
    }
    let text = String::from_utf8_lossy(&bytes);
    let q_lower = query.to_lowercase();
    let all_lines: Vec<&str> = text.lines().collect();

    for (idx, line) in all_lines.iter().enumerate() {
        let matched = if case_sensitive {
            line.contains(query)
        } else {
            line.to_lowercase().contains(&q_lower)
        };
        if matched {
            let trimmed: String = line.trim().chars().take(180).collect();
            if context_lines == 0 {
                hits.push(format!("{}:{}: {}", path.display(), idx + 1, trimmed));
            } else {
                let start = idx.saturating_sub(context_lines);
                let end = (idx + context_lines + 1).min(all_lines.len());
                let mut block = Vec::new();
                for (ci, ctx_line) in all_lines.iter().enumerate().take(end).skip(start) {
                    let marker = if ci == idx { ">" } else { " " };
                    let c_trim: String = ctx_line.trim().chars().take(180).collect();
                    block.push(format!("{}:{}:{} {}", path.display(), ci + 1, marker, c_trim));
                }
                hits.push(block.join("\n"));
            }
            if hits.len() >= max_results {
                break;
            }
        }
    }
}

#[async_trait]
impl Tool for GrepSearchTool {
    fn name(&self) -> &'static str {
        "grep_search"
    }

    fn description(&self) -> &'static str {
        "Mencari teks/simbol di berkas workspace dengan nomor baris, filter pola berkas, konteks baris, dan menghormati .gitignore."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Teks atau nama fungsi/simbol yang dicari"
                },
                "path": {
                    "type": "string",
                    "description": "Folder atau berkas target (opsional, default: '.')"
                },
                "file_pattern": {
                    "type": "string",
                    "description": "Filter glob berkas seperti '*.rs' atau 'src/*.ts' (opsional)"
                },
                "context_lines": {
                    "type": "integer",
                    "description": "Jumlah baris konteks sebelum/sesudah kecocokan, 0-5 (opsional, default: 0)"
                },
                "case_sensitive": {
                    "type": "boolean",
                    "description": "Cocokkan huruf besar/kecil secara persis (opsional, default: false)"
                },
                "respect_gitignore": {
                    "type": "boolean",
                    "description": "Patuhi aturan .gitignore lokal (opsional, default: true)"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maksimum hasil (opsional, default: 40)"
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("Argumen 'query' wajib diisi"))?;
        let root_str = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let file_pattern = args.get("file_pattern").and_then(|v| v.as_str());
        let context_lines = args
            .get("context_lines")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            .min(5) as usize;
        let case_sensitive = args
            .get("case_sensitive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let respect_gitignore = args
            .get("respect_gitignore")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let max_results = args
            .get("max_results")
            .and_then(|v| v.as_u64())
            .unwrap_or(40)
            .clamp(1, 200) as usize;

        let root = Path::new(root_str);
        if !root.exists() {
            anyhow::bail!("Path '{}' tidak ditemukan", root_str);
        }

        let mut gitignore = GitignoreMatcher::from_root(root);
        let mut hits = Vec::new();
        search_path(
            root,
            query,
            case_sensitive,
            file_pattern,
            context_lines,
            respect_gitignore,
            &mut gitignore,
            max_results,
            &mut hits,
        );
        if hits.is_empty() {
            Ok(format!("Tidak ada kecocokan untuk '{}' di '{}'.", query, root_str))
        } else {
            Ok(format!(
                "Ditemukan {} kecocokan untuk '{}':\n{}",
                hits.len(),
                query,
                hits.join("\n")
            ))
        }
    }
}
