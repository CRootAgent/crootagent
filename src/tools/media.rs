use super::Tool;
use crate::config::Config;
use crate::media::MediaEngine;
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub struct MediaInspectTool;

#[async_trait]
impl Tool for MediaInspectTool {
    fn name(&self) -> &'static str {
        "media_inspect"
    }

    fn description(&self) -> &'static str {
        "Inspeksi metadata berkas media (gambar, audio, atau video): format MIME, resolusi, durasi, codec, FPS, track audio, dan ukuran file."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path file gambar, audio, atau video yang ingin diperiksa"
                }
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let path_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Parameter 'path' wajib diisi"))?;
        let meta = MediaEngine::probe(Path::new(path_str))?;
        let json_pretty = serde_json::to_string_pretty(&meta)?;
        Ok(format!("{}\n\n```json\n{}\n```", meta.summary_line(), json_pretty))
    }
}

pub struct MediaProcessTool;

#[async_trait]
impl Tool for MediaProcessTool {
    fn name(&self) -> &'static str {
        "media_process"
    }

    fn description(&self) -> &'static str {
        "Olah berkas media lokal memakai ffmpeg: ekstrak keyframe video ('extract_frames'), ekstrak audio ('extract_audio'), potong durasi video ('trim'), konversi/resize ('convert'), atau buat thumbnail PNG ('thumbnail')."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["extract_frames", "extract_audio", "trim", "convert", "thumbnail"],
                    "description": "Operasi media yang dijalankan"
                },
                "path": {
                    "type": "string",
                    "description": "Path berkas media sumber"
                },
                "output": {
                    "type": "string",
                    "description": "Path file atau direktori output (opsional)"
                },
                "count": {
                    "type": "integer",
                    "description": "Jumlah frame untuk extract_frames (default 4)"
                },
                "format": {
                    "type": "string",
                    "description": "Format audio output untuk extract_audio (mp3, wav, ogg, m4a)"
                },
                "start": {
                    "type": "string",
                    "description": "Timestamp awal untuk trim (misal '00:00:05')"
                },
                "duration": {
                    "type": "string",
                    "description": "Durasi klip untuk trim (misal '10' atau '00:00:10')"
                },
                "width": {
                    "type": "integer",
                    "description": "Lebar target pixel untuk convert/resize"
                },
                "fps": {
                    "type": "integer",
                    "description": "Frame rate target untuk convert"
                }
            },
            "required": ["action", "path"]
        })
    }

    fn is_destructive(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Parameter 'action' wajib diisi"))?;
        let path_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Parameter 'path' wajib diisi"))?;
        let src = Path::new(path_str);
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("media");

        match action {
            "extract_frames" | "thumbnail" => {
                let count = if action == "thumbnail" {
                    1usize
                } else {
                    args.get("count").and_then(|v| v.as_u64()).unwrap_or(4) as usize
                };
                let out_dir = args
                    .get("output")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("{}_frames", stem)));
                let frames = MediaEngine::extract_video_keyframes(src, count, &out_dir)?;
                let list: Vec<String> = frames.iter().map(|p| format!("- `{}`", p.display())).collect();
                Ok(format!(
                    "✔ Berhasil mengekstrak {} frame dari '{}' ke `{}`:\n{}",
                    frames.len(),
                    src.display(),
                    out_dir.display(),
                    list.join("\n")
                ))
            }
            "extract_audio" => {
                let fmt = args
                    .get("format")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mp3")
                    .trim()
                    .to_lowercase();
                if !matches!(fmt.as_str(), "mp3" | "wav" | "ogg" | "opus" | "m4a" | "aac") {
                    bail!(
                        "Format audio '{}' tidak didukung (gunakan: mp3, wav, ogg, opus, m4a, aac).",
                        fmt
                    );
                }
                let out_path = args
                    .get("output")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("{}_audio.{}", stem, fmt)));
                let saved = MediaEngine::extract_audio(src, &out_path, &fmt)?;
                Ok(format!("✔ Audio berhasil diekstrak ke `{}`", saved.display()))
            }
            "trim" => {
                let start = args.get("start").and_then(|v| v.as_str()).unwrap_or("00:00:00");
                let duration = args.get("duration").and_then(|v| v.as_str()).unwrap_or("10");
                let out_path = args
                    .get("output")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("{}_trimmed.mp4", stem)));
                let saved = MediaEngine::trim_video(src, start, duration, &out_path)?;
                Ok(format!(
                    "✔ Video dipotong (start={}, duration={}) ke `{}`",
                    start,
                    duration,
                    saved.display()
                ))
            }
            "convert" => {
                let width = args.get("width").and_then(|v| v.as_u64()).map(|v| v as u32);
                let fps = args.get("fps").and_then(|v| v.as_u64()).map(|v| v as u32);
                let out_path = args
                    .get("output")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("{}_converted.mp4", stem)));
                let saved = MediaEngine::convert_media(src, &out_path, width, fps)?;
                Ok(format!("✔ Media berhasil dikonversi ke `{}`", saved.display()))
            }
            other => bail!(
                "Aksi media_process '{}' tidak dikenal. Pilih: extract_frames, extract_audio, trim, convert, thumbnail.",
                other
            ),
        }
    }
}

pub struct MediaGenerateTool;

#[async_trait]
impl Tool for MediaGenerateTool {
    fn name(&self) -> &'static str {
        "media_generate"
    }

    fn description(&self) -> &'static str {
        "Generate gambar (Imagen / DALL-E), video (Gemini Veo), atau audio TTS (OpenAI) memakai API key yang terkonfigurasi di Lontar."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": ["image", "video", "audio"],
                    "description": "Jenis media yang akan dibuat"
                },
                "prompt": {
                    "type": "string",
                    "description": "Deskripsi prompt gambar/video atau teks narasi untuk TTS"
                },
                "output": {
                    "type": "string",
                    "description": "Path file output (opsional)"
                },
                "provider": {
                    "type": "string",
                    "description": "Override provider ('gemini' atau 'openai')"
                },
                "model": {
                    "type": "string",
                    "description": "Override nama model generasi media"
                },
                "aspect_ratio": {
                    "type": "string",
                    "description": "Rasio aspek gambar/video, mis. '16:9', '1:1', '9:16'"
                },
                "voice": {
                    "type": "string",
                    "description": "Suara TTS OpenAI (mis. 'alloy', 'nova', 'echo')"
                }
            },
            "required": ["kind", "prompt"]
        })
    }

    fn is_destructive(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let kind = args
            .get("kind")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Parameter 'kind' wajib diisi ('image', 'video', atau 'audio')"))?;
        let prompt = args
            .get("prompt")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Parameter 'prompt' wajib diisi"))?;
        let config = Config::load().unwrap_or_default();
        let requested_provider = args.get("provider").and_then(|v| v.as_str());
        let short_id = &Uuid::new_v4().to_string()[..8];
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(180))
            .build()?;

        match kind {
            "image" => {
                let use_gemini = match requested_provider.map(|p| p.to_lowercase()).as_deref() {
                    Some("gemini") | Some("google") => true,
                    Some("openai") => false,
                    _ => config.get_api_key("gemini").is_some(),
                };
                let out_path = args
                    .get("output")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("lontar_image_{}.png", short_id)));
                let aspect = args.get("aspect_ratio").and_then(|v| v.as_str()).unwrap_or("1:1");

                if use_gemini {
                    let key = config.get_api_key("gemini").ok_or_else(|| {
                        anyhow!("gemini_api_key belum diset. Set lewat `/config set gemini_api_key <KEY>`.")
                    })?;
                    let base = config
                        .get_base_url("gemini")
                        .unwrap_or_else(|| "https://generativelanguage.googleapis.com".to_string());
                    let model = args
                        .get("model")
                        .and_then(|v| v.as_str())
                        .unwrap_or("imagen-3.0-generate-002");
                    let url = format!(
                        "{}/v1beta/models/{}:predict",
                        base.trim_end_matches('/'),
                        model
                    );
                    let res = client
                        .post(&url)
                        .header("x-goog-api-key", &key)
                        .json(&json!({
                            "instances": [{ "prompt": prompt }],
                            "parameters": { "sampleCount": 1, "aspectRatio": aspect }
                        }))
                        .send()
                        .await
                        .map_err(|e| anyhow!("Gagal menghubungi Gemini Imagen: {}", e.without_url()))?;
                    let status = res.status();
                    let text = res.text().await.unwrap_or_default();
                    if !status.is_success() {
                        bail!("Gemini Imagen error (HTTP {}): {}", status, text);
                    }
                    let val: Value = serde_json::from_str(&text)?;
                    let b64 = val
                        .get("predictions")
                        .and_then(|p| p.get(0))
                        .and_then(|p| p.get("bytesBase64Encoded"))
                        .and_then(|b| b.as_str())
                        .ok_or_else(|| anyhow!("Respons Imagen tidak memuat bytesBase64Encoded"))?;
                    let bytes = base64_decode_bytes(b64)?;
                    write_output_bytes(&out_path, &bytes)?;
                    Ok(format!("✔ Gambar berhasil dibuat ({}) dan disimpan ke `{}`", model, out_path.display()))
                } else {
                    let key = config.get_api_key("openai").ok_or_else(|| {
                        anyhow!("openai_api_key maupun gemini_api_key belum diset untuk generate image.")
                    })?;
                    let base = config
                        .get_base_url("openai")
                        .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
                    let model = args
                        .get("model")
                        .and_then(|v| v.as_str())
                        .unwrap_or("dall-e-3");
                    let url = format!("{}/images/generations", base.trim_end_matches('/'));
                    let res = client
                        .post(&url)
                        .bearer_auth(&key)
                        .json(&json!({
                            "model": model,
                            "prompt": prompt,
                            "n": 1,
                            "response_format": "b64_json"
                        }))
                        .send()
                        .await?;
                    let status = res.status();
                    let text = res.text().await.unwrap_or_default();
                    if !status.is_success() {
                        bail!("OpenAI Image error (HTTP {}): {}", status, text);
                    }
                    let val: Value = serde_json::from_str(&text)?;
                    let item = val
                        .get("data")
                        .and_then(|d| d.get(0))
                        .ok_or_else(|| anyhow!("Respons OpenAI Image kosong"))?;
                    if let Some(b64) = item.get("b64_json").and_then(|v| v.as_str()) {
                        let bytes = base64_decode_bytes(b64)?;
                        write_output_bytes(&out_path, &bytes)?;
                    } else if let Some(img_url) = item.get("url").and_then(|v| v.as_str()) {
                        let img_bytes = client.get(img_url).send().await?.bytes().await?;
                        write_output_bytes(&out_path, &img_bytes)?;
                    } else {
                        bail!("Respons OpenAI Image tidak memuat b64_json maupun url");
                    }
                    Ok(format!("✔ Gambar berhasil dibuat ({}) dan disimpan ke `{}`", model, out_path.display()))
                }
            }
            "video" => {
                let key = config.get_api_key("gemini").ok_or_else(|| {
                    anyhow!("Generasi video memerlukan gemini_api_key (Veo). Set lewat `/config set gemini_api_key <KEY>`.")
                })?;
                let base = config
                    .get_base_url("gemini")
                    .unwrap_or_else(|| "https://generativelanguage.googleapis.com".to_string());
                let model = args
                    .get("model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("veo-2.0-generate-001");
                let aspect = args.get("aspect_ratio").and_then(|v| v.as_str()).unwrap_or("16:9");
                let out_path = args
                    .get("output")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("lontar_video_{}.mp4", short_id)));

                let start_url = format!(
                    "{}/v1beta/models/{}:predictLongRunning",
                    base.trim_end_matches('/'),
                    model
                );
                let start_res = client
                    .post(&start_url)
                    .header("x-goog-api-key", &key)
                    .json(&json!({
                        "instances": [{ "prompt": prompt }],
                        "parameters": { "aspectRatio": aspect }
                    }))
                    .send()
                    .await
                    .map_err(|e| anyhow!("Gagal menghubungi Gemini Veo: {}", e.without_url()))?;
                let status = start_res.status();
                let start_text = start_res.text().await.unwrap_or_default();
                if !status.is_success() {
                    bail!("Gemini Veo error (HTTP {}): {}", status, start_text);
                }
                let start_val: Value = serde_json::from_str(&start_text)?;
                let op_name = start_val
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("Respons Veo tidak memuat operation name"))?
                    .to_string();

                let poll_url = format!(
                    "{}/v1beta/{}",
                    base.trim_end_matches('/'),
                    op_name.trim_start_matches('/')
                );
                let mut final_op = start_val;
                for _ in 0..60 {
                    if final_op.get("done").and_then(|v| v.as_bool()) == Some(true) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    let poll_res = client
                        .get(&poll_url)
                        .header("x-goog-api-key", &key)
                        .send()
                        .await
                        .map_err(|e| anyhow!("Gagal polling Gemini Veo: {}", e.without_url()))?;
                    if poll_res.status().is_success() {
                        final_op = poll_res.json().await?;
                    } else if poll_res.status().as_u16() < 500 {
                        let poll_status = poll_res.status();
                        let poll_err = poll_res.text().await.unwrap_or_default();
                        bail!("Gemini Veo polling error (HTTP {}): {}", poll_status, poll_err);
                    }
                }
                if final_op.get("done").and_then(|v| v.as_bool()) != Some(true) {
                    bail!("Generasi video Veo timeout menunggu operasi '{}'", op_name);
                }
                if let Some(err) = final_op.get("error") {
                    bail!("Generasi video Veo gagal: {}", err);
                }
                let video_uri = final_op
                    .pointer("/response/generateVideoResponse/generatedSamples/0/video/uri")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("Operasi Veo selesai tanpa video URI: {}", final_op))?;

                let dl_res = client
                    .get(video_uri)
                    .header("x-goog-api-key", &key)
                    .send()
                    .await?;
                if !dl_res.status().is_success() {
                    bail!("Gagal mengunduh video hasil Veo (HTTP {})", dl_res.status());
                }
                let vid_bytes = dl_res.bytes().await?;
                write_output_bytes(&out_path, &vid_bytes)?;
                Ok(format!(
                    "✔ Video Veo berhasil dibuat ({}) dan disimpan ke `{}` ({} byte)",
                    model,
                    out_path.display(),
                    vid_bytes.len()
                ))
            }
            "audio" => {
                let key = config.get_api_key("openai").ok_or_else(|| {
                    anyhow!("Generasi audio TTS memerlukan openai_api_key. Set lewat `/config set openai_api_key <KEY>`.")
                })?;
                let base = config
                    .get_base_url("openai")
                    .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
                let model = args
                    .get("model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("tts-1");
                let voice = args.get("voice").and_then(|v| v.as_str()).unwrap_or("alloy");
                let out_path = args
                    .get("output")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("lontar_audio_{}.mp3", short_id)));

                let url = format!("{}/audio/speech", base.trim_end_matches('/'));
                let res = client
                    .post(&url)
                    .bearer_auth(&key)
                    .json(&json!({
                        "model": model,
                        "input": prompt,
                        "voice": voice
                    }))
                    .send()
                    .await?;
                if !res.status().is_success() {
                    let err = res.text().await.unwrap_or_default();
                    bail!("OpenAI TTS error: {}", err);
                }
                let bytes = res.bytes().await?;
                write_output_bytes(&out_path, &bytes)?;
                Ok(format!("✔ Audio TTS berhasil dibuat ({}) dan disimpan ke `{}`", model, out_path.display()))
            }
            other => bail!("Kind '{}' tidak valid. Pilih: image, video, atau audio.", other),
        }
    }
}

fn write_output_bytes(out_path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(out_path, bytes).with_context(|| format!("Gagal menulis file output '{}'", out_path.display()))
}

fn base64_decode_bytes(input: &str) -> Result<Vec<u8>> {
    fn val(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 != 0 {
        bail!("Payload base64 tidak valid");
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        let a = val(chunk[0]).ok_or_else(|| anyhow!("Karakter base64 tidak valid"))?;
        let b = val(chunk[1]).ok_or_else(|| anyhow!("Karakter base64 tidak valid"))?;
        let c = if chunk[2] == b'=' { 0 } else { val(chunk[2]).ok_or_else(|| anyhow!("Karakter base64 tidak valid"))? };
        let d = if chunk[3] == b'=' { 0 } else { val(chunk[3]).ok_or_else(|| anyhow!("Karakter base64 tidak valid"))? };
        let triple = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((triple >> 16) & 0xFF) as u8);
        if chunk[2] != b'=' {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if chunk[3] != b'=' {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
}
