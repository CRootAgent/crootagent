use anyhow::Result;
use std::io::{self, Write};
use std::process::Command;

use super::state::ChatMessageItem;

pub fn last_assistant_message_text(messages: &[ChatMessageItem]) -> Option<String> {
    messages
        .iter()
        .rev()
        .find(|m| m.sender == "Lontar" && !m.text.trim().is_empty())
        .map(|m| m.text.clone())
}

pub fn format_all_messages_for_copy(messages: &[ChatMessageItem]) -> String {
    let mut parts = Vec::new();
    for msg in messages {
        if msg.text.trim().is_empty() {
            continue;
        }
        match msg.sender.as_str() {
            "User" => parts.push(format!("### Anda [{}]\n{}", msg.mode_name, msg.text.trim())),
            "Lontar" => parts.push(format!("### Lontar [{}]\n{}", msg.model_info, msg.text.trim())),
            "Tool" => parts.push(format!("### Alat\n{}", msg.text.trim())),
            "Error" => parts.push(format!("### Error\n{}", msg.text.trim())),
            _ => parts.push(format!("### Info\n{}", msg.text.trim())),
        }
    }
    parts.join("\n\n---\n\n")
}

pub fn base64_encode(input: &[u8]) -> String {
    crate::media::base64_encode_bytes(input)
}

pub fn copy_to_clipboard(text: &str) -> Result<()> {
    use std::process::Stdio;
    let mut copied = false;

    #[cfg(target_os = "macos")]
    {
        if let Ok(mut child) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if let Ok(status) = child.wait() {
                copied = status.success();
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(mut child) = Command::new("clip").stdin(Stdio::piped()).spawn() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if let Ok(status) = child.wait() {
                copied = status.success();
            }
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        for (cmd, args) in [
            ("wl-copy", &[][..]),
            ("xclip", &["-selection", "clipboard"][..]),
            ("xsel", &["--clipboard", "--input"][..]),
        ] {
            if let Ok(mut child) = Command::new(cmd).args(args).stdin(Stdio::piped()).spawn() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                if let Ok(status) = child.wait() {
                    if status.success() {
                        copied = true;
                        break;
                    }
                }
            }
        }
    }

    // Also send OSC 52 clipboard escape as universal terminal fallback
    let b64 = base64_encode(text.as_bytes());
    let mut stdout = io::stdout();
    let osc_ok = write!(stdout, "\x1b]52;c;{}\x07", b64).is_ok() && stdout.flush().is_ok();

    if copied || osc_ok {
        Ok(())
    } else {
        anyhow::bail!("Clipboard sistem dan terminal OSC 52 tidak tersedia")
    }
}

/// Read an image (screenshot) from the OS clipboard and save it to a temporary PNG file.
pub fn read_clipboard_image_to_temp() -> Result<std::path::PathBuf> {
    let dir = std::env::temp_dir().join("lontar-clipboard");
    std::fs::create_dir_all(&dir)?;
    let out_path = dir.join(format!("clip-{}.png", uuid::Uuid::new_v4()));

    #[cfg(target_os = "macos")]
    {
        if let Ok(status) = Command::new("pngpaste").arg(&out_path).status() {
            if status.success() && out_path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(out_path);
            }
        }
        // Native macOS AppleScript fallback (no external binary required)
        let escaped = out_path.display().to_string().replace('"', "\\\"");
        let script = format!(
            "try\nset imgData to the clipboard as «class PNGf»\nset outFile to open for access POSIX file \"{}\" with write permission\nset eof outFile to 0\nwrite imgData to outFile\nclose access outFile\non error errMsg\ntry\nclose access POSIX file \"{}\"\nend try\nerror errMsg\nend try",
            escaped, escaped
        );
        if let Ok(status) = Command::new("osascript").args(["-e", &script]).status() {
            if status.success() && out_path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(out_path);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let escaped = out_path.display().to_string().replace('\'', "''");
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $img = [System.Windows.Forms.Clipboard]::GetImage(); if ($null -eq $img) {{ exit 1 }}; $img.Save('{}', [System.Drawing.Imaging.ImageFormat]::Png)",
            escaped
        );
        if let Ok(status) = Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .status()
        {
            if status.success() && out_path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(out_path);
            }
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        for (cmd, args) in [
            ("wl-paste", &["--type", "image/png"][..]),
            ("xclip", &["-selection", "clipboard", "-t", "image/png", "-o"][..]),
        ] {
            if let Ok(output) = Command::new(cmd).args(args).output() {
                if output.status.success() && !output.stdout.is_empty() {
                    std::fs::write(&out_path, &output.stdout)?;
                    return Ok(out_path);
                }
            }
        }
    }

    let _ = std::fs::remove_file(&out_path);
    anyhow::bail!("Tidak ditemukan gambar PNG di clipboard sistem.")
}

pub fn open_url_in_browser(url: &str) -> Result<()> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        anyhow::bail!("URL tidak valid: {}", trimmed);
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(trimmed).spawn()?;
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd").args(["/C", "start", "", trimmed]).spawn()?;
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Command::new("xdg-open").arg(trimmed).spawn()?;
    }
    Ok(())
}


pub(crate) fn truncate_text(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars == 0 {
        s.to_string()
    } else if max_chars == 1 {
        "…".to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}
