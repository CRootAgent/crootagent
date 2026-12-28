mod archive;

use anyhow::{Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::db::{Database, DbChunk, DbDocument};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroundedChunk {
    pub file_path: String,
    pub chunk_index: usize,
    pub content: String,
    pub token_estimate: usize,
}

pub struct DocumentEngine;

impl DocumentEngine {
    /// Compute SHA-256 hex digest of a file for integrity validation and re-indexing.
    pub fn compute_sha256(path: &Path) -> Result<String> {
        let bytes = fs::read(path)
            .with_context(|| format!("Gagal membaca byte file {:?} untuk hash SHA-256", path))?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let digest = hasher.finalize();
        Ok(digest.iter().map(|b| format!("{:02x}", b)).collect())
    }

    /// Normalize extracted text by removing null/control anomalies and collapsing excess blank lines.
    pub fn normalize_extracted_text(raw: &str) -> String {
        let cleaned: String = raw
            .chars()
            .filter(|&c| c == '\n' || c == '\r' || c == '\t' || !c.is_control())
            .collect();

        let mut out_lines = Vec::new();
        let mut consecutive_empty = 0usize;
        for line in cleaned.lines() {
            let trimmed_end = line.trim_end();
            if trimmed_end.trim().is_empty() {
                consecutive_empty += 1;
                if consecutive_empty <= 1 {
                    out_lines.push("");
                }
            } else {
                consecutive_empty = 0;
                out_lines.push(trimmed_end);
            }
        }
        out_lines.join("\n").trim().to_string()
    }

    /// Ingest a file (markdown, text, code, docx, or pdf) into the database for a session.
    /// Computes SHA-256 hash; skips redundant re-indexing if unchanged, or re-indexes if modified.
    pub fn ingest_file(db: &Database, session_id: &str, path_str: &str) -> Result<DbDocument> {
        let path = PathBuf::from(path_str);
        if !path.exists() || !path.is_file() {
            anyhow::bail!("File {:?} tidak ditemukan atau bukan berkas reguler", path);
        }

        let metadata = fs::metadata(&path)
            .with_context(|| format!("Gagal membaca metadata file {:?}", path))?;
        let file_size = metadata.len() as i64;
        let file_type = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("txt")
            .to_lowercase();

        let file_hash = Self::compute_sha256(&path)?;
        let path_lossy = path.to_string_lossy().to_string();

        if let Some(existing) = db.find_document_by_exact_path(session_id, &path_lossy)? {
            if !existing.file_hash.is_empty() && existing.file_hash == file_hash {
                return Ok(existing);
            }
            let _ = db.delete_document(session_id, &existing.id)?;
        }

        let raw_text = Self::extract_text(&path, &file_type)?;
        let chunks_text = Self::chunk_text(&raw_text, 800, 100);

        let doc_id = Uuid::new_v4().to_string();
        let db_doc = DbDocument {
            id: doc_id.clone(),
            session_id: session_id.to_string(),
            file_path: path_lossy,
            file_type,
            file_size,
            file_hash,
            chunk_count: chunks_text.len() as i64,
            created_at: Utc::now().to_rfc3339(),
        };

        let mut db_chunks = Vec::new();
        for (i, c) in chunks_text.iter().enumerate() {
            let tokens = c.split_whitespace().count();
            db_chunks.push(DbChunk {
                id: 0,
                document_id: doc_id.clone(),
                chunk_index: i as i64,
                content: c.clone(),
                token_estimate: tokens as i64,
            });
        }

        db.insert_document(&db_doc, &db_chunks)?;
        Ok(db_doc)
    }

    /// Extract text from file based on type (PDF, DOCX, PPTX, XLSX, EPUB, DOC, XLS, safe ZIP/RAR, Markdown, Plain Text, Code).
    pub fn extract_text(path: &Path, file_type: &str) -> Result<String> {
        match file_type.to_lowercase().as_str() {
            "pdf" => {
                // Read PDF using lopdf with sorted page order and [Halaman N] labels
                if let Ok(doc) = lopdf::Document::load(path) {
                    let mut text = String::new();
                    let mut pages: Vec<u32> = doc.get_pages().keys().cloned().collect();
                    pages.sort_unstable();
                    for page in pages {
                        if let Ok(page_text) = doc.extract_text(&[page]) {
                            let norm_page = Self::normalize_extracted_text(&page_text);
                            if !norm_page.is_empty() {
                                text.push_str(&format!("[Halaman {}]\n{}\n\n", page, norm_page));
                            }
                        }
                    }
                    let normalized = Self::normalize_extracted_text(&text);
                    if !normalized.is_empty() {
                        return Ok(normalized);
                    }
                }
                // Fallback if lopdf fails or yields empty
                let bytes = fs::read(path)?;
                Ok(Self::normalize_extracted_text(&Self::extract_pdf_simple(&bytes)))
            }
            "docx" => {
                let bytes = fs::read(path)
                    .with_context(|| format!("Gagal membaca file DOCX {:?}", path))?;
                Self::extract_docx_text(&bytes)
                    .with_context(|| format!("Gagal mengekstrak teks DOCX dari {:?}", path))
            }
            "pptx" => {
                let bytes = fs::read(path)
                    .with_context(|| format!("Gagal membaca file PPTX {:?}", path))?;
                Self::extract_pptx_text(&bytes)
                    .with_context(|| format!("Gagal mengekstrak teks PPTX dari {:?}", path))
            }
            "xlsx" => {
                let bytes = fs::read(path)
                    .with_context(|| format!("Gagal membaca file XLSX {:?}", path))?;
                Self::extract_xlsx_text(&bytes)
                    .with_context(|| format!("Gagal mengekstrak teks XLSX dari {:?}", path))
            }
            "epub" => {
                let bytes = fs::read(path)
                    .with_context(|| format!("Gagal membaca file EPUB {:?}", path))?;
                Self::extract_epub_text(&bytes)
                    .with_context(|| format!("Gagal mengekstrak teks EPUB dari {:?}", path))
            }
            "doc" | "xls" => Self::extract_legacy_office_text(path, file_type),
            "zip" => {
                let bytes = fs::read(path)
                    .with_context(|| format!("Gagal membaca arsip ZIP {:?}", path))?;
                Self::extract_zip_archive_safe(&bytes)
                    .with_context(|| format!("Gagal mengekstrak arsip ZIP aman dari {:?}", path))
            }
            "rar" => Self::extract_rar_archive_safe(path),
            _ => {
                // Plain text / markdown / code
                let content = fs::read_to_string(path)
                    .with_context(|| format!("Gagal membaca isi file {:?}", path))?;
                Ok(Self::normalize_extracted_text(&content))
            }
        }
    }

    /// Extract readable text (headers, body paragraphs, tables, footnotes, footers) from a .docx ZIP archive.
    pub fn extract_docx_text(bytes: &[u8]) -> Result<String> {
        let entries = Self::read_zip_xml_entries(bytes)?;
        if entries.is_empty() {
            anyhow::bail!("Arsip DOCX tidak berisi bagian XML Word yang valid (word/*.xml).");
        }

        let mut body_parts = Vec::new();
        let mut header_parts = Vec::new();
        let mut footer_parts = Vec::new();
        let mut note_parts = Vec::new();

        for (name, xml_bytes) in entries {
            let xml = String::from_utf8_lossy(&xml_bytes);
            let extracted = Self::parse_wordprocessing_xml(&xml);
            let trimmed = extracted.trim();
            if trimmed.is_empty() {
                continue;
            }
            if name == "word/document.xml" {
                body_parts.push(trimmed.to_string());
            } else if name.starts_with("word/header") {
                header_parts.push(trimmed.to_string());
            } else if name.starts_with("word/footer") {
                footer_parts.push(trimmed.to_string());
            } else if name == "word/footnotes.xml" || name == "word/endnotes.xml" {
                note_parts.push(trimmed.to_string());
            }
        }

        if body_parts.is_empty() && header_parts.is_empty() && footer_parts.is_empty() && note_parts.is_empty() {
            anyhow::bail!("Dokumen DOCX terbaca kosong atau tidak memiliki teks yang dapat diekstrak.");
        }

        let mut sections = Vec::new();
        if !header_parts.is_empty() {
            sections.push(header_parts.join("\n"));
        }
        sections.extend(body_parts);
        if !note_parts.is_empty() {
            sections.push(note_parts.join("\n"));
        }
        if !footer_parts.is_empty() {
            sections.push(footer_parts.join("\n"));
        }

        Ok(sections.join("\n\n"))
    }

    fn parse_wordprocessing_xml(xml: &str) -> String {
        let mut out = String::new();
        let mut rest = xml;
        let mut in_table_cell = false;
        let mut row_cell_count = 0usize;
        let mut skip_depth = 0usize;
        let mut in_text = false;

        while let Some(lt) = rest.find('<') {
            let text_chunk = &rest[..lt];
            if !text_chunk.is_empty() && skip_depth == 0 && in_text {
                out.push_str(&Self::decode_xml_entities(text_chunk));
            }
            let after_lt = &rest[lt + 1..];
            let Some(gt) = after_lt.find('>') else {
                break;
            };
            let tag = after_lt[..gt].trim();
            let is_closing = tag.starts_with('/');
            let self_closing = !is_closing && tag.ends_with('/');
            let base_name = tag
                .trim_start_matches('/')
                .trim_end_matches('/')
                .split_whitespace()
                .next()
                .unwrap_or("");
            let local_name = base_name.rsplit(':').next().unwrap_or(base_name);

            match (is_closing, local_name) {
                (false, "instrText") | (false, "delText") | (false, "del") if !self_closing => {
                    skip_depth += 1;
                }
                (true, "instrText") | (true, "delText") | (true, "del") => {
                    skip_depth = skip_depth.saturating_sub(1);
                }
                (false, "t") if !self_closing => {
                    in_text = true;
                }
                (true, "t") => {
                    in_text = false;
                }
                (false, "tr") => {
                    row_cell_count = 0;
                    in_table_cell = false;
                }
                (true, "tr") => {
                    in_table_cell = false;
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                (false, "tc") => {
                    if row_cell_count > 0 && !out.ends_with('\t') && !out.ends_with('\n') {
                        out.push_str(" | ");
                    }
                    in_table_cell = true;
                    row_cell_count += 1;
                }
                (true, "tc") => {
                    while out.ends_with('\n') || (in_table_cell && out.ends_with(' ')) {
                        out.pop();
                    }
                    in_table_cell = false;
                }
                (true, "p") if skip_depth == 0 => {
                    if !in_table_cell && !out.ends_with('\n') {
                        out.push('\n');
                    } else if in_table_cell
                        && !out.ends_with('\n')
                        && !out.ends_with(' ')
                        && !out.ends_with(" | ")
                    {
                        out.push(' ');
                    }
                }
                (false, "br") | (false, "cr") if skip_depth == 0 => {
                    out.push('\n');
                }
                (false, "tab") if skip_depth == 0 => {
                    out.push('\t');
                }
                _ => {}
            }

            rest = &after_lt[gt + 1..];
        }

        if !rest.is_empty() && skip_depth == 0 && in_text {
            out.push_str(&Self::decode_xml_entities(rest));
        }

        out.lines()
            .map(|l| l.trim_end())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn decode_xml_entities(input: &str) -> String {
        if !input.contains('&') {
            return input.to_string();
        }
        let mut out = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(amp) = rest.find('&') {
            out.push_str(&rest[..amp]);
            let after = &rest[amp + 1..];
            if let Some(semi) = after.find(';') {
                let entity = &after[..semi];
                match entity {
                    "amp" => out.push('&'),
                    "lt" => out.push('<'),
                    "gt" => out.push('>'),
                    "quot" => out.push('"'),
                    "apos" => out.push('\''),
                    "nbsp" => out.push(' '),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                        if let Ok(cp) = u32::from_str_radix(&entity[2..], 16) {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                            }
                        }
                    }
                    _ if entity.starts_with('#') => {
                        if let Ok(cp) = entity[1..].parse::<u32>() {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                            }
                        }
                    }
                    _ => {
                        out.push('&');
                        out.push_str(entity);
                        out.push(';');
                    }
                }
                rest = &after[semi + 1..];
            } else {
                out.push('&');
                rest = after;
            }
        }
        out.push_str(rest);
        out
    }

    /// Extract text streams from raw PDF bytes (no heavy native C dependencies required)
    fn extract_pdf_simple(bytes: &[u8]) -> String {
        let mut text = String::new();
        let content_str = String::from_utf8_lossy(bytes);

        // Scan for standard PDF stream blocks containing text or literal strings
        for line in content_str.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('(') && trimmed.ends_with(')') && trimmed.len() > 2 {
                text.push_str(&trimmed[1..trimmed.len() - 1]);
                text.push('\n');
            } else if trimmed.contains("BT") && trimmed.contains("ET") {
                // Text object in PDF
                text.push_str(trimmed);
                text.push('\n');
            }
        }

        if text.trim().is_empty() {
            // Fallback: extract all ASCII printable sequences >= 4 chars
            let mut current = String::new();
            for &b in bytes {
                if b.is_ascii_graphic() || b == b' ' || b == b'\n' {
                    current.push(b as char);
                } else {
                    if current.trim().len() >= 4 {
                        text.push_str(current.trim());
                        text.push('\n');
                    }
                    current.clear();
                }
            }
        }
        text
    }

    /// Chunk text into overlapping segments with safe step bounds.
    pub fn chunk_text(text: &str, chunk_words: usize, overlap_words: usize) -> Vec<String> {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() || chunk_words == 0 {
            return vec![];
        }

        let step = chunk_words.saturating_sub(overlap_words).max(1);
        let mut chunks = Vec::new();
        let mut start = 0;

        while start < words.len() {
            let end = (start + chunk_words).min(words.len());
            let chunk_slice = &words[start..end];
            chunks.push(chunk_slice.join(" "));

            if end >= words.len() {
                break;
            }
            start += step;
        }

        chunks
    }

    /// Retrieve relevant grounded context chunks for a prompt query
    pub fn retrieve_context(db: &Database, session_id: &str, query: &str, max_chunks: usize) -> Result<String> {
        let docs = db.list_documents(session_id)?;
        if docs.is_empty() {
            return Ok(String::new());
        }

        // Prefer SQLite FTS5 BM25 ranking when available and matched
        if let Ok(fts_hits) = db.search_chunks_fts(session_id, query, max_chunks) {
            if !fts_hits.is_empty() {
                let mut context_block = String::from("\n=== GROUNDED CONTEXT FROM NOTEBOOKLM DOCUMENTS ===\n");
                for (idx, (score, path, chunk_idx, content)) in fts_hits.into_iter().enumerate() {
                    let file_name = Path::new(&path)
                        .file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or(path.clone());
                    context_block.push_str(&format!(
                        "\n--- [Source #{}: {} | Chunk #{} | BM25 Score: {:.2}] ---\n{}\n",
                        idx + 1,
                        file_name,
                        chunk_idx + 1,
                        score,
                        content
                    ));
                }
                context_block.push_str("\n=== END GROUNDED CONTEXT ===\n");
                return Ok(context_block);
            }
        }

        let query_terms: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
            .filter(|w| w.len() > 2)
            .collect();

        let mut scored_chunks: Vec<(usize, String, i64, String)> = Vec::new();

        for doc in &docs {
            let chunks = db.get_document_chunks(&doc.id)?;
            for chunk in chunks {
                let content_lower = chunk.content.to_lowercase();
                let mut score = 0;
                for term in &query_terms {
                    let hits = content_lower.matches(term).count();
                    if hits > 0 {
                        score += 2 + hits.min(3);
                    }
                }
                scored_chunks.push((score, doc.file_path.clone(), chunk.chunk_index, chunk.content));
            }
        }

        scored_chunks.sort_by(|a, b| b.0.cmp(&a.0));

        let selected = scored_chunks.into_iter().take(max_chunks);
        let mut context_block = String::from("\n=== GROUNDED CONTEXT FROM NOTEBOOKLM DOCUMENTS ===\n");
        for (idx, (score, path, chunk_idx, content)) in selected.enumerate() {
            let file_name = Path::new(&path)
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or(path.clone());
            context_block.push_str(&format!(
                "\n--- [Source #{}: {} | Chunk #{} | Relevance Score: {}] ---\n{}\n",
                idx + 1,
                file_name,
                chunk_idx + 1,
                score,
                content
            ));
        }
        context_block.push_str("\n=== END GROUNDED CONTEXT ===\n");

        Ok(context_block)
    }

    /// Write a generated artifact (STUDY_GUIDE.md, PRD.md, TASKLIST.md) safely to disk.
    pub fn write_artifact_file(out_path: &Path, content: &str) -> Result<()> {
        if content.trim().is_empty() {
            anyhow::bail!("Konten artefak kosong; file {:?} tidak ditulis.", out_path);
        }
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(out_path, content)
            .with_context(|| format!("Gagal menulis artefak ke {:?}", out_path))?;
        Ok(())
    }

    /// Parse Markdown task checklist lines (`- [ ] ...` / `- [x] ...`) for TUI roadmap synchronization.
    pub fn parse_tasklist_markdown(md: &str) -> Vec<(bool, String)> {
        let mut items = Vec::new();
        for line in md.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
                let label = rest.trim();
                if !label.is_empty() {
                    items.push((false, label.to_string()));
                }
            } else if let Some(rest) = trimmed
                .strip_prefix("- [x] ")
                .or_else(|| trimmed.strip_prefix("- [X] "))
            {
                let label = rest.trim();
                if !label.is_empty() {
                    items.push((true, label.to_string()));
                }
            }
        }
        items
    }

    /// Generate NotebookLM Study Guide artifact
    pub fn build_study_guide_prompt(topic: &str, grounded_context: &str) -> String {
        format!(
            r#"Tolong buatkan Study Guide (Panduan Belajar Lengkap) yang terstruktur dan komprehensif mengenai: '{}' berdasarkan dokumen berikut.

{}

Format output WAJIB mengikuti struktur ini:
# 📚 STUDY GUIDE: {}

## 1. Ikhtisar Eksekutif & Tujuan Pembelajaran
[Jelaskan rangkuman inti dalam 2-3 paragraf terstruktur]

## 2. Poin-Poin Konsep Kunci
- **Konsep A**: [Penjelasan mendalam]
- **Konsep B**: [Penjelasan mendalam]

## 3. Glosarium Istilah Penting
| Istilah | Definisi Konseptual |
|---|---|
| ... | ... |

## 4. Analisis Komparatif & Studi Kasus
[Sajikan perbandingan atau penerapan praktis]

## 5. Pertanyaan Evaluasi Diri (Kuis Pemahaman)
1. [Pertanyaan 1]?
2. [Pertanyaan 2]?
3. [Pertanyaan 3]?
"#,
            topic, grounded_context, topic
        )
    }

    /// Generate Product Requirements Document (PRD) artifact
    pub fn build_prd_prompt(feature_name: &str, context: &str) -> String {
        format!(
            r#"Tolong buatkan Product Requirement Document (PRD) standar industri software engineering untuk: '{}' berdasarkan konteks berikut:

{}

Format output WAJIB mengikuti struktur ini:
# 📋 PRODUCT REQUIREMENT DOCUMENT (PRD): {}

## 1. Latar Belakang & Masalah (Problem Statement)
[Jelaskan problem apa yang diselesaikan dan dampaknya]

## 2. Tujuan & Metrik Keberhasilan (Success Metrics)
- Metrik 1: ...
- Metrik 2: ...

## 3. Profil Pengguna (User Personas) & User Stories
- Sebagai [Persona], saya ingin [Aksi], sehingga [Manfaat].

## 4. Ruang Lingkup Fitur (Feature Scope)
### In-Scope (MVP)
- [ ] Fitur A
- [ ] Fitur B
### Out-of-Scope (Future Phasing)
- Fitur C

## 5. Persyaratan Non-Fungsional (Performance, Security, Reliability)
- Kinerja: ...
- Keamanan: ...

## 6. Kriteria Penerimaan (Acceptance Criteria)
- GIVEN ... WHEN ... THEN ...
"#,
            feature_name, context, feature_name
        )
    }

    /// Generate Tasklist artifact from PRD or user goal
    pub fn build_tasklist_prompt(prd_text: &str) -> String {
        format!(
            r#"Tolong buatkan daftar tugas implementasi teknis (Actionable Tasklist) dengan prioritas dan gate pengujian berdasarkan PRD berikut:

{}

Format output WAJIB mengikuti struktur ini:
# 📝 IMPLEMENTATION TASKLIST & ROADMAP

## Phase 1: Setup & Data Layer
- [ ] Task 1.1: ... -> Verifikasi: ...
- [ ] Task 1.2: ... -> Verifikasi: ...

## Phase 2: Core Business Logic & Integration
- [ ] Task 2.1: ... -> Verifikasi: ...
- [ ] Task 2.2: ... -> Verifikasi: ...

## Phase 3: Testing & Code Coverage Gate
- [ ] Task 3.1: Unit & Integration Tests (Target >=80% Code Coverage)
- [ ] Task 3.2: Multi-OS release verification
"#,
            prd_text
        )
    }

    /// Parse raw input from `/context add` or drag & drop.
    /// Handles unescaping shell backslashes (e.g. `\ ` -> ` `), quotes (`"..."` / `'...'`),
    /// home directory expansion (`~`), and separates the valid file path from trailing user prompt.
    pub fn parse_path_and_prompt(raw: &str) -> (PathBuf, Option<String>) {
        let raw = raw.trim();
        if raw.is_empty() {
            return (PathBuf::new(), None);
        }

        fn clean_str(s: &str) -> PathBuf {
            let mut unescaped = String::with_capacity(s.len());
            let mut chars = s.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(&next_c) = chars.peek() {
                        if next_c == ' ' || next_c == '\\' || next_c == '"' || next_c == '\'' {
                            unescaped.push(next_c);
                            chars.next();
                            continue;
                        }
                    }
                }
                unescaped.push(c);
            }

            let trimmed = unescaped.trim_matches(|c| c == '"' || c == '\'');
            if trimmed.starts_with("~/") || trimmed == "~" {
                if let Ok(home) = std::env::var("HOME") {
                    return PathBuf::from(trimmed.replacen('~', &home, 1));
                }
            }
            PathBuf::from(trimmed)
        }

        // 1. Quoted path: "path with spaces" [prompt]
        if raw.starts_with('"') {
            if let Some(end_quote) = raw[1..].find('"') {
                let path_part = &raw[1..=end_quote];
                let rest_part = raw[end_quote + 2..].trim();
                let prompt = if rest_part.is_empty() { None } else { Some(rest_part.to_string()) };
                return (clean_str(path_part), prompt);
            }
        } else if raw.starts_with('\'') {
            if let Some(end_quote) = raw[1..].find('\'') {
                let path_part = &raw[1..=end_quote];
                let rest_part = raw[end_quote + 2..].trim();
                let prompt = if rest_part.is_empty() { None } else { Some(rest_part.to_string()) };
                return (clean_str(path_part), prompt);
            }
        }

        // 2. Test if entire input (cleaned) exists
        let full_cleaned = clean_str(raw);
        if full_cleaned.exists() {
            return (full_cleaned, None);
        }

        // 3. Tokenize respecting backslash-escaped spaces (`\ `)
        let mut tokens = Vec::new();
        let mut current_token = String::new();
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(&next_c) = chars.peek() {
                    if next_c == ' ' {
                        current_token.push('\\');
                        current_token.push(' ');
                        chars.next();
                        continue;
                    }
                }
                current_token.push('\\');
            } else if c == ' ' {
                if !current_token.is_empty() {
                    tokens.push(current_token.clone());
                    current_token.clear();
                }
            } else {
                current_token.push(c);
            }
        }
        if !current_token.is_empty() {
            tokens.push(current_token);
        }

        // Scan from right to left to find the longest token sequence that exists on disk
        for k in (1..=tokens.len()).rev() {
            let candidate_str = tokens[..k].join(" ");
            let candidate_path = clean_str(&candidate_str);
            if candidate_path.exists() {
                let prompt_str = tokens[k..].join(" ").trim().to_string();
                let prompt = if prompt_str.is_empty() { None } else { Some(prompt_str) };
                return (candidate_path, prompt);
            }
        }

        // Fallback: first token is path, remainder is prompt
        if !tokens.is_empty() {
            let first_path = clean_str(&tokens[0]);
            let prompt_str = tokens[1..].join(" ").trim().to_string();
            let prompt = if prompt_str.is_empty() { None } else { Some(prompt_str) };
            (first_path, prompt)
        } else {
            (clean_str(raw), None)
        }
    }
}
