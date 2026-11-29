use super::Tool;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub struct FindFilesTool;

fn should_skip_dir(name: &str) -> bool {
    matches!(name, ".git" | "target" | "node_modules" | ".next" | "dist" | "build")
}

fn matches_pattern(haystack_lower: &str, pattern_lower: &str) -> bool {
    if pattern_lower.is_empty() {
        return true;
    }
    if !pattern_lower.contains('*') {
        return haystack_lower.contains(pattern_lower);
    }
    // Simple glob match on `*` segments in order (supports `*.rs`, `*foo*`, `src/*.ts`)
    let parts: Vec<&str> = pattern_lower.split('*').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return true;
    }
    let mut rest = haystack_lower;
    for (idx, part) in parts.iter().enumerate() {
        if let Some(pos) = rest.find(part) {
            rest = &rest[pos + part.len()..];
            if idx + 1 == parts.len() && !pattern_lower.ends_with('*') && !haystack_lower.ends_with(part) {
                return false;
            }
        } else {
            return false;
        }
    }
    true
}

pub fn collect_workspace_files(root: &Path, pattern_lower: &str, max_results: usize, out: &mut Vec<String>) {
    if out.len() >= max_results {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();

    for p in paths {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if should_skip_dir(name) {
                continue;
            }
            collect_workspace_files(&p, pattern_lower, max_results, out);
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

#[async_trait]
impl Tool for FindFilesTool {
    fn name(&self) -> &'static str {
        "find_files"
    }

    fn description(&self) -> &'static str {
        "Mencari file berdasarkan nama atau ekstensi di workspace (mengabaikan .git dan target/)."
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
