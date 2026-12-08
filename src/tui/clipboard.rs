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
