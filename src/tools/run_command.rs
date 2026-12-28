use super::Tool;
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::timeout;

pub struct RunCommandTool;

#[cfg(target_os = "macos")]
fn build_macos_seatbelt_profile(workspace: &Path) -> String {
    let resolved = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let esc = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    };
    let ws = esc(&resolved);
    let raw_ws = esc(workspace);
    format!(
        "(version 1)\n\
         (allow default)\n\
         (deny file-write* (regex #\"^/\"))\n\
         (allow file-write*\n\
           (subpath \"{}\")\n\
           (subpath \"{}\")\n\
           (subpath \"/tmp\")\n\
           (subpath \"/private/tmp\")\n\
           (subpath \"/var/folders\")\n\
           (subpath \"/private/var/folders\")\n\
           (subpath \"/dev\"))",
        ws, raw_ws
    )
}

fn truncate_command_output(raw: &str, max_chars: usize, label: &str) -> String {
    let total = raw.chars().count();
    if total <= max_chars {
        return raw.to_string();
    }
    let spill_note = {
        let path = std::env::temp_dir().join(format!(
            "lontar_cmd_{}_{}.log",
            label,
            uuid::Uuid::new_v4().simple()
        ));
        if std::fs::write(&path, raw).is_ok() {
            format!(" | output lengkap disimpan di '{}' (baca dengan read_file)", path.display())
        } else {
            String::new()
        }
    };
    let head: String = raw.chars().take(max_chars / 2).collect();
    let tail: String = raw
        .chars()
        .skip(total.saturating_sub(max_chars / 2))
        .collect();
    format!(
        "{}\n... [{} karakter dipotong di tengah{}] ...\n{}",
        head,
        total - max_chars,
        spill_note,
        tail
    )
}

#[async_trait]
impl Tool for RunCommandTool {
    fn name(&self) -> &'static str {
        "run_command"
    }

    fn description(&self) -> &'static str {
        "Mengeksekusi perintah shell/terminal di sistem operasi lokal dan menangkap output stdout, stderr, serta exit code (mendukung mode sandbox macOS)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Perintah shell lengkap yang ingin dijalankan (mis. 'git status', 'cargo test')"
                },
                "cwd": {
                    "type": "string",
                    "description": "Direktori kerja tempat perintah dijalankan (opsional, default: direktori aktif saat ini)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Batas waktu eksekusi dalam detik (opsional, default: 60)"
                },
                "sandbox": {
                    "type": "boolean",
                    "description": "Jalankan di sandbox OS (Seatbelt macOS) agar write di luar workspace ditolak (opsional)"
                }
            },
            "required": ["command"]
        })
    }

    fn is_destructive(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let command_str = args
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Argumen 'command' wajib diisi"))?;

        let cwd = args.get("cwd").and_then(|v| v.as_str());
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(60)
            .clamp(1, 300);
        let use_sandbox = args
            .get("sandbox")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| std::env::var("LONTAR_SANDBOX").ok().as_deref() == Some("1"));

        let workdir_buf = match cwd {
            Some(d) => std::path::PathBuf::from(d),
            None => std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
        };

        #[cfg(target_os = "windows")]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.args(["/C", command_str]);
            c
        };

        #[cfg(not(target_os = "windows"))]
        let mut cmd = {
            #[cfg(target_os = "macos")]
            let sandbox_bin = if use_sandbox && Path::new("/usr/bin/sandbox-exec").exists() {
                let profile = build_macos_seatbelt_profile(&workdir_buf);
                let mut c = Command::new("/usr/bin/sandbox-exec");
                c.args(["-p", &profile, "sh", "-c", command_str]);
                Some(c)
            } else {
                None
            };
            #[cfg(not(target_os = "macos"))]
            let sandbox_bin: Option<Command> = None;

            if let Some(c) = sandbox_bin {
                c
            } else {
                let _ = use_sandbox;
                let mut c = Command::new("sh");
                c.args(["-c", command_str]);
                c
            }
        };

        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let run_future = async {
            let child = cmd
                .spawn()
                .with_context(|| format!("Gagal spawn proses: {}", command_str))?;
            let output = child
                .wait_with_output()
                .await
                .with_context(|| "Gagal menunggu proses selesai")?;
            Ok::<std::process::Output, anyhow::Error>(output)
        };

        let result = match timeout(Duration::from_secs(timeout_secs), run_future).await {
            Ok(output_res) => output_res?,
            Err(_) => {
                anyhow::bail!(
                    "Perintah melampaui batas waktu timeout ({} detik): {}",
                    timeout_secs,
                    command_str
                );
            }
        };

        let stdout = truncate_command_output(&String::from_utf8_lossy(&result.stdout), 24_000, "stdout");
        let stderr = truncate_command_output(&String::from_utf8_lossy(&result.stderr), 12_000, "stderr");
        let status = result.status.code().unwrap_or(-1);

        let mut output = String::new();
        output.push_str(&format!("Exit Code: {}\n", status));
        if !stdout.is_empty() {
            output.push_str("--- STDOUT ---\n");
            output.push_str(&stdout);
            output.push('\n');
        }
        if !stderr.is_empty() {
            output.push_str("--- STDERR ---\n");
            output.push_str(&stderr);
            output.push('\n');
        }

        Ok(output)
    }
}
