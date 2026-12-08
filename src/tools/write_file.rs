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
        "Membuat atau menimpa file dengan konten yang diberikan. Otomatis membuat direktori induk jika belum ada."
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
                    "description": "Konten teks lengkap yang akan ditulis ke file"
                },
                "overwrite": {
                    "type": "boolean",
                    "description": "Boleh menimpa jika file sudah ada (default: true)"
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

        let path = Path::new(path_str);

        if path.exists() && !overwrite {
            anyhow::bail!("File '{}' sudah ada dan overwrite diset ke false.", path_str);
        }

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
        fs::write(&tmp_path, content)
            .with_context(|| format!("Gagal menulis berkas sementara untuk '{}'", path_str))?;

        if let Err(rename_err) = fs::rename(&tmp_path, path) {
            let fallback_res = fs::write(path, content);
            let _ = fs::remove_file(&tmp_path);
            fallback_res.with_context(|| {
                format!(
                    "Gagal menulis file '{}' (rename error: {})",
                    path_str, rename_err
                )
            })?;
        }

        Ok(format!("Berhasil menulis {} byte ke '{}'", content.len(), path_str))
    }
}
