use super::Tool;
use crate::document::DocumentEngine;
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub struct ReadFileTool;

#[async_trait]
impl Tool for ReadFileTool {
    fn name(&self) -> &'static str {
        "read_file"
    }

    fn description(&self) -> &'static str {
        "Membaca isi file lokal (teks, kode sumber, PDF, maupun Word .docx) dengan nomor baris. Mendukung pembacaan seluruh file atau rentang baris tertentu (start_line, end_line)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path relatif atau absolut ke file yang ingin dibaca"
                },
                "start_line": {
                    "type": "integer",
                    "description": "Nomor baris awal (1-indexed, opsional)"
                },
                "end_line": {
                    "type": "integer",
                    "description": "Nomor baris akhir (inklusif, opsional)"
                }
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let path_owned = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Argumen 'path' wajib diisi"))?
            .to_string();
        let start_line = args.get("start_line").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
        let requested_end = args.get("end_line").and_then(|v| v.as_u64()).map(|v| v as usize);

        tokio::task::spawn_blocking(move || -> Result<String> {
            let path = Path::new(&path_owned);
            if !path.exists() {
                anyhow::bail!("File '{}' tidak ditemukan.", path_owned);
            }

            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();

            let start = if start_line > 0 { start_line - 1 } else { 0 };
            if let Some(req_end) = requested_end {
                if req_end < start + 1 {
                    anyhow::bail!(
                        "end_line ({}) harus >= start_line ({})",
                        req_end,
                        start + 1
                    );
                }
            }

            const DEFAULT_MAX_LINES: usize = 400;
            const MAX_OUTPUT_BYTES: usize = 48_000;

            let is_structured_doc = matches!(
                ext.as_str(),
                "docx" | "pdf" | "pptx" | "xlsx" | "epub" | "doc" | "xls" | "zip" | "rar"
            );

            let (total_lines, actual_end, hit_byte_cap, body) = if is_structured_doc {
                let content = DocumentEngine::extract_text(path, &ext).with_context(|| {
                    format!("Gagal mengekstrak isi {} '{}'", ext.to_uppercase(), path_owned)
                })?;
                let lines: Vec<&str> = content.lines().collect();
                let total_lines = lines.len();
                if start >= total_lines && total_lines > 0 {
                    anyhow::bail!(
                        "start_line {} melebihi total baris file ({})",
                        start_line,
                        total_lines
                    );
                }
                let tentative_end = requested_end
                    .unwrap_or_else(|| start.saturating_add(DEFAULT_MAX_LINES))
                    .min(total_lines);
                let mut actual_end = start;
                let mut hit_byte_cap = false;
                let mut body = String::new();
                for (idx, line) in lines[start..tentative_end].iter().enumerate() {
                    let formatted = format!("{:4}: {}\n", start + idx + 1, line);
                    if actual_end > start && body.len() + formatted.len() > MAX_OUTPUT_BYTES {
                        hit_byte_cap = true;
                        break;
                    }
                    body.push_str(&formatted);
                    actual_end = start + idx + 1;
                }
                (total_lines, actual_end, hit_byte_cap, body)
            } else {
                use std::io::{BufRead, BufReader, Read};
                // Quick binary check on first 8 KiB to avoid gibberish or UTF-8 failures
                {
                    let mut probe = fs::File::open(path)
                        .with_context(|| format!("Gagal membaca file '{}'", path_owned))?;
                    let mut sample = [0u8; 8192];
                    let n = probe.read(&mut sample).unwrap_or(0);
                    if sample[..n].contains(&0) {
                        anyhow::bail!(
                            "File '{}' terdeteksi sebagai berkas biner (mengandung byte NUL). Gunakan `media_inspect` untuk media atau `run_command` untuk inspeksi biner.",
                            path_owned
                        );
                    }
                }
                let file = fs::File::open(path)
                    .with_context(|| format!("Gagal membaca file '{}'", path_owned))?;
                let mut reader = BufReader::with_capacity(64 * 1024, file);
                let target_end = requested_end.unwrap_or_else(|| start.saturating_add(DEFAULT_MAX_LINES));
                let mut raw_buf = Vec::new();
                let mut total_lines = 0usize;
                let mut actual_end = start;
                let mut hit_byte_cap = false;
                let mut body = String::new();
                loop {
                    raw_buf.clear();
                    let n = reader
                        .read_until(b'\n', &mut raw_buf)
                        .with_context(|| format!("Gagal membaca file '{}'", path_owned))?;
                    if n == 0 {
                        break;
                    }
                    let line_idx = total_lines;
                    total_lines += 1;
                    if line_idx >= start && line_idx < target_end && !hit_byte_cap {
                        let decoded = String::from_utf8_lossy(&raw_buf);
                        let clean = decoded.trim_end_matches(&['\r', '\n'][..]);
                        let formatted = format!("{:4}: {}\n", line_idx + 1, clean);
                        if actual_end > start && body.len() + formatted.len() > MAX_OUTPUT_BYTES {
                            hit_byte_cap = true;
                        } else {
                            body.push_str(&formatted);
                            actual_end = line_idx + 1;
                        }
                    }
                }
                if start >= total_lines && total_lines > 0 {
                    anyhow::bail!(
                        "start_line {} melebihi total baris file ({})",
                        start_line,
                        total_lines
                    );
                }
                (total_lines, actual_end, hit_byte_cap, body)
            };

            let mut output = String::new();
            output.push_str(&format!(
                "--- Menampilkan baris {}-{} dari total {} baris di '{}' ---\n",
                if total_lines == 0 { 0 } else { start + 1 },
                actual_end,
                total_lines,
                path_owned
            ));
            output.push_str(&body);
            if actual_end < total_lines {
                let reason = if hit_byte_cap {
                    "batas ukuran output 48 KiB"
                } else {
                    "batas default 400 baris"
                };
                output.push_str(&format!(
                    "... [Terpotong karena {} — lanjutkan dengan start_line={}]\n",
                    reason,
                    actual_end + 1
                ));
            }
            Ok(output)
        })
        .await?
    }
}
