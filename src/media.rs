use anyhow::{anyhow, bail, Context, Result};
use image::GenericImageView;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

pub const INLINE_MEDIA_MAX_BYTES: u64 = 15 * 1024 * 1024; // 15 MB raw (~20 MB base64)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Audio,
    Video,
}

impl MediaKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::Image => "🖼",
            Self::Audio => "🎵",
            Self::Video => "🎬",
        }
    }
}

impl std::fmt::Display for MediaKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaMetadata {
    pub kind: MediaKind,
    pub mime_type: String,
    pub file_name: String,
    pub file_path: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_audio: Option<bool>,
}

impl MediaMetadata {
    pub fn summary_line(&self) -> String {
        let mut parts = vec![format!("{} {}", self.kind.icon(), self.file_name)];
        if let (Some(w), Some(h)) = (self.width, self.height) {
            parts.push(format!("{}x{}", w, h));
        }
        if let Some(dur) = self.duration_secs {
            parts.push(format!("{:.1}s", dur));
        }
        if let Some(ref codec) = self.codec {
            parts.push(codec.clone());
        }
        parts.push(format_bytes(self.size_bytes));
        parts.join(" · ")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

pub fn base64_encode_bytes(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub struct MediaEngine;

impl MediaEngine {
    pub fn detect_kind(path: &Path) -> Option<MediaKind> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())?;
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" => Some(MediaKind::Image),
            "mp3" | "wav" | "ogg" | "m4a" | "flac" | "aac" | "opus" => Some(MediaKind::Audio),
            "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" => Some(MediaKind::Video),
            _ => None,
        }
    }

    pub fn mime_for_path(path: &Path) -> Option<String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())?;
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "ogg" | "opus" => "audio/ogg",
            "m4a" => "audio/mp4",
            "flac" => "audio/flac",
            "aac" => "audio/aac",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            "mkv" => "video/x-matroska",
            "webm" => "video/webm",
            "avi" => "video/x-msvideo",
            _ => return None,
        };
        Some(mime.to_string())
    }

    pub fn has_ffmpeg() -> bool {
        Command::new("ffmpeg")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn has_ffprobe() -> bool {
        Command::new("ffprobe")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn require_ffmpeg() -> Result<()> {
        if !Self::has_ffmpeg() {
            bail!(
                "ffmpeg tidak ditemukan di PATH. Install ffmpeg terlebih dahulu (macOS: `brew install ffmpeg`, Ubuntu/Debian: `sudo apt install ffmpeg`, Windows: `winget install Gyan.FFmpeg`)."
            );
        }
        Ok(())
    }

    fn ensure_media_file(path: &Path) -> Result<()> {
        if !path.exists() || !path.is_file() {
            bail!("File media reguler tidak ditemukan: {}", path.display());
        }
        Ok(())
    }

    pub fn probe(path: &Path) -> Result<MediaMetadata> {
        Self::ensure_media_file(path)?;
        let kind = Self::detect_kind(path)
            .ok_or_else(|| anyhow!("Format media tidak didukung: {}", path.display()))?;
        let mime_type = Self::mime_for_path(path).unwrap_or_else(|| "application/octet-stream".to_string());
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let size_bytes = fs::metadata(path)
            .with_context(|| format!("Gagal membaca metadata {}", path.display()))?
            .len();

        let mut meta = MediaMetadata {
            kind,
            mime_type,
            file_name,
            file_path: path.to_string_lossy().to_string(),
            size_bytes,
            width: None,
            height: None,
            duration_secs: None,
            codec: None,
            fps: None,
            has_audio: None,
        };

        if kind == MediaKind::Image {
            if let Ok((w, h)) = image::image_dimensions(path) {
                meta.width = Some(w);
                meta.height = Some(h);
            }
            return Ok(meta);
        }

        // Audio / Video: use ffprobe if available, gracefully degrade if absent
        if Self::has_ffprobe() {
            if let Ok(out) = Command::new("ffprobe")
                .args([
                    "-v",
                    "quiet",
                    "-print_format",
                    "json",
                    "-show_format",
                    "-show_streams",
                ])
                .arg(path)
                .output()
            {
                if out.status.success() {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                        if let Some(dur_str) = val
                            .get("format")
                            .and_then(|f| f.get("duration"))
                            .and_then(|d| d.as_str())
                        {
                            if let Ok(d) = dur_str.parse::<f64>() {
                                meta.duration_secs = Some(d);
                            }
                        }
                        if let Some(streams) = val.get("streams").and_then(|s| s.as_array()) {
                            let mut has_audio = false;
                            for st in streams {
                                let codec_type = st.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
                                let codec_name = st.get("codec_name").and_then(|v| v.as_str()).map(|s| s.to_string());
                                if codec_type == "video" {
                                    meta.width = st.get("width").and_then(|v| v.as_u64()).map(|v| v as u32);
                                    meta.height = st.get("height").and_then(|v| v.as_u64()).map(|v| v as u32);
                                    if meta.codec.is_none() {
                                        meta.codec = codec_name;
                                    }
                                    if let Some(rate) = st.get("r_frame_rate").and_then(|v| v.as_str()) {
                                        if let Some((num, den)) = rate.split_once('/') {
                                            if let (Ok(n), Ok(d)) = (num.parse::<f64>(), den.parse::<f64>()) {
                                                if d > 0.0 {
                                                    meta.fps = Some((n / d * 100.0).round() / 100.0);
                                                }
                                            }
                                        }
                                    }
                                    if meta.duration_secs.is_none() {
                                        if let Some(sd) = st.get("duration").and_then(|v| v.as_str()) {
                                            if let Ok(d) = sd.parse::<f64>() {
                                                meta.duration_secs = Some(d);
                                            }
                                        }
                                    }
                                } else if codec_type == "audio" {
                                    has_audio = true;
                                    if kind == MediaKind::Audio && meta.codec.is_none() {
                                        meta.codec = codec_name;
                                    }
                                }
                            }
                            if kind == MediaKind::Video {
                                meta.has_audio = Some(has_audio);
                            } else if kind == MediaKind::Audio {
                                meta.has_audio = Some(true);
                            }
                        }
                    }
                }
            }
        }

        Ok(meta)
    }

    pub fn encode_file_base64(path: &Path, max_bytes: u64) -> Result<String> {
        Self::ensure_media_file(path)?;
        let meta = fs::metadata(path)
            .with_context(|| format!("Gagal mengakses file media '{}'", path.display()))?;
        if meta.len() > max_bytes {
            bail!(
                "Ukuran file '{}' ({}) melebihi batas inline {}",
                path.display(),
                format_bytes(meta.len()),
                format_bytes(max_bytes)
            );
        }
        let bytes = fs::read(path)
            .with_context(|| format!("Gagal membaca file media '{}'", path.display()))?;
        Ok(base64_encode_bytes(&bytes))
    }

    /// Render an image or representative video frame as Ratatui Unicode half-block (`▀`) colored lines.
    pub fn render_halfblock_preview(
        path: &Path,
        max_w: u16,
        max_h: u16,
    ) -> Result<Vec<Line<'static>>> {
        Self::ensure_media_file(path)?;
        let kind = Self::detect_kind(path)
            .ok_or_else(|| anyhow!("Format tidak didukung untuk preview: {}", path.display()))?;

        match kind {
            MediaKind::Audio => {
                let meta = Self::probe(path)?;
                let dur = meta
                    .duration_secs
                    .map(|d| format!("{:.1}s", d))
                    .unwrap_or_else(|| "unknown".to_string());
                let codec = meta.codec.unwrap_or_else(|| "audio".to_string());
                Ok(vec![
                    Line::from(Span::styled(
                        "  🎵 Audio Asset (Waveform Preview)",
                        Style::default().fg(Color::Rgb(251, 191, 36)),
                    )),
                    Line::from(Span::styled(
                        "  ▂▃▅▇█▇▅▃▂▁▂▄▆█▆▄▂▁▃▅▇█▇▅▃▂",
                        Style::default().fg(Color::Rgb(56, 189, 248)),
                    )),
                    Line::from(Span::styled(
                        format!("  Durasi: {} · Codec: {} · {}", dur, codec, format_bytes(meta.size_bytes)),
                        Style::default().fg(Color::Rgb(154, 160, 172)),
                    )),
                ])
            }
            MediaKind::Image => {
                let img = image::ImageReader::open(path)
                    .with_context(|| format!("Gagal membuka gambar '{}'", path.display()))?
                    .with_guessed_format()?
                    .decode()
                    .with_context(|| format!("Gagal decode gambar '{}'", path.display()))?;
                Ok(image_to_halfblock_lines(&img, max_w, max_h))
            }
            MediaKind::Video => {
                Self::require_ffmpeg()?;
                let tmp_dir = std::env::temp_dir().join(format!("lontar_prev_{}", Uuid::new_v4()));
                fs::create_dir_all(&tmp_dir)?;
                let frame_path = tmp_dir.join("preview.png");
                let seek = Self::probe(path)
                    .ok()
                    .and_then(|m| m.duration_secs)
                    .map(|d| if d > 2.0 { "00:00:01" } else { "00:00:00" })
                    .unwrap_or("00:00:00");

                let out = Command::new("ffmpeg")
                    .args(["-y", "-ss", seek, "-i"])
                    .arg(path)
                    .args(["-frames:v", "1", "-q:v", "2"])
                    .arg(&frame_path)
                    .output()?;

                let result = if out.status.success() && frame_path.exists() {
                    let img = image::ImageReader::open(&frame_path)?
                        .with_guessed_format()?
                        .decode()?;
                    Ok(image_to_halfblock_lines(&img, max_w, max_h))
                } else {
                    Err(anyhow!(
                        "ffmpeg gagal mengekstrak frame preview: {}",
                        String::from_utf8_lossy(&out.stderr)
                    ))
                };
                let _ = fs::remove_dir_all(&tmp_dir);
                result
            }
        }
    }

    pub fn render_ansi_halfblock(path: &Path, max_w: u16, max_h: u16) -> Result<String> {
        let lines = Self::render_halfblock_preview(path, max_w, max_h)?;
        let mut out = String::new();
        for line in lines {
            for sp in line.spans {
                let fg_code = match sp.style.fg {
                    Some(Color::Rgb(r, g, b)) => format!("\x1b[38;2;{};{};{}m", r, g, b),
                    _ => String::new(),
                };
                let bg_code = match sp.style.bg {
                    Some(Color::Rgb(r, g, b)) => format!("\x1b[48;2;{};{};{}m", r, g, b),
                    _ => String::new(),
                };
                out.push_str(&fg_code);
                out.push_str(&bg_code);
                out.push_str(&sp.content);
                out.push_str("\x1b[0m");
            }
            out.push('\n');
        }
        Ok(out)
    }

    /// Extract up to `count` evenly spaced PNG keyframes from a video into `out_dir`.
    pub fn extract_video_keyframes(
        path: &Path,
        count: usize,
        out_dir: &Path,
    ) -> Result<Vec<PathBuf>> {
        Self::require_ffmpeg()?;
        Self::ensure_media_file(path)?;
        let target_count = count.clamp(1, 16);
        fs::create_dir_all(out_dir)?;

        let duration = Self::probe(path)
            .ok()
            .and_then(|m| m.duration_secs)
            .unwrap_or(0.0);

        let mut extracted = Vec::new();
        for idx in 0..target_count {
            let ts = if duration > 0.2 && target_count > 1 {
                let frac = (idx as f64 + 0.5) / (target_count as f64);
                (duration * frac).max(0.0)
            } else {
                0.0
            };
            let ts_str = format!("{:.3}", ts);
            let out_file = out_dir.join(format!("frame_{:02}.png", idx + 1));

            let out = Command::new("ffmpeg")
                .args(["-y", "-ss", &ts_str, "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale='min(1280,iw)':-2"])
                .arg(&out_file)
                .output()
                .with_context(|| "Gagal menjalankan ffmpeg untuk ekstrak frame")?;

            if out.status.success() && out_file.exists() {
                extracted.push(out_file);
            }
        }

        if extracted.is_empty() {
            // Fallback single frame at t=0
            let out_file = out_dir.join("frame_01.png");
            let out = Command::new("ffmpeg")
                .args(["-y", "-i"])
                .arg(path)
                .args(["-frames:v", "1"])
                .arg(&out_file)
                .output()?;
            if out.status.success() && out_file.exists() {
                extracted.push(out_file);
            } else {
                bail!(
                    "ffmpeg gagal mengekstrak keyframe dari '{}': {}",
                    path.display(),
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }

        Ok(extracted)
    }

    pub fn extract_audio(path: &Path, out_path: &Path, format: &str) -> Result<PathBuf> {
        Self::require_ffmpeg()?;
        Self::ensure_media_file(path)?;
        let fmt_lower = format.trim().to_lowercase();
        if !matches!(fmt_lower.as_str(), "mp3" | "wav" | "ogg" | "opus" | "m4a" | "aac") {
            bail!(
                "Format audio '{}' tidak didukung (gunakan: mp3, wav, ogg, opus, m4a, aac).",
                format
            );
        }
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let codec_args: &[&str] = match fmt_lower.as_str() {
            "wav" => &["-vn", "-acodec", "pcm_s16le"],
            "ogg" | "opus" => &["-vn", "-acodec", "libopus"],
            "m4a" | "aac" => &["-vn", "-acodec", "aac"],
            _ => &["-vn", "-acodec", "libmp3lame", "-q:a", "2"],
        };
        let out = Command::new("ffmpeg")
            .args(["-y", "-i"])
            .arg(path)
            .args(codec_args)
            .arg(out_path)
            .output()?;
        if !out.status.success() || !out_path.exists() {
            bail!(
                "ffmpeg gagal mengekstrak audio: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Ok(out_path.to_path_buf())
    }

    pub fn trim_video(
        path: &Path,
        start: &str,
        duration: &str,
        out_path: &Path,
    ) -> Result<PathBuf> {
        Self::require_ffmpeg()?;
        Self::ensure_media_file(path)?;
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let out = Command::new("ffmpeg")
            .args(["-y", "-ss", start, "-i"])
            .arg(path)
            .args(["-t", duration, "-c:v", "libx264", "-c:a", "aac", "-movflags", "+faststart"])
            .arg(out_path)
            .output()?;
        if !out.status.success() || !out_path.exists() {
            bail!(
                "ffmpeg gagal memotong video: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Ok(out_path.to_path_buf())
    }

    pub fn convert_media(
        path: &Path,
        out_path: &Path,
        width: Option<u32>,
        fps: Option<u32>,
    ) -> Result<PathBuf> {
        Self::require_ffmpeg()?;
        Self::ensure_media_file(path)?;
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-y", "-i"]).arg(path);
        if let Some(w) = width {
            cmd.args(["-vf", &format!("scale={}:-2", w)]);
        }
        if let Some(r) = fps {
            cmd.args(["-r", &r.to_string()]);
        }
        cmd.arg(out_path);
        let out = cmd.output()?;
        if !out.status.success() || !out_path.exists() {
            bail!(
                "ffmpeg gagal mengonversi media: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Ok(out_path.to_path_buf())
    }
}

fn image_to_halfblock_lines(
    img: &image::DynamicImage,
    max_w: u16,
    max_h: u16,
) -> Vec<Line<'static>> {
    let target_w = max_w.max(4) as u32;
    let target_h = (max_h.max(2) as u32) * 2;
    let resized = img.thumbnail(target_w, target_h);
    let (w, h) = resized.dimensions();
    let rgba = resized.to_rgba8();

    let mut lines = Vec::new();
    let mut y = 0u32;
    while y < h {
        let mut spans = Vec::with_capacity(w as usize);
        for x in 0..w {
            let top = rgba.get_pixel(x, y);
            let top_col = Color::Rgb(top[0], top[1], top[2]);
            let bot_col = if y + 1 < h {
                let bot = rgba.get_pixel(x, y + 1);
                Color::Rgb(bot[0], bot[1], bot[2])
            } else {
                Color::Rgb(24, 26, 31)
            };
            spans.push(Span::styled(
                "▀",
                Style::default().fg(top_col).bg(bot_col),
            ));
        }
        lines.push(Line::from(spans));
        y += 2;
    }
    lines
}
