use super::workspace_ignore::{glob_matches, GitignoreMatcher};
use super::Tool;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub struct FindFilesTool;

fn matches_pattern(haystack_lower: &str, pattern_lower: &str) -> bool {
    if pattern_lower.is_empty() {
        return true;
    }
    if !pattern_lower.contains('*') && !pattern_lower.contains('?') {
        return haystack_lower.contains(pattern_lower);
    }
    glob_matches(pattern_lower, haystack_lower)
}

fn collect_with_matcher(
    root: &Path,
    pattern_lower: &str,
    respect_gitignore: bool,
    gitignore: &mut GitignoreMatcher,
    max_results: usize,
    out: &mut Vec<String>,
) {
    if out.len() >= max_results {
        return;
    }
    if respect_gitignore {
        gitignore.load_dir(root);
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();

    for p in paths {
        let is_dir = p.is_dir();
        if respect_gitignore && gitignore.is_ignored(&p, is_dir) {
            continue;
        }
        if is_dir {
            collect_with_matcher(&p, pattern_lower, respect_gitignore, gitignore, max_results, out);
        } else {
            let rel = p.to_string_lossy().trim_start_matches("./").to_string();
            if matches_pattern(&rel.to_lowercase(), pattern_lower) {
                out.push(rel);
            }
        }
        if out.len() >= max_results {
            break;
        }
    }
}

pub fn collect_workspace_files(root: &Path, pattern_lower: &str, max_results: usize, out: &mut Vec<String>) {
    let mut gitignore = GitignoreMatcher::from_root(root);
    collect_with_matcher(root, pattern_lower, true, &mut gitignore, max_results, out);
}

#[async_trait]
impl Tool for FindFilesTool {
    fn name(&self) -> &'static str {
        "find_files"
    }

    fn description(&self) -> &'static str {
        "Mencari file berdasarkan nama atau glob di workspace secara otomatis mematuhi .gitignore."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Potongan nama file atau ekstensi (mis. '.rs', 'config', 'prd')"
                },
                "path": {
                    "type": "string",
                    "description": "Folder awal pencarian (opsional, default: '.')"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maksimum jumlah file (opsional, default: 60)"
                }
            }
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let pattern = args
            .get("pattern")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let root_str = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let max_results = args
            .get("max_results")
            .and_then(|v| v.as_u64())
            .unwrap_or(60)
            .clamp(1, 300) as usize;

        let root = Path::new(root_str);
        if !root.exists() {
            anyhow::bail!("Direktori '{}' tidak ditemukan", root_str);
        }

        let mut files = Vec::new();
        collect_workspace_files(root, &pattern, max_results, &mut files);
        if files.is_empty() {
            Ok(format!("Tidak ada berkas cocok dengan pola '{}' di '{}'.", pattern, root_str))
        } else {
            Ok(format!("Ditemukan {} berkas:\n{}", files.len(), files.join("\n")))
        }
    }
}
