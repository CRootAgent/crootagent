use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::config::Config;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbSession {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    pub provider: String,
    pub model: String,
    pub total_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbDocument {
    pub id: String,
    pub session_id: String,
    pub file_path: String,
    pub file_type: String,
    pub file_size: i64,
    #[serde(default)]
    pub file_hash: String,
    pub chunk_count: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbChunk {
    pub id: i64,
    pub document_id: String,
    pub chunk_index: i64,
    pub content: String,
    pub token_estimate: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbProvider {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub is_free: bool,
    pub base_url: String,
    pub default_model: String,
    pub priority: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbTestLog {
    pub id: i64,
    pub session_id: String,
    pub test_name: String,
    pub status: String,
    pub output: String,
    pub duration_ms: i64,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbMediaAsset {
    pub id: String,
    pub session_id: String,
    pub file_path: String,
    pub media_kind: String,
    pub mime_type: String,
    pub file_size: i64,
    pub duration_secs: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DbUsageSummary {
    pub provider: String,
    pub model: String,
    pub requests: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DbMessage {
    pub id: i64,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub model: String,
    pub mode: String,
    pub created_at: String,
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open_default() -> Result<Self> {
        let dir = Config::config_dir();
        fs::create_dir_all(&dir)?;
        let db_path = dir.join("lontar.db");
        Self::open(db_path)
    }

    pub fn open(path: PathBuf) -> Result<Self> {
        let conn = Connection::open(path)?;
        let _ = conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA foreign_keys = ON;",
        );
        let db = Self { conn };
        db.init_schema()?;
        db.seed_free_providers()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
        let db = Self { conn };
        db.init_schema()?;
        db.seed_free_providers()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                total_tokens INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS documents (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_type TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                file_hash TEXT NOT NULL DEFAULT '',
                chunk_count INTEGER NOT NULL,
                created_at TEXT NOT NULL,
                FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS document_chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                document_id TEXT NOT NULL,
                chunk_index INTEGER NOT NULL,
                content TEXT NOT NULL,
                token_estimate INTEGER NOT NULL,
                FOREIGN KEY(document_id) REFERENCES documents(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS providers (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                display_name TEXT NOT NULL,
                is_free INTEGER NOT NULL DEFAULT 1,
                base_url TEXT NOT NULL,
                default_model TEXT NOT NULL,
                priority INTEGER NOT NULL DEFAULT 10
            );

            CREATE TABLE IF NOT EXISTS test_logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                test_name TEXT NOT NULL,
                status TEXT NOT NULL,
                output TEXT NOT NULL,
                duration_ms INTEGER NOT NULL,
                timestamp TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS media_assets (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                file_path TEXT NOT NULL,
                media_kind TEXT NOT NULL,
                mime_type TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                duration_secs REAL,
                width INTEGER,
                height INTEGER,
                created_at TEXT NOT NULL,
                FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS token_usage_logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                prompt_tokens INTEGER NOT NULL,
                completion_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                model TEXT NOT NULL DEFAULT '',
                mode TEXT NOT NULL DEFAULT 'chat',
                created_at TEXT NOT NULL,
                FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE CASCADE
            );
            "#,
        )?;
        self.ensure_documents_file_hash_column()?;
        let _ = self.conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS document_chunks_fts USING fts5(content, document_id UNINDEXED, chunk_index UNINDEXED, session_id UNINDEXED);",
        );
        let _ = self.conn.execute_batch("PRAGMA user_version = 2;");
        Ok(())
    }

    fn ensure_documents_file_hash_column(&self) -> Result<()> {
        let mut stmt = self.conn.prepare("PRAGMA table_info(documents)")?;
        let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
        let mut has_file_hash = false;
        for col in cols {
            if col? == "file_hash" {
                has_file_hash = true;
                break;
            }
        }
        if !has_file_hash {
            self.conn.execute(
                "ALTER TABLE documents ADD COLUMN file_hash TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        Ok(())
    }

    fn seed_free_providers(&self) -> Result<()> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM providers",
            [],
            |row| row.get(0),
        )?;

        if count == 0 {
            let defaults = [
                ("groq", "Groq Cloud", 1, "https://api.groq.com/openai/v1", "llama-3.3-70b-versatile", 1),
                ("gemini", "Google Gemini", 1, "https://generativelanguage.googleapis.com", "gemini-3.5-flash-lite", 2),
                ("openrouter", "OpenRouter Free", 1, "https://openrouter.ai/api/v1", "meta-llama/llama-3.3-70b-instruct:free", 3),
                ("deepseek", "DeepSeek", 1, "https://api.deepseek.com/v1", "deepseek-chat", 4),
                ("github", "GitHub Models (Free Tier)", 1, "https://models.inference.ai.azure.com", "gpt-4o-mini", 5),
                ("sambanova", "SambaNova Cloud", 1, "https://api.sambanova.ai/v1", "Meta-Llama-3.3-70B-Instruct", 6),
                ("mistral", "Mistral NeMo", 1, "https://api.mistral.ai/v1", "mistral-nemo", 7),
                ("ollama", "Ollama Local (Offline)", 1, "http://localhost:11434/v1", "llama3.2", 8),
            ];

            for (id, name, is_free, url, model, prio) in defaults {
                self.conn.execute(
                    "INSERT OR IGNORE INTO providers (id, name, display_name, is_free, base_url, default_model, priority)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![id, id, name, is_free, url, model, prio],
                )?;
            }
        }
        Ok(())
    }

    // --- Session CRUD ---
    pub fn insert_session(&self, session: &DbSession) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sessions (id, name, created_at, updated_at, provider, model, total_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                session.id,
                session.name,
                session.created_at,
                session.updated_at,
                session.provider,
                session.model,
                session.total_tokens
            ],
        )?;
        Ok(())
    }

    /// Idempotently register a session row so foreign-key inserts (documents, media) succeed
    /// for sessions loaded from JSON or created before SQLite synchronization.
    pub fn ensure_session(&self, session: &DbSession) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO sessions (id, name, created_at, updated_at, provider, model, total_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                session.id,
                session.name,
                session.created_at,
                session.updated_at,
                session.provider,
                session.model,
                session.total_tokens
            ],
        )?;
        Ok(())
    }

    pub fn get_session(&self, id: &str) -> Result<Option<DbSession>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, created_at, updated_at, provider, model, total_tokens
             FROM sessions WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(DbSession {
                id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(2)?,
                updated_at: row.get(3)?,
                provider: row.get(4)?,
                model: row.get(5)?,
                total_tokens: row.get(6)?,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn list_sessions(&self) -> Result<Vec<DbSession>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, created_at, updated_at, provider, model, total_tokens
             FROM sessions ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(DbSession {
                id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(2)?,
                updated_at: row.get(3)?,
                provider: row.get(4)?,
                model: row.get(5)?,
                total_tokens: row.get(6)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn delete_session(&self, id: &str) -> Result<bool> {
        let count = self.conn.execute("DELETE FROM sessions WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    pub fn update_session_name(&self, id: &str, name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;
        Ok(())
    }

    pub fn add_session_tokens(&self, id: &str, added_tokens: i64) -> Result<()> {
        if added_tokens <= 0 {
            return Ok(());
        }
        self.conn.execute(
            "UPDATE sessions SET total_tokens = total_tokens + ?1 WHERE id = ?2",
            params![added_tokens, id],
        )?;
        Ok(())
    }

    // --- Document CRUD ---
    pub fn insert_document(&self, doc: &DbDocument, chunks: &[DbChunk]) -> Result<()> {
        self.conn.execute(
            "INSERT INTO documents (id, session_id, file_path, file_type, file_size, file_hash, chunk_count, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                doc.id,
                doc.session_id,
                doc.file_path,
                doc.file_type,
                doc.file_size,
                doc.file_hash,
                doc.chunk_count,
                doc.created_at
            ],
        )?;

        for chunk in chunks {
            self.conn.execute(
                "INSERT INTO document_chunks (document_id, chunk_index, content, token_estimate)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    doc.id,
                    chunk.chunk_index,
                    chunk.content,
                    chunk.token_estimate
                ],
            )?;
            let _ = self.conn.execute(
                "INSERT INTO document_chunks_fts (content, document_id, chunk_index, session_id)
                 VALUES (?1, ?2, ?3, ?4)",
                params![chunk.content, doc.id, chunk.chunk_index, doc.session_id],
            );
        }
        Ok(())
    }

    pub fn list_documents(&self, session_id: &str) -> Result<Vec<DbDocument>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, file_path, file_type, file_size, file_hash, chunk_count, created_at
             FROM documents WHERE session_id = ?1 ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            Ok(DbDocument {
                id: row.get(0)?,
                session_id: row.get(1)?,
                file_path: row.get(2)?,
                file_type: row.get(3)?,
                file_size: row.get(4)?,
                file_hash: row.get(5)?,
                chunk_count: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn find_document_by_exact_path(&self, session_id: &str, file_path: &str) -> Result<Option<DbDocument>> {
        let docs = self.list_documents(session_id)?;
        Ok(docs.into_iter().find(|d| d.file_path == file_path))
    }

    pub fn find_document_by_path(&self, session_id: &str, file_path: &str) -> Result<Option<DbDocument>> {
        let docs = self.list_documents(session_id)?;
        if let Some(exact) = docs.iter().find(|d| d.file_path == file_path) {
            return Ok(Some(exact.clone()));
        }
        let target_name = std::path::Path::new(file_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        Ok(docs.into_iter().find(|d| {
            target_name.as_deref().map_or(false, |name| {
                std::path::Path::new(&d.file_path)
                    .file_name()
                    .map(|dn| dn.to_string_lossy() == name)
                    .unwrap_or(false)
            })
        }))
    }

    pub fn delete_document(&self, session_id: &str, id_or_path: &str) -> Result<bool> {
        let needle = id_or_path.trim();
        if needle.is_empty() {
            return Ok(false);
        }
        let docs = self.list_documents(session_id)?;
        let target_doc = docs
            .iter()
            .find(|d| d.id == needle || d.file_path == needle)
            .or_else(|| {
                docs.iter().find(|d| {
                    std::path::Path::new(&d.file_path)
                        .file_name()
                        .map(|n| n.to_string_lossy() == needle)
                        .unwrap_or(false)
                })
            })
            .or_else(|| docs.iter().find(|d| d.id.starts_with(needle)))
            .cloned();

        if let Some(doc) = target_doc {
            let _ = self.conn.execute(
                "DELETE FROM document_chunks_fts WHERE document_id = ?1",
                params![doc.id],
            );
            self.conn.execute("DELETE FROM document_chunks WHERE document_id = ?1", params![doc.id])?;
            let affected = self.conn.execute("DELETE FROM documents WHERE id = ?1", params![doc.id])?;
            Ok(affected > 0)
        } else {
            Ok(false)
        }
    }

    pub fn get_document_chunks(&self, doc_id: &str) -> Result<Vec<DbChunk>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, document_id, chunk_index, content, token_estimate
             FROM document_chunks WHERE document_id = ?1 ORDER BY chunk_index ASC",
        )?;
        let rows = stmt.query_map(params![doc_id], |row| {
            Ok(DbChunk {
                id: row.get(0)?,
                document_id: row.get(1)?,
                chunk_index: row.get(2)?,
                content: row.get(3)?,
                token_estimate: row.get(4)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn clear_session_documents(&self, session_id: &str) -> Result<()> {
        let docs = self.list_documents(session_id)?;
        for doc in docs {
            let _ = self.conn.execute(
                "DELETE FROM document_chunks_fts WHERE document_id = ?1",
                params![doc.id],
            );
            self.conn.execute("DELETE FROM document_chunks WHERE document_id = ?1", params![doc.id])?;
        }
        self.conn.execute("DELETE FROM documents WHERE session_id = ?1", params![session_id])?;
        Ok(())
    }

    // --- Provider CRUD ---
    pub fn list_providers(&self) -> Result<Vec<DbProvider>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, display_name, is_free, base_url, default_model, priority
             FROM providers ORDER BY priority ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let is_free_int: i64 = row.get(3)?;
            Ok(DbProvider {
                id: row.get(0)?,
                name: row.get(1)?,
                display_name: row.get(2)?,
                is_free: is_free_int == 1,
                base_url: row.get(4)?,
                default_model: row.get(5)?,
                priority: row.get(6)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    // --- Test Log CRUD (For Academic Code Coverage Proof) ---
    pub fn insert_test_log(&self, log: &DbTestLog) -> Result<()> {
        self.conn.execute(
            "INSERT INTO test_logs (session_id, test_name, status, output, duration_ms, timestamp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                log.session_id,
                log.test_name,
                log.status,
                log.output,
                log.duration_ms,
                log.timestamp
            ],
        )?;
        Ok(())
    }

    pub fn list_test_logs(&self) -> Result<Vec<DbTestLog>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, test_name, status, output, duration_ms, timestamp
             FROM test_logs ORDER BY id DESC LIMIT 50",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(DbTestLog {
                id: row.get(0)?,
                session_id: row.get(1)?,
                test_name: row.get(2)?,
                status: row.get(3)?,
                output: row.get(4)?,
                duration_ms: row.get(5)?,
                timestamp: row.get(6)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    // --- Media Asset CRUD ---
    pub fn insert_media_asset(&self, asset: &DbMediaAsset) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO media_assets (id, session_id, file_path, media_kind, mime_type, file_size, duration_secs, width, height, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                asset.id,
                asset.session_id,
                asset.file_path,
                asset.media_kind,
                asset.mime_type,
                asset.file_size,
                asset.duration_secs,
                asset.width,
                asset.height,
                asset.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_media_assets(&self, session_id: &str) -> Result<Vec<DbMediaAsset>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, file_path, media_kind, mime_type, file_size, duration_secs, width, height, created_at
             FROM media_assets WHERE session_id = ?1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            Ok(DbMediaAsset {
                id: row.get(0)?,
                session_id: row.get(1)?,
                file_path: row.get(2)?,
                media_kind: row.get(3)?,
                mime_type: row.get(4)?,
                file_size: row.get(5)?,
                duration_secs: row.get(6)?,
                width: row.get(7)?,
                height: row.get(8)?,
                created_at: row.get(9)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn delete_media_asset(&self, id: &str) -> Result<bool> {
        let count = self.conn.execute("DELETE FROM media_assets WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    pub fn clear_session_media(&self, session_id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM media_assets WHERE session_id = ?1", params![session_id])?;
        Ok(())
    }

    // --- Token Usage Tracking ---
    pub fn record_token_usage(
        &self,
        session_id: &str,
        provider: &str,
        model: &str,
        prompt_tokens: i64,
        completion_tokens: i64,
        total_tokens: i64,
        created_at: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO token_usage_logs (session_id, provider, model, prompt_tokens, completion_tokens, total_tokens, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                session_id,
                provider,
                model,
                prompt_tokens,
                completion_tokens,
                total_tokens,
                created_at
            ],
        )?;
        Ok(())
    }

    pub fn get_token_usage_summary(&self) -> Result<Vec<DbUsageSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT provider, model, COUNT(*), COALESCE(SUM(prompt_tokens), 0), COALESCE(SUM(completion_tokens), 0), COALESCE(SUM(total_tokens), 0)
             FROM token_usage_logs
             GROUP BY provider, model
             ORDER BY SUM(total_tokens) DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(DbUsageSummary {
                provider: row.get(0)?,
                model: row.get(1)?,
                requests: row.get(2)?,
                prompt_tokens: row.get(3)?,
                completion_tokens: row.get(4)?,
                total_tokens: row.get(5)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    // --- Schema Version, Messages CRUD & FTS5 RAG Search ---
    pub fn schema_version(&self) -> Result<i64> {
        let v: i64 = self.conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(v)
    }

    pub fn append_message(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        model: &str,
        mode: &str,
        created_at: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO messages (session_id, role, content, model, mode, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session_id, role, content, model, mode, created_at],
        )?;
        Ok(())
    }

    pub fn list_messages(&self, session_id: &str) -> Result<Vec<DbMessage>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, role, content, model, mode, created_at
             FROM messages WHERE session_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            Ok(DbMessage {
                id: row.get(0)?,
                session_id: row.get(1)?,
                role: row.get(2)?,
                content: row.get(3)?,
                model: row.get(4)?,
                mode: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    /// Search document chunks using SQLite FTS5 BM25 ranking.
    /// Returns `(abs_score, file_path, chunk_index, content)`.
    pub fn search_chunks_fts(
        &self,
        session_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(f64, String, i64, String)>> {
        let terms: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
            .filter(|w| w.len() >= 2 || matches!(w.as_str(), "c" | "r"))
            .collect();
        if terms.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let match_expr = terms
            .iter()
            .map(|t| format!("\"{}\"", t.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut stmt = self.conn.prepare(
            "SELECT -bm25(document_chunks_fts) AS score, d.file_path, f.chunk_index, f.content
             FROM document_chunks_fts f
             JOIN documents d ON d.id = f.document_id
             WHERE f.session_id = ?1 AND document_chunks_fts MATCH ?2
             ORDER BY bm25(document_chunks_fts) ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![session_id, match_expr, limit as i64], |row| {
            Ok((
                row.get::<_, f64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}
