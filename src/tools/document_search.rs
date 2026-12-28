use super::Tool;
use crate::db::Database;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};

pub struct DocumentSearchTool;

#[async_trait]
impl Tool for DocumentSearchTool {
    fn name(&self) -> &'static str {
        "document_search"
    }

    fn description(&self) -> &'static str {
        "Mencari dan membaca potongan (chunks) dokumen yang sudah di-ingest ke SQLite RAG (PDF, DOCX, PPTX, XLSX, EPUB, ZIP, Markdown) menggunakan FTS5 BM25."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Kata kunci atau topik yang dicari di dalam dokumen SQLite"
                },
                "session_id": {
                    "type": "string",
                    "description": "ID sesi target (opsional, otomatis mencari di semua sesi terbaru bila kosong)"
                },
                "limit": {
                    "type": "integer",
                    "description": "Jumlah maksimum chunk hasil (opsional, default: 10, maks: 30)"
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Argumen 'query' wajib diisi"))?;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(10)
            .clamp(1, 30) as usize;
        let explicit_sid = args
            .get("session_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let db = Database::open_default()?;
        let mut hits: Vec<(f64, String, i64, String)> = Vec::new();
        if let Some(sid) = explicit_sid {
            hits = db.search_chunks_fts(sid, query, limit)?;
        } else if let Ok(sessions) = crate::session::SessionStore::list() {
            for header in sessions.iter().take(10) {
                if let Ok(mut found) = db.search_chunks_fts(&header.id, query, limit) {
                    hits.append(&mut found);
                }
                if hits.len() >= limit {
                    break;
                }
            }
            hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            hits.truncate(limit);
        }

        if hits.is_empty() {
            return Ok(format!(
                "Tidak ditemukan chunk dokumen SQLite yang cocok untuk '{}'.",
                query
            ));
        }

        let mut out = format!("Ditemukan {} chunk relevan untuk '{}':\n\n", hits.len(), query);
        for (idx, (score, file_path, chunk_index, content)) in hits.iter().enumerate() {
            out.push_str(&format!(
                "--- [{}] {} (chunk #{}, skor {:.2}) ---\n{}\n\n",
                idx + 1,
                file_path,
                chunk_index,
                score,
                content.trim()
            ));
        }
        Ok(out)
    }
}
