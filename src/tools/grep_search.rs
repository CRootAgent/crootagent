use super::Tool;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub struct GrepSearchTool;

fn should_skip_dir(name: &str) -> bool {
    matches!(name, ".git" | "target" | "node_modules" | ".next" | "dist" | "build")
}

fn search_path(
    path: &Path,
    query: &str,
    case_sensitive: bool,
    max_results: usize,
    hits: &mut Vec<String>,
) {
    if hits.len() >= max_results {
        return;
    }

    if path.is_dir() {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        let mut sorted: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        sorted.sort();
        for entry in sorted {
            if let Some(name) = entry.file_name().and_then(|n| n.to_str()) {
                if entry.is_dir() && should_skip_dir(name) {
                    continue;
                }
            }
            search_path(&entry, query, case_sensitive, max_results, hits);
            if hits.len() >= max_results {
                break;
            }
        }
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

    for (idx, line) in text.lines().enumerate() {
        let matched = if case_sensitive {
            line.contains(query)
        } else {
            line.to_lowercase().contains(&q_lower)
        };
        if matched {
            let trimmed: String = line.trim().chars().take(180).collect();
            hits.push(format!("{}:{}: {}", path.display(), idx + 1, trimmed));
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
        "Mencari teks/simbol di seluruh berkas workspace dengan nomor baris (mengabaikan .git dan target/)."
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
                "case_sensitive": {
                    "type": "boolean",
                    "description": "Cocokkan huruf besar/kecil secara persis (opsional, default: false)"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maksimum baris hasil (opsional, default: 40)"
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
        let case_sensitive = args
            .get("case_sensitive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let max_results = args
            .get("max_results")
            .and_then(|v| v.as_u64())
            .unwrap_or(40)
            .clamp(1, 200) as usize;

        let root = Path::new(root_str);
        if !root.exists() {
            anyhow::bail!("Path '{}' tidak ditemukan", root_str);
        }

        let mut hits = Vec::new();
        search_path(root, query, case_sensitive, max_results, &mut hits);
        if hits.is_empty() {
            Ok(format!("Tidak ada kecocokan untuk '{}' di '{}'.", query, root_str))
        } else {
            Ok(format!("Ditemukan {} kecocokan untuk '{}':\n{}", hits.len(), query, hits.join("\n")))
        }
    }
}
