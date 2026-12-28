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

fn contains_ascii_ci(haystack: &str, needle_lower_bytes: &[u8]) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower_bytes.len();
    if n == 0 {
        return true;
    }
    if n > h.len() {
        return false;
    }
    let first = needle_lower_bytes[0];
    let first_upper = first.to_ascii_uppercase();
    for i in 0..=(h.len() - n) {
        let b = h[i];
        if b == first || b == first_upper {
            if h[i..i + n]
                .iter()
                .zip(needle_lower_bytes.iter())
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
            {
                return true;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn search_path(
    path: &Path,
    query: &str,
    q_lower: &str,
    ascii_query: bool,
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
                q_lower,
                ascii_query,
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

    // Check size before reading into RAM so large binaries/datasets are skipped in O(1)
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() > 2_000_000 {
        return;
    }

    let Ok(bytes) = fs::read(path) else {
        return;
    };
    if bytes.iter().take(512).any(|&b| b == 0) {
        return;
    }
    let text = String::from_utf8_lossy(&bytes);
    let q_lower_bytes = q_lower.as_bytes();
    let all_lines: Vec<&str> = text.lines().collect();

    for (idx, line) in all_lines.iter().enumerate() {
        let matched = if case_sensitive {
            line.contains(query)
        } else if ascii_query {
            contains_ascii_ci(line, q_lower_bytes)
        } else {
            line.to_lowercase().contains(q_lower)
        };
        if matched {
            let trimmed_raw = line.trim();
            let trimmed = if trimmed_raw.chars().count() > 400 {
                format!("{}...", trimmed_raw.chars().take(400).collect::<String>())
            } else {
                trimmed_raw.to_string()
            };
            if context_lines == 0 {
                hits.push(format!("{}:{}: {}", path.display(), idx + 1, trimmed));
            } else {
                let start = idx.saturating_sub(context_lines);
                let end = (idx + context_lines + 1).min(all_lines.len());
                let mut block = Vec::new();
                for (ci, ctx_line) in all_lines.iter().enumerate().take(end).skip(start) {
                    let marker = if ci == idx { ">" } else { " " };
                    let cr = ctx_line.trim();
                    let c_trim = if cr.chars().count() > 400 {
                        format!("{}...", cr.chars().take(400).collect::<String>())
                    } else {
                        cr.to_string()
                    };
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
                    "description": "Maksimum hasil per halaman (opsional, default: 60, maks: 250)"
                },
                "offset": {
                    "type": "integer",
                    "description": "Lewati N hasil pertama untuk pagination (opsional, default: 0)"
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
            .unwrap_or(60)
            .clamp(1, 250) as usize;
        let offset = args
            .get("offset")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;

        let root_owned = root_str.to_string();
        let query_owned = query.to_string();
        let file_pattern_owned = file_pattern.map(|s| s.to_string());
        let fetch_limit = offset.saturating_add(max_results).saturating_add(1).min(5_000);

        let all_hits = tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
            let root = Path::new(&root_owned);
            if !root.exists() {
                anyhow::bail!("Path '{}' tidak ditemukan", root_owned);
            }
            let q_lower = query_owned.to_lowercase();
            let ascii_query = query_owned.is_ascii();
            let mut gitignore = GitignoreMatcher::from_root(root);
            let mut hits = Vec::new();
            search_path(
                root,
                &query_owned,
                &q_lower,
                ascii_query,
                case_sensitive,
                file_pattern_owned.as_deref(),
                context_lines,
                respect_gitignore,
                &mut gitignore,
                fetch_limit,
                &mut hits,
            );
            Ok(hits)
        })
        .await??;
        let has_more = all_hits.len() > offset.saturating_add(max_results);
        let hits: Vec<String> = all_hits.into_iter().skip(offset).take(max_results).collect();
        if hits.is_empty() {
            Ok(format!("Tidak ada kecocokan untuk '{}' di '{}' (offset {}).", query, root_str, offset))
        } else {
            let mut out = format!(
                "Ditemukan {} kecocokan untuk '{}' (offset {}):\n{}",
                hits.len(),
                query,
                offset,
                hits.join("\n")
            );
            if has_more {
                out.push_str(&format!(
                    "\n... [Terpotong: masih ada kecocokan lain — lanjutkan dengan offset={}]",
                    offset + hits.len()
                ));
            }
            Ok(out)
        }
    }
}
