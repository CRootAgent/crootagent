use super::Tool;
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use uuid::Uuid;

pub struct WriteFileTool;

#[async_trait]
impl Tool for WriteFileTool {
    fn name(&self) -> &'static str {
        "write_file"
    }

    fn description(&self) -> &'static str {
        "Membuat, menimpa, atau menambahkan teks di akhir file (append: true untuk file panjang bertahap). Otomatis membuat direktori induk dan mengembalikan jumlah baris serta kata total."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path relatif atau absolut ke file yang ingin ditulis"
                },
                "content": {
                    "type": "string",
                    "description": "Konten teks yang akan ditulis (atau ditambahkan di akhir file bila append: true)"
                },
                "overwrite": {
                    "type": "boolean",
                    "description": "Boleh menimpa jika file sudah ada saat append false (default: true)"
                },
                "append": {
                    "type": "boolean",
                    "description": "Tambahkan content ke akhir file tanpa menimpa isi lama (default: false; gunakan untuk menulis dokumen/novel panjang bertahap)"
                }
            },
            "required": ["path", "content"]
        })
    }

    fn is_destructive(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let path_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Argumen 'path' wajib diisi"))?;

        let content = args
            .get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Argumen 'content' wajib diisi"))?;

        let overwrite = args
            .get("overwrite")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        let append = args
            .get("append")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let path = Path::new(path_str);

        if path.exists() && !overwrite && !append {
            anyhow::bail!("File '{}' sudah ada dan overwrite diset ke false.", path_str);
        }

        let final_content = if append && path.exists() {
            let existing = fs::read_to_string(path)
                .with_context(|| format!("Gagal membaca file '{}' sebelum append", path_str))?;
            let need_nl = !existing.is_empty()
                && !existing.ends_with('\n')
                && !content.starts_with('\n');
            let mut combined = String::with_capacity(existing.len() + content.len() + usize::from(need_nl));
            combined.push_str(&existing);
            if need_nl {
                combined.push('\n');
            }
            combined.push_str(content);
            combined
        } else {
            content.to_string()
        };

        let parent_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !parent_dir.exists() {
            fs::create_dir_all(parent_dir)
                .with_context(|| format!("Gagal membuat direktori induk {:?}", parent_dir))?;
        }

        // Atomic write via sibling temporary file to prevent partial/corrupted writes
        let tmp_name = format!(".lontar_tmp_{}", Uuid::new_v4());
        let tmp_path = parent_dir.join(tmp_name);
        fs::write(&tmp_path, &final_content)
            .with_context(|| format!("Gagal menulis berkas sementara untuk '{}'", path_str))?;

        if let Err(rename_err) = fs::rename(&tmp_path, path) {
            let fallback_res = fs::write(path, &final_content);
            let _ = fs::remove_file(&tmp_path);
            fallback_res.with_context(|| {
                format!(
                    "Gagal menulis file '{}' (rename error: {})",
                    path_str, rename_err
                )
            })?;
        }

        let total_lines = final_content.lines().count();
        let total_words = final_content.split_whitespace().count();
        if append {
            Ok(format!(
                "Berhasil menambahkan {} byte ke '{}' (total: {} byte, {} baris, {} kata)",
                content.len(),
                path_str,
                final_content.len(),
                total_lines,
                total_words
            ))
        } else {
            Ok(format!(
                "Berhasil menulis {} byte ({} baris, {} kata) ke '{}'",
                final_content.len(),
                total_lines,
                total_words,
                path_str
            ))
        }
    }
}
